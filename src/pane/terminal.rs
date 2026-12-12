//! A single terminal pane: PTY + alacritty grid + rendering + key input.

use std::{borrow::Cow, ops::Range, sync::Arc};

use alacritty_terminal::{
    event::{Event as TermEvent, EventListener, WindowSize},
    event_loop::{EventLoop, EventLoopSender, Msg},
    grid::Dimensions,
    index::{Column, Line, Point, Side},
    selection::{Selection, SelectionType},
    sync::FairMutex,
    term::{cell::Flags, Config, Term, TermMode},
    tty,
    vte::ansi::{Color, NamedColor},
};
use crate::settings::config;

/// Gap between typed text and its Enter in `send_line`, so the receiving TUI sees the Enter as a keypress.
const SUBMIT_DELAY: std::time::Duration = std::time::Duration::from_millis(400);
use gpui_kit::{
    actions, canvas, div, font, point, prelude::*, px, rgb, size, App, Bounds, ClipboardItem,
    Context, ElementInputHandler, EntityInputHandler, EventEmitter, FocusHandle, UTF16Selection, Focusable, FontFallbacks, FontWeight, Hsla, KeyDownEvent,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Rgba, ScrollEvent, SharedString, Size,
    Window,
};

actions!(terminal_pane, [SendTab, SendBackTab, CopySelection, PasteClipboard, ClearTerminal]);

// Key bindings for these actions are installed by `keymap` (Tab/Shift-Tab are fixed there:
// gpui-base's `Root` binds them to focus movement, so the deeper "Terminal" context
// rebinds them to the pane).

/// What a wheel event does, given the terminal's mode.
#[derive(Debug, PartialEq, Eq)]
enum WheelAction {
    /// App enabled mouse reporting: send wheel button events.
    Report,
    /// Alt screen without mouse reporting (alternate scroll): send arrow keys.
    Arrows,
    /// Scroll our own scrollback.
    Scrollback,
}

fn wheel_action(mode: TermMode) -> WheelAction {
    if mode.intersects(TermMode::MOUSE_MODE) {
        WheelAction::Report
    } else if mode.contains(TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL) {
        WheelAction::Arrows
    } else {
        WheelAction::Scrollback
    }
}

/// Accumulate a pixel delta (positive = towards older output) and return whole lines to scroll.
fn take_wheel_lines(acc: &mut f32, delta_px: f32, line_px: f32) -> i32 {
    if line_px <= 0.0 {
        return 0;
    }
    *acc += delta_px / line_px;
    let whole = acc.trunc();
    *acc -= whole;
    whole as i32
}

const SELECTION_BG: u32 = 0x264f78;

/// Line height used for the grid (font size x configured multiplier).
pub fn line_height() -> Pixels {
    let f = &config::get().font;
    (px(f.size) * f.line_height).round()
}

/// Width of one terminal cell for the configured font.
pub fn cell_width(window: &Window) -> Pixels {
    advance_m(window.text_system())
}

pub fn cell_width_for(cx: &App) -> Pixels {
    advance_m(&cx.text_system().clone())
}

fn advance_m(text_system: &gpui_kit::TextSystem) -> Pixels {
    let f = &config::get().font;
    let font_id = text_system.resolve_font(&font(f.family.clone()));
    text_system
        .advance(font_id, px(f.size), 'm')
        .map(|s| s.width)
        .unwrap_or(px(f.size * 0.602))
}

pub enum PaneEvent {
    /// The shell exited.
    Exited,
    /// Title or grid size changed; the workspace should redraw.
    Changed,
    /// The pane was clicked and wants focus.
    Focused,
    /// Editor panes: a short message for the status bar.
    Notice(String),
    /// Editor panes: the buffer has no path yet; ask for a save destination.
    NeedSavePath,
    /// Editor panes: the × of a file tab was clicked (the workspace asks about unsaved changes, then closes it).
    CloseFileTab(u64),
}

#[derive(Clone)]
struct Listener(smol::channel::Sender<TermEvent>);

impl EventListener for Listener {
    fn send_event(&self, event: TermEvent) {
        let _ = self.0.try_send(event);
    }
}

struct TermSize {
    cols: usize,
    rows: usize,
}

impl Dimensions for TermSize {
    fn total_lines(&self) -> usize {
        self.rows
    }
    fn screen_lines(&self) -> usize {
        self.rows
    }
    fn columns(&self) -> usize {
        self.cols
    }
}

pub struct TerminalPane {
    term: Arc<FairMutex<Term<Listener>>>,
    sender: EventLoopSender,
    focus_handle: FocusHandle,
    cell_width: Pixels,
    line_height: Pixels,
    pub size: (usize, usize), // (cols, rows)
    origin: gpui_kit::Point<Pixels>,
    dragging: bool,
    /// Fractional lines left over from precise (trackpad) scroll deltas.
    scroll_acc: f32,
    pub title: Option<String>,
    /// Process id of the shell (for its working directory).
    pid: u32,
    /// Foreground process group of the PTY (sidebar agent icons); polled by the workspace.
    pub probe: Option<Arc<crate::ui::agent_icons::Probe>>,
    /// IME composition (uncommitted) text, shown inline at the cursor.
    marked: Option<String>,
    /// Caret inside the marked text (UTF-16 offsets into it).
    marked_sel: Range<usize>,
}

/// Working directory of a pane's shell. The PTY's child may be `login` (setuid, its cwd
/// is not readable) which runs the shell as its child: follow the first child while
/// the process itself has no readable cwd.
pub fn shell_cwd(pid: u32) -> Option<std::path::PathBuf> {
    let mut pid = pid;
    for _ in 0..4 {
        if let Some(p) = pid_cwd(pid) {
            return Some(p);
        }
        pid = first_child(pid)?;
    }
    None
}

#[cfg(target_os = "macos")]
fn first_child(pid: u32) -> Option<u32> {
    let mut buf = [0 as libc::pid_t; 16];
    // SAFETY: the buffer is valid for the stated size.
    let n = unsafe {
        libc::proc_listchildpids(pid as libc::pid_t, buf.as_mut_ptr() as *mut libc::c_void, std::mem::size_of_val(&buf) as libc::c_int)
    };
    (n > 0).then(|| buf[0] as u32).filter(|c| *c > 0)
}

#[cfg(not(target_os = "macos"))]
fn first_child(_pid: u32) -> Option<u32> {
    None
}

/// Working directory of process `pid` (macOS: `proc_pidinfo`; elsewhere None).
#[cfg(target_os = "macos")]
pub fn pid_cwd(pid: u32) -> Option<std::path::PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    // SAFETY: plain C struct of integers/bytes, filled by proc_pidinfo; the path is read
    // as bytes within the struct up to the first NUL.
    unsafe {
        let mut info: libc::proc_vnodepathinfo = std::mem::zeroed();
        let size = std::mem::size_of::<libc::proc_vnodepathinfo>() as libc::c_int;
        let n = libc::proc_pidinfo(
            pid as libc::c_int,
            libc::PROC_PIDVNODEPATHINFO,
            0,
            &mut info as *mut _ as *mut libc::c_void,
            size,
        );
        if n < size {
            return None;
        }
        let p = info.pvi_cdir.vip_path.as_ptr() as *const u8;
        let bytes = std::slice::from_raw_parts(p, std::mem::size_of_val(&info.pvi_cdir.vip_path));
        let end = bytes.iter().position(|&b| b == 0)?;
        (end > 0).then(|| std::path::PathBuf::from(std::ffi::OsStr::from_bytes(&bytes[..end])))
    }
}

#[cfg(not(target_os = "macos"))]
pub fn pid_cwd(_pid: u32) -> Option<std::path::PathBuf> {
    None
}

/// Terminal cell width of a char (2 for East Asian wide / fullwidth, else 1).
pub fn char_cols(c: char) -> usize {
    let u = c as u32;
    let wide = matches!(u,
        0x1100..=0x115F | 0x2E80..=0x303E | 0x3041..=0x33FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF
        | 0xA000..=0xA4CF | 0xAC00..=0xD7A3 | 0xF900..=0xFAFF | 0xFE30..=0xFE6F
        | 0xFF00..=0xFF60 | 0xFFE0..=0xFFE6 | 0x1F300..=0x1F64F | 0x1F900..=0x1F9FF
        | 0x20000..=0x3FFFD);
    if wide { 2 } else { 1 }
}

fn utf16_len(s: &str) -> usize {
    s.encode_utf16().count()
}

/// Display columns of the first `utf16_end` UTF-16 units of `s`.
fn cols_before(s: &str, utf16_end: usize) -> usize {
    let mut n = 0;
    let mut cols = 0;
    for c in s.chars() {
        if n >= utf16_end {
            break;
        }
        n += c.len_utf16();
        cols += char_cols(c);
    }
    cols
}

impl EventEmitter<PaneEvent> for TerminalPane {}

impl Focusable for TerminalPane {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl TerminalPane {
    /// `cwd` overrides `terminal.working_directory`; `command` is typed into the
    /// interactive shell (plus a newline) right after the PTY starts, so the shell
    /// stays alive after the command ends.
    pub fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        cwd: Option<std::path::PathBuf>,
        command: Option<String>,
    ) -> Self {
        Self::build(window, cx, cwd, command, None)
    }

    /// A pane that runs `program args` directly instead of the shell (the pane closes when it exits),
    /// with `env` added to the usual pane environment. Nothing is typed into a shell, so the user's
    /// shell history stays untouched.
    pub fn new_program(
        window: &mut Window,
        cx: &mut Context<Self>,
        program: String,
        args: Vec<String>,
        env: Vec<(String, String)>,
    ) -> Self {
        Self::build(window, cx, None, None, Some((tty::Shell::new(program, args), env)))
    }

    fn build(
        window: &mut Window,
        cx: &mut Context<Self>,
        cwd: Option<std::path::PathBuf>,
        command: Option<String>,
        program: Option<(tty::Shell, Vec<(String, String)>)>,
    ) -> Self {
        let (tx, rx) = smol::channel::unbounded();
        let listener = Listener(tx);

        let cfg = config::get();
        let (cols, rows) = (cfg.window.columns, cfg.window.rows);
        let term_config = Config {
            scrolling_history: cfg.terminal.scrollback,
            // Without this alacritty_terminal ignores CSI > u, so apps like Claude Code never
            // get the kitty keyboard mode and Shift+Enter can't be told from Enter.
            kitty_keyboard: true,
            ..Config::default()
        };
        let term = Arc::new(FairMutex::new(Term::new(
            term_config,
            &TermSize { cols, rows },
            listener.clone(),
        )));

        let (program_shell, program_env) = match program {
            Some((sh, env)) => (Some(sh), env),
            None => (None, Vec::new()),
        };
        let options = tty::Options {
            shell: program_shell.or_else(|| {
                cfg.terminal.shell.clone().map(|p| tty::Shell::new(p, cfg.terminal.args.clone()))
            }),
            working_directory: crate::pane::session::effective_cwd(cwd.as_deref(), cfg.terminal.working_directory.as_deref()),
            env: {
                // terminal.env + MINIMAL_TERMINAL_IPC/PANE, PATH with mt-edit's directory, EDITOR/VISUAL.
                let exe_dir = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.to_path_buf()));
                let process_path = std::env::var("PATH").ok();
                let mut env = crate::pane::ipc::shell_env(
                    &cfg.terminal.env,
                    &crate::pane::ipc::ShellEnv {
                        ipc: crate::pane::ipc::socket(),
                        pane: cx.entity_id().as_u64(),
                        exe_dir: exe_dir.as_deref(),
                        process_path: process_path.as_deref(),
                        set_editor: cfg.editor.set_editor_env,
                    },
                );
                env.extend(program_env);
                env
            },
            ..Default::default()
        };
        let window_size = WindowSize {
            num_lines: rows as u16,
            num_cols: cols as u16,
            cell_width: 1,
            cell_height: 1,
        };
        let pty = tty::new(&options, window_size, 0).expect("failed to spawn pty");
        let pid = pty.child().id();
        let probe = {
            use std::os::fd::AsRawFd;
            crate::ui::agent_icons::Probe::new(pty.file().as_raw_fd()).map(Arc::new)
        };
        let event_loop =
            EventLoop::new(term.clone(), listener, pty, false, false).expect("event loop");
        let sender = event_loop.channel();
        event_loop.spawn();
        if let Some(cmd) = command {
            // Queued in the PTY input buffer; the shell reads it once its prompt is ready.
            let mut line = cmd.trim_end_matches(['\r', '\n']).to_string();
            line.push('\n');
            let _ = sender.send(Msg::Input(Cow::Owned(line.into_bytes())));
        }

        cx.spawn(async move |this, cx| {
            while let Ok(event) = rx.recv().await {
                let result = this.update(cx, |this, cx| match event {
                    TermEvent::Exit | TermEvent::ChildExit(_) => cx.emit(PaneEvent::Exited),
                    TermEvent::Wakeup => cx.notify(),
                    TermEvent::Title(t) => {
                        this.title = Some(t);
                        cx.emit(PaneEvent::Changed);
                    }
                    TermEvent::ResetTitle => {
                        this.title = None;
                        cx.emit(PaneEvent::Changed);
                    }
                    // Replies to queries the app sent (e.g. CSI ? u kitty keyboard mode, DA, DSR).
                    // Dropping these made Claude Code think kitty keyboard was unsupported.
                    TermEvent::PtyWrite(text) => this.write(text.into_bytes()),
                    _ => {}
                });
                if result.is_err() {
                    break;
                }
            }
        })
        .detach();

        let cell_width = cell_width(window);
        let line_height = line_height();

        Self {
            term,
            sender,
            focus_handle: cx.focus_handle(),
            cell_width,
            line_height,
            size: (cols, rows),
            origin: Default::default(),
            dragging: false,
            scroll_acc: 0.0,
            title: None,
            pid,
            probe,
            marked: None,
            marked_sel: 0..0,
        }
    }

    /// Recompute font metrics after a config reload; the next paint re-fits the grid.
    pub fn refresh_metrics(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.cell_width = cell_width(window);
        self.line_height = line_height();
        cx.notify();
    }

    /// Resize the grid + PTY to fit a pane of `size` pixels.
    fn resize_to(&mut self, size: Size<Pixels>, cx: &mut Context<Self>) {
        let cols = ((size.width / self.cell_width + 1e-3).floor() as usize).max(2);
        let rows = ((size.height / self.line_height + 1e-3).floor() as usize).max(1);
        if (cols, rows) == self.size {
            return;
        }
        self.size = (cols, rows);
        self.term.lock().resize(TermSize { cols, rows });
        let _ = self.sender.send(Msg::Resize(WindowSize {
            num_lines: rows as u16,
            num_cols: cols as u16,
            cell_width: 1,
            cell_height: 1,
        }));
        cx.emit(PaneEvent::Changed);
        cx.notify();
    }

    /// Current working directory of the shell (None when it cannot be determined).
    pub fn cwd(&self) -> Option<std::path::PathBuf> {
        shell_cwd(self.pid)
    }

    /// Process id of the shell (or its launcher), for `shell_cwd` on a background thread.
    pub fn shell_pid(&self) -> u32 {
        self.pid
    }

    /// Text of the last `n` rows of the visible screen (trailing blanks trimmed), top to bottom. Used to
    /// spot Claude Code's permission prompt; ignores the scrollback.
    pub fn screen_tail(&self, n: usize) -> Vec<String> {
        use alacritty_terminal::index::{Column, Line, Point};
        let term = self.term.lock();
        let grid = term.grid();
        let rows = grid.screen_lines();
        (rows.saturating_sub(n)..rows)
            .map(|l| {
                let line: String = (0..grid.columns()).map(|c| grid[Point::new(Line(l as i32), Column(c))].c).collect();
                line.trim_end().to_string()
            })
            .collect()
    }

    /// Terminate the PTY / shell of this pane.
    pub fn shutdown(&self) {
        let _ = self.sender.send(Msg::Shutdown);
    }

    /// Type `line`, then press Enter a moment later, as if the user did (`bot send`). The caller has checked it has
    /// no control characters. Enter is a separate, delayed write: TUIs such as Claude Code treat a burst of text
    /// ending in `\r` as a paste and take the `\r` as a newline, not as submit.
    pub fn send_line(&self, line: &str) {
        self.write(line.as_bytes().to_vec());
        let sender = self.sender.clone();
        std::thread::spawn(move || {
            std::thread::sleep(SUBMIT_DELAY);
            let _ = sender.send(Msg::Input(Cow::Borrowed(b"\r")));
        });
    }

    fn write(&self, bytes: impl Into<Cow<'static, [u8]>>) {
        let _ = self.sender.send(Msg::Input(bytes.into()));
    }

    fn grid_point(&self, pos: gpui_kit::Point<Pixels>) -> (Point, Side) {
        let (cols, rows) = self.size;
        let fx = ((pos.x - self.origin.x) / self.cell_width).max(0.0);
        let fy = ((pos.y - self.origin.y) / self.line_height).max(0.0);
        let col = (fx.floor() as usize).min(cols.saturating_sub(1));
        let line = (fy.floor() as usize).min(rows.saturating_sub(1));
        let side = if fx.fract() < 0.5 { Side::Left } else { Side::Right };
        let offset = self.term.lock().grid().display_offset() as i32;
        (Point::new(Line(line as i32 - offset), Column(col)), side)
    }

    /// Mouse wheel / trackpad: scroll the scrollback, or forward to the app when it asked for it.
    fn on_scroll_wheel(&mut self, e: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let dy: f32 = e.delta.pixel_delta(self.line_height).y.into();
        let lines = take_wheel_lines(&mut self.scroll_acc, dy, self.line_height.into());
        if lines == 0 {
            return;
        }
        let mode = *self.term.lock().mode();
        match wheel_action(mode) {
            WheelAction::Report => {
                let (p, _) = self.grid_point(e.position);
                let (col, row) = (p.column.0 + 1, p.line.0.max(0) as usize + 1);
                let button = if lines > 0 { 64 } else { 65 };
                let one = if mode.contains(TermMode::SGR_MOUSE) {
                    format!("\x1b[<{button};{col};{row}M").into_bytes()
                } else {
                    let enc = |v: usize| (32 + v).min(255) as u8;
                    vec![0x1b, b'[', b'M', 32 + button as u8, enc(col), enc(row)]
                };
                for _ in 0..lines.unsigned_abs() {
                    self.write(one.clone());
                }
            }
            WheelAction::Arrows => {
                let app = mode.contains(TermMode::APP_CURSOR);
                let seq: &[u8] = match (lines > 0, app) {
                    (true, false) => b"\x1b[A",
                    (true, true) => b"\x1bOA",
                    (false, false) => b"\x1b[B",
                    (false, true) => b"\x1bOB",
                };
                for _ in 0..lines.unsigned_abs() {
                    self.write(seq);
                }
            }
            WheelAction::Scrollback => {
                self.term
                    .lock()
                    .scroll_display(alacritty_terminal::grid::Scroll::Delta(lines));
                cx.notify();
            }
        }
        cx.stop_propagation();
    }

    fn on_mouse_down(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus_handle, cx);
        cx.emit(PaneEvent::Focused);
        let (point, side) = self.grid_point(e.position);
        let ty = match e.click_count {
            1 => SelectionType::Simple,
            2 => SelectionType::Semantic,
            _ => SelectionType::Lines,
        };
        self.term.lock().selection = Some(Selection::new(ty, point, side));
        self.dragging = true;
        cx.notify();
    }

    fn on_mouse_move(&mut self, e: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if !self.dragging {
            return;
        }
        let (point, side) = self.grid_point(e.position);
        if let Some(sel) = self.term.lock().selection.as_mut() {
            sel.update(point, side);
        }
        cx.notify();
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.dragging = false;
        cx.notify();
    }

    fn copy_selection(&mut self, cx: &mut Context<Self>) {
        let text = self.term.lock().selection_to_string();
        if let Some(text) = text.filter(|t| !t.is_empty()) {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    /// Cmd+K: drop the scrollback and ask the shell to redraw its prompt (Ctrl-L).
    fn clear_terminal(&mut self, cx: &mut Context<Self>) {
        {
            let mut t = self.term.lock();
            t.selection = None;
            t.scroll_display(alacritty_terminal::grid::Scroll::Bottom);
            t.grid_mut().clear_history();
        }
        self.write(&b"\x0c"[..]);
        cx.notify();
    }

    fn paste(&mut self, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) else {
            return;
        };
        self.term.lock().selection = None;
        if self.term.lock().mode().contains(TermMode::BRACKETED_PASTE) {
            // Strip ESC so pasted text cannot terminate the bracket early.
            let text = text.replace('\x1b', "");
            self.write(format!("\x1b[200~{text}\x1b[201~").into_bytes());
        } else {
            self.write(text.replace("\r\n", "\r").replace('\n', "\r").into_bytes());
        }
        cx.notify();
    }

    /// Keys the IME does not take (specials, Ctrl, Alt). Plain printable keys are
    /// deliberately left unhandled: macOS then routes them through the input
    /// handler (`replace_text_in_range`), which writes the committed text to the PTY.
    /// While composing, the IME consumes keys (incl. Enter) before this runs.
    fn on_key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if !event.keystroke.modifiers.platform && self.term.lock().selection.take().is_some() {
            cx.notify();
        }
        let ks = &event.keystroke;
        let m = &ks.modifiers;

        // Shift+PageUp/PageDown / Shift+Home/End: browse the scrollback (not sent to the app).
        if m.shift && !m.platform && !m.control && !m.alt {
            let rows = self.term.lock().screen_lines() as i32;
            let scroll = match ks.key.as_str() {
                "pageup" => Some(alacritty_terminal::grid::Scroll::Delta((rows - 1).max(1))),
                "pagedown" => Some(alacritty_terminal::grid::Scroll::Delta(-(rows - 1).max(1))),
                "home" => Some(alacritty_terminal::grid::Scroll::Top),
                "end" => Some(alacritty_terminal::grid::Scroll::Bottom),
                _ => None,
            };
            if let Some(sc) = scroll {
                self.term.lock().scroll_display(sc);
                cx.notify();
                cx.stop_propagation();
                return;
            }
        }
        // Typing returns to the live screen (Cmd shortcuts like copy keep the position).
        if !m.platform && self.term.lock().grid().display_offset() > 0 {
            self.term.lock().scroll_display(alacritty_terminal::grid::Scroll::Bottom);
            cx.notify();
        }

        // macOS line-editing conventions (Terminal.app / iTerm2): Opt+arrows move by word,
        // Opt+Backspace deletes a word, Cmd+Left/Right/Backspace go to line start/end / kill the line.
        let line_edit: Option<&'static [u8]> = match (ks.key.as_str(), m.platform, m.alt) {
            _ if m.control || m.shift => None,
            ("left", false, true) => Some(b"\x1bb"),
            ("right", false, true) => Some(b"\x1bf"),
            ("backspace", false, true) => Some(b"\x1b\x7f"),
            ("left", true, false) => Some(b"\x01"),
            ("right", true, false) => Some(b"\x05"),
            ("backspace", true, false) => Some(b"\x15"),
            _ => None,
        };
        if let Some(seq) = line_edit {
            self.write(seq);
            cx.stop_propagation();
            return;
        }

        // Modified Enter (Shift/Alt/Ctrl+Enter): only apps that enabled the kitty keyboard
        // protocol (e.g. Claude Code) can tell it from plain Enter, so send CSI 13;<mods> u.
        if ks.key == "enter"
            && !m.platform
            && (m.shift || m.alt || m.control)
            && self.term.lock().mode().contains(TermMode::DISAMBIGUATE_ESC_CODES)
        {
            let mods = 1 + u8::from(m.shift) + 2 * u8::from(m.alt) + 4 * u8::from(m.control);
            self.write(format!("\x1b[13;{mods}u").into_bytes());
            cx.stop_propagation();
            return;
        }

        let special: Option<&'static [u8]> = match ks.key.as_str() {
            "enter" => Some(b"\r"),
            "tab" => Some(b"\t"),
            "escape" => Some(b"\x1b"),
            "backspace" => Some(b"\x7f"),
            "up" => Some(b"\x1b[A"),
            "down" => Some(b"\x1b[B"),
            "right" => Some(b"\x1b[C"),
            "left" => Some(b"\x1b[D"),
            "home" => Some(b"\x1b[H"),
            "end" => Some(b"\x1b[F"),
            "delete" => Some(b"\x1b[3~"),
            "pageup" => Some(b"\x1b[5~"),
            "pagedown" => Some(b"\x1b[6~"),
            _ => None,
        };
        if let Some(seq) = special {
            self.write(seq);
            cx.stop_propagation();
            return;
        }

        if m.control {
            if let Some(c) = ks.key.chars().next().filter(|_| ks.key.len() == 1) {
                if c.is_ascii_alphabetic() {
                    self.write(vec![c.to_ascii_lowercase() as u8 - b'a' + 1]);
                    cx.stop_propagation();
                    return;
                }
            }
        }

        if m.platform {
            return;
        }

        if m.alt {
            if let Some(text) = &ks.key_char {
                let mut bytes = vec![0x1b];
                bytes.extend_from_slice(text.as_bytes());
                self.write(bytes);
                cx.stop_propagation();
            }
        }
        // Plain text: handled by the input handler (IME aware).
    }
}

impl EntityInputHandler for TerminalPane {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let m = self.marked.as_ref()?;
        let u: Vec<u16> = m.encode_utf16().collect();
        let (a, b) = (range.start.min(u.len()), range.end.min(u.len()));
        *adjusted = Some(a..b);
        Some(String::from_utf16_lossy(&u[a..b.max(a)]))
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let range = if self.marked.is_some() { self.marked_sel.clone() } else { 0..0 };
        Some(UTF16Selection { range, reversed: false })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.as_ref().map(|m| 0..utf16_len(m))
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        cx.notify();
    }

    /// Committed text: sent to the PTY as plain UTF-8 input (not bracketed paste).
    fn replace_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.marked = None;
        self.marked_sel = 0..0;
        if !text.is_empty() {
            self.term.lock().selection = None;
            self.write(text.replace("\r\n", "\r").replace('\n', "\r").into_bytes());
        }
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        new_text: &str,
        new_selected: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if new_text.is_empty() {
            self.marked = None;
            self.marked_sel = 0..0;
        } else {
            let len = utf16_len(new_text);
            self.marked_sel = new_selected
                .map(|r| r.start.min(len)..r.end.min(len))
                .unwrap_or(len..len);
            self.marked = Some(new_text.to_string());
        }
        cx.notify();
    }

    /// Position the IME candidate window next to the cursor (+ composed text so far).
    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        element_bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let cur = self.term.lock().grid().cursor.point;
        let extra = self.marked.as_deref().map(|m| cols_before(m, range.start)).unwrap_or(0);
        let col = cur.column.0 + extra;
        Some(Bounds::new(
            point(
                element_bounds.origin.x + self.cell_width * col as f32,
                element_bounds.origin.y + self.line_height * cur.line.0 as f32,
            ),
            size(self.cell_width, self.line_height),
        ))
    }

    fn character_index_for_point(
        &mut self,
        _: gpui_kit::Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        Some(0)
    }
}

// ---------------------------------------------------------------------------
// Colors
// ---------------------------------------------------------------------------

fn indexed(i: u8) -> u32 {
    match i {
        0..=15 => config::get().theme.ansi[i as usize],
        16..=231 => {
            let i = i as u32 - 16;
            let lv = |n: u32| if n == 0 { 0 } else { 55 + n * 40 };
            (lv(i / 36) << 16) | (lv(i / 6 % 6) << 8) | lv(i % 6)
        }
        _ => {
            let v = 8 + (i as u32 - 232) * 10;
            (v << 16) | (v << 8) | v
        }
    }
}

fn resolve(color: Color, default: u32) -> u32 {
    match color {
        Color::Spec(c) => ((c.r as u32) << 16) | ((c.g as u32) << 8) | c.b as u32,
        Color::Indexed(i) => indexed(i),
        Color::Named(n) => match n {
            NamedColor::Foreground | NamedColor::BrightForeground => config::get().theme.foreground,
            NamedColor::Background => config::get().theme.background,
            NamedColor::Cursor => default,
            n => {
                let i = n as usize;
                if i < 16 {
                    config::get().theme.ansi[i]
                } else {
                    default
                }
            }
        },
    }
}

/// Theme background with the window opacity applied.
pub fn bg_alpha(c: u32) -> Hsla {
    let mut h = hsla(c);
    h.a = config::get().window.opacity;
    h
}

pub fn hsla(c: u32) -> Hsla {
    let c: Rgba = rgb(c);
    c.into()
}

// ---------------------------------------------------------------------------
// Rendering
// ---------------------------------------------------------------------------

struct Run {
    text: String,
    cols: usize,
    fg: u32,
    bg: u32,
    bold: bool,
    italic: bool,
    underline: bool,
    /// Holds a char whose glyph advance may not match one cell (double-width + its spacer,
    /// PUA / Nerd Font icons, emoji...): never merged with neighbours so that the glyph and
    /// whatever follows are anchored to their own cell, whatever advance the font has.
    wide: bool,
}

/// One grid cell, already resolved to colours (cursor / inverse / selection applied).
#[derive(Clone, Debug)]
struct CellIn {
    ch: char,
    fg: u32,
    bg: u32,
    bold: bool,
    italic: bool,
    underline: bool,
    wide: bool,
    spacer: bool,
}

/// Chars whose rendered advance can differ from the 1-cell advance of `m`: they are fallback
/// glyphs (Private Use Area icons such as Nerd Font), emoji, or zero-width joiners / variation
/// selectors. Rendering them inside a longer run would shift the rest of the run.
fn unsure_advance(c: char) -> bool {
    matches!(c as u32,
        0xE000..=0xF8FF            // PUA (Nerd Font / Powerline / devicons)
        | 0xF0000..=0x10FFFF       // supplementary PUA (Material Design icons)
        | 0x2190..=0x23FF          // arrows, math, technical (often fallback)
        | 0x2500..=0x27BF          // box drawing, geometric, dingbats
        | 0x2900..=0x2BFF          // supplemental arrows / symbols
        | 0x200B..=0x200F          // zero-width chars, joiners
        | 0xFE00..=0xFE0F          // variation selectors
        | 0x1F000..=0x1FAFF        // emoji / pictographs
    )
}

/// Group the cells of one row into runs. Each run is drawn as one text element anchored at its
/// first column, so every cell whose glyph advance is not trustworthy gets a run of its own
/// (and the cell after it starts a fresh run): selection, which only changes colours, must
/// never change where text lands.
fn build_runs(cells: &[CellIn]) -> Vec<Run> {
    let mut runs: Vec<Run> = Vec::new();
    for c in cells {
        let isolated = c.wide || unsure_advance(c.ch);
        match runs.last_mut() {
            Some(r)
                if !isolated
                    && !(r.wide && !c.spacer)
                    && r.fg == c.fg
                    && r.bg == c.bg
                    && r.bold == c.bold
                    && r.italic == c.italic
                    && r.underline == c.underline =>
            {
                if !c.spacer {
                    r.text.push(c.ch);
                }
                r.cols += 1;
            }
            _ => runs.push(Run {
                text: if c.spacer { String::new() } else { c.ch.to_string() },
                cols: 1,
                fg: c.fg,
                bg: c.bg,
                bold: c.bold,
                italic: c.italic,
                underline: c.underline,
                wide: isolated,
            }),
        }
    }
    runs
}

impl Render for TerminalPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (default_fg, default_bg) = {
            let t = &config::get().theme;
            (t.foreground, t.background)
        };
        let rows: Vec<Vec<Run>> = {
            let term = self.term.lock();
            let grid = term.grid();
            let cursor = grid.cursor.point;
            let selection = term.selection.as_ref().and_then(|s| s.to_range(&term));
            let offset = grid.display_offset() as i32;
            let show_cursor = offset == 0
                && term.mode().contains(TermMode::SHOW_CURSOR)
                && self.focus_handle.is_focused(window);

            (0..grid.screen_lines())
                .map(|line| {
                    let mut cells: Vec<CellIn> = Vec::with_capacity(grid.columns());
                    for col in 0..grid.columns() {
                        let cell = &grid[Point::new(Line(line as i32 - offset), Column(col))];
                        let spacer = cell.flags.contains(Flags::WIDE_CHAR_SPACER);
                        let mut fg = resolve(cell.fg, default_fg);
                        let mut bg = resolve(cell.bg, default_bg);
                        let wide = cell.flags.contains(Flags::WIDE_CHAR);
                        let is_cursor = show_cursor
                            && cursor.line.0 == line as i32
                            && (cursor.column.0 == col
                                || (spacer && cursor.column.0 + 1 == col));
                        if cell.flags.contains(Flags::INVERSE) != is_cursor {
                            std::mem::swap(&mut fg, &mut bg);
                        }
                        if selection
                            .as_ref()
                            .is_some_and(|r| r.contains(Point::new(Line(line as i32 - offset), Column(col))))
                        {
                            bg = SELECTION_BG;
                        }
                        let bold = cell.flags.contains(Flags::BOLD);
                        let italic = cell.flags.contains(Flags::ITALIC);
                        let underline = cell.flags.contains(Flags::UNDERLINE);
                        let ch = if cell.c == '\0' { ' ' } else { cell.c };

                        cells.push(CellIn { ch, fg, bg, bold, italic, underline, wide, spacer });
                    }
                    build_runs(&cells)
                })
                .collect()
        };

        let (cell_width, line_height) = (self.cell_width, self.line_height);
        let entity_c = cx.entity();
        let entity_in = cx.entity();
        let focus_in = self.focus_handle.clone();
        let marked_overlay = self.marked.clone().map(|m| {
            let cur = self.term.lock().grid().cursor.point;
            let mut el = div()
                .absolute()
                .left(cell_width * cur.column.0 as f32)
                .top(line_height * cur.line.0 as f32)
                .h(line_height)
                .flex()
                .flex_row()
                .bg(hsla(default_bg))
                .text_color(hsla(default_fg))
                .underline();
            for c in m.chars() {
                el = el.child(
                    div()
                        .w(cell_width * char_cols(c) as f32)
                        .flex_none()
                        .h(line_height)
                        .child(SharedString::from(c.to_string())),
                );
            }
            el
        });

        let mut root = div()
            .id("pane")
            .relative()
            .size_full()
            .overflow_hidden()
            .key_context("Terminal")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_action(cx.listener(|this, _: &SendTab, _, _| this.write(&b"\t"[..])))
            .on_action(cx.listener(|this, _: &SendBackTab, _, _| this.write(&b"\x1b[Z"[..])))
            .on_action(cx.listener(|this, _: &CopySelection, _, cx| this.copy_selection(cx)))
            .on_action(cx.listener(|this, _: &PasteClipboard, _, cx| this.paste(cx)))
            .on_action(cx.listener(|this, _: &ClearTerminal, _, cx| this.clear_terminal(cx)))
            .on_scroll(cx.listener(Self::on_scroll_wheel))
            .on_mouse_down(gpui_kit::MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_mouse_up(gpui_kit::MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(gpui_kit::MouseButton::Left, cx.listener(Self::on_mouse_up))
            .bg(bg_alpha(default_bg))
            .text_color(hsla(default_fg))
            .font_family(config::get().font.family.clone())
            .text_size(px(config::get().font.size))
            .flex()
            .flex_col()
            // Invisible overlay that reports this pane's real pixel size.
            .child(
                canvas(
                    move |bounds, _, cx| {
                        entity_c.update(cx, |pane, cx| {
                            pane.origin = bounds.origin;
                            pane.resize_to(bounds.size, cx)
                        });
                    },
                    move |bounds, _, window, cx| {
                        // Register the IME input handler for this frame (only active while focused).
                        window.handle_input(
                            &focus_in,
                            ElementInputHandler::new(bounds, entity_in),
                            cx,
                        );
                    },
                )
                .absolute()
                .size_full(),
            );
        root.text_style().font_fallbacks = Some(FontFallbacks::from_fonts(
            config::get().font.fallback.clone(),
        ));

        root.children(rows.into_iter().map(move |runs| {
            div()
                .flex()
                .flex_row()
                .flex_none()
                .h(line_height)
                .line_height(line_height)
                .whitespace_nowrap()
                .children(runs.into_iter().map(move |r| {
                    let mut el = div()
                        .w(cell_width * r.cols as f32)
                        .flex_none()
                        .h(line_height)
                        // Default-bg cells stay unpainted: the pane already paints bg_alpha, and a
                        // second translucent layer would make the grid more opaque than its surroundings.
                        .when(r.bg != default_bg, |d| d.bg(hsla(r.bg)))
                        .text_color(hsla(r.fg))
                        .child(SharedString::from(r.text));
                    if r.bold {
                        el = el.font_weight(FontWeight::BOLD);
                    }
                    if r.italic {
                        el = el.italic();
                    }
                    if r.underline {
                        el = el.underline();
                    }
                    el
                }))
        }))
        .children(marked_overlay)
    }
}


#[cfg(test)]
mod run_tests {
    use super::*;

    fn row(text: &str, selected: std::ops::Range<usize>) -> Vec<CellIn> {
        text.chars()
            .enumerate()
            .map(|(i, ch)| CellIn {
                ch,
                fg: 0xcccccc,
                bg: if selected.contains(&i) { SELECTION_BG } else { 0x101010 },
                bold: false,
                italic: false,
                underline: false,
                wide: false,
                spacer: false,
            })
            .collect()
    }

    /// (start column, text) of every run.
    fn anchors(runs: &[Run]) -> Vec<(usize, String)> {
        let mut col = 0;
        runs.iter()
            .map(|r| {
                let a = (col, r.text.clone());
                col += r.cols;
                a
            })
            .collect()
    }

    /// Start column of every char, as determined by run anchors (chars inside a run follow
    /// the font advance, so only isolated-run chars and run starts are trustworthy).
    #[test]
    fn icon_is_isolated_and_following_text_is_anchored_after_it() {
        let runs = build_runs(&row("\u{f15c} config.yaml", 0..0));
        let a = anchors(&runs);
        assert_eq!(a[0], (0, "\u{f15c}".to_string()));
        assert_eq!(a[1], (1, " config.yaml".to_string()));
    }

    #[test]
    fn selection_does_not_move_text_anchors() {
        let line = "\u{f15c} config.yaml  \u{f15c} config.schema.json";
        let plain = anchors(&build_runs(&row(line, 0..0)));
        // select "config.schema.json"
        let sel = anchors(&build_runs(&row(line, 17..35)));
        // every anchor of the unselected layout is still an anchor when selected
        for p in &plain {
            assert!(sel.iter().any(|s| s.0 == p.0), "anchor {p:?} lost: {sel:?}");
        }
        // icons stay in their own runs either way
        assert!(sel.iter().any(|s| s == &(15, "\u{f15c}".to_string())));
        assert!(sel.iter().any(|s| s == &(17, "config.schema.json".to_string())));
    }

    #[test]
    fn plain_ascii_still_merges() {
        assert_eq!(build_runs(&row("hello world", 0..0)).len(), 1);
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    #[test]
    fn pid_cwd_reports_the_working_directory_of_a_process() {
        let me = pid_cwd(std::process::id()).expect("own cwd");
        assert_eq!(me.canonicalize().unwrap(), std::env::current_dir().unwrap().canonicalize().unwrap());
        // a child started in another directory
        let mut child = std::process::Command::new("sleep").arg("5").current_dir("/tmp").spawn().unwrap();
        let got = pid_cwd(child.id());
        let _ = child.kill();
        assert_eq!(got.map(|p| p.canonicalize().unwrap()), Some(std::path::PathBuf::from("/tmp").canonicalize().unwrap()));
        assert_eq!(pid_cwd(u32::MAX - 1), None);
    }

    #[test]
    fn kitty_keyboard_push_sets_disambiguate_mode() {
        use alacritty_terminal::vte::ansi::Processor;
        let (tx, rx) = smol::channel::unbounded();
        let mut term = Term::new(
            Config { kitty_keyboard: true, ..Config::default() },
            &TermSize { cols: 80, rows: 24 },
            Listener(tx),
        );
        let mut p: Processor = Processor::new();
        p.advance(&mut term, b"\x1b[?u\x1b[>5u");
        assert!(term.mode().contains(TermMode::DISAMBIGUATE_ESC_CODES));
        let mut got = vec![];
        while let Ok(e) = rx.try_recv() {
            if let TermEvent::PtyWrite(s) = e { got.push(s); }
        }
        assert_eq!(got, vec!["\x1b[?0u".to_string()]);
    }
}

#[cfg(test)]
mod scroll_tests {
    use super::*;

    #[test]
    fn precise_deltas_accumulate_into_whole_lines() {
        let mut acc = 0.0;
        assert_eq!(take_wheel_lines(&mut acc, 6.0, 20.0), 0);
        assert_eq!(take_wheel_lines(&mut acc, 6.0, 20.0), 0);
        assert_eq!(take_wheel_lines(&mut acc, 10.0, 20.0), 1);
        assert_eq!(take_wheel_lines(&mut acc, -50.0, 20.0), -2);
        assert_eq!(take_wheel_lines(&mut acc, 0.0, 0.0), 0);
    }

    #[test]
    fn wheel_goes_to_the_right_place() {
        assert_eq!(wheel_action(TermMode::empty()), WheelAction::Scrollback);
        // Alt screen alone (no ALTERNATE_SCROLL flag) keeps own scrollback.
        assert_eq!(wheel_action(TermMode::ALT_SCREEN), WheelAction::Scrollback);
        assert_eq!(
            wheel_action(TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL),
            WheelAction::Arrows
        );
        assert_eq!(
            wheel_action(TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL | TermMode::MOUSE_REPORT_CLICK),
            WheelAction::Report
        );
        assert_eq!(wheel_action(TermMode::MOUSE_DRAG), WheelAction::Report);
    }
}

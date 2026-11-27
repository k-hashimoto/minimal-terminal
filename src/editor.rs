//! Editor pane: a text editor view on top of `buffer::Buffer`. One kind of pane
//! next to `TerminalPane`; tabs, splits, focus and close are the workspace's.

use std::{
    ops::Range,
    path::{Path, PathBuf},
};

use gpui_kit::{
    actions, canvas, div, font, point, prelude::*, px, size, App, Bounds, ClipboardItem, Context,
    ElementInputHandler, EntityInputHandler, EventEmitter, FocusHandle, Focusable, FontFallbacks,
    KeyBinding, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels,
    ScrollEvent, SharedString, Size, UTF16Selection, Window,
};

use crate::buffer::{self, char_at_col, col_of, segments, wrap_chunks, Buffer};
use crate::config;
use crate::terminal::{bg_alpha, hsla, PaneEvent};

actions!(
    editor_pane,
    [EditCopy, EditCut, EditPaste, EditSelectAll, EditUndo, EditRedo, Save, EditTab, EditBackTab]
);

/// Bindings in the deeper "Editor" context win over the root ones (`tab`, `cmd-c`).
pub fn bind_keys(cx: &mut App) {
    let c = Some("Editor");
    cx.bind_keys([
        KeyBinding::new("cmd-c", EditCopy, c),
        KeyBinding::new("cmd-x", EditCut, c),
        KeyBinding::new("cmd-v", EditPaste, c),
        KeyBinding::new("cmd-a", EditSelectAll, c),
        KeyBinding::new("cmd-z", EditUndo, c),
        KeyBinding::new("cmd-shift-z", EditRedo, c),
        KeyBinding::new("cmd-s", Save, c),
        KeyBinding::new("tab", EditTab, c),
        KeyBinding::new("shift-tab", EditBackTab, c),
    ]);
}

/// Read a file into a buffer. A missing file is a new, empty buffer; a directory
/// or non-UTF-8 content is an error (nothing is opened).
pub fn load(path: Option<&Path>) -> Result<Buffer, String> {
    let Some(p) = path else { return Ok(Buffer::from_text("")) };
    match std::fs::metadata(p) {
        Ok(m) if m.is_dir() => Err(format!("{} is a directory", p.display())),
        Ok(_) => {
            let bytes = std::fs::read(p).map_err(|e| format!("{}: {e}", p.display()))?;
            buffer::decode(&bytes).map_err(|e| format!("{}: {e}", p.display()))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Buffer::from_text("")),
        Err(e) => Err(format!("{}: {e}", p.display())),
    }
}

/// Write the buffer (original line endings / BOM) and mark it saved.
fn write_buffer(path: &Path, buf: &mut Buffer) -> Result<(), String> {
    std::fs::write(path, buf.to_file_string()).map_err(|e| format!("{}: {e}", path.display()))?;
    buf.mark_saved();
    Ok(())
}

/// (cell width, line height) of the editor font.
fn metrics(ts: &gpui_kit::TextSystem) -> (Pixels, Pixels) {
    let c = config::get();
    let (family, size, lh) = c.editor.resolved_font(&c.font);
    let id = ts.resolve_font(&font(family));
    let cw = ts.advance(id, px(size), 'm').map(|s| s.width).unwrap_or(px(size * 0.602));
    (cw, (px(size) * lh).round())
}

/// One drawn row: a whole line (no wrap) or a chunk of it (wrap). Char indices are within the line.
struct VRow {
    line: usize,
    start: usize,
    end: usize,
    first: bool,
    last: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Unit {
    Char,
    Word,
    Line,
}

struct Drag {
    unit: Unit,
    base: Range<usize>,
}

pub struct EditorPane {
    buf: Buffer,
    path: Option<PathBuf>,
    focus_handle: FocusHandle,
    cw: Pixels,
    lh: Pixels,
    origin: gpui_kit::Point<Pixels>,
    view: Size<Pixels>,
    /// First visible line, and (no-wrap mode) first visible display column.
    top: usize,
    left: usize,
    wheel: (f32, f32),
    drag: Option<Drag>,
    /// IME composition text, drawn at the cursor.
    marked: Option<String>,
    marked_sel: Range<usize>,
}

impl EventEmitter<PaneEvent> for EditorPane {}

impl Focusable for EditorPane {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EditorPane {
    pub fn new(buf: Buffer, path: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (cw, lh) = metrics(window.text_system());
        Self {
            buf,
            path,
            focus_handle: cx.focus_handle(),
            cw,
            lh,
            origin: Default::default(),
            view: Size::default(),
            top: 0,
            left: 0,
            wheel: (0.0, 0.0),
            drag: None,
            marked: None,
            marked_sel: 0..0,
        }
    }

    pub fn refresh_metrics(&mut self, window: &Window, cx: &mut Context<Self>) {
        (self.cw, self.lh) = metrics(window.text_system());
        self.reveal_cursor();
        cx.notify();
    }

    // --- file state ---------------------------------------------------------

    pub fn is_dirty(&self) -> bool {
        self.buf.is_dirty()
    }

    /// File name, or "Untitled" without a path.
    pub fn title(&self) -> String {
        self.path
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Untitled".into())
    }

    /// Tab/pane title with the unsaved mark.
    pub fn display_title(&self) -> String {
        if self.is_dirty() { format!("● {}", self.title()) } else { self.title() }
    }

    /// Write to the path. `Ok(false)` = there is no path yet (caller asks for one).
    pub fn save(&mut self) -> Result<bool, String> {
        let Some(p) = self.path.clone() else { return Ok(false) };
        write_buffer(&p, &mut self.buf)?;
        Ok(true)
    }

    /// Save under a new path (untitled buffer); the path is adopted only on success.
    pub fn save_to(&mut self, path: PathBuf) -> Result<(), String> {
        write_buffer(&path, &mut self.buf)?;
        self.path = Some(path);
        Ok(())
    }

    /// Status bar text: position, encoding, line ending, path.
    pub fn status(&self) -> String {
        let (l, c) = self.buf.line_col(self.buf.cursor());
        format!(
            "Ln {}, Col {}  ·  UTF-8  ·  {}  ·  {}{}",
            l + 1,
            c + 1,
            self.buf.eol.label(),
            self.path.as_ref().map(|p| p.display().to_string()).unwrap_or_else(|| "Untitled".into()),
            if self.is_dirty() { " ●" } else { "" }
        )
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        cx.emit(PaneEvent::Changed);
    }

    fn do_save(&mut self, cx: &mut Context<Self>) {
        match self.save() {
            Ok(true) => {
                let p = self.path.as_ref().map(|p| p.display().to_string()).unwrap_or_default();
                cx.emit(PaneEvent::Notice(format!("Saved {p}")));
                self.changed(cx);
            }
            Ok(false) => cx.emit(PaneEvent::NeedSavePath),
            Err(e) => cx.emit(PaneEvent::Notice(format!("Save failed: {e}"))),
        }
    }

    // --- layout --------------------------------------------------------------

    fn tab(&self) -> usize {
        config::get().editor.tab_width
    }

    fn wrap(&self) -> bool {
        config::get().editor.wrap
    }

    fn rows(&self) -> usize {
        ((f32::from(self.view.height) / f32::from(self.lh) + 1e-3).floor() as usize).max(1)
    }

    fn gutter_cols(&self) -> usize {
        if config::get().editor.line_numbers {
            self.buf.line_count().to_string().len().max(3) + 2
        } else {
            0
        }
    }

    fn text_x0(&self) -> Pixels {
        self.cw * (self.gutter_cols() as f32 + 0.5)
    }

    fn text_cols(&self) -> usize {
        let w = f32::from(self.view.width - self.text_x0()) / f32::from(self.cw);
        (w.floor() as usize).max(2)
    }

    fn vrows(&self) -> Vec<VRow> {
        let (tab, wrap, n_rows, cols) = (self.tab(), self.wrap(), self.rows(), self.text_cols());
        let mut out = Vec::new();
        let mut line = self.top;
        while out.len() < n_rows && line < self.buf.line_count() {
            if wrap {
                let chunks = wrap_chunks(&self.buf.line_text(line), cols, tab);
                let n = chunks.len();
                for (i, r) in chunks.into_iter().enumerate() {
                    out.push(VRow { line, start: r.start, end: r.end, first: i == 0, last: i + 1 == n });
                    if out.len() >= n_rows {
                        break;
                    }
                }
            } else {
                out.push(VRow { line, start: 0, end: self.buf.line_len(line), first: true, last: true });
            }
            line += 1;
        }
        out
    }

    fn row_str(&self, r: &VRow) -> String {
        let s = self.buf.line_text(r.line);
        if r.start == 0 && r.end >= s.chars().count() {
            s
        } else {
            s.chars().skip(r.start).take(r.end - r.start).collect()
        }
    }

    /// (index into `rows`, display column inside that row) of the cursor.
    fn cursor_in_rows(&self, rows: &[VRow]) -> Option<(usize, usize)> {
        let (l, ch) = self.buf.line_col(self.buf.cursor());
        let i = rows.iter().position(|r| r.line == l && r.start <= ch && (ch < r.end || (ch == r.end && r.last)))?;
        let s = self.row_str(&rows[i]);
        Some((i, col_of(&s, ch - rows[i].start, self.tab())))
    }

    /// Scroll so the cursor is visible.
    fn reveal_cursor(&mut self) {
        let rows = self.rows();
        let tab = self.tab();
        let (l, ch) = self.buf.line_col(self.buf.cursor());
        if self.wrap() {
            self.left = 0;
            let cols = self.text_cols();
            let chunks_of = |this: &Self, ln: usize| wrap_chunks(&this.buf.line_text(ln), cols, tab);
            let cc = chunks_of(self, l);
            let sub = cc.iter().position(|r| ch < r.end).unwrap_or(cc.len() - 1);
            if l < self.top {
                self.top = l;
                return;
            }
            let mut acc = 0;
            let mut ln = self.top;
            let fits = loop {
                if ln == l {
                    break acc + sub + 1 <= rows;
                }
                acc += chunks_of(self, ln).len();
                if acc > rows {
                    break false;
                }
                ln += 1;
            };
            if !fits {
                let mut acc = sub + 1;
                let mut t = l;
                while t > 0 {
                    let r = chunks_of(self, t - 1).len();
                    if acc + r > rows {
                        break;
                    }
                    acc += r;
                    t -= 1;
                }
                self.top = t;
            }
            return;
        }
        if l < self.top {
            self.top = l;
        } else if l >= self.top + rows {
            self.top = l + 1 - rows;
        }
        let cols = self.text_cols();
        let col = col_of(&self.buf.line_text(l), ch, tab);
        if col < self.left {
            self.left = col;
        } else if col + 2 > self.left + cols {
            self.left = col + 2 - cols;
        }
    }

    // --- mouse ---------------------------------------------------------------

    /// Document position under a window point (clamped to the text).
    fn hit(&self, pos: gpui_kit::Point<Pixels>) -> usize {
        let rows = self.vrows();
        let Some(last) = rows.len().checked_sub(1) else { return self.buf.len_chars() };
        let fy = f32::from((pos.y - self.origin.y) / self.lh).floor().max(0.0) as usize;
        let row = &rows[fy.min(last)];
        let x = f32::from((pos.x - self.origin.x - self.text_x0()) / self.cw);
        let x = x + if self.wrap() { 0.0 } else { self.left as f32 };
        let s = self.row_str(row);
        let mut idx = char_at_col(&s, x.max(0.0), self.tab());
        if !row.last && idx >= row.end - row.start {
            idx = (row.end - row.start).saturating_sub(1); // never land on the next row's start
        }
        self.buf.line_start(row.line) + row.start + idx
    }

    fn unit_range(&self, unit: Unit, p: usize) -> Range<usize> {
        match unit {
            Unit::Char => p..p,
            Unit::Word => self.buf.word_range_at(p),
            Unit::Line => self.buf.line_range_at(p),
        }
    }

    fn on_mouse_down(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus_handle, cx);
        cx.emit(PaneEvent::Focused);
        let p = self.hit(e.position);
        let unit = match e.click_count {
            1 => Unit::Char,
            2 => Unit::Word,
            _ => Unit::Line,
        };
        let r = self.unit_range(unit, p);
        if unit == Unit::Char {
            self.buf.set_cursor(p, e.modifiers.shift);
        } else {
            self.buf.select(r.start, r.end);
        }
        self.drag = Some(Drag { unit, base: r });
        self.changed(cx);
    }

    fn on_mouse_move(&mut self, e: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = &self.drag else { return };
        let (unit, base) = (d.unit, d.base.clone());
        // Dragging past the top/bottom edge scrolls.
        if e.position.y < self.origin.y {
            self.top = self.top.saturating_sub(1);
        } else if e.position.y > self.origin.y + self.view.height {
            self.top = (self.top + 1).min(self.buf.line_count() - 1);
        }
        let p = self.hit(e.position);
        let r = self.unit_range(unit, p);
        if unit == Unit::Char {
            self.buf.set_cursor(p, true);
        } else if r.start < base.start {
            self.buf.select(base.end, r.start);
        } else {
            self.buf.select(base.start, r.end);
        }
        self.changed(cx);
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.drag = None;
    }

    fn on_wheel(&mut self, e: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let d = e.delta.pixel_delta(self.lh);
        self.wheel.1 += f32::from(d.y) / f32::from(self.lh);
        self.wheel.0 += f32::from(d.x) / f32::from(self.cw);
        let (dy, dx) = (self.wheel.1.trunc(), self.wheel.0.trunc());
        self.wheel.1 -= dy;
        self.wheel.0 -= dx;
        let max_top = self.buf.line_count() as isize - 1;
        self.top = (self.top as isize - dy as isize).clamp(0, max_top) as usize;
        if !self.wrap() && dx != 0.0 {
            let tab = self.tab();
            let widest = (self.top..(self.top + self.rows()).min(self.buf.line_count()))
                .map(|l| col_of(&self.buf.line_text(l), usize::MAX, tab))
                .max()
                .unwrap_or(0);
            self.left = (self.left as isize - dx as isize).clamp(0, widest as isize) as usize;
        }
        cx.notify();
        cx.stop_propagation();
    }

    // --- keyboard --------------------------------------------------------------

    /// Keys the IME does not take. Plain printable keys are left to the input
    /// handler (`replace_text_in_range`), exactly like the terminal pane.
    fn on_key_down(&mut self, e: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let ks = &e.keystroke;
        let m = &ks.modifiers;
        if m.control {
            return;
        }
        let (ext, tab) = (m.shift, self.tab());
        let page = self.rows().saturating_sub(1).max(1) as isize;
        let b = &mut self.buf;
        match ks.key.as_str() {
            "left" if m.platform => b.move_line_start(ext),
            "left" if m.alt => b.move_word_left(ext),
            "left" => b.move_left(ext),
            "right" if m.platform => b.move_line_end(ext),
            "right" if m.alt => b.move_word_right(ext),
            "right" => b.move_right(ext),
            "up" if m.platform => b.move_doc_start(ext),
            "up" => b.move_vertical(-1, tab, ext),
            "down" if m.platform => b.move_doc_end(ext),
            "down" => b.move_vertical(1, tab, ext),
            "home" => b.move_line_start(ext),
            "end" => b.move_line_end(ext),
            "pageup" => b.move_vertical(-page, tab, ext),
            "pagedown" => b.move_vertical(page, tab, ext),
            "enter" if !m.platform => b.insert_text("\n"),
            "backspace" if m.platform => b.delete_to_line_start(),
            "backspace" if m.alt => b.delete_word_back(),
            "backspace" => b.backspace(),
            "delete" if m.alt => b.delete_word_forward(),
            "delete" => b.delete_forward(),
            _ => return,
        }
        cx.stop_propagation();
        self.reveal_cursor();
        self.changed(cx);
    }

    fn copy(&mut self, cx: &mut Context<Self>) {
        if let Some(t) = self.buf.selected_text() {
            cx.write_to_clipboard(ClipboardItem::new_string(t));
        }
    }

    fn edited(&mut self, cx: &mut Context<Self>) {
        self.reveal_cursor();
        self.changed(cx);
    }
}

// ---------------------------------------------------------------------------
// IME
// ---------------------------------------------------------------------------

fn utf16_len(s: &str) -> usize {
    s.encode_utf16().count()
}

impl EntityInputHandler for EditorPane {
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

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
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

    /// Committed text (typed characters, IME results) is inserted at the cursor.
    fn replace_text_in_range(&mut self, _: Option<Range<usize>>, text: &str, _: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        self.marked_sel = 0..0;
        if !text.is_empty() {
            let t: String = text.chars().filter(|c| !c.is_control() || matches!(c, '\n' | '\r' | '\t')).collect();
            self.buf.insert_text(&t);
            self.edited(cx);
        } else {
            cx.notify();
        }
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
            self.marked_sel = new_selected.map(|r| r.start.min(len)..r.end.min(len)).unwrap_or(len..len);
            self.marked = Some(new_text.to_string());
        }
        cx.notify();
    }

    /// Put the IME candidate window next to the cursor (after the composed text so far).
    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        element_bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let rows = self.vrows();
        let (ri, col) = self.cursor_in_rows(&rows)?;
        let extra = self
            .marked
            .as_deref()
            .map(|m| {
                let mut n = 0;
                let mut cols = 0;
                for c in m.chars() {
                    if n >= range.start {
                        break;
                    }
                    n += c.len_utf16();
                    cols += crate::terminal::char_cols(c);
                }
                cols
            })
            .unwrap_or(0);
        let x_off = if self.wrap() { 0 } else { self.left };
        let cx_cols = (col + extra) as f32 - x_off as f32;
        Some(Bounds::new(
            point(
                element_bounds.origin.x + self.text_x0() + self.cw * cx_cols,
                element_bounds.origin.y + self.lh * ri as f32,
            ),
            size(self.cw, self.lh),
        ))
    }

    fn character_index_for_point(&mut self, _: gpui_kit::Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(0)
    }
}

// ---------------------------------------------------------------------------
// Rendering
// ---------------------------------------------------------------------------

impl Render for EditorPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let cfg = config::get();
        let th = &cfg.theme;
        let (family, font_size, _) = cfg.editor.resolved_font(&cfg.font);
        let (cw, lh, tab, wrap) = (self.cw, self.lh, self.tab(), self.wrap());
        let x_off = if wrap { 0 } else { self.left };
        let text_cols = self.text_cols();
        let gutter_cols = self.gutter_cols();
        let focused = self.focus_handle.is_focused(window);

        let rows = self.vrows();
        let cur = self.cursor_in_rows(&rows);
        let (cur_line, _) = self.buf.line_col(self.buf.cursor());
        let sel = self.buf.sel_range();
        let lc = self.buf.line_count();
        let (fg, bg) = (hsla(th.foreground), th.background);
        let ec = th.editor;

        let row_els = rows.iter().enumerate().map(|(ri, r)| {
            let s = self.row_str(r);
            let ls = self.buf.line_start(r.line);
            let (a, row_end) = (ls + r.start, ls + r.end);

            // Selection highlight (a selected line break is shown as one extra cell).
            let nl_sel = r.last && r.line + 1 < lc && sel.start <= row_end && sel.end > row_end;
            let (lo, hi) = (sel.start.max(a), sel.end.min(row_end));
            let sel_cols = (lo < hi || nl_sel).then(|| {
                let c0 = col_of(&s, lo.min(row_end) - a, tab);
                let c1 = col_of(&s, hi.max(lo.min(row_end)) - a, tab) + usize::from(nl_sel);
                (c0, c1)
            });

            let segs = segments(&s, tab, x_off, x_off + text_cols + 2);
            let mut text = div()
                .absolute()
                .left(self.text_x0())
                .top_0()
                .right_0()
                .h_full()
                .overflow_hidden();
            if let Some((c0, c1)) = sel_cols {
                let (c0, c1) = (c0.max(x_off), c1.max(x_off));
                text = text.child(
                    div()
                        .absolute()
                        .left(cw * (c0 - x_off) as f32)
                        .top_0()
                        .w(cw * (c1 - c0) as f32)
                        .h(lh)
                        .bg(hsla(ec.selection)),
                );
            }
            for sg in segs {
                text = text.child(
                    div()
                        .absolute()
                        .left(cw * (sg.col as f32 - x_off as f32))
                        .top_0()
                        .w(cw * sg.cols as f32)
                        .h(lh)
                        .child(SharedString::from(sg.text)),
                );
            }
            if let Some((ci, col)) = cur.filter(|(ci, _)| *ci == ri) {
                let x = cw * (col as f32 - x_off as f32);
                if let Some(m) = &self.marked {
                    let mut el = div()
                        .absolute()
                        .left(x)
                        .top_0()
                        .h(lh)
                        .flex()
                        .flex_row()
                        .bg(hsla(bg))
                        .text_color(fg)
                        .underline();
                    for c in m.chars() {
                        el = el.child(
                            div()
                                .w(cw * crate::terminal::char_cols(c) as f32)
                                .flex_none()
                                .h(lh)
                                .child(SharedString::from(c.to_string())),
                        );
                    }
                    text = text.child(el);
                } else if focused {
                    let _ = ci;
                    text = text.child(div().absolute().left(x).top_0().w(px(2.0)).h(lh).bg(hsla(ec.cursor)));
                }
            }

            let current = r.line == cur_line;
            div()
                .relative()
                .flex_none()
                .w_full()
                .h(lh)
                .line_height(lh)
                .whitespace_nowrap()
                .when(current, |d| d.bg(hsla(ec.current_line)))
                .when(gutter_cols > 0, |d| {
                    d.child(
                        div()
                            .absolute()
                            .left_0()
                            .top_0()
                            .w(cw * gutter_cols as f32)
                            .h(lh)
                            .flex()
                            .flex_row()
                            .justify_end()
                            .pr(cw)
                            .text_color(if current { fg } else { hsla(ec.line_number) })
                            .when(r.first, |d| d.child(SharedString::from((r.line + 1).to_string()))),
                    )
                })
                .child(text)
        });

        let (entity_c, entity_in, focus_in) = (cx.entity(), cx.entity(), self.focus_handle.clone());
        let mut root = div()
            .id("editor")
            .relative()
            .size_full()
            .overflow_hidden()
            .key_context("Editor")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_action(cx.listener(|this, _: &EditCopy, _, cx| this.copy(cx)))
            .on_action(cx.listener(|this, _: &EditCut, _, cx| {
                this.copy(cx);
                this.buf.delete_selection();
                this.edited(cx);
            }))
            .on_action(cx.listener(|this, _: &EditPaste, _, cx| {
                if let Some(t) = cx.read_from_clipboard().and_then(|c| c.text()) {
                    this.buf.insert_text(&t);
                    this.edited(cx);
                }
            }))
            .on_action(cx.listener(|this, _: &EditSelectAll, _, cx| {
                this.buf.select_all();
                this.changed(cx);
            }))
            .on_action(cx.listener(|this, _: &EditUndo, _, cx| {
                if this.buf.undo() {
                    this.edited(cx);
                }
            }))
            .on_action(cx.listener(|this, _: &EditRedo, _, cx| {
                if this.buf.redo() {
                    this.edited(cx);
                }
            }))
            .on_action(cx.listener(|this, _: &Save, _, cx| this.do_save(cx)))
            .on_action(cx.listener(|this, _: &EditTab, _, cx| {
                let c = &config::get().editor;
                this.buf.insert_tab(c.tab_width, c.insert_spaces);
                this.edited(cx);
            }))
            // Shift+Tab is swallowed (not a focus move); there is nothing to outdent in stage 1.
            .on_action(cx.listener(|_, _: &EditBackTab, _, _| {}))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_scroll(cx.listener(Self::on_wheel))
            .bg(bg_alpha(bg))
            .text_color(fg)
            .font_family(family)
            .text_size(px(font_size))
            .flex()
            .flex_col()
            .child(
                // Invisible overlay: reports the pane's pixel size, registers the IME handler.
                canvas(
                    move |bounds, _, cx| {
                        entity_c.update(cx, |pane, cx| {
                            pane.origin = bounds.origin;
                            if pane.view != bounds.size {
                                pane.view = bounds.size;
                                pane.reveal_cursor();
                                cx.notify();
                            }
                        });
                    },
                    move |bounds, _, window, cx| {
                        window.handle_input(&focus_in, ElementInputHandler::new(bounds, entity_in), cx);
                    },
                )
                .absolute()
                .size_full(),
            );
        root.text_style().font_fallbacks = Some(FontFallbacks::from_fonts(cfg.font.fallback.clone()));
        root.children(row_els)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmpdir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("mt-editor-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn load_missing_is_empty_new_buffer_and_none_is_untitled() {
        let d = tmpdir("missing");
        let b = load(Some(&d.join("new.txt"))).unwrap();
        assert_eq!((b.line_count(), b.is_dirty()), (1, false));
        assert!(load(None).is_ok());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn load_rejects_directories_and_invalid_utf8() {
        let d = tmpdir("reject");
        let e = load(Some(&d)).err().unwrap();
        assert!(e.contains("is a directory"), "{e}");
        let f = d.join("bin");
        std::fs::write(&f, [b'o', b'k', 0xff]).unwrap();
        let e = load(Some(&f)).err().unwrap();
        assert!(e.contains("UTF-8") && e.contains("bin"), "{e}");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn save_roundtrip_keeps_crlf_and_clears_dirty() {
        let d = tmpdir("save");
        let f = d.join("a.txt");
        std::fs::write(&f, "one\r\ntwo\r\n").unwrap();
        let mut b = load(Some(&f)).unwrap();
        assert!(!b.is_dirty());
        b.move_doc_end(false);
        b.insert_text("three");
        assert!(b.is_dirty());
        write_buffer(&f, &mut b).unwrap();
        assert!(!b.is_dirty());
        assert_eq!(std::fs::read(&f).unwrap(), b"one\r\ntwo\r\nthree");
        // saving into a missing directory fails and keeps the buffer dirty
        b.insert_text("!");
        let e = write_buffer(&d.join("nope/x.txt"), &mut b).err().unwrap();
        assert!(e.contains("nope"), "{e}");
        assert!(b.is_dirty());
        let _ = std::fs::remove_dir_all(&d);
    }
}

//! Tabs, split panes and the status bar.

use gpui_kit::{
    actions,
    component::{
        resizable::{h_resizable, resizable_panel, v_resizable, ResizableState},
        status_bar::StatusBar,
    },
    div, prelude::*, px, AnyElement, ElementId, MouseButton, App, Axis, Context, Entity, EntityId, FocusHandle, Focusable,
    KeyBinding, KeyDownEvent, Menu, MenuItem, Window,
    Bounds, ElementInputHandler, EntityInputHandler, MouseMoveEvent, MouseUpEvent, Pixels,
    UTF16Selection,
};
use std::{cell::Cell, collections::HashMap, ops::Range, path::PathBuf, rc::Rc};

use crate::config;
use crate::editor::{self, EditorPane};
use crate::ipc::{self, Incoming};
use crate::ipc_proto::{canon_key, Reply};
use crate::prompt::{self, LineInput};
use crate::startup::{Layout, SplitDir};
use crate::terminal::{bg_alpha, hsla, PaneEvent, TerminalPane};

/// Height of the tab bar (shown only with 2+ tabs); the window height excludes it.
/// Linear blend of two 0xRRGGBB colors (`t` = weight of `b`).
fn mix(a: u32, b: u32, t: f32) -> u32 {
    let ch = |sh: u32| {
        let (x, y) = (((a >> sh) & 0xff) as f32, ((b >> sh) & 0xff) as f32);
        (x + (y - x) * t).round() as u32
    };
    (ch(16) << 16) | (ch(8) << 8) | ch(0)
}

/// Approximate perceived luminance, 0.0..=1.0.
fn luminance(c: u32) -> f32 {
    let (r, g, b) = ((c >> 16) & 0xff, (c >> 8) & 0xff, c & 0xff);
    (0.299 * r as f32 + 0.587 * g as f32 + 0.114 * b as f32) / 255.0
}

/// Fixed status bar height (py_1 + text_xs line, no border).
pub const STATUS_BAR_HEIGHT: f32 = 24.0;
/// Border width around each pane (per side).
pub const PANE_BORDER: f32 = 1.0;
/// Top row under the transparent native title bar (traffic lights + sidebar toggle).
pub const TITLEBAR_INSET: f32 = 28.0;
/// Left padding of that row so the toggle sits right of the traffic lights.
const TITLEBAR_LEFT: f32 = 78.0;
/// Width of the invisible drag handle on the sidebar's right edge.
const SIDEBAR_GRAB: f32 = 6.0;
const TAB_BAR_HEIGHT: f32 = 36.0;
/// Horizontal / vertical padding of the tab bar (bar = pill + 2 * vertical).
const TAB_BAR_PAD_X: f32 = 8.0;
const TAB_BAR_PAD_Y: f32 = 4.0;
/// Gap between the tab pill and the "+" button.
const TAB_BAR_GAP: f32 = 6.0;
/// Height/diameter of the tab pill and the circular "+" button.
const TAB_PILL_HEIGHT: f32 = 28.0;
/// Inner padding of the pill around the tabs.
const TAB_PILL_PAD: f32 = 2.0;
/// Tab label font size and horizontal padding (room for the close button).
const TAB_FONT_SIZE: f32 = 12.0;
const TAB_LABEL_PAD_X: f32 = 22.0;
/// Close "×" button: left offset and diameter.
const TAB_CLOSE_LEFT: f32 = 8.0;
const TAB_CLOSE_SIZE: f32 = 14.0;
/// "+" glyph font size.
const TAB_PLUS_FONT_SIZE: f32 = 15.0;

actions!(
    terminal,
    [
        Quit, ReloadConfig, OpenConfig, NewTab, ClosePane, SplitRight, SplitDown, NextTab, PrevTab,
        NextPane, ToggleSidebar, NewGroup, NextGroup, PrevGroup, NewEditorTab, SplitEditorRight,
        SplitEditorDown
    ]
);

pub fn apply_theme_mode(cx: &mut App) {
    use crate::config::ThemeModeSetting;
    use gpui_kit::component::theme::{Theme, ThemeMode};
    match config::get().theme.mode {
        ThemeModeSetting::Dark => Theme::change(ThemeMode::Dark, None, cx),
        ThemeModeSetting::Light => Theme::change(ThemeMode::Light, None, cx),
        ThemeModeSetting::System => Theme::sync_system_appearance(None, cx),
    }
}

pub fn bind_keys(cx: &mut App) {
    crate::terminal::bind_keys(cx);
    editor::bind_keys(cx);
    // Quit is handled by the Workspace (unsaved editors are confirmed first).
    cx.set_menus(vec![
        Menu {
            name: "Terminal".into(),
            disabled: false,
            items: vec![
                MenuItem::action("Settings…", OpenConfig),
                MenuItem::action("Reload Config", ReloadConfig),
                MenuItem::action("Toggle Sidebar", ToggleSidebar),
                MenuItem::action("New Group", NewGroup),
                MenuItem::action("Next Group", NextGroup),
                MenuItem::action("Previous Group", PrevGroup),
                MenuItem::action("Quit", Quit),
            ],
        },
        Menu {
            name: "Editor".into(),
            disabled: false,
            items: vec![
                MenuItem::action("New Editor Tab", NewEditorTab),
                MenuItem::action("Split Editor Right", SplitEditorRight),
                MenuItem::action("Split Editor Down", SplitEditorDown),
                MenuItem::action("Save", editor::Save),
                MenuItem::action("Find…", editor::Find),
                MenuItem::action("Find and Replace…", editor::FindReplace),
                MenuItem::action("Find Next", editor::FindNext),
                MenuItem::action("Find Previous", editor::FindPrev),
            ],
        },
    ]);
    cx.bind_keys([
        KeyBinding::new("cmd-q", Quit, None),
        KeyBinding::new("cmd-t", NewTab, None),
        KeyBinding::new("cmd-,", OpenConfig, None),
        KeyBinding::new("cmd-shift-r", ReloadConfig, None),
        KeyBinding::new("cmd-w", ClosePane, None),
        KeyBinding::new("cmd-d", SplitRight, None),
        KeyBinding::new("cmd-shift-d", SplitDown, None),
        KeyBinding::new("cmd-shift-]", NextTab, None),
        KeyBinding::new("cmd-shift-[", PrevTab, None),
        KeyBinding::new("ctrl-tab", NextTab, None),
        KeyBinding::new("ctrl-shift-tab", PrevTab, None),
        KeyBinding::new("cmd-]", NextPane, None),
        KeyBinding::new("cmd-ctrl-s", ToggleSidebar, None),
        KeyBinding::new("cmd-shift-n", NewGroup, None),
        KeyBinding::new("cmd-alt-down", NextGroup, None),
        KeyBinding::new("cmd-alt-up", PrevGroup, None),
        KeyBinding::new("cmd-shift-e", NewEditorTab, None),
        KeyBinding::new("cmd-alt-e", SplitEditorRight, None),
        KeyBinding::new("cmd-alt-shift-e", SplitEditorDown, None),
    ]);
}

/// What a pane shows: a terminal or an editor. Tabs, splits, focus and closing
/// treat both alike.
#[derive(Clone)]
enum Pane {
    Term(Entity<TerminalPane>),
    Edit(Entity<EditorPane>),
}

impl Pane {
    fn id(&self) -> EntityId {
        match self {
            Pane::Term(p) => p.entity_id(),
            Pane::Edit(p) => p.entity_id(),
        }
    }

    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match self {
            Pane::Term(p) => p.focus_handle(cx),
            Pane::Edit(p) => p.focus_handle(cx),
        }
    }

    fn shutdown(&self, cx: &App) {
        if let Pane::Term(p) = self {
            p.read(cx).shutdown();
        }
    }

    fn element(&self) -> AnyElement {
        match self {
            Pane::Term(p) => p.clone().into_any_element(),
            Pane::Edit(p) => p.clone().into_any_element(),
        }
    }

    /// Terminal: the shell's title. Editor: file name with the unsaved mark.
    fn title(&self, cx: &App) -> Option<String> {
        match self {
            Pane::Term(p) => p.read(cx).title.clone(),
            Pane::Edit(p) => Some(p.read(cx).display_title()),
        }
    }

    fn fallback_title(&self, n: usize) -> String {
        match self {
            Pane::Term(_) => format!("Terminal {n}"),
            Pane::Edit(_) => "Untitled".into(),
        }
    }

    fn is_dirty(&self, cx: &App) -> bool {
        matches!(self, Pane::Edit(p) if p.read(cx).is_dirty())
    }

    fn refresh_metrics(&self, window: &mut Window, cx: &mut App) {
        match self {
            Pane::Term(p) => p.update(cx, |p, cx| p.refresh_metrics(window, cx)),
            Pane::Edit(p) => p.update(cx, |p, cx| p.refresh_metrics(window, cx)),
        }
    }
}

enum Node {
    Leaf(Pane),
    Split {
        axis: Axis,
        state: Entity<ResizableState>,
        children: Vec<Node>,
        /// Initial panel sizes in px (from a startup `ratio`); empty = equal split.
        init: Vec<f32>,
    },
}

impl Node {
    fn contains(&self, id: EntityId) -> bool {
        match self {
            Node::Leaf(p) => p.id() == id,
            Node::Split { children, .. } => children.iter().any(|c| c.contains(id)),
        }
    }

    fn leaves(&self, out: &mut Vec<Pane>) {
        match self {
            Node::Leaf(p) => out.push(p.clone()),
            Node::Split { children, .. } => children.iter().for_each(|c| c.leaves(out)),
        }
    }

    /// Terminate the PTY of every pane under this node.
    fn shutdown(&self, cx: &App) {
        let mut v = Vec::new();
        self.leaves(&mut v);
        for p in v {
            p.shutdown(cx);
        }
    }

    /// Replace the leaf `id` with a split containing it and `new`.
    fn split(
        &mut self,
        id: EntityId,
        axis: Axis,
        new: &Pane,
        state: &Entity<ResizableState>,
    ) -> bool {
        match self {
            Node::Leaf(p) if p.id() == id => {
                let old = p.clone();
                *self = Node::Split {
                    axis,
                    state: state.clone(),
                    children: vec![Node::Leaf(old), Node::Leaf(new.clone())],
                    init: Vec::new(),
                };
                true
            }
            Node::Leaf(_) => false,
            Node::Split { children, .. } => {
                children.iter_mut().any(|c| c.split(id, axis, new, state))
            }
        }
    }

    /// Remove the leaf `id`, collapsing splits that are left with one child.
    fn remove(self, id: EntityId, cx: &mut App) -> Option<Node> {
        match self {
            Node::Leaf(p) => (p.id() != id).then_some(Node::Leaf(p)),
            Node::Split {
                axis,
                state,
                children,
                init,
            } => {
                let before = children.len();
                let mut kids: Vec<Node> = children
                    .into_iter()
                    .filter_map(|c| c.remove(id, cx))
                    .collect();
                match kids.len() {
                    0 => None,
                    1 => kids.pop(),
                    n => Some(Node::Split {
                        axis,
                        init: if n == before { init } else { Vec::new() },
                        // The panel count changed, so the old sizes are stale.
                        state: if n == before {
                            state
                        } else {
                            cx.new(|_| ResizableState::default())
                        },
                        children: kids,
                    }),
                }
            }
        }
    }
}

struct TabState {
    /// Fixed title from `startup` (never replaced by the shell's OSC title).
    title: Option<String>,
    root: Node,
    active: Pane,
}

/// A set of tabs; only the current group's tabs are shown in the tab bar.
struct Group {
    name: String,
    tabs: Vec<TabState>,
    active_tab: usize,
}

/// What is being closed; unsaved editors inside it are confirmed first.
#[derive(Clone)]
enum Closing {
    Pane(EntityId),
    /// The tab containing this pane.
    Tab(EntityId),
    Group(usize),
    Quit,
}

#[derive(Clone, Copy)]
enum OpenTarget {
    Tab,
    Right,
    Down,
}

enum PromptKind {
    /// Path of the file to open in a new editor pane.
    Open(OpenTarget),
    /// Save destination of an untitled buffer; `then` resumes a pending close.
    SaveAs { pane: EntityId, then: Option<Closing> },
}

/// The in-window mini prompt (path input). IME composition text lives in `rename_marked`.
struct PromptState {
    kind: PromptKind,
    input: LineInput,
    error: Option<String>,
    /// Existing path the user was warned about; a second Enter overwrites it.
    armed: Option<PathBuf>,
}

/// "Save / Don't save / Cancel" dialog for unsaved editors.
struct ConfirmState {
    closing: Closing,
    names: Vec<String>,
}

const PROMPT_WIDTH: f32 = 560.0;
const PROMPT_TOP: f32 = TITLEBAR_INSET + 10.0;
/// Approximate advance of one prompt text column (for the IME candidate window).
const PROMPT_COL_PX: f32 = 7.0;

/// A `mt-edit --wait` request: answers `closed` once every editor pane it opened is closed.
struct WaitGroup {
    left: Cell<usize>,
    reply: smol::channel::Sender<Reply>,
}

pub struct Workspace {
    groups: Vec<Group>,
    cur: usize,
    /// Total groups ever created (for default names).
    group_seq: usize,
    sidebar: bool,
    /// Group being renamed in the sidebar: (index, text).
    renaming: Option<(usize, String)>,
    /// IME composition text of the rename field (UTF-16 caret range inside it).
    rename_marked: Option<(String, Range<usize>)>,
    /// Sidebar width set by dragging; wins over `ui.sidebar_width` (also across reloads).
    sidebar_width: Option<f32>,
    resizing_sidebar: bool,
    focus_handle: FocusHandle,
    prompt: Option<PromptState>,
    confirm: Option<ConfirmState>,
    /// Set right before quitting so the window-close hook lets it through.
    force_quit: bool,
    /// Transient status-bar message (generation, text), e.g. reload result.
    notice: Option<(u64, String)>,
    notice_gen: u64,
    /// Pending `mt-edit --wait` requests by the editor pane they wait for.
    waiters: HashMap<EntityId, Vec<Rc<WaitGroup>>>,
}

impl Workspace {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let startup = config::get().startup.clone();
        let mut this = Self {
            groups: vec![Group {
                name: "Group 1".into(),
                tabs: Vec::new(),
                active_tab: 0,
            }],
            cur: 0,
            group_seq: 1,
            sidebar: false,
            renaming: None,
            rename_marked: None,
            sidebar_width: None,
            resizing_sidebar: false,
            focus_handle: cx.focus_handle(),
            prompt: None,
            confirm: None,
            force_quit: false,
            notice: None,
            notice_gen: 0,
            waiters: HashMap::new(),
        };
        match startup {
            Some(s) => this.build_startup(&s, window, cx),
            None => this.new_tab(window, cx),
        }
        this.watch_config(window, cx);
        this.watch_ipc(window, cx);
        // The red close button goes through the same unsaved-changes check as Cmd+Q.
        let me = cx.entity().downgrade();
        window.on_window_should_close(cx, move |window, cx| {
            me.update(cx, |ws, cx| ws.allow_window_close(window, cx)).unwrap_or(true)
        });
        this
    }

    fn set_notice(&mut self, text: String, cx: &mut Context<Self>) {
        self.notice_gen += 1;
        let id = self.notice_gen;
        self.notice = Some((id, text));
        cx.notify();
        cx.spawn(async move |this, cx| {
            smol::Timer::after(std::time::Duration::from_secs(6)).await;
            let _ = this.update(cx, |this, cx| {
                if this.notice.as_ref().is_some_and(|(g, _)| *g == id) {
                    this.notice = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Re-read config.yaml. On failure the previous config stays active.
    fn reload_config(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match config::reload() {
            Ok(o) => {
                apply_theme_mode(cx);
                let mut panes = Vec::new();
                for t in self.groups.iter().flat_map(|g| &g.tabs) {
                    t.root.leaves(&mut panes);
                }
                for p in panes {
                    p.refresh_metrics(window, cx);
                }
                let mut msg = String::from("Config reloaded");
                if o.warnings > 0 {
                    msg += &format!(" ({} warning(s), see stderr)", o.warnings);
                }
                if !o.restart_required.is_empty() {
                    let r = o.restart_required.join(", ");
                    eprintln!("minimal-terminal: config: restart required for: {r}");
                    msg += &format!(" - restart required: {r}");
                }
                self.set_notice(msg, cx);
            }
            Err(e) => {
                eprintln!("minimal-terminal: config reload failed: {e}; keeping previous config");
                self.set_notice(format!("Config reload failed (kept previous): {e}"), cx);
            }
        }
    }

    /// Open the config YAML in TextEdit (saving triggers the auto-reload).
    fn open_config(&mut self, cx: &mut Context<Self>) {
        let res = config::path_for_editing().and_then(|p| {
            config::open_in_text_editor(&p).map(|()| p)
        });
        match res {
            Ok(p) => self.set_notice(format!("Opened {} (saving reloads it)", p.display()), cx),
            Err(e) => {
                eprintln!("minimal-terminal: open config failed: {e}");
                self.set_notice(format!("Cannot open config: {e}"), cx);
            }
        }
    }

    /// Auto-reload: poll the file's mtime; reload once it has been stable for
    /// one tick (debounce). A half-written/broken file just fails and keeps the old config.
    fn watch_config(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            let mut last = config::config_mtime();
            let mut pending = None;
            loop {
                smol::Timer::after(std::time::Duration::from_millis(500)).await;
                let m = config::config_mtime();
                if m == last {
                    pending = None;
                    continue;
                }
                if pending != Some(m) {
                    pending = Some(m);
                    continue;
                }
                last = m;
                pending = None;
                if this
                    .update_in(cx, |this, window, cx| this.reload_config(window, cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }

    /// Instantiate the `startup:` layout (called once, at launch).
    fn build_startup(&mut self, s: &crate::startup::StartupConfig, window: &mut Window, cx: &mut Context<Self>) {
        let cfg = config::get();
        let cell = (f32::from(crate::terminal::cell_width(window)), f32::from(crate::terminal::line_height()));
        // Estimated pane area, used only to turn ratios into initial panel sizes.
        let area = (cfg.window.columns as f32 * cell.0, cfg.window.rows as f32 * cell.1);
        self.groups.clear();
        for (gi, g) in s.groups.iter().enumerate() {
            let mut tabs = Vec::new();
            for t in &g.tabs {
                let mut panes = Vec::new();
                let root = self.build_layout(&t.layout, area, &mut panes, window, cx);
                let active = panes.get(t.layout.focus_index()).or(panes.first()).cloned().expect("a tab has a pane");
                tabs.push(TabState { title: t.title.clone(), root, active });
            }
            self.groups.push(Group {
                name: g.name.clone().unwrap_or_else(|| format!("Group {}", gi + 1)),
                tabs,
                active_tab: g.active_tab,
            });
        }
        self.group_seq = self.groups.len();
        self.cur = s.active_group.min(self.groups.len() - 1);
        self.focus_active(window, cx);
        cx.notify();
    }

    fn build_layout(
        &mut self,
        l: &Layout,
        area: (f32, f32),
        panes: &mut Vec<Pane>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Node {
        match l {
            Layout::Pane(p) => {
                let pane = match p.editor.as_ref().and_then(|e| self.startup_editor(e, window, cx)) {
                    Some(editor) => editor,
                    None => Pane::Term(self.new_pane(window, cx, p.cwd.clone(), p.command.clone())),
                };
                panes.push(pane.clone());
                Node::Leaf(pane)
            }
            Layout::Split { dir, ratio, children } => {
                let (axis, total) = match dir {
                    SplitDir::Right => (Axis::Horizontal, area.0),
                    SplitDir::Down => (Axis::Vertical, area.1),
                };
                let fr = Layout::fractions(*ratio, children.len());
                let init = fr.iter().map(|f| f * total).collect();
                let kids = children
                    .iter()
                    .zip(&fr)
                    .map(|(c, f)| {
                        let a = match dir {
                            SplitDir::Right => (area.0 * f, area.1),
                            SplitDir::Down => (area.0, area.1 * f),
                        };
                        self.build_layout(c, a, panes, window, cx)
                    })
                    .collect();
                Node::Split { axis, state: cx.new(|_| ResizableState::default()), children: kids, init }
            }
        }
    }

    /// Editor pane for a startup `editor:` path (relative paths use
    /// `terminal.working_directory`). On failure the pane falls back to a terminal.
    fn startup_editor(&mut self, path: &std::path::Path, window: &mut Window, cx: &mut Context<Self>) -> Option<Pane> {
        let path = if path.is_absolute() { path.to_path_buf() } else { prompt::default_base().join(path) };
        match editor::load(Some(&path)) {
            Ok(buf) => Some(self.new_editor_pane(buf, Some(path), window, cx)),
            Err(e) => {
                eprintln!("minimal-terminal: startup: cannot open editor file: {e}; opening a terminal instead");
                None
            }
        }
    }

    fn new_pane(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        cwd: Option<std::path::PathBuf>,
        command: Option<String>,
    ) -> Entity<TerminalPane> {
        let pane = cx.new(|cx| TerminalPane::new(window, cx, cwd, command));
        cx.subscribe_in(&pane, window, |this, p, ev, window, cx| {
            this.on_pane_event(Pane::Term(p.clone()), ev, window, cx)
        })
        .detach();
        pane
    }

    fn new_editor_pane(&mut self, buf: crate::buffer::Buffer, path: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Pane {
        let pane = cx.new(|cx| EditorPane::new(buf, path, window, cx));
        cx.subscribe_in(&pane, window, |this, p, ev, window, cx| {
            this.on_pane_event(Pane::Edit(p.clone()), ev, window, cx)
        })
        .detach();
        Pane::Edit(pane)
    }

    fn on_pane_event(&mut self, pane: Pane, event: &PaneEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            PaneEvent::Exited => self.close_pane(pane.id(), window, cx),
            PaneEvent::Changed => cx.notify(),
            PaneEvent::Focused => {
                if let Some(tab) = self
                    .groups
                    .iter_mut()
                    .flat_map(|g| g.tabs.iter_mut())
                    .find(|t| t.root.contains(pane.id()))
                {
                    tab.active = pane.clone();
                }
                cx.notify();
            }
            PaneEvent::Notice(text) => self.set_notice(text.clone(), cx),
            PaneEvent::NeedSavePath => {
                self.open_prompt(PromptKind::SaveAs { pane: pane.id(), then: None }, window, cx)
            }
        }
    }

    fn group(&self) -> &Group {
        &self.groups[self.cur]
    }

    fn group_mut(&mut self) -> &mut Group {
        &mut self.groups[self.cur]
    }

    fn focus_active(&self, window: &mut Window, cx: &mut App) {
        let g = self.group();
        if let Some(tab) = g.tabs.get(g.active_tab) {
            window.focus(&tab.active.focus_handle(cx), cx);
        }
    }

    fn new_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pane = Pane::Term(self.new_pane(window, cx, None, None));
        self.new_tab_with(pane, window, cx);
    }

    fn new_tab_with(&mut self, pane: Pane, window: &mut Window, cx: &mut Context<Self>) {
        self.commit_rename();
        let g = self.group_mut();
        g.tabs.push(TabState {
            title: None,
            root: Node::Leaf(pane.clone()),
            active: pane,
        });
        g.active_tab = g.tabs.len() - 1;
        self.focus_active(window, cx);
        cx.notify();
    }

    fn select_tab(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if ix < self.group().tabs.len() {
            self.commit_rename();
            self.group_mut().active_tab = ix;
            self.focus_active(window, cx);
            cx.notify();
        }
    }

    fn cycle_tab(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let n = self.group().tabs.len() as isize;
        let ix = (self.group().active_tab as isize + delta).rem_euclid(n) as usize;
        self.select_tab(ix, window, cx);
    }

    fn split(&mut self, axis: Axis, window: &mut Window, cx: &mut Context<Self>) {
        let new = Pane::Term(self.new_pane(window, cx, None, None));
        self.split_with(axis, new, window, cx);
    }

    fn split_with(&mut self, axis: Axis, new: Pane, window: &mut Window, cx: &mut Context<Self>) {
        let state = cx.new(|_| ResizableState::default());
        let g = self.group_mut();
        let Some(tab) = g.tabs.get_mut(g.active_tab) else {
            return;
        };
        let active = tab.active.id();
        self.split_in_tab(active, axis, new, state, window, cx);
    }

    /// Split the leaf `target` of the current tab; the new pane becomes active.
    fn split_in_tab(
        &mut self,
        target: EntityId,
        axis: Axis,
        new: Pane,
        state: Entity<ResizableState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let g = self.group_mut();
        let Some(tab) = g.tabs.get_mut(g.active_tab) else {
            return;
        };
        let active = target;
        if tab.root.split(active, axis, &new, &state) {
            tab.active = new;
        }
        self.focus_active(window, cx);
        cx.notify();
    }

    fn close_pane(&mut self, id: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        self.release_waiters(&[id]);
        let Some((gi, ti)) = self
            .groups
            .iter()
            .enumerate()
            .find_map(|(gi, g)| g.tabs.iter().position(|t| t.root.contains(id)).map(|ti| (gi, ti)))
        else {
            return;
        };
        let g = &mut self.groups[gi];
        let tab = g.tabs.remove(ti);
        match tab.root.remove(id, cx) {
            Some(root) => {
                let active = if tab.active.id() == id {
                    let mut leaves = Vec::new();
                    root.leaves(&mut leaves);
                    leaves.remove(0)
                } else {
                    tab.active
                };
                g.tabs.insert(ti, TabState { title: tab.title, root, active });
            }
            None => {
                if g.tabs.is_empty() {
                    // The group lost its last pane: drop it (quit if it was the only one).
                    self.remove_group_entry(gi, cx);
                    if self.groups.is_empty() {
                        ipc::cleanup();
                        cx.quit();
                        return;
                    }
                } else if g.active_tab >= g.tabs.len() || ti < g.active_tab {
                    g.active_tab = g.active_tab.saturating_sub(1);
                }
            }
        }
        self.focus_active(window, cx);
        cx.notify();
    }

    /// Remove group `gi` from the list and keep `cur` / rename state consistent.
    fn remove_group_entry(&mut self, gi: usize, _cx: &mut Context<Self>) {
        self.groups.remove(gi);
        self.renaming = None;
        if gi < self.cur {
            self.cur -= 1;
        }
        if self.cur >= self.groups.len() {
            self.cur = self.groups.len().saturating_sub(1);
        }
    }

    /// Close the tab containing `pane` (all of its panes).
    fn close_tab(&mut self, pane: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        self.release_waiters(&self.leaves_of(&Closing::Tab(pane)).iter().map(Pane::id).collect::<Vec<_>>());
        let Some((gi, ti)) = self
            .groups
            .iter()
            .enumerate()
            .find_map(|(gi, g)| g.tabs.iter().position(|t| t.root.contains(pane)).map(|ti| (gi, ti)))
        else {
            return;
        };
        let g = &mut self.groups[gi];
        g.tabs.remove(ti);
        if g.tabs.is_empty() {
            self.remove_group_entry(gi, cx);
            if self.groups.is_empty() {
                ipc::cleanup();
                cx.quit();
                return;
            }
        } else if g.active_tab >= g.tabs.len() || ti < g.active_tab {
            g.active_tab = g.active_tab.saturating_sub(1);
        }
        self.focus_active(window, cx);
        cx.notify();
    }

    fn next_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let g = self.group_mut();
        let Some(tab) = g.tabs.get_mut(g.active_tab) else {
            return;
        };
        let mut leaves = Vec::new();
        tab.root.leaves(&mut leaves);
        let ix = leaves
            .iter()
            .position(|p| p.id() == tab.active.id())
            .unwrap_or(0);
        tab.active = leaves[(ix + 1) % leaves.len()].clone();
        self.focus_active(window, cx);
        cx.notify();
    }

    // ---- editor: open/save prompts and the unsaved-changes dialog ---------

    fn modal_active(&self) -> bool {
        self.prompt.is_some() || self.confirm.is_some()
    }

    fn open_prompt(&mut self, kind: PromptKind, window: &mut Window, cx: &mut Context<Self>) {
        self.commit_rename();
        self.confirm = None;
        self.rename_marked = None;
        self.prompt = Some(PromptState { kind, input: LineInput::new(), error: None, armed: None });
        // Keystrokes (and IME) go to the workspace while the prompt is open.
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    fn cancel_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.prompt = None;
        self.rename_marked = None;
        self.focus_active(window, cx);
        cx.notify();
    }

    fn all_panes(&self) -> Vec<Pane> {
        let mut v = Vec::new();
        for t in self.groups.iter().flat_map(|g| &g.tabs) {
            t.root.leaves(&mut v);
        }
        v
    }

    fn find_editor(&self, id: EntityId) -> Option<Entity<EditorPane>> {
        self.all_panes().into_iter().find_map(|p| match p {
            Pane::Edit(e) if e.entity_id() == id => Some(e),
            _ => None,
        })
    }

    /// Show the tab holding pane `id` (so a save-as prompt refers to something visible).
    fn reveal_pane(&mut self, id: EntityId) {
        for (gi, g) in self.groups.iter_mut().enumerate() {
            if let Some(ti) = g.tabs.iter().position(|t| t.root.contains(id)) {
                let mut v = Vec::new();
                g.tabs[ti].root.leaves(&mut v);
                if let Some(p) = v.into_iter().find(|p| p.id() == id) {
                    g.tabs[ti].active = p;
                }
                g.active_tab = ti;
                self.cur = gi;
                return;
            }
        }
    }

    fn commit_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mut p) = self.prompt.take() else { return };
        self.rename_marked = None;
        let path = prompt::resolve_input_path(&p.input.text(), &prompt::default_base());
        match &p.kind {
            PromptKind::Open(target) => {
                let target = *target;
                match editor::load(path.as_deref()) {
                    Ok(buf) => {
                        let pane = self.new_editor_pane(buf, path, window, cx);
                        match target {
                            OpenTarget::Tab => self.new_tab_with(pane, window, cx),
                            OpenTarget::Right => self.split_with(Axis::Horizontal, pane, window, cx),
                            OpenTarget::Down => self.split_with(Axis::Vertical, pane, window, cx),
                        }
                    }
                    Err(e) => {
                        p.error = Some(e);
                        self.prompt = Some(p);
                        cx.notify();
                    }
                }
            }
            PromptKind::SaveAs { pane, then } => {
                let (pane, then) = (*pane, then.clone());
                let Some(path) = path else {
                    p.error = Some("Enter a file path".into());
                    self.prompt = Some(p);
                    cx.notify();
                    return;
                };
                if path.exists() && p.armed.as_ref() != Some(&path) {
                    p.error = Some(format!("{} already exists - press Enter again to overwrite", path.display()));
                    p.armed = Some(path);
                    self.prompt = Some(p);
                    cx.notify();
                    return;
                }
                let Some(ed) = self.find_editor(pane) else {
                    self.focus_active(window, cx);
                    return;
                };
                let res = ed.update(cx, |e, cx| {
                    let r = e.save_to(path.clone());
                    cx.notify();
                    r
                });
                match res {
                    Ok(()) => {
                        self.set_notice(format!("Saved {}", path.display()), cx);
                        match then {
                            Some(c) => self.continue_closing(c, window, cx),
                            None => self.focus_active(window, cx),
                        }
                    }
                    Err(e) => {
                        p.error = Some(format!("Save failed: {e}"));
                        self.prompt = Some(p);
                    }
                }
            }
        }
        cx.notify();
    }

    fn leaves_of(&self, closing: &Closing) -> Vec<Pane> {
        let mut v = Vec::new();
        match closing {
            Closing::Pane(id) => v.extend(self.all_panes().into_iter().filter(|p| p.id() == *id)),
            Closing::Tab(id) => {
                if let Some(t) = self.groups.iter().flat_map(|g| &g.tabs).find(|t| t.root.contains(*id)) {
                    t.root.leaves(&mut v);
                }
            }
            Closing::Group(ix) => {
                if let Some(g) = self.groups.get(*ix) {
                    g.tabs.iter().for_each(|t| t.root.leaves(&mut v));
                }
            }
            Closing::Quit => v = self.all_panes(),
        }
        v
    }

    /// Editors with unsaved changes inside what is being closed.
    fn dirty_in(&self, closing: &Closing, cx: &App) -> Vec<Entity<EditorPane>> {
        self.leaves_of(closing)
            .into_iter()
            .filter_map(|p| match p {
                Pane::Edit(e) if e.read(cx).is_dirty() => Some(e),
                _ => None,
            })
            .collect()
    }

    /// Close something; with unsaved editors inside, ask first.
    fn request_close(&mut self, closing: Closing, window: &mut Window, cx: &mut Context<Self>) {
        if let Closing::Group(ix) = &closing {
            if self.groups.len() <= 1 || *ix >= self.groups.len() {
                return; // the last group cannot be deleted
            }
        }
        let dirty = self.dirty_in(&closing, cx);
        if dirty.is_empty() {
            return self.perform_close(closing, window, cx);
        }
        self.commit_rename();
        self.prompt = None;
        self.rename_marked = None;
        let names = dirty.iter().map(|e| e.read(cx).title()).collect();
        self.confirm = Some(ConfirmState { closing, names });
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    /// "Save": write every unsaved editor; an untitled one asks for a path first
    /// (the close resumes afterwards). A failed save cancels the close.
    fn continue_closing(&mut self, closing: Closing, window: &mut Window, cx: &mut Context<Self>) {
        for ed in self.dirty_in(&closing, cx) {
            match ed.update(cx, |e, _| e.save()) {
                Ok(true) => {}
                Ok(false) => {
                    self.reveal_pane(ed.entity_id());
                    let kind = PromptKind::SaveAs { pane: ed.entity_id(), then: Some(closing.clone()) };
                    return self.open_prompt(kind, window, cx);
                }
                Err(e) => {
                    self.set_notice(format!("Save failed: {e}"), cx);
                    self.focus_active(window, cx);
                    return;
                }
            }
        }
        self.perform_close(closing, window, cx);
    }

    fn perform_close(&mut self, closing: Closing, window: &mut Window, cx: &mut Context<Self>) {
        match closing {
            Closing::Pane(id) => self.close_pane(id, window, cx),
            Closing::Tab(id) => self.close_tab(id, window, cx),
            Closing::Group(ix) => self.delete_group(ix, window, cx),
            Closing::Quit => {
                self.force_quit = true;
                ipc::cleanup();
                cx.quit();
            }
        }
    }

    /// Window close button: allowed unless an editor has unsaved changes.
    fn allow_window_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.force_quit || self.dirty_in(&Closing::Quit, cx).is_empty() {
            return true;
        }
        self.request_close(Closing::Quit, window, cx);
        false
    }

    fn open_editor(&mut self, target: OpenTarget, window: &mut Window, cx: &mut Context<Self>) {
        self.open_prompt(PromptKind::Open(target), window, cx);
    }

    fn on_confirm_key(&mut self, ks: &gpui_kit::Keystroke, window: &mut Window, cx: &mut Context<Self>) {
        let plain = !ks.modifiers.platform && !ks.modifiers.control && !ks.modifiers.alt;
        match ks.key.as_str() {
            "enter" => self.confirm_save(window, cx),
            "escape" => self.confirm_cancel(window, cx),
            "d" if plain => self.confirm_discard(window, cx),
            _ => {}
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn confirm_save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(c) = self.confirm.take() {
            self.continue_closing(c.closing, window, cx);
        }
        cx.notify();
    }

    fn confirm_discard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(c) = self.confirm.take() {
            self.perform_close(c.closing, window, cx);
        }
        cx.notify();
    }

    fn confirm_cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.confirm = None;
        self.focus_active(window, cx);
        cx.notify();
    }

    fn on_prompt_key(&mut self, ks: &gpui_kit::Keystroke, window: &mut Window, cx: &mut Context<Self>) {
        let m = &ks.modifiers;
        let Some(p) = self.prompt.as_mut() else { return };
        match ks.key.as_str() {
            "enter" => return self.commit_prompt_key(window, cx),
            "escape" => {
                self.cancel_prompt(window, cx);
                return cx.stop_propagation();
            }
            "backspace" if m.platform => p.input.delete_to_start(),
            "backspace" => p.input.backspace(),
            "delete" => p.input.delete(),
            "left" if m.platform => p.input.home(),
            "left" => p.input.left(),
            "right" if m.platform => p.input.end(),
            "right" => p.input.right(),
            "home" => p.input.home(),
            "end" => p.input.end(),
            "v" if m.platform => {
                if let Some(t) = cx.read_from_clipboard().and_then(|c| c.text()) {
                    p.input.insert(t.lines().next().unwrap_or(""));
                }
            }
            // Printable text arrives via the input handler (IME aware).
            _ => return,
        }
        p.error = None;
        cx.stop_propagation();
        cx.notify();
    }

    fn commit_prompt_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.commit_prompt(window, cx);
        cx.stop_propagation();
    }

    /// Dimmed backdrop + the open/save prompt or the unsaved-changes dialog.
    fn render_modal(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.modal_active() {
            return None;
        }
        let th = &config::get().theme;
        let dark = luminance(th.background) < 0.5;
        let towards = if dark { 0xffffff } else { 0x000000 };
        let fg = hsla(th.foreground);
        let fg_dim = hsla(mix(th.foreground, th.background, 0.4));
        let panel = hsla(mix(th.background, towards, 0.10));
        let edge = hsla(mix(th.background, towards, 0.28));
        let input_bg = hsla(mix(th.background, towards, 0.04));
        let btn_bg = hsla(mix(th.background, towards, 0.16));
        let btn_hover = hsla(mix(th.background, towards, 0.26));
        let accent = hsla(0x3b8eea);
        let this = cx.entity();

        let backdrop = div()
            .id("modal-backdrop")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .occlude()
            .flex()
            .flex_col()
            .items_center();

        if let Some(p) = &self.prompt {
            let (label, hint) = match &p.kind {
                PromptKind::Open(_) => (
                    "Open file".to_string(),
                    "Enter: 開く (存在しないパスは新規ファイル / 空なら無題)  ·  Esc: 中止".to_string(),
                ),
                PromptKind::SaveAs { .. } => (
                    format!("Save as (relative paths: {})", prompt::default_base().display()),
                    "Enter: 保存  ·  Esc: 中止".to_string(),
                ),
            };
            let cancel = this.clone();
            let marked = self.rename_marked.as_ref().map(|(m, _)| m.clone());
            let input = div()
                .flex()
                .flex_row()
                .items_center()
                .h(px(28.))
                .px(px(8.))
                .rounded(px(5.))
                .bg(input_bg)
                .border_1()
                .border_color(accent)
                .text_size(px(13.))
                .text_color(fg)
                .whitespace_nowrap()
                .overflow_hidden()
                .child(p.input.before())
                .children(marked.map(|m| div().underline().child(m)))
                .child(div().flex_none().w(px(1.5)).h(px(16.)).bg(fg))
                .child(p.input.after());
            let boxed = div()
                .mt(px(PROMPT_TOP))
                .w(px(PROMPT_WIDTH))
                .flex()
                .flex_col()
                .gap(px(6.))
                .p(px(12.))
                .rounded(px(8.))
                .bg(panel)
                .border_1()
                .border_color(edge)
                .text_color(fg)
                .child(div().text_size(px(11.)).text_color(fg_dim).child(label))
                .child(input)
                .children(p.error.clone().map(|e| div().text_size(px(11.)).text_color(hsla(0xf14c4c)).child(e)))
                .child(div().text_size(px(11.)).text_color(fg_dim).child(hint));
            return Some(
                backdrop
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        cancel.update(cx, |this, cx| this.cancel_prompt(window, cx));
                    })
                    .child(boxed.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()))
                    .into_any_element(),
            );
        }

        let c = self.confirm.as_ref()?;
        let button = |id: &'static str, text: &'static str, primary: bool| {
            div()
                .id(id)
                .px(px(12.))
                .py(px(5.))
                .rounded(px(6.))
                .text_size(px(12.))
                .cursor_pointer()
                .text_color(fg)
                .bg(if primary { accent } else { btn_bg })
                .hover(|h| h.bg(if primary { accent } else { btn_hover }))
                .child(text)
        };
        let (s, d, x) = (this.clone(), this.clone(), this.clone());
        let more = c.names.len().saturating_sub(5);
        let boxed = div()
            .mt(px(120.))
            .w(px(440.))
            .flex()
            .flex_col()
            .gap(px(10.))
            .p(px(16.))
            .rounded(px(10.))
            .bg(panel)
            .border_1()
            .border_color(edge)
            .text_color(fg)
            .child(div().text_size(px(14.)).child("未保存の変更があります"))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .text_size(px(12.))
                    .text_color(fg_dim)
                    .children(c.names.iter().take(5).map(|n| div().child(format!("● {n}"))))
                    .children((more > 0).then(|| div().child(format!("… 他 {more} 件")))),
            )
            .child(div().text_size(px(12.)).text_color(fg_dim).child("保存しますか? 閉じるとこの変更は失われます。"))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .justify_end()
                    .gap(px(8.))
                    .child(button("confirm-cancel", "キャンセル (Esc)", false).on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        x.update(cx, |this, cx| this.confirm_cancel(window, cx));
                    }))
                    .child(button("confirm-discard", "保存せず閉じる (D)", false).on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        d.update(cx, |this, cx| this.confirm_discard(window, cx));
                    }))
                    .child(button("confirm-save", "保存 (Enter)", true).on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        s.update(cx, |this, cx| this.confirm_save(window, cx));
                    })),
            );
        Some(backdrop.child(boxed).into_any_element())
    }

    // ---- mt-edit (IPC) ------------------------------------------------

    /// Serve requests from `mt-edit` (validated by the socket server thread).
    fn watch_ipc(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(rx) = ipc::take_receiver() else { return };
        cx.spawn_in(window, async move |this, cx| {
            while let Ok(inc) = rx.recv().await {
                if this.update_in(cx, |this, window, cx| this.handle_ipc(inc, window, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    /// Open the requested files next to the calling pane (or focus the editor that
    /// already has the file), then answer; `wait` requests are answered again when closed.
    fn handle_ipc(&mut self, inc: Incoming, window: &mut Window, cx: &mut Context<Self>) {
        enum Plan {
            Existing(Entity<EditorPane>),
            New(crate::buffer::Buffer, PathBuf),
        }
        let Incoming { req, reply } = inc;
        // Load everything first so a bad file rejects the whole request, opening nothing.
        let mut plans: Vec<(Plan, Option<u32>)> = Vec::new();
        let mut seen: Vec<PathBuf> = Vec::new();
        for f in &req.files {
            let path = PathBuf::from(&f.path);
            let key = canon_key(&path);
            if seen.contains(&key) {
                continue;
            }
            seen.push(key.clone());
            let existing = self.all_panes().into_iter().find_map(|p| match p {
                Pane::Edit(e) if e.read(cx).path().is_some_and(|ep| canon_key(ep) == key) => Some(e),
                _ => None,
            });
            match existing {
                Some(e) => plans.push((Plan::Existing(e), f.line)),
                None => match editor::load(Some(&path)) {
                    Ok(buf) => plans.push((Plan::New(buf, path), f.line)),
                    Err(e) => {
                        let _ = reply.try_send(Reply::err(e));
                        return;
                    }
                },
            }
        }
        let axis = match config::get().editor.open_split {
            config::OpenSplit::Right => Axis::Horizontal,
            config::OpenSplit::Down => Axis::Vertical,
        };
        // Open next to the calling pane (it may be gone: then next to the active one).
        let mut anchor = req
            .pane
            .and_then(|n| self.all_panes().into_iter().map(|p| p.id()).find(|id| id.as_u64() == n));
        let mut ids: Vec<EntityId> = Vec::new();
        for (plan, line) in plans {
            let ed = match plan {
                Plan::Existing(e) => {
                    self.reveal_pane(e.entity_id());
                    self.focus_active(window, cx);
                    e
                }
                Plan::New(buf, path) => {
                    let Pane::Edit(e) = self.new_editor_pane(buf, Some(path), window, cx) else { unreachable!() };
                    if let Some(a) = anchor {
                        self.reveal_pane(a);
                    }
                    let target = anchor.unwrap_or_else(|| self.group().tabs[self.group().active_tab].active.id());
                    let state = cx.new(|_| ResizableState::default());
                    self.split_in_tab(target, axis, Pane::Edit(e.clone()), state, window, cx);
                    anchor = Some(e.entity_id());
                    e
                }
            };
            if let Some(l) = line {
                ed.update(cx, |e, cx| e.goto_line(l as usize, cx));
            }
            if !ids.contains(&ed.entity_id()) {
                ids.push(ed.entity_id());
            }
        }
        if self.modal_active() {
            window.focus(&self.focus_handle, cx);
        }
        let _ = reply.try_send(Reply::ack());
        if req.wait {
            let wg = Rc::new(WaitGroup { left: Cell::new(ids.len()), reply });
            for id in ids {
                self.waiters.entry(id).or_default().push(wg.clone());
            }
        }
        cx.notify();
    }

    /// Editor panes `ids` are closing: finish the `--wait` requests that were waiting for them.
    fn release_waiters(&mut self, ids: &[EntityId]) {
        for id in ids {
            for wg in self.waiters.remove(id).unwrap_or_default() {
                wg.left.set(wg.left.get().saturating_sub(1));
                if wg.left.get() == 0 {
                    let _ = wg.reply.try_send(Reply::closed());
                }
            }
        }
    }

    // ---- groups -------------------------------------------------------

    fn toggle_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar = !self.sidebar;
        self.commit_rename();
        self.focus_active(window, cx);
        cx.notify();
    }

    fn new_group(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.commit_rename();
        self.group_seq += 1;
        let pane = Pane::Term(self.new_pane(window, cx, None, None));
        self.groups.push(Group {
            name: format!("Group {}", self.group_seq),
            tabs: vec![TabState {
                title: None,
                root: Node::Leaf(pane.clone()),
                active: pane,
            }],
            active_tab: 0,
        });
        self.cur = self.groups.len() - 1;
        self.focus_active(window, cx);
        cx.notify();
    }

    fn select_group(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if ix < self.groups.len() {
            if self.renaming.as_ref().is_some_and(|(r, _)| *r != ix) {
                self.commit_rename();
            }
            self.cur = ix;
            if self.renaming.is_none() {
                self.focus_active(window, cx);
            }
            cx.notify();
        }
    }

    fn cycle_group(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let n = self.groups.len() as isize;
        let ix = (self.cur as isize + delta).rem_euclid(n) as usize;
        self.commit_rename();
        self.select_group(ix, window, cx);
    }

    /// Delete a group and terminate every PTY in it. The last group cannot be deleted.
    fn delete_group(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.groups.len() <= 1 || ix >= self.groups.len() {
            return;
        }
        let ids: Vec<EntityId> = self.leaves_of(&Closing::Group(ix)).iter().map(Pane::id).collect();
        self.release_waiters(&ids);
        for t in &self.groups[ix].tabs {
            t.root.shutdown(cx);
        }
        self.remove_group_entry(ix, cx);
        self.focus_active(window, cx);
        cx.notify();
    }

    fn start_rename(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if ix >= self.groups.len() {
            return;
        }
        self.cur = ix;
        self.renaming = Some((ix, self.groups[ix].name.clone()));
        // Keystrokes go to the workspace while editing.
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    fn sidebar_px(&self) -> f32 {
        self.sidebar_width.unwrap_or(config::get().ui.sidebar_width)
    }

    fn commit_rename(&mut self) {
        self.rename_marked = None;
        if let Some((ix, text)) = self.renaming.take() {
            let text = text.trim();
            if !text.is_empty() {
                if let Some(g) = self.groups.get_mut(ix) {
                    g.name = text.chars().take(40).collect();
                }
            }
        }
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let ks = &event.keystroke;
        if self.confirm.is_some() {
            return self.on_confirm_key(ks, window, cx);
        }
        if self.prompt.is_some() {
            return self.on_prompt_key(ks, window, cx);
        }
        if self.renaming.is_some() {
            match ks.key.as_str() {
                "enter" => {
                    self.commit_rename();
                    self.focus_active(window, cx);
                }
                "escape" => {
                    self.renaming = None;
                    self.rename_marked = None;
                    self.focus_active(window, cx);
                }
                "backspace" => {
                    if let Some((_, t)) = self.renaming.as_mut() {
                        t.pop();
                    }
                }
                // Printable text arrives via the input handler (IME aware).
                _ => return,
            }
            // Enter/Esc/Backspace while not composing (the IME consumes them otherwise).
            cx.stop_propagation();
            cx.notify();
            return;
        }
        // Cmd+1..9 jump to a tab.
        if ks.modifiers.platform && !ks.modifiers.shift {
            if let Some(n) = ks.key.parse::<usize>().ok().filter(|n| (1..=9).contains(n)) {
                self.select_tab(n - 1, window, cx);
            }
        }
    }

    /// Top row (under the transparent title bar) and the group sidebar.
    fn render_chrome(&self, cx: &mut Context<Self>) -> (impl IntoElement + use<>, Option<AnyElement>) {
        let th = &config::get().theme;
        let dark = luminance(th.background) < 0.5;
        let towards = if dark { 0xffffff } else { 0x000000 };
        let fg = hsla(th.foreground);
        let fg_dim = hsla(mix(th.foreground, th.background, 0.4));
        let btn_bg = hsla(mix(th.background, towards, 0.10));
        let btn_hover = hsla(mix(th.background, towards, 0.17));
        let this = cx.entity();

        // Sidebar toggle: rounded grey button with a "window with sidebar" icon.
        let toggle = this.clone();
        let icon = div()
            .relative()
            .overflow_hidden()
            .w(px(15.))
            .h(px(11.))
            .rounded(px(3.5))
            .border(px(1.3))
            .border_color(fg)
            .child(div().absolute().top_0().left_0().w(px(5.)).h_full().bg(fg));
        let button = div()
            .id("sidebar-toggle")
            .flex_none()
            .w(px(30.))
            .h(px(22.))
            .rounded(px(6.))
            .flex()
            .items_center()
            .justify_center()
            .bg(btn_bg)
            .hover(|h| h.bg(btn_hover))
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                cx.stop_propagation();
                toggle.update(cx, |this, cx| this.toggle_sidebar(window, cx));
            })
            .child(icon);
        let top_row = div()
            .id("titlebar-row")
            .flex_none()
            .w_full()
            .h(px(TITLEBAR_INSET))
            .pl(px(TITLEBAR_LEFT))
            .flex()
            .flex_row()
            .items_center()
            .bg(bg_alpha(th.background))
            .on_mouse_down(MouseButton::Left, |_, window, _| window.start_window_move())
            .child(button);

        if !self.sidebar {
            return (top_row, None);
        }
        let with_alpha = |c: u32| {
            let mut h = hsla(c);
            h.a = config::get().window.opacity;
            h
        };
        let side_bg = with_alpha(mix(th.background, towards, 0.04));
        let edge = hsla(mix(th.background, towards, 0.16));
        let sel_bg = hsla(mix(th.background, towards, 0.14));
        let hover = hsla(mix(th.background, towards, 0.09));
        let can_delete = self.groups.len() > 1;
        let new_g = this.clone();
        let grab = this.clone();
        let items = self.groups.iter().enumerate().map(|(i, g)| {
            let selected = i == self.cur;
            let sel = this.clone();
            let ren = this.clone();
            let del = this.clone();
            let editing = self.renaming.as_ref().filter(|(r, _)| *r == i).map(|(_, t)| t.clone());
            let count: usize = g.tabs.len();
            div()
                .id(ElementId::Integer(2000 + i as u64))
                .group("grp")
                .w_full()
                .h(px(28.))
                .flex_none()
                .px(px(8.))
                .rounded(px(6.))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.))
                .text_size(px(12.))
                .text_color(if selected { fg } else { fg_dim })
                .when(selected, |d| d.bg(sel_bg))
                .when(!selected, |d| d.hover(|h| h.bg(hover)))
                .on_mouse_down(MouseButton::Left, move |e, window, cx| {
                    let double = e.click_count >= 2;
                    sel.update(cx, |this, cx| {
                        if double {
                            this.start_rename(i, window, cx)
                        } else {
                            this.select_group(i, window, cx)
                        }
                    });
                })
                .on_mouse_down(MouseButton::Right, move |_, window, cx| {
                    ren.update(cx, |this, cx| this.start_rename(i, window, cx));
                })
                .child(match editing {
                    Some(t) => div()
                        .flex_1()
                        .min_w(px(0.))
                        .overflow_hidden()
                        .flex()
                        .flex_row()
                        .whitespace_nowrap()
                        .text_color(fg)
                        .child(t)
                        .children(self.rename_marked.as_ref().map(|(m, _)| div().underline().child(m.clone())))
                        .child("▏"),
                    None => div().flex_1().min_w(px(0.)).truncate().child(g.name.clone()),
                })
                .child(div().flex_none().text_size(px(11.)).text_color(fg_dim).child(count.to_string()))
                .when(can_delete, |d| {
                    d.child(
                        div()
                            .id(ElementId::Integer(3000 + i as u64))
                            .flex_none()
                            .size(px(16.))
                            .rounded(px(8.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .invisible()
                            .group_hover("grp", |d| d.visible())
                            .hover(|h| h.bg(sel_bg))
                            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                cx.stop_propagation();
                                del.update(cx, |this, cx| this.request_close(Closing::Group(i), window, cx));
                            })
                            .child("×"),
                    )
                })
        });
        let sidebar = div()
            .id("sidebar")
            .flex_none()
            .relative()
            .w(px(self.sidebar_px()))
            .h_full()
            .flex()
            .flex_col()
            .gap(px(2.))
            .p(px(8.))
            .bg(side_bg)
            .border_r_1()
            .border_color(edge)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .h(px(24.))
                    .px(px(8.))
                    .text_size(px(11.))
                    .text_color(fg_dim)
                    .child("GROUPS")
                    .child(
                        div()
                            .id("new-group")
                            .size(px(20.))
                            .rounded(px(5.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(15.))
                            .text_color(fg)
                            .hover(|h| h.bg(hover))
                            .cursor_pointer()
                            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                new_g.update(cx, |this, cx| this.new_group(window, cx));
                            })
                            .child("+"),
                    ),
            )
            .children(items)
            .child(
                // Drag handle on the right edge.
                div()
                    .id("sidebar-resize")
                    .absolute()
                    .top_0()
                    .right_0()
                    .h_full()
                    .w(px(SIDEBAR_GRAB))
                    .cursor_col_resize()
                    .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                        cx.stop_propagation();
                        grab.update(cx, |this, cx| {
                            this.resizing_sidebar = true;
                            cx.notify();
                        });
                    }),
            )
            .into_any_element();
        (top_row, Some(sidebar))
    }

    fn render_node(&self, node: &Node, active: EntityId, multi: bool) -> AnyElement {
        match node {
            Node::Leaf(pane) => div()
                .size_full()
                .border(px(PANE_BORDER))
                .border_color(if multi && pane.id() == active {
                    hsla(0x3b8eea)
                } else {
                    bg_alpha(config::get().theme.background)
                })
                .child(pane.element())
                .into_any_element(),
            Node::Split {
                axis,
                state,
                children,
                init,
            } => {
                let id = format!("split-{}", state.entity_id().as_u64());
                let group = match axis {
                    Axis::Horizontal => h_resizable(id),
                    Axis::Vertical => v_resizable(id),
                }
                .with_state(state)
                .children(children.iter().enumerate().map(|(i, c)| {
                    let panel = resizable_panel().child(self.render_node(c, active, multi));
                    match init.get(i) {
                        Some(px_size) => panel.size(px(*px_size)),
                        None => panel,
                    }
                }));
                div().size_full().child(group).into_any_element()
            }
        }
    }
}

impl Focusable for Workspace {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for Workspace {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let group = &self.groups[self.cur];
        let tab = &group.tabs[group.active_tab];
        let mut leaves = Vec::new();
        tab.root.leaves(&mut leaves);
        let multi = leaves.len() > 1;
        let pane_ix = leaves
            .iter()
            .position(|p| p.id() == tab.active.id())
            .unwrap_or(0);

        let tab_labels: Vec<String> = group
            .tabs
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let title = t.title.clone().or_else(|| t.active.title(cx));
                let title = title.unwrap_or_else(|| t.active.fallback_title(i + 1));
                let mut label: String = title.chars().take(24).collect();
                // An unsaved editor anywhere in the tab marks the tab (the active one already shows it).
                let mut leaves = Vec::new();
                t.root.leaves(&mut leaves);
                if !label.starts_with('●') && leaves.iter().any(|p| p.is_dirty(cx)) {
                    label = format!("● {label}");
                }
                label
            })
            .collect();

        // Terminal.app-style tab bar: a rounded pill holding the tabs plus a
        // circular "+" button. Only shown with two or more tabs.
        let tab_bar = (group.tabs.len() > 1).then(|| {
            // Derive every tab-bar color from the terminal background so the
            // bar blends with the terminal in both light and dark themes.
            let th = &config::get().theme;
            let dark = luminance(th.background) < 0.5;
            let towards = if dark { 0xffffff } else { 0x000000 };
            let bar_bg = bg_alpha(th.background);
            let pill_bg = hsla(mix(th.background, towards, 0.08));
            let sel_bg = hsla(if dark { mix(th.background, 0xffffff, 0.17) } else { 0xffffff });
            let edge = hsla(mix(th.background, towards, 0.16));
            let hover = hsla(mix(th.background, towards, 0.24));
            let fg = hsla(th.foreground);
            let fg_dim = hsla(mix(th.foreground, th.background, 0.4));
            let this = cx.entity();
            let new_tab = this.clone();
            let r = TAB_PILL_HEIGHT / 2.;
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(TAB_BAR_GAP))
                .w_full()
                .h(px(TAB_BAR_HEIGHT))
                .flex_none()
                .px(px(TAB_BAR_PAD_X))
                .py(px(TAB_BAR_PAD_Y))
                .bg(bar_bg)
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .flex_1()
                        .min_w(px(0.))
                        .h(px(TAB_PILL_HEIGHT))
                        .p(px(TAB_PILL_PAD))
                        .rounded(px(r))
                        .bg(pill_bg)
                        .border_1()
                        .border_color(edge)
                        .children(tab_labels.into_iter().enumerate().map(|(i, label)| {
                            let selected = i == group.active_tab;
                            let select = this.clone();
                            let close = this.clone();
                            let pane_id = group.tabs[i].active.id();
                            div()
                                .id(ElementId::Integer(i as u64))
                                .group("tab")
                                .relative()
                                .flex_1()
                                .min_w(px(0.))
                                .h_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .px(px(TAB_LABEL_PAD_X))
                                .rounded(px(r - TAB_PILL_PAD))
                                .text_size(px(TAB_FONT_SIZE))
                                .when(selected, |d| d.bg(sel_bg).border_1().border_color(edge))
                                .text_color(if selected { fg } else { fg_dim })
                                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                    select.update(cx, |this, cx| this.select_tab(i, window, cx));
                                })
                                .child(div().truncate().child(label))
                                .child(
                                    div()
                                        .id(ElementId::Integer(1000 + i as u64))
                                        .absolute()
                                        .left(px(TAB_CLOSE_LEFT))
                                        .size(px(TAB_CLOSE_SIZE))
                                        .rounded(px(TAB_CLOSE_SIZE / 2.))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_color(fg_dim)
                                        .invisible()
                                        .group_hover("tab", |d| d.visible())
                                        .hover(|h| h.bg(hover))
                                        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                            cx.stop_propagation();
                                            close.update(cx, |this, cx| this.request_close(Closing::Tab(pane_id), window, cx));
                                        })
                                        .child("×"),
                                )
                        })),
                )
                .child(
                    div()
                        .id("new-tab")
                        .flex_none()
                        .size(px(TAB_PILL_HEIGHT))
                        .rounded(px(r))
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(pill_bg)
                        .border_1()
                        .border_color(edge)
                        .text_color(fg)
                        .text_size(px(TAB_PLUS_FONT_SIZE))
                        .hover(|h| h.bg(hover))
                        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                            new_tab.update(cx, |this, cx| this.new_tab(window, cx));
                        })
                        .child("+"),
                )
        });

        let th = &config::get().theme;
        let status = StatusBar::new()
            .h(px(STATUS_BAR_HEIGHT))
            .bg(bg_alpha(th.background))
            // No top border: it painted a second translucent layer (a lighter band).
            .border_t_0()
            .text_color(hsla(mix(th.foreground, th.background, 0.35)))
            .left(format!(
                "{}  ·  Tab {}/{}  ·  Pane {}/{}{}",
                group.name,
                group.active_tab + 1,
                group.tabs.len(),
                pane_ix + 1,
                leaves.len(),
                self.notice.as_ref().map(|(_, n)| format!("  ·  {n}")).unwrap_or_default()
            ))
            .right(match &tab.active {
                Pane::Term(t) => {
                    let (cols, rows) = t.read(cx).size;
                    format!("{cols}×{rows}  ·  {} {}pt", config::get().font.family, config::get().font.size)
                }
                Pane::Edit(e) => e.read(cx).status(),
            });

        let (top_row, sidebar) = self.render_chrome(cx);
        let modal = self.modal_active();
        let modal_el = self.render_modal(cx);

        // Registers the IME input handler while a group name is being edited.
        let renaming = self.renaming.is_some() || self.prompt.is_some();
        let (ime_entity, ime_focus) = (cx.entity(), self.focus_handle.clone());
        let ime_canvas = gpui_kit::canvas(
            |_, _, _| {},
            move |bounds, _, window, cx| {
                if renaming {
                    window.handle_input(&ime_focus, ElementInputHandler::new(bounds, ime_entity), cx);
                }
            },
        )
        .absolute()
        .size_full();

        let bg_img = config::get().window.background_image.as_ref().map(|b| {
            use gpui_kit::{img, ObjectFit, StyledImage as _};
            img(b.path.clone())
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .object_fit(match b.fit {
                    config::ImageFit::Cover => ObjectFit::Cover,
                    config::ImageFit::Contain => ObjectFit::Contain,
                    config::ImageFit::Stretch => ObjectFit::Fill,
                    config::ImageFit::Center => ObjectFit::None,
                })
                .opacity(b.opacity)
        });

        div()
            .id("workspace")
            .key_context("Workspace")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .when(!modal, |d| d
                .on_action(cx.listener(|this, _: &Quit, w, cx| this.request_close(Closing::Quit, w, cx)))
                .on_action(cx.listener(|this, _: &NewEditorTab, w, cx| this.open_editor(OpenTarget::Tab, w, cx)))
                .on_action(cx.listener(|this, _: &SplitEditorRight, w, cx| this.open_editor(OpenTarget::Right, w, cx)))
                .on_action(cx.listener(|this, _: &SplitEditorDown, w, cx| this.open_editor(OpenTarget::Down, w, cx)))
                .on_action(cx.listener(|this, _: &ToggleSidebar, w, cx| this.toggle_sidebar(w, cx)))
                .on_action(cx.listener(|this, _: &NewGroup, w, cx| this.new_group(w, cx)))
                .on_action(cx.listener(|this, _: &NextGroup, w, cx| this.cycle_group(1, w, cx)))
                .on_action(cx.listener(|this, _: &PrevGroup, w, cx| this.cycle_group(-1, w, cx)))
                .on_action(cx.listener(|this, _: &NewTab, w, cx| this.new_tab(w, cx)))
                .on_action(cx.listener(|this, _: &OpenConfig, _, cx| this.open_config(cx)))
                .on_action(cx.listener(|this, _: &ReloadConfig, w, cx| this.reload_config(w, cx)))
                .on_action(cx.listener(|this, _: &ClosePane, w, cx| {
                if let Some(tab) = this.groups[this.cur].tabs.get(this.groups[this.cur].active_tab) {
                    let id = tab.active.id();
                    this.request_close(Closing::Pane(id), w, cx);
                }
            }))
                .on_action(cx.listener(|this, _: &SplitRight, w, cx| {
                this.split(Axis::Horizontal, w, cx)
            }))
                .on_action(cx.listener(|this, _: &SplitDown, w, cx| {
                this.split(Axis::Vertical, w, cx)
            }))
                .on_action(cx.listener(|this, _: &NextTab, w, cx| this.cycle_tab(1, w, cx)))
                .on_action(cx.listener(|this, _: &PrevTab, w, cx| this.cycle_tab(-1, w, cx)))
                .on_action(cx.listener(|this, _: &NextPane, w, cx| this.next_pane(w, cx)))
            )
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                if this.resizing_sidebar {
                    // The sidebar starts at the window's left edge, so x is the width.
                    let w = f32::from(e.position.x)
                        .clamp(config::SIDEBAR_WIDTH_MIN, config::SIDEBAR_WIDTH_MAX);
                    this.sidebar_width = Some(w);
                    cx.notify(); // panes re-fit grid + PTY on the next layout
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _: &MouseUpEvent, _, _| {
                this.resizing_sidebar = false;
            }))
            .on_mouse_up_out(MouseButton::Left, cx.listener(|this, _: &MouseUpEvent, _, _| {
                this.resizing_sidebar = false;
            }))
            .when(self.resizing_sidebar, |d| d.cursor_col_resize())
            .size_full()
            .flex()
            .flex_col()
            .relative()
            .children(bg_img)
            .child(ime_canvas)
            .child(top_row)
            .child(
                div()
                    .flex_1()
                    .min_h(px(0.))
                    .w_full()
                    .flex()
                    .flex_row()
                    .children(sidebar)
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .h_full()
                            .flex()
                            .flex_col()
                            .children(tab_bar)
                            .child(
                                div()
                                    .flex_1()
                                    .min_h(px(0.))
                                    .child(self.render_node(&tab.root, tab.active.id(), multi)),
                            )
                            .child(status),
                    ),
            )
            .children(modal_el)
    }
}

/// IME support for the sidebar's group-name field. The "document" is the marked
/// (composing) text only; committed text is appended to the rename buffer.
impl EntityInputHandler for Workspace {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let (m, _) = self.rename_marked.as_ref()?;
        let u: Vec<u16> = m.encode_utf16().collect();
        let (a, b) = (range.start.min(u.len()), range.end.min(u.len()));
        *adjusted = Some(a..b);
        Some(String::from_utf16_lossy(&u[a..b.max(a)]))
    }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        let range = self.rename_marked.as_ref().map(|(_, r)| r.clone()).unwrap_or(0..0);
        Some(UTF16Selection { range, reversed: false })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.rename_marked.as_ref().map(|(m, _)| 0..m.encode_utf16().count())
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.rename_marked = None;
        cx.notify();
    }

    fn replace_text_in_range(&mut self, _: Option<Range<usize>>, text: &str, _: &mut Window, cx: &mut Context<Self>) {
        self.rename_marked = None;
        if let Some(p) = self.prompt.as_mut() {
            p.input.insert(text);
            p.error = None;
        } else if let Some((_, t)) = self.renaming.as_mut() {
            t.extend(text.chars().filter(|c| !c.is_control()));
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
        self.rename_marked = if new_text.is_empty() {
            None
        } else {
            let len = new_text.encode_utf16().count();
            let sel = new_selected.map(|r| r.start.min(len)..r.end.min(len)).unwrap_or(len..len);
            Some((new_text.to_string(), sel))
        };
        cx.notify();
    }

    /// Approximate caret position (inside the edited sidebar row) for the candidate window.
    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        element_bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        if let Some(p) = &self.prompt {
            let cols: usize = p.input.before().chars().map(crate::terminal::char_cols).sum::<usize>()
                + self.rename_marked.as_ref().map_or(0, |(m, _)| m.chars().map(crate::terminal::char_cols).sum());
            let left = (f32::from(element_bounds.size.width) - PROMPT_WIDTH) / 2.0;
            let x = left + 12.0 + 8.0 + cols as f32 * PROMPT_COL_PX;
            let y = PROMPT_TOP + 12.0 + 14.0 + 6.0;
            return Some(Bounds::new(
                gpui_kit::point(element_bounds.origin.x + px(x), element_bounds.origin.y + px(y)),
                gpui_kit::size(px(PROMPT_COL_PX), px(28.0)),
            ));
        }
        let (ix, text) = self.renaming.as_ref()?;
        let cols: usize = text.chars().map(crate::terminal::char_cols).sum();
        let x = (16.0 + cols as f32 * 7.0).min(self.sidebar_px() - 24.0);
        let y = TITLEBAR_INSET + 8.0 + 24.0 + 2.0 + *ix as f32 * 30.0;
        Some(Bounds::new(
            gpui_kit::point(element_bounds.origin.x + px(x), element_bounds.origin.y + px(y)),
            gpui_kit::size(px(7.0), px(28.0)),
        ))
    }

    fn character_index_for_point(&mut self, _: gpui_kit::Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(0)
    }
}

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
use std::ops::Range;

use crate::config;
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
        NextPane, ToggleSidebar, NewGroup, NextGroup, PrevGroup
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
    cx.on_action(|_: &Quit, cx| cx.quit());
    cx.set_menus(vec![Menu {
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
    }]);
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
    ]);
}

enum Node {
    Leaf(Entity<TerminalPane>),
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
            Node::Leaf(p) => p.entity_id() == id,
            Node::Split { children, .. } => children.iter().any(|c| c.contains(id)),
        }
    }

    fn leaves(&self, out: &mut Vec<Entity<TerminalPane>>) {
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
            p.read(cx).shutdown();
        }
    }

    /// Replace the leaf `id` with a split containing it and `new`.
    fn split(
        &mut self,
        id: EntityId,
        axis: Axis,
        new: &Entity<TerminalPane>,
        state: &Entity<ResizableState>,
    ) -> bool {
        match self {
            Node::Leaf(p) if p.entity_id() == id => {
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
            Node::Leaf(p) => (p.entity_id() != id).then_some(Node::Leaf(p)),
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
    active: Entity<TerminalPane>,
}

/// A set of tabs; only the current group's tabs are shown in the tab bar.
struct Group {
    name: String,
    tabs: Vec<TabState>,
    active_tab: usize,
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
    /// Transient status-bar message (generation, text), e.g. reload result.
    notice: Option<(u64, String)>,
    notice_gen: u64,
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
            notice: None,
            notice_gen: 0,
        };
        match startup {
            Some(s) => this.build_startup(&s, window, cx),
            None => this.new_tab(window, cx),
        }
        this.watch_config(window, cx);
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
                    p.update(cx, |p, cx| p.refresh_metrics(window, cx));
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
        panes: &mut Vec<Entity<TerminalPane>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Node {
        match l {
            Layout::Pane(p) => {
                let pane = self.new_pane(window, cx, p.cwd.clone(), p.command.clone());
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

    fn new_pane(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        cwd: Option<std::path::PathBuf>,
        command: Option<String>,
    ) -> Entity<TerminalPane> {
        let pane = cx.new(|cx| TerminalPane::new(window, cx, cwd, command));
        cx.subscribe_in(&pane, window, Self::on_pane_event).detach();
        pane
    }

    fn on_pane_event(
        &mut self,
        pane: &Entity<TerminalPane>,
        event: &PaneEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            PaneEvent::Exited => self.close_pane(pane.entity_id(), window, cx),
            PaneEvent::Changed => cx.notify(),
            PaneEvent::Focused => {
                if let Some(tab) = self
                    .groups
                    .iter_mut()
                    .flat_map(|g| g.tabs.iter_mut())
                    .find(|t| t.root.contains(pane.entity_id()))
                {
                    tab.active = pane.clone();
                }
                cx.notify();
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
        self.commit_rename();
        let pane = self.new_pane(window, cx, None, None);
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
        let new = self.new_pane(window, cx, None, None);
        let state = cx.new(|_| ResizableState::default());
        let g = self.group_mut();
        let Some(tab) = g.tabs.get_mut(g.active_tab) else {
            return;
        };
        let active = tab.active.entity_id();
        if tab.root.split(active, axis, &new, &state) {
            tab.active = new;
        }
        self.focus_active(window, cx);
        cx.notify();
    }

    fn close_pane(&mut self, id: EntityId, window: &mut Window, cx: &mut Context<Self>) {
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
                let active = if tab.active.entity_id() == id {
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
            .position(|p| p.entity_id() == tab.active.entity_id())
            .unwrap_or(0);
        tab.active = leaves[(ix + 1) % leaves.len()].clone();
        self.focus_active(window, cx);
        cx.notify();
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
        let pane = self.new_pane(window, cx, None, None);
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
                                del.update(cx, |this, cx| this.delete_group(i, window, cx));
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
                .border_color(if multi && pane.entity_id() == active {
                    hsla(0x3b8eea)
                } else {
                    bg_alpha(config::get().theme.background)
                })
                .child(pane.clone())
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
            .position(|p| p.entity_id() == tab.active.entity_id())
            .unwrap_or(0);
        let (cols, rows) = tab.active.read(cx).size;

        let tab_labels: Vec<String> = group
            .tabs
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let title = t.title.clone().or_else(|| t.active.read(cx).title.clone());
                let title = title.unwrap_or_else(|| format!("Terminal {}", i + 1));
                title.chars().take(24).collect()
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
                            let pane_id = group.tabs[i].active.entity_id();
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
                                            close.update(cx, |this, cx| this.close_tab(pane_id, window, cx));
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
            .right(format!("{cols}×{rows}  ·  {} {}pt", config::get().font.family, config::get().font.size));

        let (top_row, sidebar) = self.render_chrome(cx);

        // Registers the IME input handler while a group name is being edited.
        let renaming = self.renaming.is_some();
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
            .on_action(cx.listener(|this, _: &NewTab, w, cx| this.new_tab(w, cx)))
            .on_action(cx.listener(|this, _: &OpenConfig, _, cx| this.open_config(cx)))
            .on_action(cx.listener(|this, _: &ReloadConfig, w, cx| this.reload_config(w, cx)))
            .on_action(cx.listener(|this, _: &ClosePane, w, cx| {
                if let Some(tab) = this.groups[this.cur].tabs.get(this.groups[this.cur].active_tab) {
                    let id = tab.active.entity_id();
                    this.close_pane(id, w, cx);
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
            .on_action(cx.listener(|this, _: &ToggleSidebar, w, cx| this.toggle_sidebar(w, cx)))
            .on_action(cx.listener(|this, _: &NewGroup, w, cx| this.new_group(w, cx)))
            .on_action(cx.listener(|this, _: &NextGroup, w, cx| this.cycle_group(1, w, cx)))
            .on_action(cx.listener(|this, _: &PrevGroup, w, cx| this.cycle_group(-1, w, cx)))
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
                                    .child(self.render_node(&tab.root, tab.active.entity_id(), multi)),
                            )
                            .child(status),
                    ),
            )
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
        if let Some((_, t)) = self.renaming.as_mut() {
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

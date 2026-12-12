//! Session restore: the layout of the workspace saved to
//! `~/.config/minimal-terminal/state/session.json` and read back at launch.
//!
//! Pure data + file handling (no gpui): `workspace.rs` converts between this and its
//! live tree. Only references are stored (terminal working directories, paths of
//! editor files, cursor/scroll positions); unsaved text never is.

use std::{
    io::Write,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

/// Bump when the format changes incompatibly; other versions are not restored.
/// Optional fields (`sidebar`, `filetree_expanded`, `sidebar_open`, `sidebar_width`,
/// `window`) were added without a bump: files without them still load (defaults) and
/// older builds ignore them.
pub const VERSION: u32 = 1;

const MAX_DEPTH: usize = 32;
const MAX_LEAVES_PER_TAB: usize = 64;
const MAX_PANE_NAME: usize = 40;
const MIN_FRACTION: f32 = 0.05;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Session {
    pub version: u32,
    #[serde(default)]
    pub active_group: usize,
    /// What the sidebar shows.
    #[serde(default)]
    pub sidebar: SidebarMode,
    /// Sidebar open? (absent in older files = closed)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sidebar_open: Option<bool>,
    /// Sidebar width set by dragging, px; wins over `ui.sidebar_width` when present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sidebar_width: Option<f32>,
    /// Window size / position / maximized state (only with `session.restore_window`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<WindowState>,
    /// Expanded directories of the file tree (absolute paths).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub filetree_expanded: Vec<PathBuf>,
    /// Sidebar fold state of the title bar's Bot button (all bot groups share it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bot_side: Option<SideState>,
    /// Repository (`owner/name`) selected on the GitHub Issue screens (absent = the first candidate).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub github_repo: Option<String>,
    /// Repositories (`owner/name`) added on the Issue screen, in the order they were added.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub github_repos: Vec<String>,
    pub groups: Vec<Group>,
}

fn yes() -> bool {
    true
}

/// Which sidebar items are unfolded, kept per group tab (and once for the Bot button), so switching
/// tabs brings back that tab's own layout of the sidebar. Only fold state: visibility and width are global.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SideState {
    /// BOTS section unfolded.
    #[serde(default = "yes")]
    pub bots_open: bool,
    /// FILE TREE section unfolded.
    #[serde(default = "yes")]
    pub tree_open: bool,
    /// Teams folded in the BOTS section.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub teams_folded: Vec<String>,
    /// Bots whose session list is unfolded.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bot_sessions_open: Vec<String>,
    /// Expanded directories of the file tree (absolute paths).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tree_expanded: Vec<PathBuf>,
}

impl Default for SideState {
    /// What a tab never visited starts with.
    fn default() -> Self {
        SideState { bots_open: true, tree_open: true, teams_folded: Vec::new(), bot_sessions_open: Vec::new(), tree_expanded: Vec::new() }
    }
}

const MAX_SIDE_NAMES: usize = 200;

impl SideState {
    fn sanitize(&mut self) {
        self.teams_folded.truncate(MAX_SIDE_NAMES);
        self.bot_sessions_open.truncate(MAX_SIDE_NAMES);
        self.tree_expanded.retain(|p| p.is_absolute());
        self.tree_expanded.truncate(crate::ui::filetree::MAX_PERSISTED_EXPANDED);
    }
}

/// Window geometry in logical pixels (global screen coordinates, as gpui reports them).
/// For a maximized / fullscreen window the size and position are those to go back to.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct WindowState {
    pub width: f32,
    pub height: f32,
    /// Both or neither (an unusable coordinate drops the position, not the size).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y: Option<f32>,
    #[serde(default)]
    pub mode: WindowMode,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WindowMode {
    #[default]
    Windowed,
    Maximized,
    Fullscreen,
}

pub const WINDOW_MIN_W: f32 = 200.0;
pub const WINDOW_MIN_H: f32 = 120.0;
pub const WINDOW_MAX: f32 = 16384.0;
/// Coordinates beyond this are garbage (no real screen layout reaches them).
pub const COORD_LIMIT: f32 = 100_000.0;

impl WindowState {
    /// Repair what a hand-edited / corrupt file may contain. `None` = no usable size.
    fn sanitized(mut self) -> Option<WindowState> {
        if !self.width.is_finite() || !self.height.is_finite() || self.width <= 0.0 || self.height <= 0.0 {
            return None;
        }
        self.width = self.width.clamp(WINDOW_MIN_W, WINDOW_MAX);
        self.height = self.height.clamp(WINDOW_MIN_H, WINDOW_MAX);
        match (self.x, self.y) {
            (Some(x), Some(y)) if x.is_finite() && y.is_finite() && x.abs() <= COORD_LIMIT && y.abs() <= COORD_LIMIT => {}
            _ => (self.x, self.y) = (None, None),
        }
        Some(self)
    }
}

/// A display's usable area (x, y, w, h) in the same coordinates as [`WindowState`].
pub type Rect = (f32, f32, f32, f32);

/// Where the window actually opens.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    pub width: f32,
    pub height: f32,
    /// `None` = no usable saved position: let the system center it on the main display.
    pub origin: Option<(f32, f32)>,
}

/// Fit a saved window into the current screens. `displays[0]` is the main one; with none
/// the size is kept (clamped) and the position dropped. A saved position that does not
/// show enough of the window on any screen (a monitor was unplugged...) is dropped;
/// otherwise the window is moved/shrunk so that it lies fully on the screen it overlaps most.
pub fn fit_window(w: &WindowState, displays: &[Rect]) -> Placement {
    let displays: Vec<Rect> = displays.iter().copied().filter(|d| d.2 > 0.0 && d.3 > 0.0 && d.0.is_finite() && d.1.is_finite()).collect();
    let (mut width, mut height) = (w.width, w.height);
    let Some(main) = displays.first().copied() else {
        return Placement { width, height, origin: None };
    };
    let overlap = |d: &Rect, x: f32, y: f32| -> f32 {
        let ow = (x + width).min(d.0 + d.2) - x.max(d.0);
        let oh = (y + height).min(d.1 + d.3) - y.max(d.1);
        if ow > 0.0 && oh > 0.0 { ow * oh } else { 0.0 }
    };
    let saved = w.x.zip(w.y);
    let screen = match saved {
        Some((x, y)) => displays
            .iter()
            .map(|d| (d, overlap(d, x, y)))
            .filter(|(_, a)| *a > 0.0)
            .max_by(|a, b| a.1.total_cmp(&b.1))
            // enough must be visible to grab and move the window (a title bar's worth)
            .filter(|(d, _)| {
                let vis_w = ((x + width).min(d.0 + d.2) - x.max(d.0)).max(0.0);
                let vis_h = ((y + height).min(d.1 + d.3) - y.max(d.1)).max(0.0);
                vis_w >= width.min(100.0) && vis_h >= height.min(60.0)
            })
            .map(|(d, _)| *d),
        None => None,
    };
    let target = screen.unwrap_or(main);
    width = width.min(target.2);
    height = height.min(target.3);
    let origin = match (screen, saved) {
        (Some(d), Some((x, y))) => Some((x.clamp(d.0, d.0 + d.2 - width), y.clamp(d.1, d.1 + d.3 - height))),
        _ => None,
    };
    Placement { width, height, origin }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SidebarMode {
    #[default]
    Groups,
    Files,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Group {
    pub name: String,
    #[serde(default)]
    pub active_tab: usize,
    pub tabs: Vec<Tab>,
    /// Sidebar fold state last used with this group (absent = never set: defaults).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub side: Option<SideState>,
}

/// What a tab's name shows (right-click on the tab rotates `Custom` -> `Program` -> `Dir`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TabNameMode {
    /// The typed name (`Tab::title`; "新しいタブ" while empty).
    Custom,
    /// The program running in the foreground (e.g. `claude code`).
    Program,
    /// The shell's current directory, shortened to fit the tab.
    Dir,
}

impl TabNameMode {
    pub fn next(self) -> Self {
        match self {
            Self::Custom => Self::Program,
            Self::Program => Self::Dir,
            Self::Dir => Self::Custom,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Tab {
    /// The typed name (`Custom` mode) or a fixed title from `startup`; a shell's own title is not stored.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Name mode; absent = the original behaviour (the typed title if any, else the shell's own title).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name_mode: Option<TabNameMode>,
    /// Index (leaf order) of the focused pane.
    #[serde(default)]
    pub active_pane: usize,
    pub layout: Node,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Dir {
    /// Panes side by side.
    Right,
    /// Panes stacked.
    Down,
}

/// Where the cursor and the scroll position of an editor pane were (0-based).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditorView {
    pub line: usize,
    pub col: usize,
    pub top: usize,
    pub left: usize,
}

/// One file tab of an editor pane.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EditorTab {
    pub path: PathBuf,
    #[serde(default)]
    pub view: EditorView,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Node {
    Terminal {
        /// Last working directory of the shell; absent when it could not be determined.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cwd: Option<PathBuf>,
        /// Claude Code session that was running in the pane (resumed at restore).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        claude_session: Option<String>,
    },
    Editor {
        /// The active file (the one shown); kept as before so older readers and checks still work.
        path: PathBuf,
        #[serde(default)]
        view: EditorView,
        /// All file tabs in order, the active one included (absent = a single file, as in older session files).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        tabs: Vec<EditorTab>,
    },
    Split {
        dir: Dir,
        /// Share of each child (sums to 1).
        ratios: Vec<f32>,
        children: Vec<Node>,
    },
}

impl Node {
    /// An editor pane as stored: a buffer without a path (untitled) is not restorable
    /// and becomes a plain terminal in its place.
    pub fn editor(path: Option<&Path>, view: EditorView) -> Node {
        match path {
            Some(p) => Node::Editor { path: p.to_path_buf(), view, tabs: Vec::new() },
            None => Node::Terminal { cwd: None, claude_session: None },
        }
    }

    /// An editor pane with file tabs: `files` are the tabs that have a path, in order (untitled ones are not
    /// restorable and are left out); `active` indexes `files` (out of range = the first). One file is stored
    /// like a plain editor, none becomes a terminal.
    pub fn editor_tabs(files: Vec<EditorTab>, active: usize) -> Node {
        let a = if active < files.len() { active } else { 0 };
        let Some(cur) = files.get(a).cloned() else { return Node::Terminal { cwd: None, claude_session: None } };
        Node::Editor { path: cur.path, view: cur.view, tabs: if files.len() > 1 { files } else { Vec::new() } }
    }

    /// Drop the file tabs of an editor node for which `gone(path)` holds (a missing / too-large file). If the active
    /// file goes, the first remaining tab becomes the active one. Returns the dropped paths, and whether any
    /// file is left. A node without `tabs` is the single file `path`.
    fn prune_files(path: &mut PathBuf, view: &mut EditorView, tabs: &mut Vec<EditorTab>, gone: &dyn Fn(&Path) -> bool) -> (Vec<PathBuf>, bool) {
        if tabs.is_empty() {
            return if gone(path) { (vec![std::mem::take(path)], false) } else { (Vec::new(), true) };
        }
        let active = tabs.iter().position(|t| t.path == *path).unwrap_or(0);
        let mut dropped = Vec::new();
        let mut kept = Vec::new();
        let mut new_active = None;
        for (i, t) in std::mem::take(tabs).into_iter().enumerate() {
            if gone(&t.path) {
                dropped.push(t.path);
            } else {
                if i == active {
                    new_active = Some(kept.len());
                }
                kept.push(t);
            }
        }
        let Some(first) = kept.first().cloned() else { return (dropped, false) };
        let cur = kept.get(new_active.unwrap_or(0)).cloned().unwrap_or(first);
        *path = cur.path;
        *view = cur.view;
        *tabs = if kept.len() > 1 { kept } else { Vec::new() };
        (dropped, true)
    }

    pub fn leaves(&self) -> Vec<&Node> {
        match self {
            Node::Split { children, .. } => children.iter().flat_map(Node::leaves).collect(),
            leaf => vec![leaf],
        }
    }

    /// Compact structure string, e.g. `R(T,D(E,T))`, for comparing layouts.
    #[cfg(test)]
    pub fn shape(&self) -> String {
        match self {
            Node::Terminal { .. } => "T".into(),
            Node::Editor { .. } => "E".into(),
            Node::Split { dir, children, .. } => {
                let c: Vec<String> = children.iter().map(Node::shape).collect();
                format!("{}({})", if *dir == Dir::Right { "R" } else { "D" }, c.join(","))
            }
        }
    }

    /// Terminals whose directory is gone lose the cwd (the default applies); editors
    /// whose file is gone become terminals (in the file's directory, if that exists).
    /// Returns the paths of the missing files.
    pub fn replace_missing(&mut self, is_file: &dyn Fn(&Path) -> bool, is_dir: &dyn Fn(&Path) -> bool) -> Vec<PathBuf> {
        let mut missing = Vec::new();
        match self {
            Node::Terminal { cwd, claude_session } => {
                if cwd.as_deref().is_some_and(|c| !is_dir(c)) {
                    *cwd = None;
                    // the session lives under its project directory: it cannot be resumed from elsewhere
                    *claude_session = None;
                }
            }
            Node::Editor { path, view, tabs } => {
                let dir = path.parent().filter(|d| is_dir(d)).map(Path::to_path_buf);
                let (dropped, any) = Node::prune_files(path, view, tabs, &|p| !is_file(p));
                missing.extend(dropped);
                if !any {
                    *self = Node::Terminal { cwd: dir, claude_session: None };
                }
            }
            Node::Split { children, .. } => {
                for c in children {
                    missing.extend(c.replace_missing(is_file, is_dir));
                }
            }
        }
        missing
    }

    /// Editors whose file is `too_large` (`editor.large_file_warn_bytes`) become terminals
    /// in the file's directory (restoring must not stop at a dialog). Returns those paths.
    pub fn replace_large(&mut self, too_large: &dyn Fn(&Path) -> bool, is_dir: &dyn Fn(&Path) -> bool) -> Vec<PathBuf> {
        let mut skipped = Vec::new();
        match self {
            Node::Terminal { .. } => {}
            Node::Editor { path, view, tabs } => {
                let dir = path.parent().filter(|d| is_dir(d)).map(Path::to_path_buf);
                let (dropped, any) = Node::prune_files(path, view, tabs, too_large);
                skipped.extend(dropped);
                if !any {
                    *self = Node::Terminal { cwd: dir, claude_session: None };
                }
            }
            Node::Split { children, .. } => {
                for c in children {
                    skipped.extend(c.replace_large(too_large, is_dir));
                }
            }
        }
        skipped
    }

    fn normalize(&mut self, depth: usize) -> Result<(), String> {
        if depth > MAX_DEPTH {
            return Err("layout is nested too deeply".into());
        }
        if let Node::Split { children, ratios, .. } = self {
            if children.is_empty() {
                return Err("a split has no panes".into());
            }
            for c in children.iter_mut() {
                c.normalize(depth + 1)?;
            }
            if children.len() == 1 {
                *self = children.pop().unwrap();
            } else {
                *ratios = normalize_ratios(ratios, children.len());
            }
        }
        Ok(())
    }
}

/// `n` fractions summing to 1: the given ones (each at least `MIN_FRACTION`) when they
/// are usable, else equal shares. Rounded so that tiny layout jitter does not read as a change.
pub fn normalize_ratios(r: &[f32], n: usize) -> Vec<f32> {
    let equal = vec![1.0 / n.max(1) as f32; n];
    if r.len() != n || r.iter().any(|x| !x.is_finite() || *x <= 0.0) {
        return equal;
    }
    let r: Vec<f32> = r.iter().map(|x| x.max(MIN_FRACTION)).collect();
    let sum: f32 = r.iter().sum();
    r.iter().map(|x| (x / sum * 1000.0).round() / 1000.0).collect()
}

impl Session {
    /// Check and repair what a hand-edited or older file may get wrong: indices are
    /// clamped, ratios normalized, names trimmed, one-child splits collapsed.
    /// Err = not usable (the caller starts normally).
    pub fn sanitize(&mut self) -> Result<(), String> {
        self.groups.retain(|g| !g.tabs.is_empty());
        if self.groups.is_empty() {
            return Err("no groups".into());
        }
        for (gi, g) in self.groups.iter_mut().enumerate() {
            let name: String = g.name.trim().chars().take(MAX_PANE_NAME).collect();
            g.name = if name.is_empty() { format!("Group {}", gi + 1) } else { name };
            g.active_tab = g.active_tab.min(g.tabs.len() - 1);
            if let Some(side) = &mut g.side {
                side.sanitize();
            }
            for t in &mut g.tabs {
                t.layout.normalize(0)?;
                let n = t.layout.leaves().len();
                if n > MAX_LEAVES_PER_TAB {
                    return Err(format!("a tab has {n} panes (max {MAX_LEAVES_PER_TAB})"));
                }
                t.active_pane = t.active_pane.min(n - 1);
                t.title = t.title.take().map(|s| s.trim().chars().take(MAX_PANE_NAME).collect::<String>()).filter(|s| !s.is_empty());
            }
        }
        self.active_group = self.active_group.min(self.groups.len() - 1);
        self.window = self.window.and_then(WindowState::sanitized);
        self.sidebar_width = self
            .sidebar_width
            .filter(|w| w.is_finite())
            .map(|w| w.clamp(crate::settings::config::SIDEBAR_WIDTH_MIN, crate::settings::config::SIDEBAR_WIDTH_MAX));
        if let Some(side) = &mut self.bot_side {
            side.sanitize();
        }
        self.filetree_expanded.retain(|p| p.is_absolute());
        self.filetree_expanded.truncate(crate::ui::filetree::MAX_PERSISTED_EXPANDED);
        // Only a well-formed `owner/name` is kept; anything else means "first candidate".
        self.github_repo = self.github_repo.take().and_then(|s| crate::github::gh_issues::RepoId::parse(&s)).map(|r| r.to_string());
        let added: Vec<crate::github::gh_issues::RepoId> = self.github_repos.iter().filter_map(|s| crate::github::gh_issues::RepoId::parse(s)).collect();
        self.github_repos = crate::github::gh_repos::merge_candidates(&added, &[]).into_iter().take(crate::settings::config::GITHUB_REPOS_MAX).map(|r| r.to_string()).collect();
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Files
// ---------------------------------------------------------------------------

/// `~/.config/minimal-terminal/state` -- always the default location, whatever
/// `--config` / `MINIMAL_TERMINAL_CONFIG` say.
pub fn state_dir() -> Option<PathBuf> {
    crate::settings::config::home().map(|h| h.join(".config/minimal-terminal/state"))
}

pub fn session_path() -> Option<PathBuf> {
    state_dir().map(|d| d.join("session.json"))
}

/// Session restore is on: `session.restore` and no explicit `startup:` layout (which wins).
/// The embedded default layout does not count: it only fills in when nothing is saved.
/// While off, the file is neither read nor written.
pub fn enabled() -> bool {
    enabled_for(&crate::settings::config::get())
}

fn enabled_for(c: &crate::settings::config::Config) -> bool {
    c.session.restore && (c.startup.is_none() || c.startup_is_default)
}

/// Working directory a terminal starts in: the saved one, else `terminal.working_directory`
/// (None = the shell's own default). `terminal.rs` uses this for every new pane.
pub fn effective_cwd(saved: Option<&Path>, default: Option<&Path>) -> Option<PathBuf> {
    saved.or(default).map(Path::to_path_buf)
}

/// Directory a new tab (cmd-t) starts in per `terminal.new_tab_cwd`: `inherit` uses the active
/// pane's directory when it is known and still exists; otherwise None (= `terminal.working_directory`).
/// A Claude Code session running in the active pane (its launch directory, when that still exists)
/// wins over the mode, `fixed` included.
pub fn new_tab_cwd(mode: crate::settings::config::NewTabCwd, pane_cwd: Option<PathBuf>, claude_cwd: Option<PathBuf>) -> Option<PathBuf> {
    if let Some(c) = claude_cwd.filter(|p| p.is_dir()) {
        return Some(c);
    }
    match mode {
        crate::settings::config::NewTabCwd::Inherit => pane_cwd.filter(|p| p.is_dir()),
        crate::settings::config::NewTabCwd::Fixed => None,
    }
}

/// Set once the window was opened from the saved state (so the workspace sizes its
/// initial panes from the real window, not from `window.columns/rows`).
pub static WINDOW_RESTORED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The saved window state to open with: `session.restore` + `session.restore_window`,
/// no `startup:` layout (it wins over everything saved), and a usable session file.
/// Read errors are not reported here (the workspace warns when it reads the file).
pub fn saved_window() -> Option<WindowState> {
    let c = crate::settings::config::get();
    if !enabled() || !c.session.restore_window {
        return None;
    }
    read(&session_path()?).ok().flatten().and_then(|s| s.window)
}

/// Write `s` to `path` atomically (temporary file in the same directory, then rename),
/// readable by the owner only.
pub fn write_atomic(path: &Path, s: &Session) -> std::io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    let dir = path.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir)?;
    let json = serde_json::to_vec_pretty(s).map_err(std::io::Error::other)?;
    let tmp = dir.join(format!(
        ".{}.{}.tmp",
        path.file_name().and_then(|n| n.to_str()).unwrap_or("session"),
        std::process::id()
    ));
    let _ = std::fs::remove_file(&tmp);
    let res = (|| {
        let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&tmp)?;
        f.write_all(&json)?;
        f.write_all(b"\n")?;
        f.sync_all()?;
        std::fs::rename(&tmp, path)
    })();
    if res.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    res
}

/// Read and validate the session file. `Ok(None)` = there is none; `Err` = unreadable,
/// corrupt, or another format version (the caller warns and starts normally).
pub fn read(path: &Path) -> Result<Option<Session>, String> {
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("cannot read {}: {e}", path.display())),
    };
    parse(&bytes).map(Some).map_err(|e| format!("{}: {e}", path.display()))
}

pub fn parse(bytes: &[u8]) -> Result<Session, String> {
    let v: serde_json::Value = serde_json::from_slice(bytes).map_err(|e| format!("not valid JSON ({e})"))?;
    match v.get("version").and_then(|x| x.as_u64()) {
        Some(n) if n == VERSION as u64 => {}
        Some(n) => return Err(format!("unsupported session version {n} (this build reads version {VERSION})")),
        None => return Err("missing `version`".into()),
    }
    let mut s: Session = serde_json::from_value(v).map_err(|e| format!("unexpected structure ({e})"))?;
    s.sanitize()?;
    Ok(s)
}

#[cfg(test)]
mod tests {
    #[test]
    fn default_startup_does_not_disable_restore_but_explicit_does() {
        use crate::settings::config::Config;
        let mut c = Config::default();
        assert!(c.startup.is_some() && c.startup_is_default);
        assert!(enabled_for(&c)); // embedded default layout: restore stays on
        c.session.restore = false;
        assert!(!enabled_for(&c));
        c.session.restore = true;
        c.startup_is_default = false; // user-written startup wins
        assert!(!enabled_for(&c));
        c.startup = None;
        assert!(enabled_for(&c));
    }

    use super::*;

    fn tmpdir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("mt-session-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn new_tab_cwd_inherits_only_an_existing_pane_dir() {
        use crate::settings::config::NewTabCwd::{Fixed, Inherit};
        let tmp = Some(PathBuf::from("/tmp"));
        assert_eq!(new_tab_cwd(Inherit, tmp.clone(), None), tmp);
        assert_eq!(new_tab_cwd(Fixed, tmp.clone(), None), None);
        assert_eq!(new_tab_cwd(Inherit, None, None), None);
        assert_eq!(new_tab_cwd(Inherit, Some(PathBuf::from("/no/such/dir/xyz")), None), None);
        // Claude Code's launch directory wins, `fixed` too; a missing one falls back to the mode.
        let claude = Some(std::env::temp_dir().join("."));
        let other = Some(PathBuf::from("/"));
        assert_eq!(new_tab_cwd(Fixed, None, claude.clone()), claude);
        assert_eq!(new_tab_cwd(Inherit, other, claude.clone()), claude);
        assert_eq!(new_tab_cwd(Inherit, tmp, Some(PathBuf::from("/no/such/dir/xyz"))), Some(PathBuf::from("/tmp")));
        assert_eq!(new_tab_cwd(Fixed, None, Some(PathBuf::from("/no/such/dir/xyz"))), None);
    }

    fn term(cwd: &str) -> Node {
        Node::Terminal { cwd: Some(PathBuf::from(cwd)), claude_session: None }
    }

    fn sample() -> Session {
        Session {
            version: VERSION,
            active_group: 1,
            sidebar: SidebarMode::Files,
            sidebar_open: Some(true),
            sidebar_width: Some(260.0),
            window: Some(WindowState { width: 1000.0, height: 700.0, x: Some(120.0), y: Some(80.0), mode: WindowMode::Maximized }),
            filetree_expanded: vec!["/tmp".into(), "/tmp/a".into()],
            bot_side: Some(SideState { bots_open: false, ..Default::default() }),
            github_repo: Some("octo/hello".into()),
            github_repos: vec!["octo/hello".into(), "acme/tools.rs".into()],
            groups: vec![
                Group {
                    name: "Dev".into(),
                    active_tab: 1,
                    side: Some(SideState { tree_open: false, teams_folded: vec!["t".into()], bot_sessions_open: vec!["b".into()], tree_expanded: vec!["/tmp/x".into()], ..Default::default() }),
                    tabs: vec![
                        Tab { title: None, name_mode: None, active_pane: 0, layout: term("/tmp") },
                        Tab {
                            title: Some("work".into()),
                            name_mode: Some(TabNameMode::Dir),
                            active_pane: 2,
                            layout: Node::Split {
                                dir: Dir::Right,
                                ratios: vec![0.3, 0.7],
                                children: vec![
                                    Node::Editor {
                                        path: "/tmp/a.rs".into(),
                                        view: EditorView { line: 10, col: 3, top: 4, left: 0 },
                                        tabs: Vec::new(),
                                    },
                                    Node::Split {
                                        dir: Dir::Down,
                                        ratios: vec![0.5, 0.5],
                                        children: vec![term("/tmp"), Node::Terminal { cwd: None, claude_session: None }],
                                    },
                                ],
                            },
                        },
                    ],
                },
                Group { name: "Other".into(), active_tab: 0, side: None, tabs: vec![Tab { title: None, name_mode: None, active_pane: 0, layout: term("/") }] },
            ],
        }
    }

    #[test]
    fn json_roundtrip_keeps_everything() {
        let s = sample();
        let json = serde_json::to_string(&s).unwrap();
        assert!(json.contains("\"version\":1") && json.contains("\"kind\":\"split\"") && json.contains("\"dir\":\"right\""));
        // a terminal without a known cwd has no cwd key at all
        assert!(!json.contains("\"cwd\":null"));
        let back: Session = serde_json::from_str(&json).unwrap();
        assert_eq!(back, s);
        // and through the validating reader
        assert_eq!(parse(json.as_bytes()).unwrap(), s);
    }

    #[test]
    fn restored_layout_has_the_same_shape_and_leaf_order() {
        let s = sample();
        let mut back = parse(serde_json::to_string(&s).unwrap().as_bytes()).unwrap();
        let before: Vec<String> = s.groups.iter().flat_map(|g| g.tabs.iter().map(|t| t.layout.shape())).collect();
        let after: Vec<String> = back.groups.iter().flat_map(|g| g.tabs.iter().map(|t| t.layout.shape())).collect();
        assert_eq!(before, vec!["T", "R(E,D(T,T))", "T"]);
        assert_eq!(before, after);
        // with every file/dir present nothing is replaced
        let miss = back.groups[0].tabs[1].layout.replace_missing(&|_| true, &|_| true);
        assert!(miss.is_empty());
        assert_eq!(back, s);
        // selection state survives
        assert_eq!((back.active_group, back.groups[0].active_tab, back.groups[0].tabs[1].active_pane), (1, 1, 2));
        assert_eq!(back.groups[0].tabs[1].title.as_deref(), Some("work"));
        assert_eq!(back.groups[0].tabs[1].name_mode, Some(TabNameMode::Dir));
        assert_eq!(back.groups[0].tabs[0].name_mode, None);
    }

    #[test]
    fn missing_files_become_terminals_and_missing_dirs_lose_the_cwd() {
        let mut n = sample().groups[0].tabs[1].layout.clone();
        let is_file = |_: &Path| false;
        let is_dir = |p: &Path| p == Path::new("/tmp");
        let missing = n.replace_missing(&is_file, &is_dir);
        assert_eq!(missing, vec![PathBuf::from("/tmp/a.rs")]);
        assert_eq!(n.shape(), "R(T,D(T,T))", "layout kept, editor swapped for a terminal");
        assert_eq!(n.leaves()[0], &term("/tmp"), "opens in the file's directory when it exists");
        let mut t = term("/gone/dir");
        t.replace_missing(&|_| true, &|_| false);
        assert_eq!(t, Node::Terminal { cwd: None, claude_session: None });
        // file and directory both gone
        let mut e = Node::editor(Some(Path::new("/gone/f.txt")), EditorView::default());
        assert_eq!(e.replace_missing(&|_| false, &|_| false).len(), 1);
        assert_eq!(e, Node::Terminal { cwd: None, claude_session: None });
    }

    #[test]
    fn large_files_become_terminals_on_restore() {
        let mut n = sample().groups[0].tabs[1].layout.clone();
        let is_dir = |p: &Path| p == Path::new("/tmp");
        // nothing too large: untouched
        assert!(n.replace_large(&|_| false, &is_dir).is_empty());
        assert_eq!(n.shape(), "R(E,D(T,T))");
        let skipped = n.replace_large(&|p| p == Path::new("/tmp/a.rs"), &is_dir);
        assert_eq!(skipped, vec![PathBuf::from("/tmp/a.rs")]);
        assert_eq!(n.shape(), "R(T,D(T,T))", "layout kept, editor swapped for a terminal");
        assert_eq!(n.leaves()[0], &term("/tmp"));
        // the directory is gone as well: a plain terminal
        let mut e = Node::editor(Some(Path::new("/gone/big.log")), EditorView::default());
        assert_eq!(e.replace_large(&|_| true, &|_| false).len(), 1);
        assert_eq!(e, Node::Terminal { cwd: None, claude_session: None });
    }

    fn tab(p: &str, line: usize) -> EditorTab {
        EditorTab { path: p.into(), view: EditorView { line, ..Default::default() } }
    }

    #[test]
    fn editor_file_tabs_round_trip_and_old_files_still_read() {
        let n = Node::editor_tabs(vec![tab("/a", 1), tab("/b", 2), tab("/c", 3)], 1);
        let Node::Editor { path, view, tabs } = &n else { panic!("{n:?}") };
        assert_eq!((path.as_path(), view.line, tabs.len()), (Path::new("/b"), 2, 3), "path/view mirror the active tab");
        let json = serde_json::to_string(&n).unwrap();
        assert_eq!(serde_json::from_str::<Node>(&json).unwrap(), n);
        // one file: stored exactly like a plain editor (no `tabs` key); none: a terminal
        let one = serde_json::to_string(&Node::editor_tabs(vec![tab("/a", 1)], 0)).unwrap();
        assert!(!one.contains("tabs"), "{one}");
        assert!(matches!(Node::editor_tabs(vec![], 0), Node::Terminal { .. }));
        // a session file written before file tabs
        let old: Node = serde_json::from_str(r#"{"kind":"editor","path":"/x","view":{"line":4,"col":0,"top":0,"left":0}}"#).unwrap();
        assert_eq!(old, Node::Editor { path: "/x".into(), view: EditorView { line: 4, ..Default::default() }, tabs: vec![] });
        // out of range active = the first
        let Node::Editor { path, .. } = Node::editor_tabs(vec![tab("/a", 1), tab("/b", 2)], 9) else { panic!() };
        assert_eq!(path, Path::new("/a"));
    }

    #[test]
    fn missing_files_drop_out_of_the_tabs_and_the_active_one_moves() {
        let is_file = |p: &Path| p != Path::new("/gone");
        let is_dir = |_: &Path| true;
        // the active tab's file is gone: the first remaining tab takes over
        let mut n = Node::editor_tabs(vec![tab("/a", 1), tab("/gone", 2), tab("/c", 3)], 1);
        assert_eq!(n.replace_missing(&is_file, &is_dir), vec![PathBuf::from("/gone")]);
        let Node::Editor { path, view, tabs } = &n else { panic!("{n:?}") };
        assert_eq!((path.as_path(), view.line, tabs.len()), (Path::new("/a"), 1, 2));
        // an inactive tab goes: the active one stays
        let mut n = Node::editor_tabs(vec![tab("/a", 1), tab("/gone", 2), tab("/c", 3)], 2);
        n.replace_missing(&is_file, &is_dir);
        let Node::Editor { path, view, .. } = &n else { panic!("{n:?}") };
        assert_eq!((path.as_path(), view.line), (Path::new("/c"), 3));
        // down to one file: stored plainly; none left: a terminal in the directory
        let mut n = Node::editor_tabs(vec![tab("/a", 1), tab("/gone", 2)], 0);
        n.replace_missing(&is_file, &is_dir);
        assert!(matches!(&n, Node::Editor { tabs, .. } if tabs.is_empty()));
        let mut n = Node::editor_tabs(vec![tab("/gone", 1)], 0);
        n.replace_missing(&is_file, &is_dir);
        assert!(matches!(n, Node::Terminal { .. }));
        // too-large files drop the same way
        let mut n = Node::editor_tabs(vec![tab("/big", 1), tab("/b", 2)], 0);
        assert_eq!(n.replace_large(&|p| p == Path::new("/big"), &is_dir), vec![PathBuf::from("/big")]);
        assert!(matches!(&n, Node::Editor { path, .. } if path == Path::new("/b")));
    }

    #[test]
    fn untitled_editor_is_not_stored_as_an_editor() {
        assert_eq!(Node::editor(None, EditorView { line: 5, ..Default::default() }), Node::Terminal { cwd: None, claude_session: None });
        let p = Path::new("/a/b.txt");
        assert!(matches!(Node::editor(Some(p), EditorView::default()), Node::Editor { .. }));
    }

    #[test]
    fn corrupt_and_foreign_files_are_errors() {
        assert!(parse(b"").unwrap_err().contains("JSON"));
        assert!(parse(b"{ not json").unwrap_err().contains("JSON"));
        assert!(parse(b"[1,2]").unwrap_err().contains("version"));
        assert!(parse(b"{\"groups\":[]}").unwrap_err().contains("version"));
        let e = parse(b"{\"version\":99,\"groups\":[]}").unwrap_err();
        assert!(e.contains("unsupported session version 99"), "{e}");
        assert!(parse(b"{\"version\":1}").unwrap_err().contains("structure"));
        assert!(parse(b"{\"version\":1,\"groups\":[]}").unwrap_err().contains("no groups"));
        assert!(parse(b"{\"version\":1,\"groups\":[{\"name\":\"x\",\"tabs\":[]}]}").unwrap_err().contains("no groups"));
        let bad_kind = br#"{"version":1,"groups":[{"name":"x","tabs":[{"layout":{"kind":"weird"}}]}]}"#;
        assert!(parse(bad_kind).unwrap_err().contains("structure"));
        // truncated file
        let json = serde_json::to_string(&sample()).unwrap();
        assert!(parse(&json.as_bytes()[..json.len() / 2]).is_err());
    }

    #[test]
    fn side_state_roundtrips_defaults_and_is_sanitized() {
        let s = sample();
        let json = String::from_utf8(serde_json::to_vec(&s).unwrap()).unwrap();
        assert_eq!(parse(json.as_bytes()).unwrap(), s);
        // absent = never set; an empty object = the defaults (both sections unfolded)
        let src = r#"{"version":1,"bot_side":{},"groups":[{"name":"g","side":{"tree_expanded":["rel","/ok"]},"tabs":[{"layout":{"kind":"terminal"}}]}]}"#;
        let p = parse(src.as_bytes()).unwrap();
        assert_eq!(p.bot_side, Some(SideState::default()));
        let side = p.groups[0].side.clone().unwrap();
        assert!(side.bots_open && side.tree_open);
        assert_eq!(side.tree_expanded, vec![PathBuf::from("/ok")], "relative paths are dropped");
        let old = br#"{"version":1,"groups":[{"name":"g","tabs":[{"layout":{"kind":"terminal"}}]}]}"#;
        let o = parse(old).unwrap();
        assert!(o.bot_side.is_none() && o.groups[0].side.is_none());
        let json = String::from_utf8(serde_json::to_vec(&o).unwrap()).unwrap();
        assert!(!json.contains("\"side\"") && !json.contains("bot_side"), "{json}");
    }

    #[test]
    fn sanitize_repairs_indices_ratios_and_names() {
        let src = r#"{"version":1,"active_group":9,"groups":[
            {"name":"  ","active_tab":7,"tabs":[
              {"active_pane":50,"layout":{"kind":"split","dir":"down","ratios":[0,5],"children":[
                 {"kind":"terminal"},
                 {"kind":"split","dir":"right","ratios":[1],"children":[{"kind":"terminal","cwd":"/x"}]}]}}]}]}"#;
        let s = parse(src.as_bytes()).unwrap();
        assert_eq!(s.active_group, 0);
        let g = &s.groups[0];
        assert_eq!(g.name, "Group 1");
        assert_eq!(g.active_tab, 0);
        let t = &g.tabs[0];
        assert_eq!(t.active_pane, 1);
        // the one-child split collapsed; unusable ratios => equal shares
        assert_eq!(t.layout.shape(), "D(T,T)");
        match &t.layout {
            Node::Split { ratios, .. } => assert_eq!(ratios, &vec![0.5, 0.5]),
            _ => panic!(),
        }
        assert_eq!(normalize_ratios(&[1.0, 3.0], 2), vec![0.25, 0.75]);
        assert_eq!(normalize_ratios(&[0.5], 2), vec![0.5, 0.5]);
        assert_eq!(normalize_ratios(&[f32::NAN, 1.0], 2), vec![0.5, 0.5]);
        // absurdly nested layouts are refused
        let mut deep = String::from(r#"{"kind":"terminal"}"#);
        for _ in 0..40 {
            deep = format!(r#"{{"kind":"split","dir":"right","ratios":[0.5,0.5],"children":[{deep},{{"kind":"terminal"}}]}}"#);
        }
        let src = format!(r#"{{"version":1,"groups":[{{"name":"g","tabs":[{{"layout":{deep}}}]}}]}}"#);
        assert!(parse(src.as_bytes()).unwrap_err().contains("nested"));
    }

    #[test]
    fn atomic_write_is_private_replaces_and_leaves_no_temp_file() {
        use std::os::unix::fs::PermissionsExt;
        let d = tmpdir("write");
        let p = d.join("state/session.json"); // directory is created
        let s = sample();
        write_atomic(&p, &s).unwrap();
        assert_eq!(std::fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(read(&p).unwrap(), Some(s.clone()));
        // overwrite with different content
        let mut s2 = s;
        s2.active_group = 0;
        write_atomic(&p, &s2).unwrap();
        assert_eq!(read(&p).unwrap().unwrap().active_group, 0);
        let names: Vec<String> =
            std::fs::read_dir(p.parent().unwrap()).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        assert_eq!(names, vec!["session.json".to_string()], "no temporary files left");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn read_missing_is_none_and_corrupt_file_is_an_error_with_the_path() {
        let d = tmpdir("read");
        let p = d.join("session.json");
        assert_eq!(read(&p).unwrap(), None);
        std::fs::write(&p, "{\"version\": 1, \"groups\": [").unwrap();
        let e = read(&p).unwrap_err();
        assert!(e.contains("session.json") && e.contains("JSON"), "{e}");
        std::fs::write(&p, "{\"version\": 2, \"groups\": []}").unwrap();
        assert!(read(&p).unwrap_err().contains("version 2"));
        let _ = std::fs::remove_dir_all(&d);
    }
    #[test]
    fn old_sessions_without_sidebar_fields_still_load() {
        let old = br#"{"version":1,"active_group":0,"groups":[{"name":"g","tabs":[{"layout":{"kind":"terminal"}}]}]}"#;
        let s = parse(old).unwrap();
        assert_eq!(s.sidebar, SidebarMode::Groups);
        assert!(s.filetree_expanded.is_empty());
        // and the new fields are not written when they are default / empty
        let json = String::from_utf8(serde_json::to_vec(&s).unwrap()).unwrap();
        assert!(!json.contains("filetree_expanded"), "{json}");
        assert!(json.contains("\"sidebar\":\"groups\""), "{json}");
    }

    #[test]
    fn sidebar_fields_serialize_roundtrip_and_are_sanitized() {
        let s = sample();
        let json = String::from_utf8(serde_json::to_vec(&s).unwrap()).unwrap();
        assert!(json.contains("\"sidebar\":\"files\"") && json.contains("\"filetree_expanded\":[\"/tmp\",\"/tmp/a\"]"), "{json}");
        assert_eq!(parse(json.as_bytes()).unwrap(), s);
        // relative entries are dropped, the list is capped; an unknown mode is a structure error
        let mut many: Vec<String> = (0..600).map(|i| format!("\"/d/{i}\"")).collect();
        many.push("\"rel/x\"".into());
        let src = format!(
            r#"{{"version":1,"sidebar":"files","filetree_expanded":[{}],"groups":[{{"name":"g","tabs":[{{"layout":{{"kind":"terminal"}}}}]}}]}}"#,
            many.join(",")
        );
        let s = parse(src.as_bytes()).unwrap();
        assert_eq!(s.filetree_expanded.len(), crate::ui::filetree::MAX_PERSISTED_EXPANDED);
        assert!(s.filetree_expanded.iter().all(|p| p.is_absolute()));
        let bad = br#"{"version":1,"sidebar":"tree","groups":[{"name":"g","tabs":[{"layout":{"kind":"terminal"}}]}]}"#;
        assert!(parse(bad).unwrap_err().contains("structure"));
    }

    const SESSION_TAIL: &str = r#""groups":[{"name":"g","tabs":[{"layout":{"kind":"terminal"}}]}]"#;

    fn with(extra: &str) -> Result<Session, String> {
        parse(format!(r#"{{"version":1,{extra}{SESSION_TAIL}}}"#).as_bytes())
    }

    #[test]
    fn old_files_without_window_fields_load_with_defaults() {
        let s = with("").unwrap();
        assert_eq!((s.sidebar_open, s.sidebar_width, s.window), (None, None, None));
        let json = String::from_utf8(serde_json::to_vec(&s).unwrap()).unwrap();
        assert!(!json.contains("window") && !json.contains("sidebar_open") && !json.contains("sidebar_width"), "{json}");
        // version stays 1 and new files carry the new keys
        let json = String::from_utf8(serde_json::to_vec(&sample()).unwrap()).unwrap();
        assert!(json.contains("\"version\":1") && json.contains("\"sidebar_open\":true") && json.contains("\"sidebar_width\":260.0"), "{json}");
        assert!(json.contains("\"mode\":\"maximized\"") && json.contains("\"width\":1000.0"), "{json}");
        assert_eq!(parse(json.as_bytes()).unwrap(), sample());
        // a window without mode / position: windowed, size only
        let s = with(r#""window":{"width":900,"height":600},"#).unwrap();
        assert_eq!(s.window, Some(WindowState { width: 900.0, height: 600.0, x: None, y: None, mode: WindowMode::Windowed }));
        // an unknown mode is a structure error (older/newer builds start normally)
        assert!(with(r#""window":{"width":900,"height":600,"mode":"tiled"},"#).unwrap_err().contains("structure"));
    }

    #[test]
    fn added_github_repos_are_kept_in_order_and_sanitized() {
        let mut s = sample();
        let json = serde_json::to_string(&s).unwrap();
        assert_eq!(parse(json.as_bytes()).unwrap().github_repos, vec!["octo/hello", "acme/tools.rs"]);
        s.github_repos = vec!["a/one".into(), "bad".into(), "A/ONE".into(), "b/two".into(), "x y/z".into()];
        s.sanitize().unwrap();
        assert_eq!(s.github_repos, vec!["a/one", "b/two"]);
        // none: the key is not written, and an old file without it reads as empty
        s.github_repos.clear();
        let json = serde_json::to_string(&s).unwrap();
        assert!(!json.contains("github_repos"));
        assert!(parse(json.as_bytes()).unwrap().github_repos.is_empty());
    }

    #[test]
    fn window_values_are_sanitized() {
        let win = |w: &str, h: &str, x: &str, y: &str| with(&format!(r#""window":{{"width":{w},"height":{h},"x":{x},"y":{y}}},"#)).map(|s| s.window);
        // sane values pass through (negative coordinates are normal on a second display)
        assert_eq!(win("800", "600", "-1500", "40").unwrap().map(|w| (w.width, w.height, w.x, w.y)), Some((800.0, 600.0, Some(-1500.0), Some(40.0))));
        // zero / negative size: the whole window state is dropped
        assert_eq!(win("0", "600", "1", "1").unwrap(), None);
        assert_eq!(win("800", "-5", "1", "1").unwrap(), None);
        // tiny and huge sizes are clamped
        let w = win("3", "2", "0", "0").unwrap().unwrap();
        assert_eq!((w.width, w.height), (WINDOW_MIN_W, WINDOW_MIN_H));
        let w = win("1e9", "99999999", "0", "0").unwrap().unwrap();
        assert_eq!((w.width, w.height), (WINDOW_MAX, WINDOW_MAX));
        // absurd coordinates drop the position, keep the size
        let w = win("800", "600", "1e12", "5").unwrap().unwrap();
        assert_eq!((w.width, w.height, w.x, w.y), (800.0, 600.0, None, None));
        // a lone coordinate is unusable too
        let w = with(r#""window":{"width":800,"height":600,"x":10},"#).unwrap().window.unwrap();
        assert_eq!((w.x, w.y), (None, None));
        // non-finite values (serde_json cannot even read NaN): a string is a structure error
        assert!(with(r#""window":{"width":"NaN","height":600},"#).is_err());
        let nan = WindowState { width: f32::NAN, height: 600.0, x: None, y: None, mode: WindowMode::Windowed };
        assert_eq!(nan.sanitized(), None);
        let inf = WindowState { width: 800.0, height: 600.0, x: Some(f32::INFINITY), y: Some(0.0), mode: WindowMode::Windowed };
        assert_eq!(inf.sanitized().map(|w| w.x), Some(None));
    }

    #[test]
    fn sidebar_width_is_clamped_and_open_state_roundtrips() {
        assert_eq!(with(r#""sidebar_width":5,"#).unwrap().sidebar_width, Some(crate::settings::config::SIDEBAR_WIDTH_MIN));
        assert_eq!(with(r#""sidebar_width":99999,"#).unwrap().sidebar_width, Some(crate::settings::config::SIDEBAR_WIDTH_MAX));
        assert_eq!(with(r#""sidebar_width":250,"sidebar_open":false,"#).unwrap().sidebar_width, Some(250.0));
        assert_eq!(with(r#""sidebar_open":false,"#).unwrap().sidebar_open, Some(false));
        assert!(with(r#""sidebar_open":"yes","#).unwrap_err().contains("structure"));
        // active selection is kept / clamped
        let s = with(r#""active_group":0,"#).unwrap();
        assert_eq!((s.active_group, s.groups[0].active_tab), (0, 0));
    }

    const D1: Rect = (0.0, 0.0, 1440.0, 900.0);
    const D2: Rect = (1440.0, 0.0, 1920.0, 1080.0);
    const LEFT: Rect = (-1920.0, -100.0, 1920.0, 1080.0);

    fn ws(x: Option<f32>, y: Option<f32>, w: f32, h: f32) -> WindowState {
        WindowState { width: w, height: h, x, y, mode: WindowMode::Windowed }
    }

    #[test]
    fn window_on_a_screen_is_kept_as_is() {
        let p = fit_window(&ws(Some(100.0), Some(50.0), 1000.0, 700.0), &[D1, D2]);
        assert_eq!(p, Placement { width: 1000.0, height: 700.0, origin: Some((100.0, 50.0)) });
        // on the second display, and on a display to the left (negative coordinates)
        let p = fit_window(&ws(Some(1500.0), Some(100.0), 800.0, 600.0), &[D1, D2]);
        assert_eq!(p.origin, Some((1500.0, 100.0)));
        let p = fit_window(&ws(Some(-1800.0), Some(0.0), 800.0, 600.0), &[D1, LEFT]);
        assert_eq!(p.origin, Some((-1800.0, 0.0)));
    }

    #[test]
    fn window_off_screen_loses_its_position() {
        // the second display is gone
        let p = fit_window(&ws(Some(1500.0), Some(100.0), 800.0, 600.0), &[D1]);
        assert_eq!(p, Placement { width: 800.0, height: 600.0, origin: None });
        // far away / negative beyond all screens
        assert_eq!(fit_window(&ws(Some(9000.0), Some(9000.0), 800.0, 600.0), &[D1]).origin, None);
        assert_eq!(fit_window(&ws(Some(-5000.0), Some(0.0), 800.0, 600.0), &[D1]).origin, None);
        // only a sliver is visible: not grabbable => dropped
        assert_eq!(fit_window(&ws(Some(1420.0), Some(0.0), 800.0, 600.0), &[D1]).origin, None);
        // no position saved
        assert_eq!(fit_window(&ws(None, None, 800.0, 600.0), &[D1]).origin, None);
    }

    #[test]
    fn window_partly_off_screen_is_moved_in_and_oversize_is_shrunk() {
        // sticks out to the right/bottom but is mostly visible: pulled back inside
        let p = fit_window(&ws(Some(900.0), Some(500.0), 1000.0, 700.0), &[D1]);
        assert_eq!(p.origin, Some((440.0, 200.0)));
        // bigger than the screen (e.g. saved on a larger monitor): shrunk, placed at its corner
        let p = fit_window(&ws(Some(0.0), Some(0.0), 3000.0, 2000.0), &[D1]);
        assert_eq!(p, Placement { width: 1440.0, height: 900.0, origin: Some((0.0, 0.0)) });
        // position lost + oversize: shrunk to the main display
        let p = fit_window(&ws(Some(9999.0), Some(0.0), 3000.0, 2000.0), &[D1]);
        assert_eq!(p, Placement { width: 1440.0, height: 900.0, origin: None });
    }

    #[test]
    fn no_displays_or_broken_displays_keep_the_size_only() {
        let p = fit_window(&ws(Some(10.0), Some(10.0), 800.0, 600.0), &[]);
        assert_eq!(p, Placement { width: 800.0, height: 600.0, origin: None });
        let p = fit_window(&ws(Some(10.0), Some(10.0), 800.0, 600.0), &[(0.0, 0.0, 0.0, 0.0), (f32::NAN, 0.0, 100.0, 100.0)]);
        assert_eq!(p.origin, None);
        assert_eq!((p.width, p.height), (800.0, 600.0));
    }

    #[test]
    fn terminal_cwd_is_stored_per_terminal_and_restored_or_falls_back() {
        // each terminal keeps its own directory; an unknown one has no key
        let s = sample();
        let cwds: Vec<Option<&Path>> = s.groups[0].tabs[1]
            .layout
            .leaves()
            .into_iter()
            .map(|n| match n {
                Node::Terminal { cwd, .. } => cwd.as_deref(),
                _ => None,
            })
            .collect();
        assert_eq!(cwds, vec![None, Some(Path::new("/tmp")), None]);
        let back = parse(serde_json::to_string(&s).unwrap().as_bytes()).unwrap();
        assert_eq!(back.groups[0].tabs[1].layout, s.groups[0].tabs[1].layout);
        let two = Node::Split { dir: Dir::Right, ratios: vec![0.5, 0.5], children: vec![term("/a"), term("/b")] };
        let json = serde_json::to_string(&two).unwrap();
        assert_eq!(serde_json::from_str::<Node>(&json).unwrap(), two);
        // a directory that is gone is dropped on restore, which means "use the default"
        let mut n = two.clone();
        n.replace_missing(&|_| true, &|p| p == Path::new("/a"));
        assert_eq!(n.leaves(), vec![&term("/a"), &Node::Terminal { cwd: None, claude_session: None }]);
        assert_eq!(effective_cwd(Some(Path::new("/a")), Some(Path::new("/default"))), Some(PathBuf::from("/a")));
        assert_eq!(effective_cwd(None, Some(Path::new("/default"))), Some(PathBuf::from("/default")));
        assert_eq!(effective_cwd(None, None), None);
    }
}

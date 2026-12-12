//! YAML configuration (P0 subset).
//!
//! Lookup order: `--config <path>` > `$MINIMAL_TERMINAL_CONFIG` >
//! `~/.config/minimal-terminal/config.yaml`.
//!
//! A theme is a settings profile (same schema as config.yaml). Precedence:
//! embedded defaults < theme file < keys explicitly written in config.yaml,
//! merged per key (maps recursively, lists replaced).
//!
//! Policy: missing file => defaults; YAML syntax error => all defaults + a
//! warning with line/column; invalid single value => that item only falls back
//! to its default + a warning; unknown keys => warning only.

use crate::editing::syntax::{Cat, CATS};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        atomic::{AtomicUsize, Ordering},
        OnceLock, RwLock,
    },
};

use serde::de::DeserializeOwned;
use serde_yaml_ng::{Mapping, Value};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemeModeSetting {
    Dark,
    Light,
    System,
}

#[derive(Clone, Debug)]
pub struct FontConfig {
    pub family: String,
    pub fallback: Vec<String>,
    pub size: f32,
    /// Multiplier of the font size.
    pub line_height: f32,
}

#[derive(Clone, Debug)]
pub struct WindowConfig {
    pub columns: usize,
    pub rows: usize,
    /// Alpha applied to the theme background (0.0-1.0; 1.0 = opaque).
    pub opacity: f32,
    /// Blur what is behind the window (only effective when `opacity` < 1).
    pub blur: bool,
    /// `window.titlebar_style`.
    pub titlebar_style: TitlebarStyle,
    pub background_image: Option<BackgroundImage>,
}

/// `window.titlebar_style`: how the (always transparent, content-under-it) title bar looks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TitlebarStyle {
    /// The traffic-light buttons are drawn over the top row (the look since the first version).
    Transparent,
    /// The traffic-light buttons are hidden; the top row stays and still moves the window.
    Hidden,
}

impl TitlebarStyle {
    pub fn name(self) -> &'static str {
        match self {
            TitlebarStyle::Transparent => "transparent",
            TitlebarStyle::Hidden => "hidden",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageFit {
    Cover,
    Contain,
    Stretch,
    Center,
}

#[derive(Clone, Debug)]
pub struct BackgroundImage {
    pub path: PathBuf,
    pub fit: ImageFit,
    pub opacity: f32,
}

#[derive(Clone, Debug)]
pub struct TerminalConfig {
    pub shell: Option<String>,
    pub args: Vec<String>,
    pub working_directory: Option<PathBuf>,
    pub new_tab_cwd: NewTabCwd,
    pub scrollback: usize,
    pub env: HashMap<String, String>,
}

#[derive(Clone, Debug)]
pub struct ThemeConfig {
    pub mode: ThemeModeSetting,
    pub foreground: u32,
    pub background: u32,
    pub ansi: [u32; 16],
    pub editor: EditorColors,
    pub filetree: FiletreeColors,
    /// Sidebar name colour of a group / bot whose Claude Code waits for a permission (`theme.attention`).
    pub attention: u32,
    /// Sidebar name colour of a group / bot whose Claude Code finished and waits for input (`theme.attention_done`).
    pub attention_done: u32,
    /// Status bar colour of the Claude Code plan usage (`theme.usage`).
    pub usage: u32,
    /// Bar a minimized pane folds into (`theme.minimized`).
    pub minimized: MinimizedColors,
    /// Colour the sidebar / top bar / hover / border surfaces are blended toward (`theme.surface_tint`); `None` = white
    /// (dark themes) or black (light themes).
    pub surface_tint: Option<u32>,
    /// Colour of the selected-row bar and the keyboard focus ring (`theme.accent`); `None` = the built-in blue.
    pub accent: Option<u32>,
    /// Sidebar text colour of the selected row (`theme.sidebar_text`); `None` = `foreground`.
    pub sidebar_text: Option<u32>,
    /// Sidebar text colour of unselected rows, counts and meta lines (`theme.sidebar_text_dim`); `None` = `foreground`
    /// mixed toward `background` by `TEXT_DIM`.
    pub sidebar_text_dim: Option<u32>,
    /// Background of the selected sidebar row (`theme.sidebar_selected`); `None` = the surface tint blend.
    pub sidebar_selected: Option<u32>,
    /// Colour of a working agent: the pulsing dot, its status text and the live count badge (`theme.working`); `None` = the built-in green.
    pub working: Option<u32>,
    /// Colour of the sidebar section headings (GROUPS / AGENTS / BOTS) (`theme.sidebar_header`); `None` = the dim sidebar text.
    pub sidebar_header: Option<u32>,
    /// Colour of the faint sidebar text: the second line of a row, the unselected count badge and idle status (`theme.sidebar_faint`); `None` = the dim sidebar text.
    pub sidebar_faint: Option<u32>,
}

/// Colors of a minimized pane's bar (`theme.minimized`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MinimizedColors {
    pub background: u32,
    pub foreground: u32,
}

/// Colors of the sidebar file tree (`theme.filetree`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FiletreeColors {
    pub foreground: u32,
    pub directory: u32,
    /// Background of the selected row.
    pub selection: u32,
    /// Text color of the file shown in the active editor.
    pub active_file: u32,
    /// Icons, the root path and the "…more" row.
    pub muted: u32,
    /// File name / badge of a file with uncommitted changes (modified, staged).
    pub git_modified: u32,
    /// File name / badge of a new file (untracked or newly staged).
    pub git_added: u32,
}

/// Colors of the built-in editor (`theme.editor`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EditorColors {
    pub line_number: u32,
    pub current_line: u32,
    pub selection: u32,
    pub cursor: u32,
    /// Background of every search match / of the current one.
    pub search_match: u32,
    pub search_current: u32,
    pub syntax: SyntaxColors,
}

/// `theme.editor.syntax.<category>`; `None` = draw in the foreground color.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SyntaxColors(pub [Option<u32>; CATS.len()]);

impl SyntaxColors {
    pub fn get(&self, c: Cat) -> Option<u32> {
        self.0[c.index()]
    }
}

/// Built-in palettes (same values as themes/dark.yaml and light.yaml, in `CATS` order):
/// used to derive syntax colors for legacy themes that set only foreground/background.
const DARK_SYNTAX: [u32; CATS.len()] = [
    0x569cd6, 0xce9178, 0xd7ba7d, 0x6a9955, 0xdcdcaa, 0x4ec9b0, 0xb5cea8, 0x4fc1ff, 0x9cdcfe, 0x9cdcfe, 0xd4d4d4, 0x9b9b9b,
    0x569cd6, 0x9cdcfe, 0x569cd6, 0x3794ff, 0xc586c0, 0xe5c07b, 0xce9178,
];
const LIGHT_SYNTAX: [u32; CATS.len()] = [
    0xcf222e, 0x0a3069, 0x0550ae, 0x6e7781, 0x8250df, 0x953800, 0x0550ae, 0x0550ae, 0x24292f, 0x0550ae, 0xcf222e, 0x57606a,
    0x116329, 0x0550ae, 0x0550ae, 0x0969da, 0x8250df, 0x953800, 0x0a3069,
];

/// Font overrides of the editor; unset fields use the terminal's `font`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EditorFont {
    pub family: Option<String>,
    pub size: Option<f32>,
    pub line_height: Option<f32>,
}

#[derive(Clone, Debug)]
pub struct EditorConfig {
    /// Tab stop width in columns (1..=16).
    pub tab_width: usize,
    /// Tab key inserts spaces instead of a tab character.
    pub insert_spaces: bool,
    pub line_numbers: bool,
    /// Soft-wrap long lines.
    pub wrap: bool,
    pub font: EditorFont,
    /// Where `mt-edit` puts a new editor relative to the calling pane.
    pub open_split: OpenSplit,
    /// Give pane shells `EDITOR` / `VISUAL` = `mt-edit --wait` (unless set in `terminal.env`).
    pub set_editor_env: bool,
    /// Syntax highlighting (tree-sitter) for files whose extension names a supported language.
    pub syntax_highlight: bool,
    /// Buffers larger than this many bytes are not highlighted.
    pub syntax_max_bytes: usize,
    /// Ask before opening a file larger than this many bytes (0 = never ask).
    pub large_file_warn_bytes: usize,
}

/// `terminal.new_tab_cwd`: directory a new tab (cmd-t) starts in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NewTabCwd {
    /// `terminal.working_directory`.
    Fixed,
    /// The active pane's directory (falls back to `Fixed` when unknown).
    Inherit,
}

/// `editor.open_split`: direction of the split `mt-edit` makes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenSplit {
    /// Beside the calling pane, except inside a side-by-side split (then `Down`, see `openplan::split_axis`).
    Auto,
    Right,
    Down,
    /// New editor on the left of the calling pane.
    Left,
    /// New editor above the calling pane.
    Up,
}

pub const TAB_WIDTH_MAX: usize = 16;
/// Upper bound accepted for `editor.syntax_max_bytes` (1 GiB).
pub const SYNTAX_MAX_BYTES_LIMIT: usize = 1 << 30;
/// Upper bound accepted for `editor.large_file_warn_bytes` (1 TiB).
pub const LARGE_FILE_WARN_LIMIT: usize = 1 << 40;

/// Allowed sidebar width range (px); also used to clamp dragging.
pub const SIDEBAR_WIDTH_MIN: f32 = 140.0;
pub const SIDEBAR_WIDTH_MAX: f32 = 400.0;
/// (min, max, default) in px of the density settings under `ui`.
pub const UI_CORNER_RADIUS: (f32, f32, f32) = (0.0, 16.0, 12.0);
pub const UI_PANE_PADDING: (f32, f32, f32) = (0.0, 24.0, 6.0);
pub const UI_SIDEBAR_PADDING: (f32, f32, f32) = (0.0, 24.0, 12.0);
pub const UI_TAB_BAR_HEIGHT: (f32, f32, f32) = (30.0, 56.0, 42.0);

#[derive(Clone, Debug)]
pub struct UiConfig {
    /// Default width of the group sidebar in px (SIDEBAR_WIDTH_MIN..=SIDEBAR_WIDTH_MAX).
    pub sidebar_width: f32,
    /// Show the running AI agent CLI's icon in front of a group's name.
    pub show_group_icons: bool,
    /// Where the group tabs live (`ui.tab_layout`, or the deprecated `ui.group_tabs`; see `layer_tab_layout`).
    pub tab_layout: TabLayout,
    /// Derived from `tab_layout` (`Titlebar`): group switcher as tabs in the title bar row instead of the sidebar list.
    pub group_tabs: bool,
    /// List the bots (`~/.minimal-terminal/bots`) in the group sidebar.
    pub show_bots: bool,
    /// Mark the BOTS rows whose claude is working / waiting for a permission (needs the hooks `bot run` passes).
    pub show_bot_activity: bool,
    /// List the Claude Code / Antigravity (`agy`) sessions running in any tab of any normal group (AGENTS section).
    pub show_agent_sessions: bool,
    /// Mark a group / bot in the sidebar when its Claude Code finishes and waits for input (`theme.attention_done`).
    pub notify_on_done: bool,
    /// Show git branch, foreground command and attention / done badge on the group rows.
    pub show_tab_meta: bool,
    /// Corner radius (px) of rows, buttons, menus and tabs; the other radii scale with it (0 = square).
    pub corner_radius: f32,
    /// Space (px) around the content of every pane.
    pub pane_padding: f32,
    /// Inner padding (px) of the sidebar.
    pub sidebar_padding: f32,
    /// Height (px) of the tab bar.
    pub tab_bar_height: f32,
    /// Show Claude Code's 5-hour / weekly plan usage in the status bar (needs the data `usage tee` records).
    pub show_claude_usage: bool,
    /// Show the local time (HH:MM) in the status bar.
    pub show_clock: bool,
    /// A small pixel-art cat at the right end of the group-tab bar (needs `group_tabs`).
    pub mascot: bool,
    /// How the dividers between split panes are drawn.
    pub pane_border: PaneBorder,
    /// Agent detection rules (first match wins); `[]` = no icons.
    pub group_icons: Vec<crate::ui::agent_icons::IconRule>,
}

/// `ui.tab_layout`: where the group tabs are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabLayout {
    /// A vertical group list in the sidebar (the default).
    Sidebar,
    /// Tabs in the title bar row (the former `ui.group_tabs: true`).
    Titlebar,
}

impl TabLayout {
    pub fn name(self) -> &'static str {
        match self {
            TabLayout::Sidebar => "sidebar",
            TabLayout::Titlebar => "titlebar",
        }
    }
}

/// The layout one layer (the theme file, or config.yaml itself) asks for: its `ui.tab_layout`, else its
/// deprecated `ui.group_tabs` (`true` = titlebar); `None` when it says neither. Invalid values are warned
/// about and count as not written. Layers are resolved separately because the merged map is key-wise: the
/// built-in themes write `group_tabs: false`, which must not hide a `group_tabs: true` in config.yaml.
fn layer_tab_layout(layer: &Mapping) -> Option<TabLayout> {
    let ui = section(layer, "ui")?;
    if let Some(v) = field::<String>(&ui, "ui", "tab_layout") {
        match v.as_str() {
            "sidebar" => return Some(TabLayout::Sidebar),
            "titlebar" => return Some(TabLayout::Titlebar),
            other => warn(format!("invalid `ui.tab_layout`: `{other}` (expected sidebar|titlebar); using default")),
        }
    }
    field::<bool>(&ui, "ui", "group_tabs").map(|b| if b { TabLayout::Titlebar } else { TabLayout::Sidebar })
}

/// `ui.pane_border`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaneBorder {
    /// The default thin divider.
    Normal,
    /// Dividers between panes are always drawn as a solid grey line.
    Highlight,
}

impl PaneBorder {
    pub fn name(self) -> &'static str {
        match self {
            PaneBorder::Normal => "normal",
            PaneBorder::Highlight => "highlight",
        }
    }
}

/// Session restore (`session:`): the layout is saved to `~/.config/minimal-terminal/state/session.json`.
#[derive(Clone, Debug, PartialEq)]
pub struct SessionConfig {
    /// Restore the last session at launch (and keep saving it). Ignored when `startup:` is set.
    pub restore: bool,
    /// Also restore the window size / position / maximized state (needs `restore`).
    pub restore_window: bool,
    /// Resume the Claude Code sessions that were running in terminal panes (`claude --resume <id>`).
    pub resume_claude: bool,
    /// Save at most this often (seconds) while the state changes.
    pub save_interval_secs: u64,
}

/// AI agent integration (`ai:`).
#[derive(Clone, Debug, PartialEq)]
pub struct AiConfig {
    /// `ai.claude_skill.install`: ask | always | never (read at launch only).
    pub claude_skill_install: crate::skills::claude_skill::InstallMode,
}

pub const SESSION_INTERVAL_MAX: usize = 3600;

/// Sidebar file tree (`filetree:`).
#[derive(Clone, Debug, PartialEq)]
pub struct FiletreeConfig {
    /// Fixed root (absolute, `~` expanded); `None` = `auto` (the focused terminal pane's cwd).
    pub root: Option<PathBuf>,
    pub show_hidden: bool,
    pub respect_gitignore: bool,
    /// Entries shown per directory.
    pub max_entries: usize,
}

pub const FILETREE_MAX_ENTRIES_LIMIT: usize = 1_000_000;

/// GitHub Issue management (`github:`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GithubConfig {
    /// `github.repos`: repositories always offered to the Issue screens (invalid entries are dropped with a warning).
    pub repos: Vec<crate::github::gh_issues::RepoId>,
}

pub const GITHUB_REPOS_MAX: usize = 50;

#[derive(Clone, Debug)]
pub struct Config {
    pub ui: UiConfig,
    pub session: SessionConfig,
    pub ai: AiConfig,
    pub filetree: FiletreeConfig,
    pub github: GithubConfig,
    pub font: FontConfig,
    pub editor: EditorConfig,
    pub window: WindowConfig,
    pub terminal: TerminalConfig,
    pub theme: ThemeConfig,
    /// Theme file referenced by `theme: <string>` (watched for changes). It may
    /// not exist (a missing dark/light falls back to the embedded theme).
    pub theme_source: Option<PathBuf>,
    /// Extra theme directories (`theme_dirs:`, config.yaml only), searched before `themes/`.
    /// Nonexistent entries are dropped with a warning.
    pub theme_dirs: Vec<PathBuf>,
    /// Startup layout (`startup:`); `None` = one group, one tab, one pane. Applied at launch only.
    pub startup: Option<crate::settings::startup::StartupConfig>,
    /// `startup` is exactly the embedded default layout (the user wrote none of their own).
    /// Such a layout only applies when there is no saved session to restore.
    pub startup_is_default: bool,
    /// Keyboard shortcuts (`keybindings:`), applied by `keymap::apply` (also on reload).
    pub keybindings: crate::settings::keymap::Keybindings,
}

/// The default (dark) and light themes. Every `themes/*.yaml` is embedded by build.rs (see
/// `themes::BUILTIN_THEMES`); these two are only named for the built-in defaults and tests.
pub const DARK_THEME_YAML: &str = include_str!("../../themes/dark.yaml");
#[cfg(test)]
pub const LIGHT_THEME_YAML: &str = include_str!("../../themes/light.yaml");

/// Minimal config.yaml written on first run (`theme: dark.yaml` + comments).
pub const INITIAL_CONFIG_YAML: &str = include_str!("../../config.example.yaml");
/// Built-in defaults are the complete dark theme. `Config::default()` is derived
/// from it, so the written themes/dark.yaml and the defaults can never drift apart.
const DEFAULT_CONFIG_YAML: &str = DARK_THEME_YAML;

/// Empty starting point that the embedded YAML is applied onto.
fn blank() -> Config {
    Config {
        ui: UiConfig { sidebar_width: 0.0, show_group_icons: false, tab_layout: TabLayout::Sidebar, group_tabs: false, show_bots: false, show_bot_activity: false, show_agent_sessions: true, notify_on_done: false, show_tab_meta: false, corner_radius: UI_CORNER_RADIUS.2, pane_padding: UI_PANE_PADDING.2, sidebar_padding: UI_SIDEBAR_PADDING.2, tab_bar_height: UI_TAB_BAR_HEIGHT.2, show_claude_usage: false, show_clock: false, mascot: false, pane_border: PaneBorder::Normal, group_icons: Vec::new() },
        session: SessionConfig { restore: true, restore_window: true, resume_claude: true, save_interval_secs: 2 },
        ai: AiConfig { claude_skill_install: crate::skills::claude_skill::InstallMode::Ask },
        filetree: FiletreeConfig { root: None, show_hidden: false, respect_gitignore: true, max_entries: 5000 },
        github: GithubConfig::default(),
        font: FontConfig { family: String::new(), fallback: Vec::new(), size: 0.0, line_height: 0.0 },
        editor: EditorConfig {
            tab_width: 2,
            insert_spaces: true,
            line_numbers: true,
            wrap: false,
            font: EditorFont::default(),
            open_split: OpenSplit::Auto,
            set_editor_env: false,
            syntax_highlight: true,
            syntax_max_bytes: 1_048_576,
            large_file_warn_bytes: 20_971_520,
        },
        window: WindowConfig {
            columns: 0,
            rows: 0,
            opacity: 1.0,
            blur: false,
            titlebar_style: TitlebarStyle::Transparent,
            background_image: None,
        },
        terminal: TerminalConfig {
            shell: None,
            args: Vec::new(),
            working_directory: None,
            new_tab_cwd: NewTabCwd::Fixed,
            scrollback: 0,
            env: HashMap::new(),
        },
        theme: ThemeConfig {
            mode: ThemeModeSetting::Dark,
            foreground: 0,
            background: 0,
            ansi: [0; 16],
            editor: derive_editor_colors(0, 0),
            filetree: derive_filetree_colors(0, 0),
            attention: derive_attention_color(0, 0),
            attention_done: derive_attention_done_color(0, 0),
            usage: derive_usage_color(0, 0),
            minimized: derive_minimized_colors(0, 0),
            surface_tint: None,
            accent: None,
            sidebar_text: None,
            sidebar_text_dim: None,
            sidebar_selected: None,
            working: None,
            sidebar_header: None,
            sidebar_faint: None,
        },
        theme_source: None,
        theme_dirs: Vec::new(),
        startup: None,
        startup_is_default: false,
        keybindings: crate::settings::keymap::Keybindings::default(),
    }
}

impl Default for Config {
    fn default() -> Self {
        static DEFAULTS: OnceLock<Config> = OnceLock::new();
        DEFAULTS
            .get_or_init(|| {
                let mut c = parse_with(DEFAULT_CONFIG_YAML, "<embedded default>", blank(), None);
                c.startup_is_default = c.startup.is_some();
                c
            })
            .clone()
    }
}

/// Current config. Each installed `Config` is leaked so `get()` can hand out
/// `&'static` (a reload leaks one small struct; reloads are rare).
static CURRENT: RwLock<Option<&'static Config>> = RwLock::new(None);
/// Resolved config file path and whether it was given explicitly (CLI/env).
static SOURCE: OnceLock<Option<(PathBuf, bool)>> = OnceLock::new();
/// Number of warnings emitted so far (lets `reload` report how many it caused).
static WARN_COUNT: AtomicUsize = AtomicUsize::new(0);

/// Global config. Falls back to defaults if `init` was never called.
pub fn get() -> &'static Config {
    if let Some(c) = *CURRENT.read().unwrap() {
        return c;
    }
    let mut w = CURRENT.write().unwrap();
    *w.get_or_insert_with(|| Box::leak(Box::new(Config::default())))
}

fn install(cfg: Config) {
    *CURRENT.write().unwrap() = Some(Box::leak(Box::new(cfg)));
}

pub(crate) fn resolve_path() -> Option<(PathBuf, bool)> {
    let mut cli_path = None;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        if a == "--config" {
            match args.next() {
                Some(p) => cli_path = Some(PathBuf::from(p)),
                None => warn("--config requires a path"),
            }
        } else if let Some(p) = a.strip_prefix("--config=") {
            cli_path = Some(PathBuf::from(p));
        }
    }
    let env_path = std::env::var_os("MINIMAL_TERMINAL_CONFIG")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    let explicit = cli_path.or(env_path);
    let is_explicit = explicit.is_some();
    explicit
        .or_else(|| home().map(|h| h.join(".config/minimal-terminal/config.yaml")))
        .map(|p| (p, is_explicit))
}

/// Load the config (CLI args / env / default path) and install it globally.
pub fn init() {
    let source = resolve_path();
    let _ = SOURCE.set(source.clone());
    let cfg = match source {
        Some((p, is_explicit)) => {
            if !is_explicit {
                write_default_if_missing(&p);
            }
            // themes/builtin/ next to the config in use (differences only; failures are warnings)
            write_default_themes(&config_dir(&p));
            load(&p, is_explicit)
        }
        None => Config::default(),
    };
    install(cfg);
}

/// Modification times of the config file and the theme file in use (for change
/// polling). Either changing (or appearing/disappearing) changes the value.
pub fn config_mtime() -> (Option<std::time::SystemTime>, Option<std::time::SystemTime>) {
    let mtime = |p: &std::path::Path| std::fs::metadata(p).ok()?.modified().ok();
    let cfg = SOURCE.get().and_then(|s| s.as_ref()).and_then(|(p, _)| mtime(p));
    let theme = get().theme_source.as_deref().and_then(mtime);
    (cfg, theme)
}

/// Path of the config file in use, creating it from the embedded defaults first
/// when it is missing (default path only). An explicit path (`--config` / env)
/// that does not exist is an `Err`; nothing is generated.
pub fn path_for_editing() -> Result<PathBuf, String> {
    let Some((path, explicit)) = SOURCE.get().cloned().flatten() else {
        return Err("no config file path".into());
    };
    if !path.exists() {
        if explicit {
            return Err(format!("config file not found: {}", path.display()));
        }
        write_default_if_missing(&path);
        write_default_themes(&config_dir(&path));
        if !path.exists() {
            return Err(format!("cannot create {}", path.display()));
        }
    }
    Ok(path)
}

pub struct ReloadOutcome {
    /// Warnings (invalid items etc.) printed to stderr during this reload.
    pub warnings: usize,
    /// Settings that changed in the file but only take effect after a restart.
    pub restart_required: Vec<&'static str>,
}

/// Re-read the config file and install it. On a read or YAML syntax error the
/// previous config stays active and `Err` describes the problem. Invalid single
/// values fall back per item (as at startup) and are counted in `warnings`.
pub fn reload() -> Result<ReloadOutcome, String> {
    let Some((path, _)) = SOURCE.get().cloned().flatten() else {
        return Err("no config file path".into());
    };
    let text = std::fs::read_to_string(&path)
        .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let before = WARN_COUNT.load(Ordering::Relaxed);
    let dir = config_dir(&path);
    let mut new =
        parse_strict(&text, &path.display().to_string(), Config::default(), Some(&dir))?;
    let old = get();

    // Startup-only settings: keep the running values so state stays consistent.
    let mut restart_required = Vec::new();
    if (new.window.columns, new.window.rows) != (old.window.columns, old.window.rows) {
        new.window.columns = old.window.columns;
        new.window.rows = old.window.rows;
        restart_required.push("window.columns/rows");
    }
    // `startup` only applies at launch; keep the running value and tell the user.
    if new.startup != old.startup {
        new.startup = old.startup.clone();
        restart_required.push("startup (applies at next launch)");
    }
    install(new);
    Ok(ReloadOutcome {
        warnings: WARN_COUNT.load(Ordering::Relaxed) - before,
        restart_required,
    })
}

/// Write the embedded default config if nothing exists at `path` (never overwrites).
fn write_default_if_missing(path: &std::path::Path) {
    write_if_missing(path, INITIAL_CONFIG_YAML, "config");
}

/// Name of the generated JSON Schema next to config.yaml.
pub const SCHEMA_FILE: &str = "config.schema.json";

/// Write (or refresh) `config.schema.json` next to the default config.yaml. Generated from the
/// settings structs, so it is rewritten whenever its content differs (app updates). Only for the
/// default location; `--config` / env paths are left alone. Failures only produce a warning.
pub fn write_schema_file() {
    let Some((path, false)) = SOURCE.get().cloned().flatten() else { return };
    write_schema_into(&config_dir(&path));
}

/// Write `<dir>/config.schema.json` unless it already has the current content.
fn write_schema_into(dir: &std::path::Path) {
    let target = dir.join(SCHEMA_FILE);
    let text = crate::settings::schema::schema_text();
    if std::fs::read_to_string(&target).is_ok_and(|cur| cur == text) {
        return;
    }
    if let Err(e) = std::fs::create_dir_all(dir).and_then(|_| std::fs::write(&target, text)) {
        eprintln!("minimal-terminal: config: cannot write {}: {e}", target.display());
    }
}

/// Refresh `<dir>/themes/builtin/` from the embedded themes (only missing/changed files).
/// `themes/` itself is the user's and is never written.
fn write_default_themes(dir: &std::path::Path) {
    crate::settings::themes::write_builtin(dir);
}

fn write_if_missing(path: &std::path::Path, content: &str, what: &str) {
    use std::io::Write;
    if let Some(dir) = path.parent() {
        if let Err(e) = std::fs::create_dir_all(dir) {
            warn(format!("cannot create {}: {e}; continuing", dir.display()));
            return;
        }
    }
    // create_new => atomic "only if absent"; an existing file is left untouched.
    match std::fs::OpenOptions::new().write(true).create_new(true).open(path) {
        Ok(mut f) => match f.write_all(content.as_bytes()) {
            Ok(()) => eprintln!("minimal-terminal: wrote default {what} to {}", path.display()),
            Err(e) => warn(format!("cannot write {}: {e}", path.display())),
        },
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => warn(format!("cannot write default {what} {}: {e}", path.display())),
    }
}

/// Directory containing the config file (themes live in `<dir>/themes/`).
pub(crate) fn config_dir(config_path: &std::path::Path) -> PathBuf {
    match config_path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
        _ => PathBuf::from("."),
    }
}

pub(crate) fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

thread_local! {
    /// While `Some`, warnings are collected here instead of printed (used by `config validate`
    /// and the tests; the loader is single-threaded, so a thread-local is enough).
    static CAPTURE: std::cell::RefCell<Option<Vec<String>>> = const { std::cell::RefCell::new(None) };
}

/// Run `f` with warnings captured; returns its result and the warning messages.
pub(crate) fn capture_warnings<T>(f: impl FnOnce() -> T) -> (T, Vec<String>) {
    CAPTURE.with(|c| *c.borrow_mut() = Some(Vec::new()));
    let r = f();
    let w = CAPTURE.with(|c| c.borrow_mut().take()).unwrap_or_default();
    (r, w)
}

pub(crate) fn warn(msg: impl std::fmt::Display) {
    WARN_COUNT.fetch_add(1, Ordering::Relaxed);
    let captured = CAPTURE.with(|c| match c.borrow_mut().as_mut() {
        Some(v) => {
            v.push(msg.to_string());
            true
        }
        None => false,
    });
    if !captured {
        eprintln!("minimal-terminal: config: {msg}");
    }
}

fn load(path: &PathBuf, explicit: bool) -> Config {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) => {
            if e.kind() != std::io::ErrorKind::NotFound || explicit {
                warn(format!("cannot read {}: {e}; using defaults", path.display()));
            }
            return Config::default();
        }
    };
    parse_with(&text, &path.display().to_string(), Config::default(), Some(&config_dir(path)))
}

/// Parse without disk access for themes (only the embedded dark/light exist).
#[cfg(test)]
pub fn parse(text: &str, origin: &str) -> Config {
    parse_with(text, origin, Config::default(), None)
}

/// `dir` = directory of the config file (base for theme paths); `None` = embedded themes only.
fn parse_with(text: &str, origin: &str, base: Config, dir: Option<&std::path::Path>) -> Config {
    match parse_strict(text, origin, base.clone(), dir) {
        Ok(c) => c,
        Err(e) => {
            warn(format!("{e}; using defaults for everything"));
            base
        }
    }
}

/// Like `parse_with`, but a YAML syntax error / wrong top level is an `Err`
/// instead of silently yielding `base` (used by reload to keep the old config).
fn parse_strict(
    text: &str,
    origin: &str,
    base: Config,
    dir: Option<&std::path::Path>,
) -> Result<Config, String> {
    parse_layered(text, origin, base, dir).map(|(c, _)| c)
}

/// The two layers above the embedded defaults, kept for `config show` (which key came from where).
#[derive(Default)]
pub struct Layers {
    /// The theme file's settings (empty when `theme:` is not a file reference).
    pub theme: Mapping,
    /// What config.yaml itself wrote.
    pub config: Mapping,
}

/// `parse_strict` that also returns the merged-from layers.
pub(crate) fn parse_layered(
    text: &str,
    origin: &str,
    base: Config,
    dir: Option<&std::path::Path>,
) -> Result<(Config, Layers), String> {
    let value: Value = serde_yaml_ng::from_str(text).map_err(|e| match e.location() {
        Some(l) => format!("{origin}:{}:{}: {e}", l.line(), l.column()),
        None => format!("{origin}: {e}"),
    })?;
    let root = match value {
        Value::Null => return Ok((base, Layers::default())), // empty file
        Value::Mapping(m) => m,
        _ => return Err(format!("{origin}: top level must be a mapping")),
    };

    let mut cfg = base;
    check_keys(&root, "", &["font", "window", "terminal", "theme", "theme_dirs", "ui", "editor", "startup", "session", "ai", "filetree", "github", "keybindings"]);
    cfg.theme_dirs = read_theme_dirs(root.get("theme_dirs"), dir);

    // Layer 1: the theme file (when `theme:` is a string).
    let mut merged = Mapping::new();
    // Layer 2: config.yaml itself (a `theme:` mapping stays as an override).
    let mut overlay = Mapping::new();
    for (k, v) in &root {
        if k.as_str() == Some("theme") {
            match v {
                Value::Null => {}
                Value::Mapping(_) => {
                    overlay.insert(k.clone(), v.clone());
                }
                Value::String(spec) => {
                    let (layer, src) = load_theme_layer(spec, dir, &cfg.theme_dirs);
                    merged = layer;
                    crate::settings::keymap::nulls_to_disabled(&mut merged);
                    cfg.theme_source = src;
                }
                _ => warn("invalid `theme`: must be a theme file name/path or a mapping; using default"),
            }
        } else if k.as_str() != Some("theme_dirs") {
            overlay.insert(k.clone(), v.clone());
        }
    }
    if let Some(d) = dir {
        absolutize_paths(&mut overlay, d);
    }
    // A null in `keybindings` means "disabled" and must beat the lower layer.
    crate::settings::keymap::nulls_to_disabled(&mut overlay);
    let layers = Layers { theme: merged.clone(), config: overlay.clone() };
    merge_maps(&mut merged, overlay);

    if let Some(m) = section(&merged, "font") {
        read_font(&m, &mut cfg.font);
    }
    if let Some(m) = section(&merged, "ui") {
        read_ui(&m, &mut cfg.ui);
    }
    // The topmost layer that writes `tab_layout` or `group_tabs` wins (config.yaml over the theme).
    if let Some(l) = layer_tab_layout(&layers.config).or_else(|| layer_tab_layout(&layers.theme)) {
        cfg.ui.tab_layout = l;
        cfg.ui.group_tabs = l == TabLayout::Titlebar;
    }
    if let Some(m) = section(&merged, "editor") {
        read_editor(&m, &mut cfg.editor);
    }
    if let Some(m) = section(&merged, "session") {
        read_session(&m, &mut cfg.session);
    }
    if let Some(m) = section(&merged, "ai") {
        read_ai(&m, &mut cfg.ai);
    }
    if let Some(m) = section(&merged, "filetree") {
        read_filetree(&m, &mut cfg.filetree);
    }
    if let Some(m) = section(&merged, "github") {
        read_github(&m, &mut cfg.github);
    }
    if let Some(m) = section(&merged, "window") {
        read_window(&m, &mut cfg.window);
    }
    if let Some(m) = section(&merged, "terminal") {
        read_terminal(&m, &mut cfg.terminal);
    }
    // The embedded default's startup stays unless a theme / config.yaml writes `startup`.
    // A layout identical to the embedded one (e.g. the generated themes/dark.yaml) still
    // counts as the default; anything else is the user's explicit choice.
    if merged.contains_key("startup") {
        let new = crate::settings::startup::read_startup(merged.get("startup"));
        cfg.startup_is_default = cfg.startup_is_default && new.is_some() && new == cfg.startup;
        cfg.startup = new;
    }
    let explicit = crate::settings::keymap::read(merged.get("keybindings"), &mut cfg.keybindings);
    crate::settings::keymap::resolve_conflicts(&mut cfg.keybindings, &explicit);
    match merged.get("theme") {
        None | Some(Value::Null) => {}
        Some(Value::Mapping(m)) => read_theme(m, "theme", &mut cfg.theme),
        Some(_) => warn("invalid `theme`: must be a mapping; using default"),
    }
    Ok((cfg, layers))
}

/// Per-key merge: maps recurse, everything else (lists, scalars) is replaced.
/// A null in `over` does not erase the lower layer's value.
fn merge_maps(base: &mut Mapping, over: Mapping) {
    for (k, v) in over {
        match (base.get_mut(&k), v) {
            (_, Value::Null) => {}
            (Some(Value::Mapping(b)), Value::Mapping(o)) => merge_maps(b, o),
            (_, v) => {
                base.insert(k, v);
            }
        }
    }
}

/// Resolve relative `window.background_image.path` / `ui.group_icons[].icon` against `dir` (the
/// directory of the file the value was written in). `~` and absolute stay.
fn absolutize_paths(root: &mut Mapping, dir: &std::path::Path) {
    if let Some(Value::Mapping(ui)) = root.get_mut("ui") {
        crate::ui::agent_icons::absolutize(ui, dir);
    }
    let Some(Value::Mapping(w)) = root.get_mut("window") else { return };
    let Some(Value::Mapping(b)) = w.get_mut("background_image") else { return };
    let Some(Value::String(p)) = b.get_mut("path") else { return };
    if !p.is_empty() && !p.starts_with('/') && !p.starts_with('~') {
        *p = dir.join(&*p).display().to_string();
    }
}

// --- helpers ---------------------------------------------------------------

pub(crate) fn check_keys(m: &Mapping, prefix: &str, known: &[&str]) {
    for k in m.keys() {
        match k.as_str() {
            Some(s) if known.contains(&s) => {}
            Some(s) => warn(format!("unknown key `{prefix}{s}` (ignored)")),
            None => warn(format!("non-string key under `{prefix}` (ignored)")),
        }
    }
}

fn section(m: &Mapping, key: &str) -> Option<Mapping> {
    match m.get(key)? {
        Value::Null => None,
        Value::Mapping(s) => Some(s.clone()),
        _ => {
            warn(format!("`{key}` must be a mapping; using defaults for it"));
            None
        }
    }
}

/// Deserialize `section.key` into `T`; warn and return None when invalid.
fn field<T: DeserializeOwned>(m: &Mapping, sec: &str, key: &str) -> Option<T> {
    let v = m.get(key)?;
    if v.is_null() {
        return None;
    }
    match serde_yaml_ng::from_value::<T>(v.clone()) {
        Ok(t) => Some(t),
        Err(e) => {
            warn(format!("invalid `{sec}.{key}`: {e}; using default"));
            None
        }
    }
}

fn parse_color(s: &str) -> Option<u32> {
    let h = s.strip_prefix('#')?;
    if h.len() != 6 || !h.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(h, 16).ok()
}

fn color_field(m: &Mapping, sec: &str, key: &str) -> Option<u32> {
    let s: String = field(m, sec, key)?;
    let c = parse_color(&s);
    if c.is_none() {
        warn(format!("invalid `{sec}.{key}`: `{s}` is not #rrggbb; using default"));
    }
    c
}

fn positive_f32(m: &Mapping, sec: &str, key: &str) -> Option<f32> {
    let v: f32 = field(m, sec, key)?;
    if v.is_finite() && v > 0.0 {
        Some(v)
    } else {
        warn(format!("invalid `{sec}.{key}`: must be > 0; using default"));
        None
    }
}

fn positive_usize(m: &Mapping, sec: &str, key: &str, max: usize) -> Option<usize> {
    let v: usize = field(m, sec, key)?;
    if v >= 1 && v <= max {
        Some(v)
    } else {
        warn(format!("invalid `{sec}.{key}`: must be 1..={max}; using default"));
        None
    }
}

/// Like `positive_usize` but 0 is allowed (it means "off" for the setting).
fn nonneg_usize(m: &Mapping, sec: &str, key: &str, max: usize) -> Option<usize> {
    let v: usize = field(m, sec, key)?;
    if v <= max {
        Some(v)
    } else {
        warn(format!("invalid `{sec}.{key}`: must be 0..={max}; using default"));
        None
    }
}

fn nonempty_string(m: &Mapping, sec: &str, key: &str) -> Option<String> {
    let s: String = field(m, sec, key)?;
    if s.trim().is_empty() {
        warn(format!("invalid `{sec}.{key}`: empty; using default"));
        None
    } else {
        Some(s)
    }
}

// --- sections --------------------------------------------------------------

fn read_font(m: &Mapping, out: &mut FontConfig) {
    check_keys(m, "font.", &["family", "fallback", "size", "line_height"]);
    if let Some(v) = nonempty_string(m, "font", "family") {
        out.family = v;
    }
    if let Some(v) = field::<Vec<String>>(m, "font", "fallback") {
        out.fallback = v;
    }
    if let Some(v) = positive_f32(m, "font", "size") {
        out.size = v;
    }
    if let Some(v) = positive_f32(m, "font", "line_height") {
        out.line_height = v;
    }
}

fn unit_f32(m: &Mapping, sec: &str, key: &str) -> Option<f32> {
    let v: f32 = field(m, sec, key)?;
    if v.is_finite() && (0.0..=1.0).contains(&v) {
        Some(v)
    } else {
        warn(format!("invalid `{sec}.{key}`: must be within 0.0..=1.0; using default"));
        None
    }
}

/// Path expansion for `startup:` (`cwd` / `editor`): `~`, `$HOME` / `${HOME}` as a leading
/// component, and `${config_dir}` / `${config_file}` = the config file in use (`--config` /
/// env aware; default `~/.config/minimal-terminal/[config.yaml]`).
pub(crate) fn expand_path_vars(v: &str) -> PathBuf {
    let (cfg_file, cfg_dir) = match SOURCE.get().cloned().flatten() {
        Some((p, _)) => (Some(p.clone()), Some(config_dir(&p))),
        None => {
            let d = home().map(|h| h.join(".config/minimal-terminal"));
            (d.as_ref().map(|d| d.join("config.yaml")), d)
        }
    };
    expand_path_vars_with(v, home(), cfg_file, cfg_dir)
}

fn expand_path_vars_with(v: &str, home: Option<PathBuf>, cfg_file: Option<PathBuf>, cfg_dir: Option<PathBuf>) -> PathBuf {
    let lead = |name: &str, base: &Option<PathBuf>| -> Option<PathBuf> {
        let b = base.as_ref()?;
        let rest = v.strip_prefix(name)?;
        if rest.is_empty() {
            Some(b.clone())
        } else {
            rest.strip_prefix('/').map(|r| b.join(r))
        }
    };
    lead("${config_file}", &cfg_file)
        .or_else(|| lead("${config_dir}", &cfg_dir))
        .or_else(|| lead("${HOME}", &home))
        .or_else(|| lead("$HOME", &home))
        .or_else(|| lead("~", &home))
        .unwrap_or_else(|| PathBuf::from(v))
}

pub(crate) fn expand_tilde(v: &str) -> PathBuf {
    if v == "~" {
        home().unwrap_or_else(|| PathBuf::from(v))
    } else if let (Some(rest), Some(h)) = (v.strip_prefix("~/"), home()) {
        h.join(rest)
    } else {
        PathBuf::from(v)
    }
}

fn read_ui(m: &Mapping, out: &mut UiConfig) {
    check_keys(m, "ui.", &["sidebar_width", "show_group_icons", "tab_layout", "group_tabs", "show_bots", "show_bot_activity", "show_agent_sessions", "notify_on_done", "show_tab_meta", "corner_radius", "pane_padding", "sidebar_padding", "tab_bar_height", "show_claude_usage", "show_clock", "mascot", "pane_border", "group_icons"]);
    if let Some(v) = field::<bool>(m, "ui", "show_group_icons") {
        out.show_group_icons = v;
    }
    // `tab_layout` / `group_tabs` are resolved per layer in `parse_layered` (`layer_tab_layout`), not here:
    // after the key-wise merge a theme's `group_tabs: false` would hide the user's `group_tabs: true`.
    if let Some(v) = field::<bool>(m, "ui", "show_bots") {
        out.show_bots = v;
    }
    if let Some(v) = field::<bool>(m, "ui", "show_bot_activity") {
        out.show_bot_activity = v;
    }
    if let Some(v) = field::<bool>(m, "ui", "show_agent_sessions") {
        out.show_agent_sessions = v;
    }
    if let Some(v) = field::<bool>(m, "ui", "notify_on_done") {
        out.notify_on_done = v;
    }
    if let Some(v) = field::<bool>(m, "ui", "show_tab_meta") {
        out.show_tab_meta = v;
    }
    for (key, (min, max, _), slot) in [
        ("corner_radius", UI_CORNER_RADIUS, &mut out.corner_radius),
        ("pane_padding", UI_PANE_PADDING, &mut out.pane_padding),
        ("sidebar_padding", UI_SIDEBAR_PADDING, &mut out.sidebar_padding),
        ("tab_bar_height", UI_TAB_BAR_HEIGHT, &mut out.tab_bar_height),
    ] {
        if let Some(v) = field::<f32>(m, "ui", key) {
            if v.is_finite() && (min..=max).contains(&v) {
                *slot = v;
            } else {
                warn(format!("invalid `ui.{key}`: must be within {min}..={max}; using default"));
            }
        }
    }
    if let Some(v) = field::<bool>(m, "ui", "show_claude_usage") {
        out.show_claude_usage = v;
    }
    if let Some(v) = field::<bool>(m, "ui", "show_clock") {
        out.show_clock = v;
    }
    if let Some(v) = field::<bool>(m, "ui", "mascot") {
        out.mascot = v;
    }
    if let Some(v) = field::<String>(m, "ui", "pane_border") {
        match v.as_str() {
            "normal" => out.pane_border = PaneBorder::Normal,
            "highlight" => out.pane_border = PaneBorder::Highlight,
            other => warn(format!("invalid `ui.pane_border`: `{other}` (expected normal|highlight); using default")),
        }
    }
    if let Some(v) = m.get("group_icons").filter(|v| !v.is_null()) {
        out.group_icons = crate::ui::agent_icons::parse_rules(v);
    }
    if let Some(v) = field::<f32>(m, "ui", "sidebar_width") {
        if v.is_finite() && (SIDEBAR_WIDTH_MIN..=SIDEBAR_WIDTH_MAX).contains(&v) {
            out.sidebar_width = v;
        } else {
            warn(format!(
                "invalid `ui.sidebar_width`: must be within {SIDEBAR_WIDTH_MIN}..={SIDEBAR_WIDTH_MAX}; using default"
            ));
        }
    }
}

fn read_session(m: &Mapping, out: &mut SessionConfig) {
    check_keys(m, "session.", &["restore", "restore_window", "resume_claude", "save_interval_secs"]);
    if let Some(v) = field::<bool>(m, "session", "restore") {
        out.restore = v;
    }
    if let Some(v) = field::<bool>(m, "session", "restore_window") {
        out.restore_window = v;
    }
    if let Some(v) = field::<bool>(m, "session", "resume_claude") {
        out.resume_claude = v;
    }
    if let Some(v) = positive_usize(m, "session", "save_interval_secs", SESSION_INTERVAL_MAX) {
        out.save_interval_secs = v as u64;
    }
}

fn read_ai(m: &Mapping, out: &mut AiConfig) {
    check_keys(m, "ai.", &["claude_skill"]);
    if let Some(sub) = section(m, "claude_skill") {
        check_keys(&sub, "ai.claude_skill.", &["install"]);
        if let Some(v) = field::<String>(&sub, "ai.claude_skill", "install") {
            match crate::skills::claude_skill::InstallMode::parse(&v) {
                Some(mode) => out.claude_skill_install = mode,
                None => warn(format!("invalid `ai.claude_skill.install`: `{v}` (expected ask|always|never); using default")),
            }
        }
    }
}

fn read_github(m: &Mapping, out: &mut GithubConfig) {
    check_keys(m, "github.", &["repos"]);
    if let Some(v) = field::<Vec<String>>(m, "github", "repos") {
        let mut repos: Vec<crate::github::gh_issues::RepoId> = Vec::new();
        for s in v {
            match crate::github::gh_issues::RepoId::parse(&s) {
                Some(r) if repos.iter().any(|o| o.key() == r.key()) => {} // a repeat is harmless
                Some(r) if repos.len() >= GITHUB_REPOS_MAX => {
                    warn(format!("`github.repos`: more than {GITHUB_REPOS_MAX} entries; `{r}` and the rest are ignored"));
                    break;
                }
                Some(r) => repos.push(r),
                None => warn(format!("invalid `github.repos` entry `{s}`: expected `owner/name`; ignored")),
            }
        }
        out.repos = repos;
    }
}

fn read_filetree(m: &Mapping, out: &mut FiletreeConfig) {
    check_keys(m, "filetree.", &["root", "show_hidden", "respect_gitignore", "max_entries"]);
    if let Some(v) = field::<String>(m, "filetree", "root") {
        let t = v.trim();
        if t.eq_ignore_ascii_case("auto") {
            out.root = None;
        } else {
            let p = expand_tilde(t);
            if p.is_absolute() {
                out.root = Some(p);
            } else {
                warn(format!("invalid `filetree.root`: `{v}` must be `auto` or an absolute path (~ allowed); using default"));
            }
        }
    }
    if let Some(v) = field::<bool>(m, "filetree", "show_hidden") {
        out.show_hidden = v;
    }
    if let Some(v) = field::<bool>(m, "filetree", "respect_gitignore") {
        out.respect_gitignore = v;
    }
    if let Some(v) = positive_usize(m, "filetree", "max_entries", FILETREE_MAX_ENTRIES_LIMIT) {
        out.max_entries = v;
    }
}

fn read_editor(m: &Mapping, out: &mut EditorConfig) {
    check_keys(
        m,
        "editor.",
        &["tab_width", "insert_spaces", "line_numbers", "wrap", "font", "open_split", "set_editor_env", "syntax_highlight", "syntax_max_bytes", "large_file_warn_bytes"],
    );
    if let Some(v) = nonneg_usize(m, "editor", "large_file_warn_bytes", LARGE_FILE_WARN_LIMIT) {
        out.large_file_warn_bytes = v;
    }
    if let Some(v) = field::<bool>(m, "editor", "syntax_highlight") {
        out.syntax_highlight = v;
    }
    if let Some(v) = positive_usize(m, "editor", "syntax_max_bytes", SYNTAX_MAX_BYTES_LIMIT) {
        out.syntax_max_bytes = v;
    }
    if let Some(v) = positive_usize(m, "editor", "tab_width", TAB_WIDTH_MAX) {
        out.tab_width = v;
    }
    if let Some(v) = field::<bool>(m, "editor", "insert_spaces") {
        out.insert_spaces = v;
    }
    if let Some(v) = field::<bool>(m, "editor", "line_numbers") {
        out.line_numbers = v;
    }
    if let Some(v) = field::<bool>(m, "editor", "wrap") {
        out.wrap = v;
    }
    if let Some(v) = field::<bool>(m, "editor", "set_editor_env") {
        out.set_editor_env = v;
    }
    if let Some(v) = field::<String>(m, "editor", "open_split") {
        match v.as_str() {
            "auto" => out.open_split = OpenSplit::Auto,
            "right" => out.open_split = OpenSplit::Right,
            "down" => out.open_split = OpenSplit::Down,
            "left" => out.open_split = OpenSplit::Left,
            "up" => out.open_split = OpenSplit::Up,
            other => warn(format!("invalid `editor.open_split`: `{other}` (expected auto|right|down|left|up); using default")),
        }
    }
    match m.get("font") {
        None | Some(Value::Null) => {}
        Some(Value::Mapping(fm)) => {
            check_keys(fm, "editor.font.", &["family", "size", "line_height"]);
            // Unset (or invalid) fields fall back to the terminal font.
            out.font = EditorFont {
                family: nonempty_string(fm, "editor.font", "family"),
                size: positive_f32(fm, "editor.font", "size"),
                line_height: positive_f32(fm, "editor.font", "line_height"),
            };
        }
        Some(_) => warn("invalid `editor.font`: must be a mapping; using the terminal font"),
    }
}

impl EditorConfig {
    /// (family, size, line_height multiplier) with the terminal font as the default.
    pub fn resolved_font(&self, term: &FontConfig) -> (String, f32, f32) {
        (
            self.font.family.clone().unwrap_or_else(|| term.family.clone()),
            self.font.size.unwrap_or(term.size),
            self.font.line_height.unwrap_or(term.line_height),
        )
    }
}

fn read_window(m: &Mapping, out: &mut WindowConfig) {
    check_keys(m, "window.", &["columns", "rows", "opacity", "blur", "titlebar_style", "background_image"]);
    if let Some(v) = positive_usize(m, "window", "columns", 1000) {
        out.columns = v;
    }
    if let Some(v) = positive_usize(m, "window", "rows", 1000) {
        out.rows = v;
    }
    if let Some(v) = unit_f32(m, "window", "opacity") {
        out.opacity = v;
    }
    if let Some(v) = field::<String>(m, "window", "titlebar_style") {
        match v.as_str() {
            "transparent" => out.titlebar_style = TitlebarStyle::Transparent,
            "hidden" => out.titlebar_style = TitlebarStyle::Hidden,
            other => warn(format!("invalid `window.titlebar_style`: `{other}` (expected transparent|hidden); using default")),
        }
    }
    if let Some(v) = field::<bool>(m, "window", "blur") {
        out.blur = v;
    }
    match m.get("background_image") {
        None | Some(Value::Null) => {}
        Some(Value::Mapping(bm)) => {
            check_keys(bm, "window.background_image.", &["path", "fit", "opacity"]);
            let sec = "window.background_image";
            let mut fit = ImageFit::Cover;
            if let Some(s) = field::<String>(bm, sec, "fit") {
                match s.as_str() {
                    "cover" => fit = ImageFit::Cover,
                    "contain" => fit = ImageFit::Contain,
                    "stretch" => fit = ImageFit::Stretch,
                    "center" => fit = ImageFit::Center,
                    _ => warn(format!(
                        "invalid `{sec}.fit`: `{s}` (expected cover|contain|stretch|center); using default"
                    )),
                }
            }
            let opacity = unit_f32(bm, sec, "opacity").unwrap_or(1.0);
            out.background_image = nonempty_string(bm, sec, "path").and_then(|v| {
                let p = expand_tilde(&v);
                match std::fs::File::open(&p) {
                    Ok(_) if p.is_file() => Some(BackgroundImage { path: p, fit, opacity }),
                    Ok(_) => {
                        warn(format!("invalid `{sec}.path`: {} is not a file; no background image", p.display()));
                        None
                    }
                    Err(e) => {
                        warn(format!("invalid `{sec}.path`: cannot read {}: {e}; no background image", p.display()));
                        None
                    }
                }
            });
        }
        Some(_) => warn("invalid `window.background_image`: must be a mapping; using default"),
    }
}

fn read_terminal(m: &Mapping, out: &mut TerminalConfig) {
    check_keys(
        m,
        "terminal.",
        &["shell", "args", "working_directory", "new_tab_cwd", "scrollback", "env"],
    );
    if let Some(v) = nonempty_string(m, "terminal", "shell") {
        out.shell = Some(v);
    }
    if let Some(v) = field::<Vec<String>>(m, "terminal", "args") {
        out.args = v;
    }
    if let Some(v) = nonempty_string(m, "terminal", "working_directory") {
        let p = if v == "~" {
            home().unwrap_or_else(|| PathBuf::from(&v))
        } else if let (Some(rest), Some(h)) = (v.strip_prefix("~/"), home()) {
            h.join(rest)
        } else {
            PathBuf::from(&v)
        };
        if p.is_dir() {
            out.working_directory = Some(p);
        } else {
            // `out` still holds the default (the home directory).
            warn(format!(
                "invalid `terminal.working_directory`: {} is not a directory; using the home directory",
                p.display()
            ));
        }
    }
    if let Some(v) = field::<String>(m, "terminal", "new_tab_cwd") {
        match v.as_str() {
            "fixed" => out.new_tab_cwd = NewTabCwd::Fixed,
            "inherit" => out.new_tab_cwd = NewTabCwd::Inherit,
            other => warn(format!("invalid `terminal.new_tab_cwd`: `{other}` (expected fixed|inherit); using default")),
        }
    }
    if let Some(v) = field::<usize>(m, "terminal", "scrollback") {
        if v <= 1_000_000 {
            out.scrollback = v;
        } else {
            warn("invalid `terminal.scrollback`: must be <= 1000000; using default");
        }
    }
    if let Some(env) = m.get("env").filter(|v| !v.is_null()) {
        match env {
            Value::Mapping(em) => {
                for (k, v) in em {
                    let val = match v {
                        Value::String(s) => Some(s.clone()),
                        Value::Number(n) => Some(n.to_string()),
                        Value::Bool(b) => Some(b.to_string()),
                        _ => None,
                    };
                    match (k.as_str(), val) {
                        (Some(k), Some(v)) if !k.is_empty() => {
                            out.env.insert(k.to_string(), v);
                        }
                        _ => warn(format!("invalid entry {k:?} in `terminal.env` (ignored)")),
                    }
                }
            }
            _ => warn("invalid `terminal.env`: must be a mapping of strings; using default"),
        }
    }
}

/// `theme_dirs:` of config.yaml: a list of directories (`~` expanded, relative to the config
/// directory `dir`). Entries that are not strings or not existing directories are skipped with a
/// warning. `dir == None` (no disk access) yields an empty list.
pub(crate) fn read_theme_dirs(v: Option<&Value>, dir: Option<&std::path::Path>) -> Vec<PathBuf> {
    let (Some(dir), Some(v)) = (dir, v) else { return Vec::new() };
    let items = match v {
        Value::Null => return Vec::new(),
        Value::Sequence(s) => s,
        _ => {
            warn("invalid `theme_dirs`: must be a list of directories; ignoring it");
            return Vec::new();
        }
    };
    let mut out = Vec::new();
    for (i, item) in items.iter().enumerate() {
        let Some(s) = item.as_str().map(str::trim).filter(|s| !s.is_empty()) else {
            warn(format!("invalid `theme_dirs[{i}]`: must be a non-empty string; skipping it"));
            continue;
        };
        let p = if s == "~" || s.starts_with("~/") { expand_tilde(s) } else { PathBuf::from(s) };
        let p = if p.is_absolute() { p } else { dir.join(p) };
        let p: PathBuf = p.components().collect(); // drop `./`
        if p.is_dir() {
            out.push(p);
        } else {
            warn(format!("invalid `theme_dirs[{i}]`: {} is not a directory; skipping it", p.display()));
        }
    }
    out
}

/// Parse a theme file into a config-shaped mapping. Accepts the new format
/// (ui/font/window/terminal/theme sections) and the legacy one (mode/foreground/
/// background/ansi at the top level; a `theme:` section wins over those).
fn theme_file_layer(text: &str, label: &str, dir: Option<&std::path::Path>) -> Result<Mapping, String> {
    let v: Value = serde_yaml_ng::from_str(text).map_err(|e| match e.location() {
        Some(l) => format!("{label}:{}:{}: {e}", l.line(), l.column()),
        None => format!("{label}: {e}"),
    })?;
    let m = match v {
        Value::Null => return Ok(Mapping::new()),
        Value::Mapping(m) => m,
        _ => return Err(format!("{label}: top level must be a mapping")),
    };
    let mut out = Mapping::new();
    let mut colors = Mapping::new();
    let mut section_colors = Mapping::new();
    for (k, v) in m {
        match k.as_str() {
            Some("font" | "window" | "terminal" | "ui" | "editor" | "startup" | "session" | "ai" | "filetree" | "github" | "keybindings") => {
                out.insert(k, v);
            }
            Some("mode" | "foreground" | "background" | "ansi") => {
                colors.insert(k, v);
            }
            Some("theme") => match v {
                Value::Mapping(tm) => section_colors = tm,
                Value::Null => {}
                _ => warn(format!("{label}: `theme` must be a mapping; ignored")),
            },
            Some(s) => warn(format!("{label}: unknown key `{s}` (ignored)")),
            None => warn(format!("{label}: non-string key (ignored)")),
        }
    }
    merge_maps(&mut colors, section_colors);
    if !colors.is_empty() {
        out.insert(Value::String("theme".into()), Value::Mapping(colors));
    }
    if let Some(d) = dir {
        absolutize_paths(&mut out, d);
    }
    Ok(out)
}

/// Resolve the theme file `spec` into a layer. Returns the file path to watch.
/// Missing file / syntax error => warning + empty layer (= embedded dark defaults);
/// a name that is no file anywhere uses the embedded theme of that name. `dir == None` => no disk access.
fn load_theme_layer(spec: &str, dir: Option<&std::path::Path>, theme_dirs: &[PathBuf]) -> (Mapping, Option<PathBuf>) {
    let spec = spec.trim();
    if spec.is_empty() {
        warn("invalid `theme`: empty; using default");
        return (Mapping::new(), None);
    }
    let cands: Vec<PathBuf> = dir.map(|d| crate::settings::themes::candidates(spec, d, theme_dirs).into_iter().map(|(_, p)| p).collect()).unwrap_or_default();
    for p in &cands {
        match std::fs::read_to_string(p) {
            Ok(text) => {
                let label = p.display().to_string();
                let layer = theme_file_layer(&text, &label, p.parent()).unwrap_or_else(|e| {
                    warn(format!("theme file error: {e}; using the embedded dark theme"));
                    Mapping::new()
                });
                return (layer, Some(p.clone()));
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                warn(format!("cannot read theme {}: {e}; using the embedded dark theme", p.display()));
                return (Mapping::new(), Some(p.clone()));
            }
        }
    }
    // Not found on disk: watch the first candidate so creating it triggers a reload.
    let watch = cands.first().cloned();
    let layer = match crate::settings::themes::embedded(spec) {
        Some(y) => theme_file_layer(y, "<embedded theme>", None).unwrap_or_default(),
        None => {
            if dir.is_some() {
                warn(format!("theme file `{spec}` not found; using the embedded dark theme"));
            } else {
                warn(format!("theme `{spec}` cannot be resolved here; using the embedded dark theme"));
            }
            Mapping::new()
        }
    };
    (layer, watch)
}

fn read_theme(m: &Mapping, sec: &str, out: &mut ThemeConfig) {
    check_keys(m, &format!("{sec}."), &["mode", "foreground", "background", "ansi", "editor", "filetree", "attention", "attention_done", "usage", "minimized", "surface_tint", "accent", "sidebar_text", "sidebar_text_dim", "sidebar_selected", "working", "sidebar_header", "sidebar_faint"]);
    if let Some(s) = field::<String>(m, sec, "mode") {
        match s.as_str() {
            "dark" => out.mode = ThemeModeSetting::Dark,
            "light" => out.mode = ThemeModeSetting::Light,
            "system" => out.mode = ThemeModeSetting::System,
            _ => warn(format!(
                "invalid `{sec}.mode`: `{s}` (expected dark|light|system); using default"
            )),
        }
    }
    if let Some(c) = color_field(m, sec, "foreground") {
        out.foreground = c;
    }
    if let Some(c) = color_field(m, sec, "background") {
        out.background = c;
    }
    read_editor_colors(m, sec, out);
    read_filetree_colors(m, sec, out);
    read_minimized_colors(m, sec, out);
    match color_field(m, sec, "attention") {
        Some(c) => out.attention = c,
        None if ["foreground", "background"].iter().any(|k| m.get(*k).is_some_and(|v| !v.is_null())) => {
            out.attention = derive_attention_color(out.foreground, out.background)
        }
        None => {}
    }
    match color_field(m, sec, "attention_done") {
        Some(c) => out.attention_done = c,
        None if ["foreground", "background"].iter().any(|k| m.get(*k).is_some_and(|v| !v.is_null())) => {
            out.attention_done = derive_attention_done_color(out.foreground, out.background)
        }
        None => {}
    }
    match color_field(m, sec, "usage") {
        Some(c) => out.usage = c,
        None if ["foreground", "background"].iter().any(|k| m.get(*k).is_some_and(|v| !v.is_null())) => {
            out.usage = derive_usage_color(out.foreground, out.background)
        }
        None => {}
    }
    if let Some(c) = color_field(m, sec, "surface_tint") {
        out.surface_tint = Some(c);
    }
    if let Some(c) = color_field(m, sec, "accent") {
        out.accent = Some(c);
    }
    if let Some(c) = color_field(m, sec, "sidebar_text") {
        out.sidebar_text = Some(c);
    }
    if let Some(c) = color_field(m, sec, "sidebar_text_dim") {
        out.sidebar_text_dim = Some(c);
    }
    if let Some(c) = color_field(m, sec, "sidebar_selected") {
        out.sidebar_selected = Some(c);
    }
    if let Some(c) = color_field(m, sec, "working") {
        out.working = Some(c);
    }
    if let Some(c) = color_field(m, sec, "sidebar_header") {
        out.sidebar_header = Some(c);
    }
    if let Some(c) = color_field(m, sec, "sidebar_faint") {
        out.sidebar_faint = Some(c);
    }
    match m.get("ansi") {
        None | Some(Value::Null) => {}
        Some(Value::Mapping(am)) => {
            check_keys(am, &format!("{sec}.ansi."), &["normal", "bright"]);
            for (key, base) in [("normal", 0usize), ("bright", 8)] {
                let Some(v) = am.get(key).filter(|v| !v.is_null()) else { continue };
                let Value::Sequence(seq) = v else {
                    warn(format!("invalid `{sec}.ansi.{key}`: must be a list; using default"));
                    continue;
                };
                if seq.len() > 8 {
                    warn(format!("`{sec}.ansi.{key}` has more than 8 entries; extras ignored"));
                }
                for (i, item) in seq.iter().take(8).enumerate() {
                    if item.is_null() {
                        continue;
                    }
                    match item.as_str().and_then(parse_color) {
                        Some(c) => out.ansi[base + i] = c,
                        None => warn(format!(
                            "invalid `{sec}.ansi.{key}[{i}]`: {item:?} is not #rrggbb; using default"
                        )),
                    }
                }
            }
        }
        Some(_) => warn(format!("invalid `{sec}.ansi`: must be a mapping (normal/bright); using default")),
    }
}

/// Editor colors: an explicit `theme.editor.*` wins; otherwise, when this layer
/// sets the foreground/background (e.g. a legacy theme file without editor
/// colors), they are derived from those so a light theme never inherits dark
/// editor colors; otherwise the current value (embedded default) stays.
fn read_editor_colors(m: &Mapping, sec: &str, out: &mut ThemeConfig) {
    let em = match m.get("editor") {
        None | Some(Value::Null) => None,
        Some(Value::Mapping(em)) => {
            check_keys(
                em,
                &format!("{sec}.editor."),
                &["line_number", "current_line", "selection", "cursor", "search_match", "search_current", "syntax"],
            );
            Some(em)
        }
        Some(_) => {
            warn(format!("invalid `{sec}.editor`: must be a mapping; using default"));
            None
        }
    };
    let colors_changed = ["foreground", "background"].iter().any(|k| m.get(*k).is_some_and(|v| !v.is_null()));
    let d = derive_editor_colors(out.foreground, out.background);
    let sec = format!("{sec}.editor");
    let pick = |key: &str, cur: &mut u32, derived: u32| {
        match em.and_then(|em| color_field(em, &sec, key)) {
            Some(c) => *cur = c,
            None if colors_changed => *cur = derived,
            None => {}
        }
    };
    pick("line_number", &mut out.editor.line_number, d.line_number);
    pick("current_line", &mut out.editor.current_line, d.current_line);
    pick("selection", &mut out.editor.selection, d.selection);
    pick("cursor", &mut out.editor.cursor, d.cursor);
    pick("search_match", &mut out.editor.search_match, d.search_match);
    pick("search_current", &mut out.editor.search_current, d.search_current);

    // syntax: per category; a legacy layer that sets fg/bg gets the matching built-in palette.
    let sm = match em.and_then(|em| em.get("syntax")) {
        None | Some(Value::Null) => None,
        Some(Value::Mapping(sm)) => {
            let keys: Vec<&str> = CATS.iter().map(|c| c.key()).collect();
            check_keys(sm, &format!("{sec}.syntax."), &keys);
            Some(sm)
        }
        Some(_) => {
            warn(format!("invalid `{sec}.syntax`: must be a mapping; using default"));
            None
        }
    };
    for c in CATS {
        let i = c.index();
        match sm.and_then(|sm| color_field(sm, &format!("{sec}.syntax"), c.key())) {
            Some(v) => out.editor.syntax.0[i] = Some(v),
            None if colors_changed => out.editor.syntax.0[i] = d.syntax.0[i],
            None => {}
        }
    }
}

/// `theme.filetree.*`: same rule as the editor colors (explicit wins; a layer that sets
/// foreground/background without them gets colors derived from those).
fn read_filetree_colors(m: &Mapping, sec: &str, out: &mut ThemeConfig) {
    let fm = match m.get("filetree") {
        None | Some(Value::Null) => None,
        Some(Value::Mapping(fm)) => {
            check_keys(fm, &format!("{sec}.filetree."), &["foreground", "directory", "selection", "active_file", "muted", "git_modified", "git_added"]);
            Some(fm)
        }
        Some(_) => {
            warn(format!("invalid `{sec}.filetree`: must be a mapping; using default"));
            None
        }
    };
    let colors_changed = ["foreground", "background"].iter().any(|k| m.get(*k).is_some_and(|v| !v.is_null()));
    let d = derive_filetree_colors(out.foreground, out.background);
    let sec = format!("{sec}.filetree");
    let pick = |key: &str, cur: &mut u32, derived: u32| match fm.and_then(|fm| color_field(fm, &sec, key)) {
        Some(c) => *cur = c,
        None if colors_changed => *cur = derived,
        None => {}
    };
    pick("foreground", &mut out.filetree.foreground, d.foreground);
    pick("directory", &mut out.filetree.directory, d.directory);
    pick("selection", &mut out.filetree.selection, d.selection);
    pick("active_file", &mut out.filetree.active_file, d.active_file);
    pick("muted", &mut out.filetree.muted, d.muted);
    pick("git_modified", &mut out.filetree.git_modified, d.git_modified);
    pick("git_added", &mut out.filetree.git_added, d.git_added);
}

/// `theme.minimized.*`: same rule as `filetree` (explicit wins; a layer that sets foreground/background
/// without them gets colors derived from those).
fn read_minimized_colors(m: &Mapping, sec: &str, out: &mut ThemeConfig) {
    let mm = match m.get("minimized") {
        None | Some(Value::Null) => None,
        Some(Value::Mapping(mm)) => {
            check_keys(mm, &format!("{sec}.minimized."), &["background", "foreground"]);
            Some(mm)
        }
        Some(_) => {
            warn(format!("invalid `{sec}.minimized`: must be a mapping; using default"));
            None
        }
    };
    let colors_changed = ["foreground", "background"].iter().any(|k| m.get(*k).is_some_and(|v| !v.is_null()));
    let d = derive_minimized_colors(out.foreground, out.background);
    let sec = format!("{sec}.minimized");
    let pick = |key: &str, cur: &mut u32, derived: u32| match mm.and_then(|mm| color_field(mm, &sec, key)) {
        Some(c) => *cur = c,
        None if colors_changed => *cur = derived,
        None => {}
    };
    pick("background", &mut out.minimized.background, d.background);
    pick("foreground", &mut out.minimized.foreground, d.foreground);
}

/// Minimized-pane bar colors: the background nudged toward the foreground, text slightly dimmed.
pub fn derive_minimized_colors(fg: u32, bg: u32) -> MinimizedColors {
    MinimizedColors { background: mix_rgb(bg, fg, 0.12), foreground: mix_rgb(bg, fg, 0.7) }
}

/// Attention colour (amber) derived from the background's lightness.
pub fn derive_attention_color(_fg: u32, bg: u32) -> u32 {
    let light = (((bg >> 16) & 0xff) * 299 + ((bg >> 8) & 0xff) * 587 + (bg & 0xff) * 114) > 128_000;
    if light { 0x9a6700 } else { 0xe3b341 }
}

/// "Finished, waiting for input" colour (blue), cooler and calmer than the amber attention colour.
pub fn derive_attention_done_color(_fg: u32, bg: u32) -> u32 {
    let light = (((bg >> 16) & 0xff) * 299 + ((bg >> 8) & 0xff) * 587 + (bg & 0xff) * 114) > 128_000;
    if light { 0x0969da } else { 0x58a6ff }
}

/// Status bar usage colour (blue / teal) derived from the background's lightness.
pub fn derive_usage_color(_fg: u32, bg: u32) -> u32 {
    let light = (((bg >> 16) & 0xff) * 299 + ((bg >> 8) & 0xff) * 587 + (bg & 0xff) * 114) > 128_000;
    if light { 0x0969da } else { 0x56b6c2 }
}

/// File tree colors derived from the terminal's foreground/background.
pub fn derive_filetree_colors(fg: u32, bg: u32) -> FiletreeColors {
    let light = (((bg >> 16) & 0xff) * 299 + ((bg >> 8) & 0xff) * 587 + (bg & 0xff) * 114) > 128_000;
    FiletreeColors {
        foreground: fg,
        directory: if light { 0x0550ae } else { 0x569cd6 },
        selection: mix_rgb(bg, fg, 0.14),
        active_file: if light { 0x953800 } else { 0xe5c07b },
        muted: mix_rgb(bg, fg, 0.5),
        git_modified: if light { 0x9a6700 } else { 0xe2c08d },
        git_added: if light { 0x1a7f37 } else { 0x73c991 },
    }
}

pub fn mix_rgb(a: u32, b: u32, t: f32) -> u32 {
    let ch = |sh: u32| {
        let (x, y) = (((a >> sh) & 0xff) as f32, ((b >> sh) & 0xff) as f32);
        (x + (y - x) * t).round() as u32
    };
    (ch(16) << 16) | (ch(8) << 8) | ch(0)
}

/// Editor colors derived from the terminal's foreground/background.
pub fn derive_editor_colors(fg: u32, bg: u32) -> EditorColors {
    EditorColors {
        line_number: mix_rgb(bg, fg, 0.45),
        current_line: mix_rgb(bg, fg, 0.07),
        selection: mix_rgb(bg, 0x3b8eea, 0.4),
        cursor: fg,
        search_match: mix_rgb(bg, 0xe5a50a, 0.3),
        search_current: mix_rgb(bg, 0xe5a50a, 0.6),
        syntax: derive_syntax_colors(bg),
    }
}

/// Built-in palette matching the background's lightness.
pub fn derive_syntax_colors(bg: u32) -> SyntaxColors {
    let lum = ((bg >> 16) & 0xff) * 299 + ((bg >> 8) & 0xff) * 587 + (bg & 0xff) * 114; // x1000, 0..255000
    let p = if lum > 128_000 { &LIGHT_SYNTAX } else { &DARK_SYNTAX };
    SyntaxColors(p.map(Some))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schema_file_is_written_and_refreshed() {
        let dir = std::env::temp_dir().join(format!("mt-schema-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        write_schema_into(&dir);
        let f = dir.join(SCHEMA_FILE);
        assert_eq!(std::fs::read_to_string(&f).unwrap(), crate::settings::schema::schema_text());
        std::fs::write(&f, "stale").unwrap(); // an app update overwrites an outdated copy
        write_schema_into(&dir);
        assert_eq!(std::fs::read_to_string(&f).unwrap(), crate::settings::schema::schema_text());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn first_run_files_point_the_editor_at_the_schema() {
        assert!(INITIAL_CONFIG_YAML.starts_with("# yaml-language-server: $schema=./config.schema.json\n"));
        assert!(DARK_THEME_YAML.starts_with("# yaml-language-server: $schema=../config.schema.json\n"));
        assert!(LIGHT_THEME_YAML.starts_with("# yaml-language-server: $schema=../config.schema.json\n"));
    }

    #[test]
    fn embedded_yaml_is_complete_and_valid() {
        let c = Config::default();
        assert_eq!(c.font.family, "Menlo");
        assert_eq!(c.font.fallback, vec!["Symbols Nerd Font Mono".to_string()]);
        assert_eq!((c.font.size, c.font.line_height), (11.0, 1.2));
        assert_eq!(c.ui.sidebar_width, 200.0);
        assert_eq!((c.window.columns, c.window.rows), (129, 31));
        assert_eq!((c.window.opacity, c.window.blur), (1.0, false));
        assert!(c.window.background_image.is_none());
        assert_eq!(c.terminal.working_directory, home().filter(|h| h.is_dir()));
        assert_eq!(c.terminal.scrollback, 10_000);
        assert_eq!(c.terminal.env["TERM"], "xterm-256color");
        assert_eq!(c.terminal.env["COLORTERM"], "truecolor");
        assert_eq!(c.theme.mode, ThemeModeSetting::Dark);
        assert_eq!((c.theme.foreground, c.theme.background), (0xd4d4d4, 0x1e1e1e));
        assert_eq!(c.theme.ansi[1], 0xcd3131);
        assert_eq!(c.theme.ansi[15], 0xffffff);
        assert!(c.theme.ansi[1..].iter().all(|&x| x != 0));
    }

    #[test]
    fn syntax_error_is_err_in_strict_mode() {
        assert!(parse_strict("font: [", "t", Config::default(), None).is_err());
        assert!(parse_strict("- a\n- b", "t", Config::default(), None).is_err());
        assert!(parse_strict("", "t", Config::default(), None).is_ok());
    }

    #[test]
    fn mascot_defaults_off_and_parses() {
        assert!(!Config::default().ui.mascot);
        assert!(parse("ui:\n  mascot: true\n", "t").ui.mascot);
        assert!(!parse("ui:\n  mascot: 3\n", "t").ui.mascot);
    }

    #[test]
    fn new_tab_cwd_parses_and_rejects_bad_values() {
        assert_eq!(Config::default().terminal.new_tab_cwd, NewTabCwd::Fixed);
        assert_eq!(parse("terminal:\n  new_tab_cwd: inherit\n", "t").terminal.new_tab_cwd, NewTabCwd::Inherit);
        assert_eq!(parse("terminal:\n  new_tab_cwd: fixed\n", "t").terminal.new_tab_cwd, NewTabCwd::Fixed);
        assert_eq!(parse("terminal:\n  new_tab_cwd: sideways\n", "t").terminal.new_tab_cwd, NewTabCwd::Fixed);
        assert_eq!(parse("terminal:\n  new_tab_cwd: 3\n", "t").terminal.new_tab_cwd, NewTabCwd::Fixed);
    }

    #[test]
    fn show_tab_meta_defaults_off_and_parses() {
        assert!(!Config::default().ui.show_tab_meta);
        assert!(parse("ui:\n  show_tab_meta: true\n", "t").ui.show_tab_meta);
        assert!(!parse("ui:\n  show_tab_meta: 3\n", "t").ui.show_tab_meta);
    }

    #[test]
    fn group_tabs_defaults_off_and_parses() {
        assert!(!Config::default().ui.group_tabs);
        assert!(!parse("ui:\n  show_group_icons: true\n", "t").ui.group_tabs);
        assert!(parse("ui:\n  group_tabs: true\n", "t").ui.group_tabs);
        assert!(!parse("ui:\n  group_tabs: 3\n", "t").ui.group_tabs);
    }

    #[test]
    fn invalid_working_directory_falls_back_to_default() {
        let d = Config::default().terminal.working_directory;
        let c = parse("terminal:\n  working_directory: /no/such/dir/xyz\n", "t");
        assert_eq!(c.terminal.working_directory, d);
        let c = parse("terminal:\n  working_directory: /tmp\n", "t");
        assert_eq!(c.terminal.working_directory, Some(PathBuf::from("/tmp")));
    }

    #[test]
    fn keybindings_defaults_overrides_disable_and_fallback() {
        use crate::settings::keymap::{resolve_conflicts, ACTIONS};
        let d = Config::default().keybindings;
        for a in ACTIONS {
            assert!(d.map.contains_key(a.name), "default for {} missing", a.name);
        }
        // the shipped defaults have no duplicate keys
        let mut again = d.clone();
        resolve_conflicts(&mut again, &ACTIONS.iter().map(|a| a.name).collect());
        assert_eq!(d, again);
        // the light theme ships the same keys
        assert_eq!(parse(LIGHT_THEME_YAML, "light").keybindings, d);
        assert_eq!(d.keys("new_tab"), ["cmd-t"]);
        assert_eq!(d.keys("next_tab"), ["shift-cmd-]", "ctrl-tab"]);
        assert!(d.keys("reveal_in_tree").is_empty());

        let c = parse(
            "keybindings:\n  new_tab: cmd-n\n  terminal_clear: ~\n  close_pane: bogus-key\n  nope: cmd-x\n  quit: [cmd-q, cmd-alt-q]\n",
            "t",
        )
        .keybindings;
        assert_eq!(c.keys("new_tab"), ["cmd-n"]);
        assert!(c.keys("terminal_clear").is_empty(), "null disables");
        assert_eq!(c.keys("close_pane"), ["cmd-w"], "invalid => default");
        assert_eq!(c.keys("quit"), ["cmd-q", "alt-cmd-q"]);
        assert_eq!(c.keys("split_right"), ["cmd-d"], "untouched stay default");
        // a key taken by the user is removed from the default holder
        let c = parse("keybindings:\n  new_group: cmd-t\n", "t").keybindings;
        assert_eq!(c.keys("new_group"), ["cmd-t"]);
        assert!(c.keys("new_tab").is_empty());
    }

    #[test]
    fn sidebar_width_validation() {
        assert_eq!(parse("ui:\n  sidebar_width: 260\n", "t").ui.sidebar_width, 260.0);
        for bad in ["50", "9999", "abc", "-1"] {
            let c = parse(&format!("ui:\n  sidebar_width: {bad}\n"), "t");
            assert_eq!(c.ui.sidebar_width, 200.0, "{bad}");
        }
    }

    // --- theme files ---

    fn tmpdir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("mt-theme-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("themes/builtin")).unwrap();
        d
    }

    fn parse_in(text: &str, dir: &std::path::Path) -> Config {
        parse_with(text, "t", Config::default(), Some(dir))
    }

    #[test]
    fn embedded_defaults_match_dark_theme_and_initial_config_is_minimal() {
        // the initial config.yaml only references the dark theme
        assert!(INITIAL_CONFIG_YAML.lines().any(|l| l == "theme: dark.yaml"));
        let v: Value = serde_yaml_ng::from_str(INITIAL_CONFIG_YAML).unwrap();
        assert_eq!(v.as_mapping().unwrap().len(), 1);
        // hermetic default: no disk access, dark colors
        let c = Config::default();
        assert!(c.theme_source.is_none());
        assert_eq!((c.theme.foreground, c.theme.background), (0xd4d4d4, 0x1e1e1e));
        // dark/light files are complete: every section and key is present
        for (file, y) in crate::settings::themes::BUILTIN_THEMES {
            let name = *file;
            let v: Value = serde_yaml_ng::from_str(y).unwrap();
            let m = v.as_mapping().unwrap();
            for (sec, keys) in [
                // `tab_layout` is deliberately not in the themes (see `layer_tab_layout`).
                ("ui", &["sidebar_width", "show_group_icons", "group_tabs", "show_bots", "show_bot_activity", "notify_on_done", "show_tab_meta", "corner_radius", "pane_padding", "sidebar_padding", "tab_bar_height", "show_claude_usage", "show_clock", "pane_border", "group_icons"][..]),
                (
                    "editor",
                    &["tab_width", "insert_spaces", "line_numbers", "wrap", "open_split", "set_editor_env", "syntax_highlight", "syntax_max_bytes", "large_file_warn_bytes"],
                ),
                ("filetree", &["root", "show_hidden", "respect_gitignore", "max_entries"]),
                ("font", &["family", "fallback", "size", "line_height"]),
                ("window", &["columns", "rows", "opacity", "blur"]),
                ("terminal", &["working_directory", "new_tab_cwd", "scrollback", "env"]),
                ("theme", &["mode", "foreground", "background", "ansi", "attention", "attention_done", "usage", "minimized"]),
            ] {
                let s = m.get(sec).and_then(|s| s.as_mapping()).unwrap_or_else(|| panic!("{name}: {sec}"));
                for k in keys {
                    assert!(s.contains_key(*k), "{name}: {sec}.{k}");
                }
            }
            let ed = m["theme"]["editor"].as_mapping().unwrap_or_else(|| panic!("{name}: theme.editor"));
            for k in ["line_number", "current_line", "selection", "cursor", "search_match", "search_current"] {
                assert!(ed.contains_key(k), "{name}: theme.editor.{k}");
            }
            let ft = m["theme"]["filetree"].as_mapping().unwrap_or_else(|| panic!("{name}: theme.filetree"));
            for k in ["foreground", "directory", "selection", "active_file", "muted", "git_modified", "git_added"] {
                assert!(ft.contains_key(k), "{name}: theme.filetree.{k}");
            }
            let sy = ed["syntax"].as_mapping().unwrap_or_else(|| panic!("{name}: theme.editor.syntax"));
            for c in CATS {
                assert!(sy.contains_key(c.key()), "{name}: theme.editor.syntax.{}", c.key());
            }
        }
        // every embedded theme is selectable by name and carries its own colors/mode
        for (file, _) in crate::settings::themes::BUILTIN_THEMES {
            let n = file.trim_end_matches(".yaml");
            let c = parse(&format!("theme: {n}\n"), "t");
            assert_eq!((c.font.size, c.window.columns, c.terminal.scrollback), (11.0, 129, 10_000), "{n}");
            if n != "dark" && n != "dark-glass" && n != "modern-roomy" {
                assert_ne!((c.theme.foreground, c.theme.background), (0xd4d4d4, 0x1e1e1e), "{n}");
            }
        }
        let g = parse("theme: dark-glass\n", "t");
        assert_eq!((g.window.opacity, g.window.blur), (0.6, true));
        assert_eq!((g.theme.foreground, g.theme.background), (0xd4d4d4, 0x1e1e1e));
        // light = dark except the colors
        let l = parse("theme: light\n", "t");
        assert_eq!(l.theme.mode, ThemeModeSetting::Light);
        assert_eq!((l.theme.foreground, l.theme.background), (0x1f2328, 0xffffff));
        assert_eq!((l.font.size, l.window.columns, l.terminal.scrollback), (11.0, 129, 10_000));
    }

    #[test]
    fn precedence_defaults_theme_config() {
        let d = tmpdir("prec");
        std::fs::write(
            d.join("themes/t.yaml"),
            "font:\n  size: 15\n  family: Courier\nwindow:\n  opacity: 0.8\nterminal:\n  scrollback: 500\n  env:\n    A: \"1\"\n    B: \"2\"\nui:\n  sidebar_width: 300\ntheme:\n  background: \"#101010\"\n  ansi:\n    normal: [\"#010101\"]\n",
        )
        .unwrap();
        let c = parse_in("theme: t.yaml\n", &d);
        // theme beats embedded defaults
        assert_eq!((c.font.size, c.font.family.as_str()), (15.0, "Courier"));
        assert_eq!((c.window.opacity, c.terminal.scrollback, c.ui.sidebar_width), (0.8, 500, 300.0));
        assert_eq!(c.theme.background, 0x101010);
        assert_eq!(c.window.columns, 129); // untouched => default
        // config.yaml keys beat the theme, key by key; maps merge, lists replace
        let c = parse_in(
            "theme: t.yaml\nfont:\n  size: 9\nterminal:\n  env:\n    B: \"x\"\n    C: \"3\"\n",
            &d,
        );
        assert_eq!((c.font.size, c.font.family.as_str()), (9.0, "Courier"));
        assert_eq!(c.terminal.env["A"], "1");
        assert_eq!(c.terminal.env["B"], "x");
        assert_eq!(c.terminal.env["C"], "3");
        assert_eq!(c.terminal.env["TERM"], "xterm-256color"); // default entries stay
        let c = parse_in("theme: t.yaml\nfont:\n  fallback: [X]\n", &d);
        assert_eq!(c.font.fallback, vec!["X".to_string()]);
        // inline `theme:` map in config.yaml overrides the theme file's colors
        let c = parse_in("theme: t.yaml\n", &d);
        assert_eq!(c.theme.background, 0x101010);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn complete_legacy_config_wins_over_theme() {
        let d = tmpdir("legacy-cfg");
        std::fs::write(d.join("themes/light.yaml"), LIGHT_THEME_YAML).unwrap();
        let c = parse_in(
            "theme: light.yaml\nfont:\n  size: 12\nwindow:\n  columns: 100\n",
            &d,
        );
        assert_eq!((c.font.size, c.window.columns), (12.0, 100));
        assert_eq!(c.theme.background, 0xffffff);
        // legacy: no string theme, inline map only
        let c = parse_in("theme:\n  background: \"#123456\"\n", &d);
        assert_eq!(c.theme.background, 0x123456);
        assert!(c.theme_source.is_none());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn legacy_theme_file_is_still_accepted() {
        let d = tmpdir("legacy-file");
        std::fs::write(
            d.join("themes/old.yaml"),
            "mode: light\nforeground: \"#111111\"\nbackground: \"#eeeeee\"\nansi:\n  normal: [\"#010101\"]\n",
        )
        .unwrap();
        let c = parse_in("theme: old.yaml\n", &d);
        assert_eq!(c.theme.mode, ThemeModeSetting::Light);
        assert_eq!((c.theme.foreground, c.theme.background), (0x111111, 0xeeeeee));
        assert_eq!((c.theme.ansi[0], c.theme.ansi[1]), (0x010101, 0xcd3131));
        // a `theme:` section wins over top-level legacy keys
        std::fs::write(
            d.join("themes/mix.yaml"),
            "foreground: \"#111111\"\nbackground: \"#222222\"\ntheme:\n  background: \"#333333\"\n",
        )
        .unwrap();
        let c = parse_in("theme: mix.yaml\n", &d);
        assert_eq!((c.theme.foreground, c.theme.background), (0x111111, 0x333333));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn relative_paths_resolve_against_the_defining_file() {
        let d = tmpdir("rel");
        std::fs::create_dir_all(d.join("sub")).unwrap();
        std::fs::write(d.join("sub/bg.png"), b"x").unwrap();
        std::fs::write(d.join("cfg.png"), b"x").unwrap();
        std::fs::write(
            d.join("sub/t.yaml"),
            "window:\n  background_image:\n    path: ./bg.png\n    fit: contain\n",
        )
        .unwrap();
        let c = parse_in("theme: ./sub/t.yaml\n", &d);
        let bg = c.window.background_image.expect("bg");
        assert_eq!(bg.path, d.join("sub").join("./bg.png"));
        assert_eq!(bg.fit, ImageFit::Contain);
        // config.yaml's relative path is relative to the config dir and overrides only `path`
        let c = parse_in(
            "theme: ./sub/t.yaml\nwindow:\n  background_image:\n    path: cfg.png\n",
            &d,
        );
        let bg = c.window.background_image.expect("bg");
        assert_eq!(bg.path, d.join("cfg.png"));
        assert_eq!(bg.fit, ImageFit::Contain);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn invalid_values_in_a_full_theme_fall_back_per_item() {
        let d = tmpdir("badfull");
        std::fs::write(
            d.join("themes/b.yaml"),
            "font:\n  size: -3\n  family: Hack\nwindow:\n  opacity: 7\n  columns: 90\nui:\n  sidebar_width: 5\nunknown_top: 1\n",
        )
        .unwrap();
        let c = parse_in("theme: b.yaml\n", &d);
        assert_eq!((c.font.size, c.font.family.as_str()), (11.0, "Hack"));
        assert_eq!((c.window.opacity, c.window.columns), (1.0, 90));
        assert_eq!(c.ui.sidebar_width, 200.0);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn theme_path_resolution() {
        use crate::settings::themes::{candidates, Kind};
        let d = std::path::Path::new("/cfg");
        let paths = |spec: &str| candidates(spec, d, &[]).into_iter().map(|c| c.1).collect::<Vec<_>>();
        // bare names: themes/ then themes/builtin/
        assert_eq!(
            paths("dark.yaml"),
            vec![PathBuf::from("/cfg/themes/dark.yaml"), PathBuf::from("/cfg/themes/builtin/dark.yaml")]
        );
        assert_eq!(paths("dark").len(), 6);
        assert_eq!(paths("dark")[..3], [PathBuf::from("/cfg/themes/dark.yaml"), PathBuf::from("/cfg/themes/dark.yml"), PathBuf::from("/cfg/themes/dark")]);
        assert_eq!(paths("./my.yaml"), vec![PathBuf::from("/cfg/./my.yaml")]);
        assert_eq!(paths("/abs/x.yaml"), vec![PathBuf::from("/abs/x.yaml")]);
        assert!(candidates("/abs/x.yaml", d, &[]).iter().all(|c| c.0 == Kind::Path));
        if let Some(h) = home() {
            assert_eq!(paths("~/t/x.yaml"), vec![h.join("t/x.yaml")]);
        }
        assert_eq!(config_dir(std::path::Path::new("config.yaml")), PathBuf::from("."));
        assert_eq!(config_dir(std::path::Path::new("/a/b/config.yaml")), PathBuf::from("/a/b"));
    }

    fn theme_text(bg: &str) -> String {
        format!("theme:\n  background: \"{bg}\"\n")
    }

    #[test]
    fn theme_name_lookup_follows_the_priority_order() {
        let d = tmpdir("prio");
        let extra = d.join("extra");
        std::fs::create_dir_all(&extra).unwrap();
        let bg = |cfg: &str| parse_in(cfg, &d).theme.background;
        let cfg = "theme: t\ntheme_dirs: [./extra]\n";
        // nothing on disk => unknown name falls back to the defaults (with a warning)
        assert_eq!(bg(cfg), 0x1e1e1e);
        std::fs::write(d.join("themes/builtin/t.yaml"), theme_text("#010101")).unwrap();
        assert_eq!(bg(cfg), 0x010101);
        std::fs::write(d.join("themes/t.yaml"), theme_text("#020202")).unwrap();
        assert_eq!(bg(cfg), 0x020202);
        std::fs::write(extra.join("t.yaml"), theme_text("#030303")).unwrap();
        assert_eq!(bg(cfg), 0x030303);
        // without theme_dirs the user's themes/ wins again
        assert_eq!(bg("theme: t\n"), 0x020202);
        // explicit paths are unchanged
        assert_eq!(bg("theme: ./themes/builtin/t.yaml\n"), 0x010101);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn builtin_dir_shadows_embedded_and_user_copy_shadows_builtin() {
        let d = tmpdir("shadow");
        // embedded light
        assert_eq!(parse_in("theme: light\n", &d).theme.background, 0xffffff);
        std::fs::write(d.join("themes/builtin/light.yaml"), theme_text("#0a0a0a")).unwrap();
        assert_eq!(parse_in("theme: light\n", &d).theme.background, 0x0a0a0a);
        // an old generated copy in themes/ keeps working as the user's theme
        std::fs::write(d.join("themes/light.yaml"), LIGHT_THEME_YAML.replace("#ffffff", "#fefefe")).unwrap();
        let c = parse_in("theme: light.yaml\n", &d);
        assert_eq!(c.theme.background, 0xfefefe);
        assert_eq!(c.theme_source, Some(d.join("themes/light.yaml")));
        // removing it falls back to the builtin copy
        std::fs::remove_file(d.join("themes/light.yaml")).unwrap();
        assert_eq!(parse_in("theme: light\n", &d).theme.background, 0x0a0a0a);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn theme_dirs_are_validated() {
        let d = tmpdir("tdirs");
        std::fs::create_dir_all(d.join("a")).unwrap();
        std::fs::write(d.join("a/x.yaml"), theme_text("#040404")).unwrap();
        std::fs::write(d.join("afile"), "").unwrap();
        let (c, w) = capture_warnings(|| {
            parse_in("theme: x\ntheme_dirs: [./missing, ./a, afile, 5, \"\"]\n", &d)
        });
        assert_eq!(c.theme_dirs, vec![d.join("./a")]);
        assert_eq!(c.theme.background, 0x040404);
        assert_eq!(w.iter().filter(|m| m.contains("theme_dirs")).count(), 4, "{w:?}");
        assert!(w.iter().any(|m| m.contains("theme_dirs[0]") && m.contains("not a directory")));
        // wrong type => ignored with a warning
        let (c, w) = capture_warnings(|| parse_in("theme_dirs: nope\n", &d));
        assert!(c.theme_dirs.is_empty());
        assert!(w.iter().any(|m| m.contains("`theme_dirs`")));
        // absolute entries work too and no warning for valid input
        let abs = format!("theme_dirs: [{:?}]\n", d.join("a").display().to_string());
        let (c, w) = capture_warnings(|| parse_in(&abs, &d));
        assert_eq!((c.theme_dirs.len(), w.len()), (1, 0), "{w:?}");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn string_theme_reads_file_and_map_stays_inline() {
        let d = tmpdir("file");
        std::fs::write(
            d.join("themes/mine.yaml"),
            "mode: light\nforeground: \"#111111\"\nbackground: \"#eeeeee\"\nansi:\n  normal: [\"#010101\"]\n",
        )
        .unwrap();
        let c = parse_in("theme: mine.yaml\n", &d);
        assert_eq!(c.theme.mode, ThemeModeSetting::Light);
        assert_eq!((c.theme.foreground, c.theme.background), (0x111111, 0xeeeeee));
        assert_eq!(c.theme.ansi[0], 0x010101);
        assert_eq!(c.theme.ansi[1], 0xcd3131); // unset => dark default
        assert_eq!(c.theme_source, Some(d.join("themes/mine.yaml")));
        // ./ is relative to the config directory, extension may be omitted
        std::fs::write(d.join("rel.yaml"), "foreground: \"#222222\"\n").unwrap();
        assert_eq!(parse_in("theme: ./rel\n", &d).theme.foreground, 0x222222);
        // legacy map form is unchanged
        let m = parse_in("theme:\n  foreground: \"#333333\"\n  ansi:\n    bright: [\"#444444\"]\n", &d);
        assert_eq!(m.theme.foreground, 0x333333);
        assert_eq!(m.theme.ansi[8], 0x444444);
        assert!(m.theme_source.is_none());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn invalid_theme_values_fall_back_per_item() {
        let d = tmpdir("bad");
        std::fs::write(
            d.join("themes/bad.yaml"),
            "mode: purple\nforeground: red\nbackground: \"#abcdef\"\nansi:\n  normal: [\"#zzzzzz\", \"#020202\"]\n",
        )
        .unwrap();
        let c = parse_in("theme: bad.yaml\n", &d);
        assert_eq!(c.theme.mode, ThemeModeSetting::Dark);
        assert_eq!(c.theme.foreground, 0xd4d4d4);
        assert_eq!(c.theme.background, 0xabcdef);
        assert_eq!((c.theme.ansi[0], c.theme.ansi[1]), (0x000000, 0x020202));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn missing_or_broken_theme_falls_back() {
        let d = tmpdir("missing");
        // unknown missing file => embedded dark, path still watched
        let c = parse_in("theme: nope.yaml\n", &d);
        assert_eq!(c.theme.background, 0x1e1e1e);
        assert_eq!(c.theme_source, Some(d.join("themes/nope.yaml")));
        // missing dark/light on disk => embedded ones
        assert_eq!(parse_in("theme: light.yaml\n", &d).theme.background, 0xffffff);
        assert_eq!(parse_in("theme: dark\n", &d).theme.background, 0x1e1e1e);
        // syntax error / wrong top level => embedded dark (even for a light base)
        std::fs::write(d.join("themes/broken.yaml"), "mode: [\n").unwrap();
        assert_eq!(parse_in("theme: broken.yaml\n", &d).theme.background, 0x1e1e1e);
        std::fs::write(d.join("themes/list.yaml"), "- a\n").unwrap();
        assert_eq!(parse_in("theme: list.yaml\n", &d).theme.background, 0x1e1e1e);
        // a real file on disk wins over the embedded one
        std::fs::write(d.join("themes/light.yaml"), "background: \"#fafafa\"\n").unwrap();
        assert_eq!(parse_in("theme: light.yaml\n", &d).theme.background, 0xfafafa);
        // wrong type
        assert_eq!(parse_in("theme: 5\n", &d).theme.background, 0x1e1e1e);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn first_run_files_are_minimal_config_and_full_themes() {
        let d = tmpdir("first");
        let cfg = d.join("config.yaml");
        write_default_if_missing(&cfg);
        write_default_themes(&d);
        assert_eq!(std::fs::read_to_string(&cfg).unwrap(), INITIAL_CONFIG_YAML);
        // themes/ itself stays empty: the app's copies live in themes/builtin/
        assert!(!d.join("themes/dark.yaml").exists());
        assert!(d.join("themes/builtin/dark.yaml").is_file());
        // the generated set loads cleanly and equals the defaults / light colors
        let c = load(&cfg, false);
        assert_eq!(c.theme_source, Some(d.join("themes/builtin/dark.yaml")));
        assert_eq!((c.font.size, c.window.columns, c.theme.background), (11.0, 129, 0x1e1e1e));
        let l = parse_in("theme: light.yaml\n", &d);
        assert_eq!((l.theme.mode, l.theme.background), (ThemeModeSetting::Light, 0xffffff));
        assert_eq!((l.font.family.as_str(), l.window.rows, l.ui.sidebar_width), ("Menlo", 31, 200.0));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn default_themes_are_written_without_overwriting_user_files() {
        let d = tmpdir("write");
        std::fs::write(d.join("themes/dark.yaml"), "# mine\n").unwrap();
        write_default_themes(&d);
        assert_eq!(std::fs::read_to_string(d.join("themes/dark.yaml")).unwrap(), "# mine\n");
        assert!(!d.join("themes/light.yaml").exists());
        assert!(d.join("themes/builtin/light.yaml").is_file());
        let _ = std::fs::remove_dir_all(&d);
    }

    // --- editor ---

    #[test]
    fn editor_defaults_come_from_the_embedded_theme() {
        let c = Config::default();
        assert_eq!((c.editor.tab_width, c.editor.insert_spaces), (2, true));
        assert_eq!((c.editor.line_numbers, c.editor.wrap), (true, false));
        assert_eq!(c.editor.font, EditorFont::default());
        // font unset => the terminal font
        assert_eq!(c.editor.resolved_font(&c.font), ("Menlo".to_string(), 11.0, 1.2));
        let e = c.theme.editor;
        assert_eq!((e.line_number, e.current_line, e.selection, e.cursor), (0x858585, 0x2a2d2e, 0x264f78, 0xaeafad));
        assert_eq!((e.search_match, e.search_current), (0x613214, 0x9e6a03));
        let l = parse("theme: light\n", "t");
        assert_eq!(l.theme.editor.current_line, 0xf6f8fa);
        assert_eq!(l.theme.editor.cursor, 0x1f2328);
    }

    #[test]
    fn editor_section_parses_and_overrides() {
        let c = parse(
            "editor:\n  tab_width: 2\n  insert_spaces: false\n  line_numbers: false\n  wrap: true\n  font:\n    family: Courier\n    size: 14\n",
            "t",
        );
        assert_eq!((c.editor.tab_width, c.editor.insert_spaces, c.editor.line_numbers, c.editor.wrap), (2, false, false, true));
        assert_eq!(c.editor.resolved_font(&c.font), ("Courier".to_string(), 14.0, 1.2));
        assert_eq!(c.font.size, 11.0); // the terminal font is untouched
    }

    #[test]
    fn invalid_editor_values_fall_back_per_item() {
        let c = parse(
            "editor:\n  tab_width: 0\n  insert_spaces: maybe\n  line_numbers: false\n  wrap: 3\n  font:\n    size: -1\n    family: Hack\n",
            "t",
        );
        assert_eq!((c.editor.tab_width, c.editor.insert_spaces, c.editor.line_numbers, c.editor.wrap), (2, true, false, false));
        assert_eq!((c.editor.font.family.as_deref(), c.editor.font.size), (Some("Hack"), None));
        for bad in ["17", "-2", "x", "1.5"] {
            assert_eq!(parse(&format!("editor:\n  tab_width: {bad}\n"), "t").editor.tab_width, 2, "{bad}");
        }
        assert_eq!(parse("editor:\n  tab_width: 16\n", "t").editor.tab_width, 16);
        // wrong container types
        assert_eq!(parse("editor: 5\n", "t").editor.tab_width, 2);
        assert_eq!(parse("editor:\n  font: 5\n", "t").editor.font, EditorFont::default());
    }

    #[test]
    fn mt_edit_settings_default_parse_and_fall_back() {
        let c = Config::default();
        assert_eq!((c.editor.open_split, c.editor.set_editor_env), (OpenSplit::Auto, false));
        let c = parse("editor:\n  open_split: right\n", "t");
        assert_eq!(c.editor.open_split, OpenSplit::Right);
        let c = parse("editor:\n  open_split: auto\n", "t");
        assert_eq!(c.editor.open_split, OpenSplit::Auto);
        let c = parse("editor:\n  open_split: down\n  set_editor_env: true\n", "t");
        assert_eq!((c.editor.open_split, c.editor.set_editor_env), (OpenSplit::Down, true));
        // invalid values fall back per item
        let c = parse("editor:\n  open_split: sideways\n  set_editor_env: maybe\n  wrap: true\n", "t");
        assert_eq!((c.editor.open_split, c.editor.set_editor_env, c.editor.wrap), (OpenSplit::Auto, false, true));
        assert_eq!(parse("editor:\n  open_split: 3\n", "t").editor.open_split, OpenSplit::Auto);
    }

    #[test]
    fn mt_edit_settings_precedence_defaults_theme_config() {
        let d = tmpdir("mtedit-prec");
        std::fs::write(d.join("themes/t.yaml"), "editor:\n  open_split: down\n  set_editor_env: true\n").unwrap();
        let c = parse_in("theme: t.yaml\n", &d);
        assert_eq!((c.editor.open_split, c.editor.set_editor_env), (OpenSplit::Down, true));
        // config.yaml wins key by key; the other key still comes from the theme
        let c = parse_in("theme: t.yaml\neditor:\n  open_split: right\n", &d);
        assert_eq!((c.editor.open_split, c.editor.set_editor_env), (OpenSplit::Right, true));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn density_settings_default_to_the_current_look_and_are_range_checked() {
        let c = Config::default();
        assert_eq!((c.ui.corner_radius, c.ui.pane_padding, c.ui.sidebar_padding, c.ui.tab_bar_height), (12.0, 6.0, 12.0, 42.0));
        let c = parse("ui:\n  corner_radius: 0\n  pane_padding: 6\n  sidebar_padding: 12\n  tab_bar_height: 42\n", "t");
        assert_eq!((c.ui.corner_radius, c.ui.pane_padding, c.ui.sidebar_padding, c.ui.tab_bar_height), (0.0, 6.0, 12.0, 42.0));
        for (key, bad) in [("corner_radius", "17"), ("corner_radius", "-1"), ("pane_padding", "25"), ("sidebar_padding", "-3"), ("tab_bar_height", "29"), ("tab_bar_height", "57"), ("tab_bar_height", "tall")] {
            let (c, w) = capture_warnings(|| parse(&format!("ui:\n  {key}: {bad}\n"), "t"));
            assert_eq!((c.ui.corner_radius, c.ui.pane_padding, c.ui.sidebar_padding, c.ui.tab_bar_height), (12.0, 6.0, 12.0, 42.0), "{key}: {bad}");
            assert!(w.iter().any(|m| m.contains(key)), "{key}: {bad}: {w:?}");
        }
        // config.yaml still wins: writing the old values brings the old look back, under any theme.
        for name in ["dark", "solarized-dark", "solarized-light"] {
            let u = parse(&format!("theme: {name}\nui:\n  corner_radius: 7\n  pane_padding: 1\n  sidebar_padding: 8\n  tab_bar_height: 38\n"), "t").ui;
            assert_eq!((u.corner_radius, u.pane_padding, u.sidebar_padding, u.tab_bar_height), (7.0, 1.0, 8.0, 38.0), "{name}");
        }
        let u = parse("ui:\n  corner_radius: 7\n", "t").ui; // no theme = dark
        assert_eq!((u.corner_radius, u.pane_padding), (7.0, 6.0));
        // The roomy density (12 / 6 / 12 / 42) is the default of dark, solarized-dark, solarized-light and
        // modern-roomy; cyberpunk has its own density (3 / 6 / 10 / 38); the other nine themes keep the
        // previous one (7 / 1 / 8 / 38).
        for name in crate::settings::themes::embedded_names() {
            let u = parse(&format!("theme: {name}\n"), "t").ui;
            let got = (u.corner_radius, u.pane_padding, u.sidebar_padding, u.tab_bar_height);
            let roomy = ["dark", "solarized-dark", "solarized-light", "modern-roomy"].contains(&name.as_str());
            let want = if name == "cyberpunk" {
                (3.0, 6.0, 10.0, 38.0)
            } else if roomy {
                (12.0, 6.0, 12.0, 42.0)
            } else {
                (7.0, 1.0, 8.0, 38.0)
            };
            assert_eq!(got, want, "{name}");
        }
    }

    /// `cyberpunk` tints the sidebar surfaces (`surface_tint`) and has its own accent; no other built-in theme does,
    /// so their surfaces keep blending toward white / black and the accent stays the built-in blue.
    #[test]
    fn only_cyberpunk_tints_surfaces_and_sets_an_accent() {
        let (t, w) = capture_warnings(|| parse("theme:\n  surface_tint: \"#112233\"\n  accent: nope\n", "t").theme);
        assert_eq!((t.surface_tint, t.accent), (Some(0x112233), None), "a bad colour is ignored");
        assert!(w.iter().any(|m| m.contains("accent")), "{w:?}");
        for name in crate::settings::themes::embedded_names() {
            let t = parse(&format!("theme: {name}\n"), "t").theme;
            if name == "cyberpunk" {
                assert_eq!((t.surface_tint, t.accent), (Some(0x6d74f5), Some(0x00f0ff)));
            } else {
                assert_eq!((t.surface_tint, t.accent), (None, None), "{name}");
            }
        }
    }

    /// `sidebar_text` / `sidebar_text_dim` are optional: only `cyberpunk` sets them, so every other built-in theme keeps
    /// the computed sidebar text. The cyberpunk pair stays AA (4.5:1) on the surfaces the sidebar is drawn on.
    #[test]
    fn only_cyberpunk_sets_sidebar_text_colours() {
        let (t, w) = capture_warnings(|| parse("theme:\n  sidebar_text: \"#e0ffff\"\n  sidebar_text_dim: nope\n", "t").theme);
        assert_eq!((t.sidebar_text, t.sidebar_text_dim), (Some(0xe0ffff), None), "a bad colour is ignored");
        assert!(w.iter().any(|m| m.contains("sidebar_text_dim")), "{w:?}");
        let lin = |c: u32| {
            let f = |sh: u32| {
                let x = ((c >> sh) & 0xff) as f32 / 255.0;
                if x <= 0.03928 { x / 12.92 } else { ((x + 0.055) / 1.055).powf(2.4) }
            };
            0.2126 * f(16) + 0.7152 * f(8) + 0.0722 * f(0)
        };
        let contrast = |a: u32, b: u32| (lin(a).max(lin(b)) + 0.05) / (lin(a).min(lin(b)) + 0.05);
        let mix = |a: u32, b: u32, t: f32| {
            let ch = |sh: u32| {
                let (x, y) = (((a >> sh) & 0xff) as f32, ((b >> sh) & 0xff) as f32);
                (x + (y - x) * t).round() as u32
            };
            (ch(16) << 16) | (ch(8) << 8) | ch(0)
        };
        for name in crate::settings::themes::embedded_names() {
            let t = parse(&format!("theme: {name}\n"), "t").theme;
            if name == "cyberpunk" {
                assert_eq!((t.sidebar_text, t.sidebar_text_dim), (Some(0xe0ffff), Some(0x5ee6f2)));
                let towards = t.surface_tint.unwrap();
                for s in [0.0, 0.07, 0.12, 0.20, 0.30] {
                    let bg = mix(t.background, towards, s);
                    for c in [t.sidebar_text.unwrap(), t.sidebar_text_dim.unwrap()] {
                        assert!(contrast(c, bg) >= 4.5, "{c:06x} on {bg:06x}: {}", contrast(c, bg));
                    }
                }
            } else {
                assert_eq!((t.sidebar_text, t.sidebar_text_dim), (None, None), "{name}");
            }
        }
    }

    /// `modern-roomy` also states tab_layout / show_tab_meta / wrap; a config.yaml still wins layer by layer, so an
    /// existing `group_tabs: true` keeps the title bar tabs, and the other built-in themes are unchanged.
    #[test]
    fn modern_roomy_theme_defaults_and_overrides() {
        let c = parse("theme: modern-roomy\n", "t");
        assert_eq!((c.ui.tab_layout, c.ui.show_tab_meta, c.editor.wrap), (TabLayout::Sidebar, true, true));
        assert_eq!((c.window.titlebar_style, c.ui.show_bot_activity), (TitlebarStyle::Hidden, true));
        assert_eq!(parse("theme: modern-roomy\nwindow:\n  titlebar_style: transparent\n", "t").window.titlebar_style, TitlebarStyle::Transparent);
        // The owner's config.yaml (group_tabs: true, mascot: true) is not overridden by the theme's tab_layout.
        let c = parse("theme: modern-roomy\nui:\n  group_tabs: true\n  mascot: true\n", "t");
        assert_eq!((c.ui.tab_layout, c.ui.group_tabs, c.ui.mascot), (TabLayout::Titlebar, true, true));
        let c = parse("theme: modern-roomy\nui:\n  tab_layout: titlebar\n  show_tab_meta: false\neditor:\n  wrap: false\n", "t");
        assert_eq!((c.ui.tab_layout, c.ui.show_tab_meta, c.editor.wrap), (TabLayout::Titlebar, false, false));
        // Every other built-in theme keeps the old defaults (cyberpunk also shows the tab meta line, for its HUD rows).
        for name in crate::settings::themes::embedded_names().into_iter().filter(|n| n != "modern-roomy") {
            let c = parse(&format!("theme: {name}\n"), "t");
            assert_eq!((c.ui.tab_layout, c.ui.show_tab_meta, c.editor.wrap), (TabLayout::Sidebar, name == "cyberpunk", false), "{name}");
        }
    }

    #[test]
    fn titlebar_style_defaults_to_the_current_look_and_rejects_bad_values() {
        assert_eq!(Config::default().window.titlebar_style, TitlebarStyle::Transparent);
        assert_eq!(parse("window:\n  titlebar_style: hidden\n", "t").window.titlebar_style, TitlebarStyle::Hidden);
        assert_eq!(parse("window:\n  titlebar_style: transparent\n", "t").window.titlebar_style, TitlebarStyle::Transparent);
        // `native` is not offered (it would need a restart): warned about, default kept.
        for bad in ["native", "tabs", "1", "true"] {
            let (c, w) = capture_warnings(|| parse(&format!("window:\n  titlebar_style: {bad}\n"), "t"));
            assert_eq!(c.window.titlebar_style, TitlebarStyle::Transparent, "{bad}");
            assert!(w.iter().any(|m| m.contains("titlebar_style")), "{bad}: {w:?}");
        }
        // Every built-in theme but `modern-roomy` and `cyberpunk` keeps the default look, and config.yaml can still switch it.
        for name in crate::settings::themes::embedded_names() {
            let want = if name == "modern-roomy" || name == "cyberpunk" { TitlebarStyle::Hidden } else { TitlebarStyle::Transparent };
            assert_eq!(parse(&format!("theme: {name}\n"), "t").window.titlebar_style, want, "{name}");
            assert_eq!(parse(&format!("theme: {name}\nwindow:\n  titlebar_style: hidden\n"), "t").window.titlebar_style, TitlebarStyle::Hidden, "{name}");
        }
    }

    #[test]
    fn tab_layout_defaults_to_sidebar_and_group_tabs_still_reads() {
        let c = Config::default();
        assert_eq!((c.ui.tab_layout, c.ui.group_tabs), (TabLayout::Sidebar, false));
        for (yaml, want) in [
            ("ui:\n  tab_layout: titlebar\n", TabLayout::Titlebar),
            ("ui:\n  tab_layout: sidebar\n", TabLayout::Sidebar),
            ("ui:\n  group_tabs: true\n", TabLayout::Titlebar),
            ("ui:\n  group_tabs: false\n", TabLayout::Sidebar),
            // Same file: tab_layout wins over the deprecated key.
            ("ui:\n  tab_layout: sidebar\n  group_tabs: true\n", TabLayout::Sidebar),
            ("ui:\n  tab_layout: titlebar\n  group_tabs: false\n", TabLayout::Titlebar),
        ] {
            let c = parse(yaml, "t");
            assert_eq!(c.ui.tab_layout, want, "{yaml}");
            assert_eq!(c.ui.group_tabs, want == TabLayout::Titlebar, "{yaml}");
        }
        // Invalid values warn and fall back to the default.
        assert_eq!(parse("ui:\n  tab_layout: tall\n", "t").ui.tab_layout, TabLayout::Sidebar);
        assert_eq!(parse("ui:\n  tab_layout: 3\n", "t").ui.tab_layout, TabLayout::Sidebar);
        // ... and an invalid `tab_layout` leaves a valid `group_tabs` of the same file in charge.
        assert_eq!(parse("ui:\n  tab_layout: tall\n  group_tabs: true\n", "t").ui.tab_layout, TabLayout::Titlebar);
        // Neither key is an unknown-key warning.
        let (_, warnings) = capture_warnings(|| parse("ui:\n  tab_layout: titlebar\n  group_tabs: true\n", "t"));
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    /// The owner's config.yaml (`group_tabs: true`, `mascot: true`) must look the same under every built-in
    /// theme, each of which writes `group_tabs: false`.
    #[test]
    fn config_yaml_group_tabs_beats_every_builtin_theme() {
        for name in crate::settings::themes::embedded_names() {
            let c = parse(&format!("theme: {name}\nui:\n  group_tabs: true\n  mascot: true\n"), "t");
            assert_eq!(c.ui.tab_layout, TabLayout::Titlebar, "{name}");
            assert!(c.ui.group_tabs && c.ui.mascot, "{name}");
            // Not writing it leaves the theme's value (sidebar).
            assert_eq!(parse(&format!("theme: {name}\n"), "t").ui.tab_layout, TabLayout::Sidebar, "{name}");
            // config.yaml's new key beats the theme as well, and so does `sidebar` over a theme's `titlebar`.
            assert_eq!(parse(&format!("theme: {name}\nui:\n  tab_layout: titlebar\n"), "t").ui.tab_layout, TabLayout::Titlebar, "{name}");
        }
    }

    #[test]
    fn tab_layout_resolves_by_layer_not_by_key() {
        let d = std::env::temp_dir().join(format!("mt-tablayout-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("themes")).unwrap();
        // A theme asking for tabs in the title bar (by either key) ...
        std::fs::write(d.join("themes/a.yaml"), "ui:\n  group_tabs: true\n").unwrap();
        std::fs::write(d.join("themes/b.yaml"), "ui:\n  tab_layout: titlebar\n").unwrap();
        for t in ["a", "b"] {
            assert_eq!(parse_in(&format!("theme: {t}.yaml\n"), &d).ui.tab_layout, TabLayout::Titlebar, "{t}");
            // ... is overridden by config.yaml, whichever key config.yaml uses.
            assert_eq!(parse_in(&format!("theme: {t}.yaml\nui:\n  group_tabs: false\n"), &d).ui.tab_layout, TabLayout::Sidebar, "{t}");
            assert_eq!(parse_in(&format!("theme: {t}.yaml\nui:\n  tab_layout: sidebar\n"), &d).ui.tab_layout, TabLayout::Sidebar, "{t}");
            // config.yaml that writes neither key leaves the theme's choice.
            assert_eq!(parse_in(&format!("theme: {t}.yaml\nui:\n  mascot: true\n"), &d).ui.tab_layout, TabLayout::Titlebar, "{t}");
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn pane_border_default_values_and_precedence() {
        assert_eq!(Config::default().ui.pane_border, PaneBorder::Normal);
        assert_eq!(parse("ui:\n  pane_border: highlight\n", "t").ui.pane_border, PaneBorder::Highlight);
        for bad in ["thick", "true", "3"] {
            assert_eq!(parse(&format!("ui:\n  pane_border: {bad}\n"), "t").ui.pane_border, PaneBorder::Normal, "{bad}");
        }
        // config.yaml wins over the theme, in both directions
        let d = tmpdir("pane-border-prec");
        std::fs::write(d.join("themes/t.yaml"), "ui:\n  pane_border: highlight\n").unwrap();
        assert_eq!(parse_in("theme: t.yaml\n", &d).ui.pane_border, PaneBorder::Highlight);
        assert_eq!(parse_in("theme: t.yaml\nui:\n  pane_border: normal\n", &d).ui.pane_border, PaneBorder::Normal);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn editor_precedence_defaults_theme_config() {
        let d = tmpdir("editor-prec");
        std::fs::write(
            d.join("themes/t.yaml"),
            "editor:\n  tab_width: 8\n  wrap: true\n  font:\n    size: 13\ntheme:\n  editor:\n    selection: \"#112233\"\n    cursor: \"#ff0000\"\n",
        )
        .unwrap();
        let c = parse_in("theme: t.yaml\n", &d);
        assert_eq!((c.editor.tab_width, c.editor.wrap, c.editor.insert_spaces), (8, true, true));
        assert_eq!(c.editor.font.size, Some(13.0));
        assert_eq!((c.theme.editor.selection, c.theme.editor.cursor), (0x112233, 0xff0000));
        assert_eq!(c.theme.editor.current_line, 0x2a2d2e); // unset => embedded default
        // config.yaml wins key by key
        let c = parse_in("theme: t.yaml\neditor:\n  tab_width: 3\n", &d);
        assert_eq!((c.editor.tab_width, c.editor.wrap), (3, true));
        assert_eq!((c.theme.editor.selection, c.theme.editor.cursor), (0x112233, 0xff0000));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn editor_colors_are_derived_for_legacy_themes_and_invalid_ones_fall_back() {
        let d = tmpdir("editor-legacy");
        // legacy light theme without editor colors must not inherit the dark ones
        std::fs::write(d.join("themes/old.yaml"), "mode: light\nforeground: \"#111111\"\nbackground: \"#f0f0f0\"\n").unwrap();
        let c = parse_in("theme: old.yaml\n", &d);
        assert_eq!(c.theme.editor, derive_editor_colors(0x111111, 0xf0f0f0));
        assert_eq!(c.theme.editor.cursor, 0x111111);
        assert!(c.theme.editor.current_line > 0xdddddd);
        // an inline override of only the background derives against the new background too
        let c = parse_in("theme:\n  background: \"#ffffff\"\n  foreground: \"#000000\"\n", &d);
        assert_eq!(c.theme.editor, derive_editor_colors(0x000000, 0xffffff));
        // explicit values still win over derivation
        let c = parse_in("theme:\n  background: \"#ffffff\"\n  editor:\n    cursor: \"#abcdef\"\n", &d);
        assert_eq!(c.theme.editor.cursor, 0xabcdef);
        // invalid color => derived/default, others untouched
        let c = parse("theme:\n  editor:\n    selection: red\n    cursor: \"#010203\"\n", "t");
        assert_eq!((c.theme.editor.selection, c.theme.editor.cursor), (0x264f78, 0x010203));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn default_startup_has_standard_and_settings_groups() {
        use crate::settings::startup::Layout;
        let c = Config::default();
        let s = c.startup.as_ref().unwrap();
        assert_eq!(s.groups.len(), 2);
        assert_eq!(s.groups[0].name.as_deref(), Some("標準"));
        assert_eq!(s.groups[1].name.as_deref(), Some("設定"));
        assert_eq!(s.active_group, 0); // 標準 is selected at launch
        match &s.groups[0].tabs[0].layout {
            Layout::Pane(p) => assert_eq!((p.cwd.clone(), p.editor.clone()), (home(), None)),
            l => panic!("{l:?}"),
        }
        match &s.groups[1].tabs[0].layout {
            Layout::Split { dir, children, .. } => {
                assert_eq!(*dir, crate::settings::startup::SplitDir::Right);
                let (Layout::Pane(l), Layout::Pane(r)) = (&children[0], &children[1]) else { panic!() };
                let d = home().unwrap().join(".config/minimal-terminal");
                if d.is_dir() {
                    assert_eq!(l.cwd.as_ref(), Some(&d));
                }
                assert_eq!(r.editor.as_ref(), Some(&d.join("config.yaml")));
            }
            l => panic!("{l:?}"),
        }
    }

    #[test]
    fn explicit_startup_is_not_default_and_unset_keeps_default() {
        let dir = tmpdir("startup-default-flag");
        // nothing written / theme without startup => the embedded default stays
        assert!(parse_in("theme: dark.yaml\n", &dir).startup_is_default);
        assert!(parse_in("font:\n  size: 12\n", &dir).startup_is_default);
        // the generated dark theme carries the same layout => still the default
        assert!(parse("theme: dark.yaml\n", "t").startup_is_default);
        // user-written (even a single group) => explicit
        let c = parse_in("startup:\n  groups:\n    - {name: Mine}\n", &dir);
        assert!(!c.startup_is_default);
        assert_eq!(c.startup.unwrap().groups.len(), 1);
        // a theme's own startup is explicit too
        std::fs::write(dir.join("themes/t.yaml"), "startup:\n  groups:\n    - {name: T}\n").unwrap();
        assert!(!parse_in("theme: t.yaml\n", &dir).startup_is_default);
    }

    #[test]
    fn startup_path_vars_expand() {
        let h = Some(PathBuf::from("/home/u"));
        let f = Some(PathBuf::from("/cfg/my.yaml"));
        let d = Some(PathBuf::from("/cfg"));
        let x = |v: &str| expand_path_vars_with(v, h.clone(), f.clone(), d.clone());
        assert_eq!(x("~"), PathBuf::from("/home/u"));
        assert_eq!(x("~/a"), PathBuf::from("/home/u/a"));
        assert_eq!(x("$HOME/a"), PathBuf::from("/home/u/a"));
        assert_eq!(x("${HOME}"), PathBuf::from("/home/u"));
        assert_eq!(x("${config_dir}/themes"), PathBuf::from("/cfg/themes"));
        assert_eq!(x("${config_file}"), PathBuf::from("/cfg/my.yaml"));
        assert_eq!(x("$HOMEX/a"), PathBuf::from("$HOMEX/a")); // not a leading component
        assert_eq!(x("/abs/p"), PathBuf::from("/abs/p"));
    }

    #[test]
    fn startup_default_absent_and_theme_config_merge() {
        // embedded default has the 標準 + 設定 layout
        assert!(Config::default().startup.is_some() && Config::default().startup_is_default);
        let dir = tmpdir("startup-merge");
        std::fs::create_dir_all(dir.join("themes")).unwrap();
        std::fs::write(
            dir.join("themes/t.yaml"),
            "startup:\n  groups:\n    - {name: FromTheme}\n    - {name: Second}\n",
        )
        .unwrap();
        // theme only
        let c = parse_in("theme: t.yaml\n", &dir);
        assert_eq!(c.startup.as_ref().unwrap().groups.len(), 2);
        // config.yaml wins; lists are replaced, not merged
        let c = parse_in("theme: t.yaml\nstartup:\n  groups:\n    - {name: Mine}\n", &dir);
        let s = c.startup.unwrap();
        assert_eq!(s.groups.len(), 1);
        assert_eq!(s.groups[0].name.as_deref(), Some("Mine"));
        // invalid => legacy
        let c = parse_in("startup:\n  groups: []\n", &dir);
        assert!(c.startup.is_none());
    }

    #[test]
    fn session_defaults_validation_and_layering() {
        let d = Config::default().session;
        assert_eq!(d, SessionConfig { restore: true, restore_window: true, resume_claude: true, save_interval_secs: 2 });
        // config.yaml alone
        let c = parse("session:\n  restore: false\n  save_interval_secs: 10\n", "t");
        assert_eq!(c.session, SessionConfig { restore: false, restore_window: true, resume_claude: true, save_interval_secs: 10 });
        // invalid items fall back individually
        for bad in ["0", "99999", "abc", "-3"] {
            let c = parse(&format!("session:\n  restore: false\n  save_interval_secs: {bad}\n"), "t");
            assert_eq!(c.session, SessionConfig { restore: false, restore_window: true, resume_claude: true, save_interval_secs: 2 }, "{bad}");
        }
        assert!(parse("session:\n  restore: maybe\n", "t").session.restore);
        // restore_window: default on, switchable, invalid value keeps the default
        assert!(!parse("session:\n  restore_window: false\n", "t").session.restore_window);
        assert!(parse("session:\n  restore_window: maybe\n", "t").session.restore_window);
        assert!(parse("session:\n  restore: false\n", "t").session.restore_window);
        // theme file < config.yaml, key by key
        let dir = tmpdir("session-merge");
        std::fs::write(dir.join("themes/t.yaml"), "session:\n  restore: false\n  save_interval_secs: 7\n").unwrap();
        let c = parse_in("theme: t.yaml\n", &dir);
        assert_eq!(c.session, SessionConfig { restore: false, restore_window: true, resume_claude: true, save_interval_secs: 7 });
        let c = parse_in("theme: t.yaml\nsession:\n  restore: true\n", &dir);
        assert_eq!(c.session, SessionConfig { restore: true, restore_window: true, resume_claude: true, save_interval_secs: 7 });
        let _ = std::fs::remove_dir_all(&dir);
        // both embedded themes document the same defaults
        for y in [DARK_THEME_YAML, LIGHT_THEME_YAML] {
            let c = parse_with(y, "t", Config::default(), None);
            assert_eq!(c.session, d);
            let v: Value = serde_yaml_ng::from_str(y).unwrap();
            assert_eq!(v["session"]["restore"], Value::Bool(true));
        }
    }

    // --- syntax / search colors and editor.syntax_* ---

    fn yaml_syntax(name: &str, y: &str) -> Vec<(String, u32)> {
        let v: Value = serde_yaml_ng::from_str(y).unwrap();
        let sy = v["theme"]["editor"]["syntax"].as_mapping().unwrap_or_else(|| panic!("{name}: syntax"));
        CATS.iter().map(|c| (c.key().to_string(), parse_color(sy[c.key()].as_str().unwrap()).unwrap())).collect()
    }

    #[test]
    fn syntax_defaults_and_palettes_match_the_theme_files() {
        let c = Config::default();
        assert_eq!((c.editor.syntax_highlight, c.editor.syntax_max_bytes), (true, 1_048_576));
        let dark: Vec<Option<u32>> = yaml_syntax("dark", DARK_THEME_YAML).into_iter().map(|(_, v)| Some(v)).collect();
        let light: Vec<Option<u32>> = yaml_syntax("light", LIGHT_THEME_YAML).into_iter().map(|(_, v)| Some(v)).collect();
        assert_eq!(c.theme.editor.syntax.0.to_vec(), dark);
        assert_eq!(parse("theme: light\n", "t").theme.editor.syntax.0.to_vec(), light);
        // the code palettes (used for legacy themes) never drift from the files
        assert_eq!(derive_syntax_colors(0x1e1e1e).0.to_vec(), dark);
        assert_eq!(derive_syntax_colors(0xffffff).0.to_vec(), light);
        assert_eq!(c.theme.editor.syntax.get(Cat::Keyword), Some(0x569cd6));
        assert_eq!(parse("theme: light\n", "t").theme.editor.search_current, 0xffd04d);
    }

    #[test]
    fn syntax_section_overrides_per_category_and_falls_back() {
        let c = parse(
            "theme:\n  editor:\n    search_match: \"#010203\"\n    syntax:\n      keyword: \"#ff0000\"\n      string: red\n      bogus: \"#00ff00\"\n",
            "t",
        );
        let e = c.theme.editor;
        assert_eq!(e.syntax.get(Cat::Keyword), Some(0xff0000));
        assert_eq!(e.syntax.get(Cat::String), Some(0xce9178)); // invalid => default
        assert_eq!(e.syntax.get(Cat::Comment), Some(0x6a9955)); // unset => default
        assert_eq!((e.search_match, e.search_current), (0x010203, 0x9e6a03));
        // a non-mapping syntax is ignored
        assert_eq!(parse("theme:\n  editor:\n    syntax: 5\n", "t").theme.editor.syntax.get(Cat::Keyword), Some(0x569cd6));
    }

    #[test]
    fn legacy_themes_get_a_palette_matching_their_background() {
        let d = tmpdir("syntax-legacy");
        std::fs::write(d.join("themes/oldlight.yaml"), "mode: light\nforeground: \"#111111\"\nbackground: \"#f0f0f0\"\n").unwrap();
        let c = parse_in("theme: oldlight.yaml\n", &d);
        assert_eq!(c.theme.editor.syntax, derive_syntax_colors(0xf0f0f0));
        assert_eq!(c.theme.editor.syntax.get(Cat::Keyword), Some(0xcf222e)); // light palette, not dark
        std::fs::write(d.join("themes/olddark.yaml"), "foreground: \"#eeeeee\"\nbackground: \"#101010\"\n").unwrap();
        let c = parse_in("theme: olddark.yaml\n", &d);
        assert_eq!(c.theme.editor.syntax.get(Cat::Keyword), Some(0x569cd6));
        // an explicit category wins over the derived palette
        let c = parse_in("theme:\n  background: \"#ffffff\"\n  editor:\n    syntax:\n      keyword: \"#123456\"\n", &d);
        assert_eq!(c.theme.editor.syntax.get(Cat::Keyword), Some(0x123456));
        assert_eq!(c.theme.editor.syntax.get(Cat::String), Some(0x0a3069));
        // theme file syntax is kept when config.yaml only overrides one category
        std::fs::write(d.join("themes/t.yaml"), "theme:\n  editor:\n    syntax:\n      keyword: \"#aa0000\"\n      type: \"#00aa00\"\n").unwrap();
        let c = parse_in("theme: t.yaml\n", &d);
        assert_eq!((c.theme.editor.syntax.get(Cat::Keyword), c.theme.editor.syntax.get(Cat::Type)), (Some(0xaa0000), Some(0x00aa00)));
        assert_eq!(c.theme.editor.syntax.get(Cat::String), Some(0xce9178)); // unset in the theme => embedded default
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn large_file_warn_bytes_parses_composes_and_falls_back() {
        assert_eq!(Config::default().editor.large_file_warn_bytes, 20_971_520);
        assert_eq!(parse("editor:\n  large_file_warn_bytes: 1000\n", "t").editor.large_file_warn_bytes, 1000);
        // 0 is valid: the warning is off
        assert_eq!(parse("editor:\n  large_file_warn_bytes: 0\n", "t").editor.large_file_warn_bytes, 0);
        // invalid values fall back to the default, per item (the neighbour is kept)
        for bad in ["-1", "\"big\"", "1.5", "2000000000000000", "true"] {
            let c = parse(&format!("editor:\n  large_file_warn_bytes: {bad}\n  tab_width: 2\n"), "t");
            assert_eq!((c.editor.large_file_warn_bytes, c.editor.tab_width), (20_971_520, 2), "{bad}");
        }
        // theme file < config.yaml (also: config.yaml 0 beats a theme value)
        let d = tmpdir("large-warn-prec");
        std::fs::write(d.join("themes/t.yaml"), "editor:\n  large_file_warn_bytes: 5000\n").unwrap();
        assert_eq!(parse_in("theme: t.yaml\n", &d).editor.large_file_warn_bytes, 5000);
        assert_eq!(parse_in("theme: t.yaml\neditor:\n  large_file_warn_bytes: 0\n", &d).editor.large_file_warn_bytes, 0);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn editor_syntax_settings_parse_and_fall_back() {
        let c = parse("editor:\n  syntax_highlight: false\n  syntax_max_bytes: 2048\n", "t");
        assert_eq!((c.editor.syntax_highlight, c.editor.syntax_max_bytes), (false, 2048));
        let c = parse("editor:\n  syntax_highlight: maybe\n  syntax_max_bytes: 0\n", "t");
        assert_eq!((c.editor.syntax_highlight, c.editor.syntax_max_bytes), (true, 1_048_576));
        assert_eq!(parse("editor:\n  syntax_max_bytes: -5\n", "t").editor.syntax_max_bytes, 1_048_576);
        assert_eq!(parse("editor:\n  syntax_max_bytes: \"big\"\n", "t").editor.syntax_max_bytes, 1_048_576);
        // theme file < config.yaml
        let d = tmpdir("syntax-prec");
        std::fs::write(d.join("themes/t.yaml"), "editor:\n  syntax_highlight: false\n  syntax_max_bytes: 5000\n").unwrap();
        let c = parse_in("theme: t.yaml\n", &d);
        assert_eq!((c.editor.syntax_highlight, c.editor.syntax_max_bytes), (false, 5000));
        let c = parse_in("theme: t.yaml\neditor:\n  syntax_highlight: true\n", &d);
        assert_eq!((c.editor.syntax_highlight, c.editor.syntax_max_bytes), (true, 5000));
        let _ = std::fs::remove_dir_all(&d);
    }
    // --- filetree ---

    #[test]
    fn filetree_defaults_validation_and_layering() {
        let d = Config::default().filetree;
        assert_eq!(d, FiletreeConfig { root: None, show_hidden: false, respect_gitignore: true, max_entries: 5000 });
        let c = parse("filetree:\n  root: /opt/x\n  show_hidden: true\n  respect_gitignore: false\n  max_entries: 10\n", "t");
        assert_eq!(
            c.filetree,
            FiletreeConfig { root: Some(PathBuf::from("/opt/x")), show_hidden: true, respect_gitignore: false, max_entries: 10 }
        );
        // `auto` (any case) resets; ~ is expanded
        assert_eq!(parse("filetree:\n  root: AUTO\n", "t").filetree.root, None);
        if let Some(h) = home() {
            assert_eq!(parse("filetree:\n  root: ~/src\n", "t").filetree.root, Some(h.join("src")));
        }
        // invalid values fall back per item
        let c = parse("filetree:\n  root: relative/dir\n  show_hidden: maybe\n  max_entries: 0\n  respect_gitignore: false\n", "t");
        assert_eq!(c.filetree, FiletreeConfig { respect_gitignore: false, ..d.clone() });
        for bad in ["-1", "\"many\"", "1000001"] {
            assert_eq!(parse(&format!("filetree:\n  max_entries: {bad}\n"), "t").filetree.max_entries, 5000, "{bad}");
        }
        assert_eq!(parse("filetree: 5\n", "t").filetree, d);
        // theme file < config.yaml, key by key
        let dir = tmpdir("filetree-merge");
        std::fs::write(dir.join("themes/t.yaml"), "filetree:\n  show_hidden: true\n  max_entries: 7\n").unwrap();
        let c = parse_in("theme: t.yaml\n", &dir);
        assert_eq!((c.filetree.show_hidden, c.filetree.max_entries), (true, 7));
        let c = parse_in("theme: t.yaml\nfiletree:\n  max_entries: 9\n", &dir);
        assert_eq!((c.filetree.show_hidden, c.filetree.max_entries), (true, 9));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn filetree_colors_defaults_overrides_and_legacy_derivation() {
        let c = Config::default();
        assert_eq!(c.theme.filetree.directory, 0x569cd6);
        assert_eq!(c.theme.filetree.active_file, 0xe5c07b);
        let l = parse("theme: light\n", "t");
        assert_eq!((l.theme.filetree.foreground, l.theme.filetree.selection), (0x1f2328, 0xe6ebf1));
        let c = parse("theme:\n  filetree:\n    directory: \"#010203\"\n    muted: red\n    bogus: \"#000000\"\n", "t");
        assert_eq!(c.theme.filetree.directory, 0x010203);
        assert_eq!(c.theme.filetree.muted, 0x858585); // invalid => default
        assert_eq!(parse("theme:\n  filetree: 5\n", "t").theme.filetree, Config::default().theme.filetree);
        // a legacy theme (only foreground/background) never inherits the dark colors
        let d = tmpdir("filetree-legacy");
        std::fs::write(d.join("themes/old.yaml"), "mode: light\nforeground: \"#111111\"\nbackground: \"#f0f0f0\"\n").unwrap();
        let c = parse_in("theme: old.yaml\n", &d);
        assert_eq!(c.theme.filetree, derive_filetree_colors(0x111111, 0xf0f0f0));
        assert_eq!(c.theme.filetree.directory, 0x0550ae);
        // the built-in palettes match the theme files
        for (y, w) in [(DARK_THEME_YAML, Config::default()), (LIGHT_THEME_YAML, parse("theme: light\n", "t"))] {
            let v: Value = serde_yaml_ng::from_str(y).unwrap();
            let f = &v["theme"]["filetree"];
            let g = |k: &str| parse_color(f[k].as_str().unwrap()).unwrap();
            let t = w.theme.filetree;
            assert_eq!((t.foreground, t.directory, t.selection, t.active_file, t.muted), (g("foreground"), g("directory"), g("selection"), g("active_file"), g("muted")));
        }
        assert_eq!(derive_filetree_colors(0xd4d4d4, 0x1e1e1e).directory, Config::default().theme.filetree.directory);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn minimized_colors_defaults_overrides_and_legacy_derivation() {
        let c = Config::default();
        let bg = parse_color("#343434").unwrap();
        assert_eq!(c.theme.minimized.background, bg);
        let c = parse("theme:\n  minimized:\n    background: \"#010203\"\n    foreground: red\n", "t");
        assert_eq!(c.theme.minimized.background, 0x010203);
        assert_eq!(c.theme.minimized.foreground, Config::default().theme.minimized.foreground); // invalid => default
        assert_eq!(parse("theme:\n  minimized: 5\n", "t").theme.minimized, Config::default().theme.minimized);
        // a legacy theme (only foreground/background) derives its own bar colors
        let d = tmpdir("minimized-legacy");
        std::fs::write(d.join("themes/old.yaml"), "mode: light\nforeground: \"#111111\"\nbackground: \"#f0f0f0\"\n").unwrap();
        let c = parse_in("theme: old.yaml\n", &d);
        assert_eq!(c.theme.minimized, derive_minimized_colors(0x111111, 0xf0f0f0));
        let _ = std::fs::remove_dir_all(&d);
    }
}

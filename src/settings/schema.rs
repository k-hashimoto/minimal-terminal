//! Typed definition of the settings file (config.yaml / themes/*.yaml).
//!
//! These serde structs are the single place where the *documented* shape of the
//! settings lives: key names, types, allowed values / ranges, and descriptions
//! (the doc comments become the JSON Schema `description`). Everything for AI and
//! tooling is generated from them:
//!
//! - `config.schema.json` (repo root, and written next to config.yaml at launch),
//! - `minimal-terminal config keys / schema`,
//! - the item table of `docs/ai-config.md`.
//!
//! Default values are not repeated here: they are taken from the embedded
//! `themes/dark.yaml` (the built-in defaults) when the schema is generated.
//!
//! The app itself reads settings with the hand-written, forgiving loader in
//! `config.rs` (invalid item => warning + default). The ranges below mirror that
//! loader's checks; tests keep the two in step. In the schema, unknown keys are
//! errors (`additionalProperties: false`); the app only warns about them.
//!
//! `x-apply` (extension keyword) says when a change takes effect:
//! `immediate` (on save / reload), `new_panes` (tabs/panes opened afterwards),
//! `restart` (next launch), `conditional` (see the description).

use std::collections::BTreeMap;

use schemars::{json_schema, JsonSchema, Schema, SchemaGenerator};
use serde::Deserialize;
use serde_json::{json, Map, Value};

use crate::settings::keymap;

/// The whole settings file. Every key is optional: whatever is left out keeps the
/// value from the theme file or the built-in default (`themes/dark.yaml`).
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(title = "minimal-terminal settings")]
#[allow(dead_code)]
pub struct ConfigFile {
    /// Theme file to use as the base profile, or an inline colour override map.
    /// A string names a theme file: a bare name (`dark`, `light`, `dark.yaml`) is looked up in
    /// `theme_dirs`, then `themes/` next to config.yaml, then `themes/builtin/` (written by the app),
    /// then the copy built into the app; the first hit wins. `./x.yaml` / `../x.yaml` are relative to config.yaml; `~/x.yaml` and absolute paths are used
    /// as is. A theme file takes every setting config.yaml takes. Precedence: built-in defaults <
    /// theme file < keys written in config.yaml. When this is a map it is applied as an override
    /// of the colours (same keys as `theme.*`).
    #[schemars(extend("x-apply" = "immediate"))]
    pub theme: Option<ThemeSetting>,
    /// Extra directories searched for theme names, before `themes/` (the order written decides
    /// which same-named theme wins). `~` is expanded; relative paths are relative to config.yaml.
    /// A directory that does not exist is skipped with a warning. Only config.yaml reads this key
    /// (theme files do not). The lookup order is `theme_dirs` > `themes/` > `themes/builtin/` >
    /// built into the app; list what is available with `minimal-terminal config themes`.
    #[schemars(extend("x-apply" = "immediate"))]
    pub theme_dirs: Option<Vec<String>>,
    /// Layout of the window chrome.
    #[schemars(extend("x-apply" = "immediate"))]
    pub ui: Option<UiSection>,
    /// Terminal font (the editor uses it too unless `editor.font` overrides it).
    #[schemars(extend("x-apply" = "immediate"))]
    pub font: Option<FontSection>,
    /// Built-in editor panes.
    #[schemars(extend("x-apply" = "immediate"))]
    pub editor: Option<EditorSection>,
    /// Restore the previous layout at launch.
    #[schemars(extend("x-apply" = "immediate"))]
    pub session: Option<SessionSection>,
    /// Integration with AI coding agents (Claude Code).
    #[schemars(extend("x-apply" = "restart"))]
    pub ai: Option<AiSection>,
    /// Sidebar file tree.
    #[schemars(extend("x-apply" = "immediate"))]
    pub filetree: Option<FiletreeSection>,
    /// GitHub Issue management (the repositories offered to the Issue screens).
    #[schemars(extend("x-apply" = "immediate"))]
    pub github: Option<GithubSection>,
    /// Window size, transparency and background image.
    pub window: Option<WindowSection>,
    /// Shell and environment of new terminal panes.
    #[schemars(extend("x-apply" = "new_panes"))]
    pub terminal: Option<TerminalSection>,
    /// Keyboard shortcuts: action name => key string, list of key strings, or null/[] to disable.
    /// Only the actions you write are overridden. Keys use modifiers `cmd` `ctrl` `alt` (`opt`)
    /// `shift` joined with `-` plus a key, e.g. `cmd-shift-]`, `alt-cmd-down`, `f5`. Keys must include
    /// Cmd (Ctrl+letter, Opt+key and bare keys belong to the shell); only function keys and
    /// Ctrl+Tab/PageUp/PageDown work without it. The same key cannot be bound twice in overlapping
    /// scopes (yours wins over a default). List the actions with `minimal-terminal config actions`.
    #[schemars(schema_with = "keybindings_schema", extend("x-apply" = "immediate"))]
    #[serde(default)]
    pub keybindings: Option<BTreeMap<String, Option<KeySpec>>>,
    /// Layout opened at launch: groups, tabs, split panes and commands typed into the shell.
    /// Applied at launch only. While set, session restore (`session.*`) is off. Commands in here
    /// are executed, so only write commands you trust.
    #[schemars(extend("x-apply" = "restart"))]
    pub startup: Option<StartupSection>,
}

/// `theme:` is either a theme file reference or a colour map.
#[derive(Deserialize, JsonSchema)]
#[serde(untagged)]
#[schemars(inline)]
#[allow(dead_code)]
pub enum ThemeSetting {
    /// Theme file name or path.
    File(String),
    /// Colour overrides (same as the `theme` section of a theme file).
    Colors(ThemeColors),
}

/// A `#rrggbb` colour (6 hex digits, `#` required).
#[derive(Deserialize)]
#[serde(transparent)]
#[allow(dead_code)]
pub struct Color(String);

impl JsonSchema for Color {
    fn inline_schema() -> bool {
        true
    }
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "Color".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({ "type": "string", "pattern": "^#[0-9a-fA-F]{6}$", "examples": ["#1e1e1e"] })
    }
}

/// A key string such as `cmd-t`, or a list of them; an empty list / null disables the action.
#[derive(Deserialize)]
#[serde(untagged)]
#[allow(dead_code)]
pub enum KeySpec {
    One(String),
    Many(Vec<String>),
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
pub struct UiSection {
    /// Default width (px) of the group sidebar, 140-400 (invalid => warning + default). Dragging the
    /// sidebar edge keeps a width for the running session that wins over this (not saved).
    #[schemars(extend("minimum" = 140, "maximum" = 400))]
    pub sidebar_width: Option<f32>,
    /// Show the AI agent CLI running in a group (Claude Code, Antigravity, ...) as a square icon in front
    /// of the group name in the sidebar's group list. The foreground process of each terminal pane is
    /// polled about once a second; nothing is polled while this is false or the group list is hidden.
    #[schemars(extend("x-apply" = "immediate"))]
    pub show_group_icons: Option<bool>,
    /// Where the groups are switched. `sidebar`: a vertical group list in the sidebar (Groups / Files switch).
    /// `titlebar` (EXPERIMENTAL): tabs in the title bar row (next to the sidebar button), one per normal group
    /// with agent icon, attention colour, `+`, double-click rename and a close button; overflow scrolls
    /// horizontally. The sidebar then has no Groups list or Groups/Files switch: it shows the file tree (and
    /// the BOTS list), and `Cmd+Shift+B` only opens / closes it. Bot groups never get a tab. `ui.mascot` needs
    /// `titlebar`. The `new_group` / `next_group` / `prev_group` shortcuts work in both. The topmost of the
    /// theme file and config.yaml that writes `tab_layout` or `group_tabs` decides (a built-in theme's
    /// `group_tabs: false` does not override your config.yaml); within one file `tab_layout` wins.
    #[schemars(extend("x-apply" = "immediate", "default" = "sidebar"))]
    pub tab_layout: Option<TabLayout>,
    /// DEPRECATED, use `ui.tab_layout`: `true` = `tab_layout: titlebar`, `false` = `sidebar`. Still read as before;
    /// `tab_layout` wins when both are written in the same file.
    #[schemars(extend("x-apply" = "immediate"))]
    pub group_tabs: Option<bool>,
    /// List the bots (experimental; `~/.minimal-terminal/bots/<name>/bot.yaml`, see docs/bot-spec.md) in a
    /// collapsible BOTS section under the group list; clicking one runs `bot run <name>`. The section is
    /// hidden while there are no bots. The list is re-read at launch, on config reload and when the section
    /// is opened.
    #[schemars(extend("x-apply" = "immediate"))]
    pub show_bots: Option<bool>,
    /// Show which bots are busy in the BOTS section: a pulsing green dot while a bot's claude is working, a
    /// steady amber dot (and the bot's name in `theme.attention`) while it waits for a permission prompt, nothing while idle. A bot with several open
    /// sessions shows the busiest one, and each session row shows its own. Needs the activity hooks that `bot run`
    /// passes to claude, so sessions that were already open before this version show nothing until reopened.
    /// The pulse is static when the OS "Reduce motion" setting is on.
    #[schemars(extend("x-apply" = "immediate"))]
    pub show_bot_activity: Option<bool>,
    /// List, in an AGENTS section of the group sidebar, every Claude Code / Antigravity (`agy`) session running in
    /// any tab of any normal group (bot groups are not listed; they have their own BOTS section). A row shows the
    /// agent icon and `group · tab`, with a state dot (working / permission prompt / finished; Claude Code only, read from its screen), and with `ui.show_tab_meta` a second line with the agent tag and the state in words; clicking it switches to that group and tab and focuses the pane. The GROUPS and AGENTS headings fold on click and show a count; with this on, a group's second line reads `⎇ branch · N agents` (or `shell`). Which processes
    /// count as these agents follows the `claude` / `antigravity` rules of `ui.group_icons`. Needs the group list
    /// to be visible (the foreground processes are polled about once a second only then). Hidden while there are none.
    #[schemars(extend("x-apply" = "immediate", "default" = true))]
    pub show_agent_sessions: Option<bool>,
    /// Mark a group (or BOTS row and its session row) in the sidebar when its Claude Code finishes and waits for
    /// input: the name takes `theme.attention_done` (blue by default, distinct from the amber permission colour),
    /// and a bot row also gets a steady dot of that colour. The mark clears when you look at that pane (its group
    /// becomes the active one) or type into it, and is never shown for the group you are already looking at; a
    /// permission prompt wins over it. Bots report the finish through the `Stop` hook that `bot run` passes (sessions
    /// opened before this version show nothing until reopened and need `ui.show_bot_activity`); normal groups are
    /// detected from the screen (a pane that showed Claude Code's `esc to interrupt` line stops showing it), so a
    /// pane that was already idle when the app started is not marked. false: no finish marks.
    #[schemars(extend("x-apply" = "immediate"))]
    pub notify_on_done: Option<bool>,
    /// Corner radius in px of rows, buttons, menus and the tabs' top corners (the small and large radii scale with it;
    /// the tab bar's rounded tab shape too). 0 = square corners everywhere. Pane contents are not clipped (they
    /// share the window background), so this does not round the terminal area itself.
    #[schemars(extend("minimum" = 0, "maximum" = 16, "x-apply" = "immediate"))]
    pub corner_radius: Option<f32>,
    /// Space in px around the content of every pane (the gap between the text and the pane edge / divider).
    /// Larger values give a roomier look; panes keep working at their minimum size because the space is inside
    /// the pane. Relates to `ui.pane_border`, which only chooses how the dividers between panes are drawn.
    #[schemars(extend("minimum" = 0, "maximum" = 24, "x-apply" = "immediate"))]
    pub pane_padding: Option<f32>,
    /// Inner padding in px of the sidebar (around the group list / file tree).
    #[schemars(extend("minimum" = 0, "maximum" = 24, "x-apply" = "immediate"))]
    pub sidebar_padding: Option<f32>,
    /// Height in px of the tab bar. It sits in the top row beside the sidebar toggle, so it is also that row's height.
    /// With `tab_layout: titlebar` the top row holds the groups and the tab bar is a separate row shown with two or more tabs.
    #[schemars(extend("minimum" = 30, "maximum" = 56, "x-apply" = "immediate"))]
    pub tab_bar_height: Option<f32>,
    /// Show a one-line summary on each group row (sidebar list and `group_tabs`): the git branch of the group's
    /// active terminal (read from `.git/HEAD`, no `git` process is run), the foreground command when something
    /// other than the shell runs, and a dot for a pending permission prompt (`theme.attention` amber) or an
    /// unseen finish (`theme.attention_done`, needs `ui.notify_on_done`). The text is shortened with `…` when the
    /// row is narrow and the dots do not animate, so Reduce Motion needs no special case. The foreground command
    /// rides on the same once-a-second poll as `show_group_icons`; the branch is read in the background too.
    /// false: group rows are shown as before.
    #[schemars(extend("x-apply" = "immediate", "default" = false))]
    pub show_tab_meta: Option<bool>,
    /// Show Claude Code's plan usage in the bottom status bar (the only other item besides the clock and transient notices), as `5h 23%  ·  週 41%` (the 5-hour window and the
    /// weekly one; each is read independently, there is no daily figure). The numbers come from the statusLine data Claude Code hands to
    /// `minimal-terminal usage tee`, which `bot run` sets up for bot sessions; for other claude sessions chain it
    /// into your own statusLine (see the user docs). Nothing is shown until data has arrived, for an expired window,
    /// or on plans that report no limits. 90% and above use `theme.attention`; otherwise `theme.usage`.
    #[schemars(extend("x-apply" = "immediate"))]
    pub show_claude_usage: Option<bool>,
    /// Show the local time as `HH:MM` at the right end of the bottom status bar (updated about once a minute).
    #[schemars(extend("x-apply" = "immediate"))]
    pub show_clock: Option<bool>,
    /// Show a small pixel-art cat at the right end of the group-tab bar (only with `ui.tab_layout: titlebar`; hidden in narrow windows).
    #[schemars(extend("x-apply" = "immediate", "default" = false))]
    pub mascot: Option<bool>,
    /// How the dividers between split panes are drawn. `normal`: the default thin divider. `highlight`: every
    /// divider is always drawn as a solid grey line (a little lighter under the pointer).
    /// A tab with a single pane looks the same in both.
    #[schemars(extend("x-apply" = "immediate"))]
    pub pane_border: Option<PaneBorder>,
    /// Agent detection rules; the first rule that matches wins. A group shows the icon of the first of its
    /// terminal panes (active pane first) that runs a matching process. An empty list disables the icons.
    /// An entry that only has a built-in `name` (claude, antigravity) uses that built-in's `match`/`icon`.
    /// Invalid entries are warned about and skipped one by one.
    #[schemars(extend("x-apply" = "immediate"))]
    pub group_icons: Option<Vec<GroupIconRule>>,
}

/// `window.titlebar_style` values.
#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
#[schemars(inline)]
pub enum TitlebarStyle {
    Transparent,
    Hidden,
}

/// `ui.tab_layout` values.
#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
#[schemars(inline)]
pub enum TabLayout {
    Sidebar,
    Titlebar,
}

/// `ui.pane_border` values.
#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
#[schemars(inline)]
pub enum PaneBorder {
    Normal,
    Highlight,
}

/// One `ui.group_icons` entry.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
pub struct GroupIconRule {
    /// Rule name (a built-in name such as `claude` or `antigravity` fills in what is left out).
    #[schemars(extend("pattern" = "\\S"))]
    pub name: String,
    /// What identifies the agent; any entry matching any process of the pane's foreground group is enough.
    /// Plain text: case-insensitive part of the executable name (argv[0] or the real file name).
    /// `args:text`: case-insensitive part of the arguments (for `node .../claude-code/cli.js`).
    /// `re:pattern`: a regex searched in the full command line (executable path + arguments).
    #[schemars(extend("minItems" = 1))]
    pub r#match: Option<Vec<String>>,
    /// Built-in icon name (`claude`, `antigravity`) or an image file path (.svg/.png/.jpg/.jpeg/.webp/.gif;
    /// relative = to the file that contains it, `~` allowed). Single-colour SVGs are tinted with the
    /// sidebar's text colour; image files are drawn as they are.
    pub icon: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
pub struct FontSection {
    /// Font family name (the font must be installed; embedded: JetBrains Mono).
    #[schemars(extend("pattern" = "\\S"))]
    pub family: Option<String>,
    /// Fallback font families, tried in order for missing glyphs.
    pub fallback: Option<Vec<String>>,
    /// Font size in points (> 0).
    #[schemars(extend("exclusiveMinimum" = 0))]
    pub size: Option<f32>,
    /// Line height as a multiplier of the font size (> 0).
    #[schemars(extend("exclusiveMinimum" = 0))]
    pub line_height: Option<f32>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
pub struct EditorSection {
    /// Tab stop width, and the number of spaces the Tab key inserts (1-16).
    #[schemars(extend("minimum" = 1, "maximum" = 16))]
    pub tab_width: Option<u32>,
    /// true: the Tab key inserts spaces; false: it inserts a tab character.
    pub insert_spaces: Option<bool>,
    /// Show the line number gutter.
    pub line_numbers: Option<bool>,
    /// true: soft-wrap long lines; false: scroll horizontally.
    pub wrap: Option<bool>,
    /// Editor font overrides; anything unset uses the terminal `font`.
    pub font: Option<EditorFontSection>,
    /// Where `mt-edit` (and $EDITOR) opens a NEW editor split. auto: right, but below the calling
    /// pane when it already sits in a side-by-side split; right / down: always that direction;
    /// left / up: always that direction, with the editor on the left / top of the calling pane.
    pub open_split: Option<OpenSplit>,
    /// true: shells in terminal panes get EDITOR/VISUAL="mt-edit --wait" (`terminal.env` wins).
    #[schemars(extend("x-apply" = "new_panes"))]
    pub set_editor_env: Option<bool>,
    /// Tree-sitter syntax highlighting (chosen by file extension).
    pub syntax_highlight: Option<bool>,
    /// Buffers larger than this many bytes are not highlighted (1 to 1073741824).
    #[schemars(extend("minimum" = 1, "maximum" = 1073741824u64))]
    pub syntax_max_bytes: Option<u64>,
    /// Ask before opening a file larger than this many bytes (0 = never ask; max 1099511627776).
    #[schemars(extend("minimum" = 0, "maximum" = 1099511627776u64))]
    pub large_file_warn_bytes: Option<u64>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
pub struct EditorFontSection {
    /// Font family for editor panes.
    #[schemars(extend("pattern" = "\\S"))]
    pub family: Option<String>,
    /// Font size in points (> 0).
    #[schemars(extend("exclusiveMinimum" = 0))]
    pub size: Option<f32>,
    /// Line height multiplier (> 0).
    #[schemars(extend("exclusiveMinimum" = 0))]
    pub line_height: Option<f32>,
}

/// Where a new tab (cmd-t) starts.
#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
#[schemars(inline)]
pub enum NewTabCwd {
    Fixed,
    Inherit,
}

/// Direction of the split `mt-edit` makes.
#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
#[schemars(inline)]
pub enum OpenSplit {
    Auto,
    Right,
    Down,
    Left,
    Up,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
pub struct AiSection {
    /// The Claude Code skill that lets Claude change these settings for you.
    pub claude_skill: Option<ClaudeSkillSection>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
#[schemars(inline)]
pub enum InstallMode {
    Ask,
    Always,
    Never,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
pub struct ClaudeSkillSection {
    /// Whether the app installs the `minimal-terminal-config` Claude Code skill (lets Claude change
    /// these settings) into ~/.claude/skills/ (or $CLAUDE_CONFIG_DIR/skills/). ask: at the first launch,
    /// when that directory exists, a terminal tab asks once (yes / not now = ask again in 7 days / never).
    /// always: install at launch without asking. never: neither ask nor install. A directory you made or
    /// edited is never overwritten and a skill you deleted is not reinstalled. Manual install:
    /// `minimal-terminal config skill install` or the menu. Read only at launch.
    #[schemars(extend("x-apply" = "restart"))]
    pub install: Option<InstallMode>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
pub struct SessionSection {
    /// true: save the layout (groups/tabs/splits, terminal cwd, editor files) to
    /// ~/.config/minimal-terminal/state/session.json and restore it at launch. Ignored while
    /// an explicit `startup` is set (the built-in default `startup` yields to a saved session).
    pub restore: Option<bool>,
    /// true: also restore the window size/position/maximized state and the sidebar (needs `restore`).
    /// false: open at window.columns/rows.
    pub restore_window: Option<bool>,
    /// true: terminal panes that were running Claude Code when the app quit are restored with
    /// `claude --resume <session id>` typed in (needs `restore`). false: plain shells.
    #[schemars(extend("default" = true))]
    pub resume_claude: Option<bool>,
    /// While the state changes it is written at most this often, in seconds (1-3600).
    #[schemars(extend("minimum" = 1, "maximum" = 3600))]
    pub save_interval_secs: Option<u32>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
pub struct FiletreeSection {
    /// `auto` = the focused terminal pane's directory (the tree follows `cd` within ~2s), or an absolute path (`~` allowed).
    #[schemars(extend("pattern" = "^\\s*([aA][uU][tT][oO]|~.*|/.*)\\s*$"))]
    pub root: Option<String>,
    /// Show dotfiles.
    pub show_hidden: Option<bool>,
    /// Hide what .gitignore / .ignore / global ignore files exclude.
    pub respect_gitignore: Option<bool>,
    /// Entries shown per directory; the rest becomes "...and N more" (1-1000000).
    #[schemars(extend("minimum" = 1, "maximum" = 1000000))]
    pub max_entries: Option<u32>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
pub struct GithubSection {
    /// Repositories (`owner/name`) always offered to the GitHub Issue screens, in this order (at most 50;
    /// a malformed or repeated entry is ignored with a warning). The app also offers the GitHub `origin`
    /// of the directories it has open (terminal panes, bot workdirs). Issues are read and changed through
    /// the `gh` CLI, which must be installed and logged in (`gh auth login`); no token is stored.
    #[schemars(extend("maxItems" = 50, "pattern" = "^\\s*[A-Za-z0-9-]+/[A-Za-z0-9._-]+\\s*$"))]
    pub repos: Option<Vec<String>>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
pub struct WindowSection {
    /// Initial window width in terminal columns (1-1000). Not used when the previous window state is restored.
    #[schemars(extend("minimum" = 1, "maximum" = 1000, "x-apply" = "restart"))]
    pub columns: Option<u32>,
    /// Initial window height in terminal rows (1-1000). Not used when the previous window state is restored.
    #[schemars(extend("minimum" = 1, "maximum" = 1000, "x-apply" = "restart"))]
    pub rows: Option<u32>,
    /// Alpha of the background, 0.0 (clear) - 1.0 (opaque); text stays opaque. Below 1.0 the
    /// window itself becomes see-through; changes apply immediately, including crossing 1.0.
    #[schemars(extend("minimum" = 0, "maximum" = 1, "x-apply" = "immediate"))]
    pub opacity: Option<f32>,
    /// Blur what is behind the window (macOS; only effective when opacity < 1).
    #[schemars(extend("x-apply" = "immediate"))]
    pub blur: Option<bool>,
    /// Title bar look (macOS). `transparent`: the window content runs under a transparent title bar and the
    /// traffic-light buttons (close / minimise / zoom) sit at the top left of the top row (the look so far).
    /// `hidden`: the buttons are hidden and the row's left padding shrinks; the top row (sidebar button, and
    /// the group tabs with `ui.tab_layout: titlebar`) stays where it is and dragging its empty space still
    /// moves the window. Without the buttons use the `minimize_window` / `toggle_fullscreen` / `quit` actions
    /// (menu or keybindings). A native, non-transparent title bar is not offered: it needs the window to be
    /// created that way, so it could not apply without a restart. Other platforms ignore this.
    #[schemars(extend("x-apply" = "immediate", "default" = "transparent"))]
    pub titlebar_style: Option<TitlebarStyle>,
    /// Image drawn behind everything; only visible when opacity < 1.
    #[schemars(extend("x-apply" = "immediate"))]
    pub background_image: Option<BackgroundImageSection>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
pub struct BackgroundImageSection {
    /// Image file. A relative path is resolved from the directory of the file that contains this
    /// value (theme file or config.yaml); `~` and absolute paths work too. Must exist.
    #[schemars(extend("pattern" = "\\S"))]
    pub path: Option<String>,
    /// How the image is fitted to the window.
    #[schemars(extend("default" = "cover"))]
    pub fit: Option<ImageFit>,
    /// Image opacity, 0.0-1.0.
    #[schemars(extend("minimum" = 0, "maximum" = 1, "default" = 1.0))]
    pub opacity: Option<f32>,
}

/// How the background image is fitted.
#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
#[schemars(inline)]
pub enum ImageFit {
    Cover,
    Contain,
    Stretch,
    Center,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
pub struct TerminalSection {
    /// Shell program. Default: $SHELL.
    #[schemars(extend("pattern" = "\\S"))]
    pub shell: Option<String>,
    /// Arguments passed to the shell, e.g. ["-l"].
    pub args: Option<Vec<String>>,
    /// Directory of new tabs, and of split panes when the focused pane's directory is unknown (a split normally starts in the focused pane's directory); `~` is expanded. A missing directory => warning + home directory.
    #[schemars(extend("pattern" = "\\S"))]
    pub working_directory: Option<String>,
    /// Directory of a new tab (cmd-t). fixed: terminal.working_directory. inherit: the active pane's directory (the tab's first terminal when an editor pane is active); falls back to terminal.working_directory when unknown. Splits always use the focused pane's directory.
    pub new_tab_cwd: Option<NewTabCwd>,
    /// Scrollback lines (0-1000000).
    #[schemars(extend("minimum" = 0, "maximum" = 1000000))]
    pub scrollback: Option<u32>,
    /// Environment variables for the shell (values may be strings, numbers or booleans).
    pub env: Option<BTreeMap<String, EnvValue>>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(untagged)]
#[allow(dead_code)]
pub enum EnvValue {
    Text(String),
    Number(f64),
    Flag(bool),
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(inline)]
#[allow(dead_code)]
pub struct ThemeColors {
    /// dark | light | system. `system` just follows what is set; there is no automatic switching with the OS yet.
    pub mode: Option<ThemeMode>,
    /// Default text colour.
    pub foreground: Option<Color>,
    /// Window background colour (alpha comes from window.opacity).
    pub background: Option<Color>,
    /// The 16 ANSI colours.
    pub ansi: Option<AnsiColors>,
    /// Built-in editor colours (unset => derived from foreground/background).
    pub editor: Option<EditorColorsSection>,
    /// Sidebar file tree colours (unset => derived from foreground/background).
    pub filetree: Option<FiletreeColorsSection>,
    /// Sidebar name colour of a group (or BOTS row) whose Claude Code is waiting for a permission prompt (unset => amber derived from the background).
    pub attention: Option<Color>,
    /// Sidebar name colour of a group (or BOTS row) whose Claude Code finished and waits for input (`ui.notify_on_done`; unset => blue derived from the background).
    pub attention_done: Option<Color>,
    /// Status bar colour of the Claude Code plan usage (`ui.show_claude_usage`; unset => blue/teal derived from the background).
    pub usage: Option<Color>,
    /// Bar a minimized pane (`toggle_minimize_pane`) folds into.
    pub minimized: Option<MinimizedColorsSection>,
    /// Colour the sidebar, top bar, hover / selected rows, borders and panels are blended toward (unset => white on dark themes, black on light ones). A saturated tint keeps those surfaces coloured instead of grey.
    pub surface_tint: Option<Color>,
    /// Colour of the bar beside a selected row / tab and of the keyboard focus ring (unset => the built-in blue `#3b8eea`).
    pub accent: Option<Color>,
    /// Text colour of the selected row in the sidebar (groups, bots, file tree header; not the terminal or editor text). Unset => `foreground`.
    pub sidebar_text: Option<Color>,
    /// Text colour of unselected sidebar rows, counts and meta lines (not the terminal or editor text). Unset => `foreground` mixed toward `background`.
    pub sidebar_text_dim: Option<Color>,
    /// Background of the selected row in the sidebar (groups and AGENTS). The row also gets a thin border, the bar and the tab-count badge in `accent`. Unset => the sidebar surface blended toward `surface_tint`.
    pub sidebar_selected: Option<Color>,
    /// Colour of a working agent in the sidebar: the pulsing dot, the status text and the AGENTS count badge. Unset => the built-in green `#3fb950`.
    pub working: Option<Color>,
    /// Text colour of the sidebar section headings (GROUPS / AGENTS / BOTS). Unset => `sidebar_text_dim`.
    pub sidebar_header: Option<Color>,
    /// Colour of the faint sidebar text: the second line of a row (branch / agent count, agent tag line), the unselected count badge and the idle status. Unset => `sidebar_text_dim`.
    pub sidebar_faint: Option<Color>,
}

/// `theme.minimized`: colors of the bar a minimized pane is folded into. Unset values are derived from the
/// theme's foreground/background.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
pub struct MinimizedColorsSection {
    /// Bar background (unset => the background nudged toward the foreground).
    pub background: Option<Color>,
    /// Bar text / icon color (unset => the foreground, slightly dimmed).
    pub foreground: Option<Color>,
}

/// Light or dark UI.
#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
#[schemars(inline)]
pub enum ThemeMode {
    Dark,
    Light,
    System,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
pub struct AnsiColors {
    /// Normal colours: black, red, green, yellow, blue, magenta, cyan, white (up to 8; a partial list keeps the rest).
    #[schemars(extend("maxItems" = 8))]
    pub normal: Option<Vec<Option<Color>>>,
    /// Bright colours, same order (up to 8; a partial list keeps the rest).
    #[schemars(extend("maxItems" = 8))]
    pub bright: Option<Vec<Option<Color>>>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
pub struct EditorColorsSection {
    /// Line number gutter text.
    pub line_number: Option<Color>,
    /// Background of the line with the cursor.
    pub current_line: Option<Color>,
    /// Selection background.
    pub selection: Option<Color>,
    /// Cursor colour.
    pub cursor: Option<Color>,
    /// Background of every search match.
    pub search_match: Option<Color>,
    /// Background of the current search match.
    pub search_current: Option<Color>,
    /// Syntax highlighting colours per category; an unset category is drawn in the foreground colour.
    pub syntax: Option<SyntaxColorsSection>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
pub struct SyntaxColorsSection {
    /// Keywords.
    pub keyword: Option<Color>,
    /// String literals.
    pub string: Option<Color>,
    /// Escape sequences in strings.
    pub escape: Option<Color>,
    /// Comments.
    pub comment: Option<Color>,
    /// Function names.
    pub function: Option<Color>,
    /// Type names.
    #[serde(rename = "type")]
    pub type_: Option<Color>,
    /// Numbers.
    pub number: Option<Color>,
    /// Constants.
    pub constant: Option<Color>,
    /// Variables.
    pub variable: Option<Color>,
    /// Properties / fields.
    pub property: Option<Color>,
    /// Operators.
    pub operator: Option<Color>,
    /// Punctuation.
    pub punctuation: Option<Color>,
    /// Markup tags.
    pub tag: Option<Color>,
    /// Markup attributes.
    pub attribute: Option<Color>,
    /// Markdown headings.
    pub heading: Option<Color>,
    /// Links.
    pub link: Option<Color>,
    /// Markdown emphasis.
    pub emphasis: Option<Color>,
    /// Markdown strong emphasis.
    pub strong: Option<Color>,
    /// Inline / fenced code.
    pub code: Option<Color>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
pub struct FiletreeColorsSection {
    /// Entry text.
    pub foreground: Option<Color>,
    /// Directory names.
    pub directory: Option<Color>,
    /// Background of the selected row.
    pub selection: Option<Color>,
    /// Text colour of the file shown in the active editor.
    pub active_file: Option<Color>,
    /// Icons, the root path and the "...and N more" row.
    pub muted: Option<Color>,
    /// File name and `M` badge of a file with uncommitted changes (modified or staged).
    pub git_modified: Option<Color>,
    /// File name and `U` / `A` badge of a new file (untracked or newly staged).
    pub git_added: Option<Color>,
}

// --- startup -------------------------------------------------------------------

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
pub struct StartupSection {
    /// Groups in sidebar order (1-20; more are ignored with a warning). The built-in default
    /// (groups "標準" and "設定") applies only without a saved session; writing this list
    /// replaces it and wins over the saved session. Paths accept ~, $HOME, ${config_dir}, ${config_file}.
    #[schemars(extend("minItems" = 1, "maxItems" = 20))]
    pub groups: Option<Vec<GroupSection>>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
pub struct GroupSection {
    /// Group name (default "Group N"; at most 40 characters).
    pub name: Option<String>,
    /// true: this group is selected at launch (default: the first; the first `true` wins).
    pub active: Option<bool>,
    /// Tabs of the group (max 20). Omitted or empty = one plain tab.
    #[schemars(extend("maxItems" = 20))]
    pub tabs: Option<Vec<TabSection>>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
pub struct TabSection {
    /// Fixed tab title (default: the shell's dynamic title; at most 40 characters).
    pub title: Option<String>,
    /// true: this tab is selected at launch (default: the first tab of the group).
    pub active: Option<bool>,
    /// Absolute working directory (`~` allowed; must exist). Default: terminal.working_directory.
    pub cwd: Option<String>,
    /// Single-pane tab: command typed into the interactive shell after it starts. Ignored when `layout` is given.
    pub command: Option<String>,
    /// Single-pane tab: open this file in an editor pane instead of a terminal (exclusive with `command`).
    pub editor: Option<String>,
    /// Split tree for a multi-pane tab (max 16 panes per tab).
    pub layout: Option<LayoutNode>,
}

/// A pane, or a split of panes (nestable).
#[derive(Deserialize, JsonSchema)]
#[serde(untagged)]
#[allow(dead_code)]
pub enum LayoutNode {
    Split(SplitNode),
    Pane(PaneNode),
}

/// Split of two or more children.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
pub struct SplitNode {
    /// right = side by side, down = stacked.
    pub split: SplitDir,
    /// Share of the first child, 0.1-0.9 (default 0.5); the others share the rest equally.
    #[schemars(extend("minimum" = 0.1, "maximum" = 0.9))]
    pub ratio: Option<f32>,
    /// Children: panes or further splits.
    #[schemars(extend("minItems" = 1))]
    pub panes: Vec<LayoutNode>,
}

/// Direction of a startup split.
#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
#[schemars(inline)]
pub enum SplitDir {
    Right,
    Down,
}

/// One pane.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
pub struct PaneNode {
    /// Absolute working directory (`~`, `$HOME`, `${config_dir}` allowed; must exist). Inherits the tab's `cwd`.
    pub cwd: Option<String>,
    /// Command typed into the interactive shell after it starts (exclusive with `editor`).
    pub command: Option<String>,
    /// Open this file in an editor pane (`~`, `$HOME`, `${config_dir}`, `${config_file}` allowed; relative paths use terminal.working_directory).
    pub editor: Option<String>,
    /// true: this pane has focus at launch (the first `true` wins).
    pub focus: Option<bool>,
}

// --- keybindings schema (one property per action) -------------------------------

fn keybindings_schema(_: &mut SchemaGenerator) -> Schema {
    let one = json!({ "type": "string" });
    let spec = json!({
        "anyOf": [one, { "type": "array", "items": { "type": "string" } }, { "type": "null" }]
    });
    let mut props = Map::new();
    for d in keymap::ACTIONS {
        let mut p = spec.clone();
        p["description"] = Value::String(format!("{} ({} scope).", d.label, d.ctx.name()));
        props.insert(d.name.to_string(), p);
    }
    let v = json!({
        "type": "object",
        "properties": Value::Object(props),
        "additionalProperties": false,
    });
    Schema::try_from(v).expect("keybindings schema")
}

// --- generation ------------------------------------------------------------------

/// The JSON Schema of the settings file, with defaults filled in from the embedded dark theme.
pub fn generate() -> Value {
    let settings = schemars::generate::SchemaSettings::draft07();
    let generator = settings.into_generator();
    let schema = generator.into_root_schema_for::<ConfigFile>();
    let mut v = serde_json::to_value(&schema).expect("schema to json");
    let obj = v.as_object_mut().expect("schema object");
    obj.insert("$id".into(), Value::String("https://github.com/k-hashimoto/minimal-terminal/config.schema.json".into()));
    obj.insert(
        "description".into(),
        Value::String(
            "Settings file of minimal-terminal (config.yaml and themes/*.yaml). Generated by `minimal-terminal config schema`; do not edit by hand."
                .into(),
        ),
    );
    let defaults: Value = serde_yaml_ng::from_str(crate::settings::config::DARK_THEME_YAML).expect("dark.yaml is valid");
    inject_defaults(&mut v, &defaults);
    v
}

/// The schema text exactly as committed / written to disk.
pub fn schema_text() -> String {
    let mut s = serde_json::to_string_pretty(&generate()).expect("serialize schema");
    s.push('\n');
    s
}

fn resolve<'a>(node: &'a Value, defs: &'a Value) -> &'a Value {
    match node.get("$ref").and_then(Value::as_str).and_then(|r| r.strip_prefix("#/definitions/")) {
        Some(name) => defs.get(name).unwrap_or(node),
        None => node,
    }
}

/// Put `default` on every property whose built-in value (from dark.yaml) is a scalar, list or
/// map (`terminal.env`); object-valued defaults are recursed into instead.
fn inject_defaults(root: &mut Value, defaults: &Value) {
    let mut ops: Vec<(String, Value)> = Vec::new();
    let snapshot = root.clone();
    collect_defaults(&snapshot, "", &snapshot, defaults, &mut ops);
    for (ptr, d) in ops {
        if let Some(n) = root.pointer_mut(&ptr) {
            n["default"] = d;
        }
    }
}

fn collect_defaults(root: &Value, ptr: &str, node: &Value, defaults: &Value, out: &mut Vec<(String, Value)>) {
    let Value::Object(dmap) = defaults else { return };
    let (ptr, node) = match node.get("$ref").and_then(Value::as_str).and_then(|r| r.strip_prefix("#/definitions/")) {
        Some(name) => (format!("/definitions/{name}"), root.pointer(&format!("/definitions/{name}")).unwrap_or(node)),
        None => (ptr.to_string(), node),
    };
    if let Some(Value::Array(branches)) = node.get("anyOf") {
        for (i, b) in branches.iter().enumerate() {
            collect_defaults(root, &format!("{ptr}/anyOf/{i}"), b, defaults, out);
        }
    }
    let Some(Value::Object(props)) = node.get("properties") else { return };
    for (k, p) in props {
        let Some(d) = dmap.get(k) else { continue };
        let child = format!("{ptr}/properties/{k}");
        if d.is_object() && k != "env" {
            collect_defaults(root, &child, p, d, out);
        } else if !d.is_null() {
            out.push((child, d.clone()));
        }
    }
}

// --- key listing (`config keys`) ---------------------------------------------------

/// One setting, flattened from the schema.
#[derive(Clone, Debug)]
pub struct KeyInfo {
    pub path: String,
    /// `string`, `number`, `integer`, `boolean`, `string[]`, `map`, `object`, `string|string[]|null` ...
    pub ty: String,
    /// Allowed values / range, empty when unconstrained.
    pub constraint: String,
    pub default: Option<Value>,
    pub description: String,
    /// `immediate` | `new_panes` | `restart` | `conditional`.
    pub apply: String,
}

impl KeyInfo {
    pub fn to_json(&self) -> Value {
        json!({
            "path": self.path,
            "type": self.ty,
            "constraint": self.constraint,
            "default": self.default,
            "description": self.description,
            "apply": self.apply,
            "restart_required": self.apply == "restart",
        })
    }
}

/// Every setting (leaf) of the schema in declaration order. Keybinding actions appear as
/// `keybindings.<action>`.
pub fn keys() -> Vec<KeyInfo> {
    let root = generate();
    let defs = root.get("definitions").cloned().unwrap_or(Value::Null);
    let mut out = Vec::new();
    walk(&root, &defs, "", "immediate", &mut Vec::new(), &mut out);
    out
}

/// Leaves of nested anyOf / oneOf (`$ref`s resolved); a plain schema is its own single branch.
fn branches<'a>(n: &'a Value, defs: &'a Value) -> Vec<&'a Value> {
    let n = resolve(n, defs);
    match n.get("anyOf").or_else(|| n.get("oneOf")) {
        Some(Value::Array(a)) if !a.iter().all(|b| b.get("const").is_some()) => a.iter().flat_map(|b| branches(b, defs)).collect(),
        _ => vec![n],
    }
}

fn type_of(n: &Value, defs: &Value) -> String {
    let n = resolve(n, defs);
    if let Some(Value::Array(a)) = n.get("anyOf").or_else(|| n.get("oneOf")) {
        let mut parts: Vec<String> = Vec::new();
        for t in a.iter().map(|b| type_of(b, defs)).filter(|t| t != "null") {
            if !parts.contains(&t) {
                parts.push(t);
            }
        }
        return parts.join("|");
    }
    match n.get("type") {
        Some(Value::String(t)) if t == "array" => {
            let it = n.get("items").map(|i| type_of(i, defs)).unwrap_or_else(|| "any".into());
            format!("{it}[]")
        }
        Some(Value::String(t)) if t == "object" && n.get("properties").is_none() => "map".into(),
        Some(Value::String(t)) => t.clone(),
        Some(Value::Array(ts)) => {
            let ts: Vec<&str> = ts.iter().filter_map(Value::as_str).filter(|t| *t != "null").collect();
            if ts.len() == 1 && ts[0] == "array" {
                let it = n.get("items").map(|i| type_of(i, defs)).unwrap_or_else(|| "any".into());
                format!("{it}[]")
            } else if ts.len() == 1 && ts[0] == "object" {
                "map".into()
            } else {
                ts.join("|")
            }
        }
        _ => "any".into(),
    }
}

fn constraint_of(n: &Value, defs: &Value) -> String {
    let n = resolve(n, defs);
    let mut parts = Vec::new();
    if let Some(Value::Array(e)) = n.get("enum") {
        parts.push(e.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" | "));
    } else if let Some(Value::Array(a)) = n.get("oneOf") {
        let c: Vec<&str> = a.iter().filter_map(|b| b.get("const").and_then(Value::as_str)).collect();
        if !c.is_empty() {
            parts.push(c.join(" | "));
        }
    }
    if let Some(p) = n.get("pattern").and_then(Value::as_str) {
        if p == "^#[0-9a-fA-F]{6}$" {
            parts.push("#rrggbb".into());
        } else if p != "\\S" {
            parts.push(format!("pattern {p}"));
        }
    }
    let num = |k: &str| n.get(k).filter(|v| v.is_number()).map(|v| v.to_string());
    match (num("minimum"), num("maximum"), num("exclusiveMinimum")) {
        (Some(a), Some(b), _) => parts.push(format!("{a}..{b}")),
        (Some(a), None, _) => parts.push(format!(">= {a}")),
        (None, Some(b), _) => parts.push(format!("<= {b}")),
        (None, None, Some(a)) => parts.push(format!("> {a}")),
        _ => {}
    }
    if let Some(m) = num("maxItems") {
        parts.push(format!("max {m} items"));
    }
    if let Some(m) = num("minItems") {
        parts.push(format!("min {m} items"));
    }
    // nested branches (Option<enum> etc.)
    if let Some(Value::Array(a)) = n.get("anyOf") {
        for b in a {
            let c = constraint_of(b, defs);
            if !c.is_empty() {
                parts.push(c);
            }
        }
    }
    parts.join("; ")
}

fn is_object_schema(n: &Value) -> bool {
    n.get("properties").is_some()
}

fn walk(node: &Value, defs: &Value, path: &str, inherited_apply: &str, seen: &mut Vec<String>, out: &mut Vec<KeyInfo>) {
    let own_desc = node.get("description").and_then(Value::as_str);
    let resolved = resolve(node, defs);
    let apply = node
        .get("x-apply")
        .or_else(|| resolved.get("x-apply"))
        .and_then(Value::as_str)
        .unwrap_or(inherited_apply)
        .to_string();
    let desc = own_desc
        .or_else(|| resolved.get("description").and_then(Value::as_str))
        .unwrap_or("")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");

    // Object with properties: recurse.
    if is_object_schema(resolved) {
        if let Some(r) = node.get("$ref").and_then(Value::as_str) {
            if seen.iter().any(|s| s == r) {
                out.push(leaf(path, "object", "", node, &desc, &apply, defs));
                return;
            }
            seen.push(r.to_string());
        }
        let Some(Value::Object(props)) = resolved.get("properties") else { return };
        for (k, p) in props {
            let child = if path.is_empty() { k.clone() } else { format!("{path}.{k}") };
            walk(p, defs, &child, &apply, seen, out);
        }
        if node.get("$ref").is_some() {
            seen.pop();
        }
        return;
    }
    // anyOf (Option<Section>, theme: string | map, split | pane): emit the non-object branches as
    // this key and recurse into the object branches.
    let bs = branches(resolved, defs);
    if bs.len() > 1 {
        let objs: Vec<&Value> = bs.iter().copied().filter(|b| is_object_schema(b)).collect();
        let has_array_of_objects = bs.iter().any(|b| b.get("items").is_some_and(|i| is_object_schema(resolve(i, defs))));
        if !objs.is_empty() && !has_array_of_objects {
            let plain = type_of(resolved, defs);
            let non_obj: Vec<&str> = plain.split('|').filter(|t| *t != "object" && !t.is_empty()).collect();
            if !non_obj.is_empty() {
                out.push(leaf(path, &non_obj.join("|"), "", node, &desc, &apply, defs));
            }
            for o in objs {
                if let Some(Value::Object(props)) = o.get("properties") {
                    for (k, p) in props {
                        let child = if path.is_empty() { k.clone() } else { format!("{path}.{k}") };
                        walk(p, defs, &child, &apply, seen, out);
                    }
                }
            }
            return;
        }
    }
    // Arrays of objects (startup.groups ...): recurse into the item properties.
    let items = bs
        .iter()
        .find_map(|b| b.get("items"))
        .filter(|i| is_object_schema(resolve(i, defs)));
    if let Some(items) = items {
        out.push(leaf(path, &type_of(node, defs), &constraint_of(node, defs), node, &desc, &apply, defs));
        walk(items, defs, &format!("{path}[]"), &apply, seen, out);
        return;
    }
    // Split / pane (anyOf of objects, recursive): list the tree node once.
    out.push(leaf(path, &type_of(node, defs), &constraint_of(node, defs), node, &desc, &apply, defs));
}

fn leaf(path: &str, ty: &str, constraint: &str, node: &Value, desc: &str, apply: &str, defs: &Value) -> KeyInfo {
    let constraint = if constraint.is_empty() { constraint_of(node, defs) } else { constraint.to_string() };
    KeyInfo {
        path: path.to_string(),
        ty: ty.to_string(),
        constraint,
        default: node.get("default").cloned(),
        description: desc.to_string(),
        apply: apply.to_string(),
    }
}

// --- docs table ----------------------------------------------------------------------

/// The markdown item table of docs/ai-config.md (generated; see the `generated_files_are_current` test).
pub fn markdown_table() -> String {
    let esc = |s: &str| s.replace('|', "\\|");
    let mut out = String::from("| Key | Type | Allowed values | Default | Applies | Description |\n|---|---|---|---|---|---|\n");
    let mut keybindings_done = false;
    for k in keys() {
        // One row for all shortcuts; `config actions` lists them.
        if let Some(action) = k.path.strip_prefix("keybindings.") {
            if keybindings_done {
                continue;
            }
            keybindings_done = true;
            let _ = action;
            out += "| `keybindings.<action>` | string \\| string[] \\| null | key strings such as `cmd-shift-]`; `null` / `[]` disables | per action (`config actions`) | immediate | Rebind one action. Action names, scopes and default keys: `minimal-terminal config actions`. |\n";
            continue;
        }
        let default = match &k.default {
            Some(v) => format!("`{}`", esc(&serde_json::to_string(v).unwrap_or_default())),
            None => "-".into(),
        };
        let allowed = if k.constraint.is_empty() { "-".to_string() } else { esc(&k.constraint) };
        out += &format!(
            "| `{}` | {} | {} | {} | {} | {} |\n",
            k.path,
            esc(&k.ty),
            allowed,
            default,
            k.apply,
            esc(&k.description)
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn yaml_to_json(text: &str) -> Value {
        serde_yaml_ng::from_str::<Value>(text).expect("yaml")
    }

    fn validator() -> jsonschema::Validator {
        jsonschema::draft7::new(&generate()).expect("generated schema compiles")
    }

    /// Rewrite the generated files instead of checking them: `UPDATE_GENERATED=1 cargo test`.
    fn update_mode() -> bool {
        std::env::var_os("UPDATE_GENERATED").is_some()
    }

    const TABLE_BEGIN: &str = "<!-- BEGIN GENERATED: config-keys";
    const TABLE_END: &str = "<!-- END GENERATED: config-keys -->";

    fn with_table(doc: &str) -> String {
        let a = doc.find(TABLE_BEGIN).expect("BEGIN marker in docs/ai-config.md");
        let a = a + doc[a..].find('\n').unwrap() + 1;
        let b = doc.find(TABLE_END).expect("END marker in docs/ai-config.md");
        format!("{}\n{}{}", &doc[..a], markdown_table(), &doc[b..])
    }

    /// A wholly generated file: header + table.
    fn generated_reference(kind: &str) -> String {
        let (title, intro, table) = match kind {
            "config-keys" => ("config.yaml items", "Every setting of config.yaml (and theme files): type, allowed values, built-in default, when a change applies.", markdown_table()),
            _ => ("Keybindings", "Every action with its scope and default keys (override in `keybindings:`).", crate::settings::keymap::markdown_table()),
        };
        format!(
            "<!-- GENERATED FILE: do not edit. Regenerate with `UPDATE_GENERATED=1 cargo test generated_files_are_current` (docs/contributing.md). -->\n# {title} (generated)\n\n{intro}\n\n{table}"
        )
    }

    #[test]
    fn generated_files_are_current() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let schema_path = root.join("config.schema.json");
        let doc_path = root.join("docs/ai-config.md");
        let schema_now = schema_text();
        let doc = std::fs::read_to_string(&doc_path).expect("docs/ai-config.md");
        let doc_now = with_table(&doc);
        let refs = [("docs/generated/config-keys.md", generated_reference("config-keys")), ("docs/generated/keybindings.md", generated_reference("keybindings"))];
        if update_mode() {
            std::fs::write(&schema_path, &schema_now).unwrap();
            std::fs::write(&doc_path, &doc_now).unwrap();
            std::fs::create_dir_all(root.join("docs/generated")).unwrap();
            for (p, text) in &refs {
                std::fs::write(root.join(p), text).unwrap();
            }
            return;
        }
        let schema_file = std::fs::read_to_string(&schema_path).unwrap_or_default();
        assert!(
            schema_file == schema_now,
            "config.schema.json is stale: run `UPDATE_GENERATED=1 cargo test generated_files_are_current` and commit it"
        );
        assert!(
            doc == doc_now,
            "the item table in docs/ai-config.md is stale: run `UPDATE_GENERATED=1 cargo test generated_files_are_current` and commit it"
        );
        for (p, text) in &refs {
            let file = std::fs::read_to_string(root.join(p)).unwrap_or_default();
            assert!(&file == text, "{p} is stale: run `UPDATE_GENERATED=1 cargo test generated_files_are_current` and commit it");
        }
    }

    #[test]
    fn items_without_a_schema_default_in_dark_yaml_still_show_the_loader_default() {
        let get = |path: &str| keys().into_iter().find(|k| k.path == path).and_then(|k| k.default);
        assert_eq!(get("ui.mascot"), Some(serde_json::json!(false)));
        assert_eq!(get("session.resume_claude"), Some(serde_json::json!(true)));
        assert_eq!(get("window.background_image.fit"), Some(serde_json::json!("cover")));
        assert_eq!(get("window.background_image.opacity"), Some(serde_json::json!(1.0)));
    }

    #[test]
    fn embedded_yaml_passes_the_schema_and_the_structs() {
        let v = validator();
        for (name, text) in [
            ("themes/dark.yaml", crate::settings::config::DARK_THEME_YAML),
            ("themes/light.yaml", crate::settings::config::LIGHT_THEME_YAML),
            ("config.example.yaml", crate::settings::config::INITIAL_CONFIG_YAML),
        ] {
            let json = yaml_to_json(text);
            let errs: Vec<String> = v.iter_errors(&json).map(|e| format!("{} at {}", e, e.instance_path)).collect();
            assert!(errs.is_empty(), "{name} violates the schema: {errs:?}");
            serde_yaml_ng::from_str::<ConfigFile>(text).unwrap_or_else(|e| panic!("{name} does not fit ConfigFile: {e}"));
        }
    }

    /// Settings that exercise every key, including the optional / commented-out ones.
    fn full_sample() -> String {
        let img = concat!(env!("CARGO_MANIFEST_DIR"), "/assets/fonts/JetBrainsMono-Regular.ttf");
        format!(
            r##"
theme:
  mode: light
  foreground: "#111111"
  ansi: {{ normal: ["#000000", null, "#00ff00"] }}
  editor: {{ cursor: "#ffffff", syntax: {{ keyword: "#ff0000", type: "#00ff00" }} }}
  filetree: {{ muted: "#999999" }}
ui:
  sidebar_width: 250
  show_group_icons: false
  group_tabs: true
  show_bots: false
  show_bot_activity: false
  notify_on_done: false
  show_claude_usage: false
  show_clock: false
  mascot: false
  pane_border: highlight
  group_icons:
    - name: claude
    - {{ name: mine, match: ["my-agent", "args:my-agent", "re:^agent[0-9]$"], icon: antigravity }}
font: {{ family: Menlo, fallback: [A, B], size: 12, line_height: 1.3 }}
editor:
  tab_width: 2
  insert_spaces: false
  line_numbers: false
  wrap: true
  font: {{ family: Menlo, size: 12, line_height: 1.1 }}
  open_split: down
  set_editor_env: true
  syntax_highlight: false
  syntax_max_bytes: 1000
  large_file_warn_bytes: 0
session: {{ restore: false, restore_window: false, save_interval_secs: 10 }}
ai: {{ claude_skill: {{ install: always }} }}
filetree: {{ root: "~", show_hidden: true, respect_gitignore: false, max_entries: 10 }}
github: {{ repos: [octo/hello, Acme/tools.rs] }}
window:
  columns: 100
  rows: 40
  opacity: 0.8
  blur: true
  background_image: {{ path: "{img}", fit: contain, opacity: 0.5 }}
terminal:
  shell: /bin/sh
  args: ["-l"]
  working_directory: "~"
  new_tab_cwd: inherit
  scrollback: 500
  env: {{ A: x, B: 1, C: true }}
keybindings:
  new_tab: "cmd-n"
  next_tab: ["cmd-shift-]", "ctrl-tab"]
  terminal_clear: null
  quit: []
startup:
  groups:
    - name: Dev
      active: true
      tabs:
        - {{ title: a, active: true, cwd: "~", command: ls }}
        - {{ editor: "~/x.md" }}
        - title: work
          layout:
            split: right
            ratio: 0.4
            panes:
              - {{ command: "git status", focus: true }}
              - split: down
                panes:
                  - {{ cwd: "~" }}
                  - {{ editor: "./a.md" }}
"##
        )
    }

    #[test]
    fn every_documented_key_is_accepted_by_schema_structs_and_loader() {
        let text = full_sample();
        let json = yaml_to_json(&text);
        let errs: Vec<String> = validator().iter_errors(&json).map(|e| format!("{} at {}", e, e.instance_path)).collect();
        assert!(errs.is_empty(), "schema rejects the sample: {errs:?}");
        serde_yaml_ng::from_str::<ConfigFile>(&text).expect("ConfigFile accepts the sample");
        let (issues, cfg) = crate::cli::validate_text(&text, "sample.yaml", Path::new(env!("CARGO_MANIFEST_DIR")));
        assert!(issues.is_empty(), "the loader reports problems for a sample the schema accepts: {issues:?}");
        assert!(cfg.is_some());
    }

    #[test]
    fn schema_and_loader_agree_on_invalid_values() {
        let v = validator();
        // (yaml, the key path the loader must complain about)
        let cases = [
            ("ui: { sidebar_width: 50 }", "ui.sidebar_width"),
            ("ui: { corner_radius: 40 }", "ui.corner_radius"),
            ("ui: { pane_padding: -1 }", "ui.pane_padding"),
            ("ui: { sidebar_padding: 99 }", "ui.sidebar_padding"),
            ("ui: { tab_bar_height: 10 }", "ui.tab_bar_height"),
            ("ui: { show_group_icons: 1 }", "ui.show_group_icons"),
            ("ui: { group_tabs: 1 }", "ui.group_tabs"),
            ("ui: { tab_layout: tall }", "ui.tab_layout"),
            ("window: { titlebar_style: native }", "window.titlebar_style"),
            ("ui: { show_bots: 1 }", "ui.show_bots"),
            ("ui: { show_bot_activity: 1 }", "ui.show_bot_activity"),
            ("ui: { show_agent_sessions: 1 }", "ui.show_agent_sessions"),
            ("ui: { show_claude_usage: 1 }", "ui.show_claude_usage"),
            ("ui: { show_clock: 1 }", "ui.show_clock"),
            ("ui: { mascot: 1 }", "ui.mascot"),
            ("ui: { pane_border: thick }", "ui.pane_border"),
            ("ai: { claude_skill: { install: maybe } }", "ai.claude_skill.install"),
            ("ai: { claude_skill: { install: true } }", "ai.claude_skill.install"),
            ("ui: { group_icons: [ { name: x, match: [], icon: claude } ] }", "ui.group_icons[0]"),
            ("ui: { group_icons: [ { match: [x], icon: claude } ] }", "ui.group_icons[0]"),
            ("font: { size: 0 }", "font.size"),
            ("font: { family: \"  \" }", "font.family"),
            ("editor: { tab_width: 17 }", "editor.tab_width"),
            ("editor: { open_split: sideways }", "editor.open_split"),
            ("window: { opacity: 1.5 }", "window.opacity"),
            ("window: { columns: 0 }", "window.columns"),
            ("window: { background_image: { fit: tile } }", "window.background_image.fit"),
            ("session: { save_interval_secs: 0 }", "session.save_interval_secs"),
            ("filetree: { root: relative/dir }", "filetree.root"),
            ("filetree: { max_entries: 0 }", "filetree.max_entries"),
            ("terminal: { scrollback: 2000000 }", "terminal.scrollback"),
            ("terminal: { new_tab_cwd: sideways }", "terminal.new_tab_cwd"),
            ("theme: { foreground: red }", "theme.foreground"),
            ("theme: { mode: blue }", "theme.mode"),
            ("theme: { ansi: { normal: [\"#12345\"] } }", "theme.ansi.normal[0]"),
            ("theme: { editor: { syntax: { keyword: \"#gggggg\" } } }", "theme.editor.syntax.keyword"),
            ("keybindings: { new_tab: 5 }", "keybindings.new_tab"),
            ("keybindings: { no_such_action: \"cmd-j\" }", "keybindings.no_such_action"),
            ("font: { sizee: 3 }", "font.sizee"),
            ("startup: { groups: [ { tabs: [ { layout: { split: up, panes: [ {}, {} ] } } ] } ] }", "startup.groups[0].tabs[0].layout.split"),
        ];
        for (yaml, key) in cases {
            let json = yaml_to_json(yaml);
            assert!(!v.is_valid(&json), "schema accepts `{yaml}`");
            let (issues, _) = crate::cli::validate_text(yaml, "case.yaml", Path::new("."));
            assert!(
                issues.iter().any(|i| i.message.contains(&format!("`{key}"))),
                "loader does not report `{key}` for `{yaml}`: {issues:?}"
            );
        }
        // top-level unknown key: schema error, loader warning
        assert!(!v.is_valid(&yaml_to_json("fnot: 1")));
        let (issues, _) = crate::cli::validate_text("fnot: 1", "case.yaml", Path::new("."));
        assert!(issues.iter().any(|i| i.message.contains("unknown key `fnot`")));
    }

    #[test]
    fn every_key_is_documented_and_defaults_match_the_loader() {
        let defaults = crate::settings::config::Config::default();
        let eff = crate::cli::effective_json(&defaults, None);
        for k in keys() {
            assert!(!k.description.trim().is_empty(), "`{}` has no doc comment", k.path);
            assert!(["immediate", "new_panes", "restart", "conditional"].contains(&k.apply.as_str()), "{}: apply={}", k.path, k.apply);
            // A default written in the schema must equal what the loader resolves for the built-in config.
            if k.path.contains("[]") || k.path == "theme" || k.path == "startup.groups" || k.path.starts_with("keybindings.") {
                continue;
            }
            if let (Some(d), Some(actual)) = (&k.default, k.path.split('.').try_fold(&eff, |c, p| c.get(p))) {
                // f32 settings are compared at f32 precision
                let norm = |v: &Value| match v {
                    Value::Number(n) => json!(n.as_f64().map(|f| f as f32 as f64)),
                    other => other.clone(),
                };
                let eq = match (d, actual) {
                    // dark.yaml writes `~`, the loader expands it
                    (Value::String(a), Value::String(b)) if k.path.ends_with("working_directory") => a == "~" || a == b,
                    (Value::String(a), Value::String(b)) => a.eq_ignore_ascii_case(b),
                    _ => norm(d) == norm(actual) || (d.is_object() && actual.is_object()),
                };
                assert!(eq, "default of `{}` in the schema ({d}) differs from the loader's ({actual})", k.path);
            }
        }
    }

    #[test]
    fn keybinding_actions_match_the_action_table() {
        let s = generate();
        let props = s["properties"]["keybindings"]["anyOf"][0]["properties"].as_object().or_else(|| s["properties"]["keybindings"]["properties"].as_object()).expect("keybindings properties");
        assert_eq!(props.len(), keymap::ACTIONS.len());
        let defaults = crate::settings::config::Config::default();
        for d in keymap::ACTIONS {
            let p = props.get(d.name).unwrap_or_else(|| panic!("schema lacks action {}", d.name));
            // default keys in dark.yaml == the loader's default key table
            let want: Vec<String> = match p.get("default") {
                Some(Value::String(s)) => vec![crate::settings::keymap::normalize_key(s).unwrap()],
                Some(Value::Array(a)) => a.iter().map(|k| crate::settings::keymap::normalize_key(k.as_str().unwrap()).unwrap()).collect(),
                _ => vec![],
            };
            assert_eq!(defaults.keybindings.keys(d.name), want.as_slice(), "default keys of {}", d.name);
        }
    }
}

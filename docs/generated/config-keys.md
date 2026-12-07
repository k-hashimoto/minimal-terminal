<!-- GENERATED FILE: do not edit. Regenerate with `UPDATE_GENERATED=1 cargo test generated_files_are_current` (docs/contributing.md). -->
# config.yaml items (generated)

Every setting of config.yaml (and theme files): type, allowed values, built-in default, when a change applies.

| Key | Type | Allowed values | Default | Applies | Description |
|---|---|---|---|---|---|
| `theme` | string | - | - | immediate | Theme file to use as the base profile, or an inline colour override map. A string names a theme file: a bare name (`dark`, `light`, `dark.yaml`) is looked up in `theme_dirs`, then `themes/` next to config.yaml, then `themes/builtin/` (written by the app), then the copy built into the app; the first hit wins. `./x.yaml` / `../x.yaml` are relative to config.yaml; `~/x.yaml` and absolute paths are used as is. A theme file takes every setting config.yaml takes. Precedence: built-in defaults < theme file < keys written in config.yaml. When this is a map it is applied as an override of the colours (same keys as `theme.*`). |
| `theme.mode` | string | dark \| light \| system | `"dark"` | immediate | dark \| light \| system. `system` just follows what is set; there is no automatic switching with the OS yet. |
| `theme.foreground` | string | #rrggbb | `"#d4d4d4"` | immediate | Default text colour. |
| `theme.background` | string | #rrggbb | `"#1e1e1e"` | immediate | Window background colour (alpha comes from window.opacity). |
| `theme.ansi.normal` | string[] | max 8 items | `["#000000","#cd3131","#0dbc79","#e5e510","#2472c8","#bc3fbc","#11a8cd","#e5e5e5"]` | immediate | Normal colours: black, red, green, yellow, blue, magenta, cyan, white (up to 8; a partial list keeps the rest). |
| `theme.ansi.bright` | string[] | max 8 items | `["#666666","#f14c4c","#23d18b","#f5f543","#3b8eea","#d670d6","#29b8db","#ffffff"]` | immediate | Bright colours, same order (up to 8; a partial list keeps the rest). |
| `theme.editor.line_number` | string | #rrggbb | `"#858585"` | immediate | Line number gutter text. |
| `theme.editor.current_line` | string | #rrggbb | `"#2a2d2e"` | immediate | Background of the line with the cursor. |
| `theme.editor.selection` | string | #rrggbb | `"#264f78"` | immediate | Selection background. |
| `theme.editor.cursor` | string | #rrggbb | `"#aeafad"` | immediate | Cursor colour. |
| `theme.editor.search_match` | string | #rrggbb | `"#613214"` | immediate | Background of every search match. |
| `theme.editor.search_current` | string | #rrggbb | `"#9e6a03"` | immediate | Background of the current search match. |
| `theme.editor.syntax.keyword` | string | #rrggbb | `"#569cd6"` | immediate | Keywords. |
| `theme.editor.syntax.string` | string | #rrggbb | `"#ce9178"` | immediate | String literals. |
| `theme.editor.syntax.escape` | string | #rrggbb | `"#d7ba7d"` | immediate | Escape sequences in strings. |
| `theme.editor.syntax.comment` | string | #rrggbb | `"#6a9955"` | immediate | Comments. |
| `theme.editor.syntax.function` | string | #rrggbb | `"#dcdcaa"` | immediate | Function names. |
| `theme.editor.syntax.type` | string | #rrggbb | `"#4ec9b0"` | immediate | Type names. |
| `theme.editor.syntax.number` | string | #rrggbb | `"#b5cea8"` | immediate | Numbers. |
| `theme.editor.syntax.constant` | string | #rrggbb | `"#4fc1ff"` | immediate | Constants. |
| `theme.editor.syntax.variable` | string | #rrggbb | `"#9cdcfe"` | immediate | Variables. |
| `theme.editor.syntax.property` | string | #rrggbb | `"#9cdcfe"` | immediate | Properties / fields. |
| `theme.editor.syntax.operator` | string | #rrggbb | `"#d4d4d4"` | immediate | Operators. |
| `theme.editor.syntax.punctuation` | string | #rrggbb | `"#9b9b9b"` | immediate | Punctuation. |
| `theme.editor.syntax.tag` | string | #rrggbb | `"#569cd6"` | immediate | Markup tags. |
| `theme.editor.syntax.attribute` | string | #rrggbb | `"#9cdcfe"` | immediate | Markup attributes. |
| `theme.editor.syntax.heading` | string | #rrggbb | `"#569cd6"` | immediate | Markdown headings. |
| `theme.editor.syntax.link` | string | #rrggbb | `"#3794ff"` | immediate | Links. |
| `theme.editor.syntax.emphasis` | string | #rrggbb | `"#c586c0"` | immediate | Markdown emphasis. |
| `theme.editor.syntax.strong` | string | #rrggbb | `"#e5c07b"` | immediate | Markdown strong emphasis. |
| `theme.editor.syntax.code` | string | #rrggbb | `"#ce9178"` | immediate | Inline / fenced code. |
| `theme.filetree.foreground` | string | #rrggbb | `"#d4d4d4"` | immediate | Entry text. |
| `theme.filetree.directory` | string | #rrggbb | `"#569cd6"` | immediate | Directory names. |
| `theme.filetree.selection` | string | #rrggbb | `"#37373d"` | immediate | Background of the selected row. |
| `theme.filetree.active_file` | string | #rrggbb | `"#e5c07b"` | immediate | Text colour of the file shown in the active editor. |
| `theme.filetree.muted` | string | #rrggbb | `"#858585"` | immediate | Icons, the root path and the "...and N more" row. |
| `theme.filetree.git_modified` | string | #rrggbb | `"#e2c08d"` | immediate | File name and `M` badge of a file with uncommitted changes (modified or staged). |
| `theme.filetree.git_added` | string | #rrggbb | `"#73c991"` | immediate | File name and `U` / `A` badge of a new file (untracked or newly staged). |
| `theme.attention` | string | #rrggbb | `"#e3b341"` | immediate | Sidebar name colour of a group (or BOTS row) whose Claude Code is waiting for a permission prompt (unset => amber derived from the background). |
| `theme.attention_done` | string | #rrggbb | `"#58a6ff"` | immediate | Sidebar name colour of a group (or BOTS row) whose Claude Code finished and waits for input (`ui.notify_on_done`; unset => blue derived from the background). |
| `theme.usage` | string | #rrggbb | `"#56b6c2"` | immediate | Status bar colour of the Claude Code plan usage (`ui.show_claude_usage`; unset => blue/teal derived from the background). |
| `theme.minimized.background` | string | #rrggbb | `"#343434"` | immediate | Bar background (unset => the background nudged toward the foreground). |
| `theme.minimized.foreground` | string | #rrggbb | `"#9d9d9d"` | immediate | Bar text / icon color (unset => the foreground, slightly dimmed). |
| `theme.surface_tint` | string | #rrggbb | - | immediate | Colour the sidebar, top bar, hover / selected rows, borders and panels are blended toward (unset => white on dark themes, black on light ones). A saturated tint keeps those surfaces coloured instead of grey. |
| `theme.accent` | string | #rrggbb | - | immediate | Colour of the bar beside a selected row / tab and of the keyboard focus ring (unset => the built-in blue `#3b8eea`). |
| `theme.sidebar_text` | string | #rrggbb | - | immediate | Text colour of the selected row in the sidebar (groups, bots, file tree header; not the terminal or editor text). Unset => `foreground`. |
| `theme.sidebar_text_dim` | string | #rrggbb | - | immediate | Text colour of unselected sidebar rows, counts and meta lines (not the terminal or editor text). Unset => `foreground` mixed toward `background`. |
| `theme_dirs` | string[] | - | - | immediate | Extra directories searched for theme names, before `themes/` (the order written decides which same-named theme wins). `~` is expanded; relative paths are relative to config.yaml. A directory that does not exist is skipped with a warning. Only config.yaml reads this key (theme files do not). The lookup order is `theme_dirs` > `themes/` > `themes/builtin/` > built into the app; list what is available with `minimal-terminal config themes`. |
| `ui.sidebar_width` | number | 140..400 | `200` | immediate | Default width (px) of the group sidebar, 140-400 (invalid => warning + default). Dragging the sidebar edge keeps a width for the running session that wins over this (not saved). |
| `ui.show_group_icons` | boolean | - | `true` | immediate | Show the AI agent CLI running in a group (Claude Code, Antigravity, ...) as a square icon in front of the group name in the sidebar's group list. The foreground process of each terminal pane is polled about once a second; nothing is polled while this is false or the group list is hidden. |
| `ui.tab_layout` | string | sidebar \| titlebar | `"sidebar"` | immediate | Where the groups are switched. `sidebar`: a vertical group list in the sidebar (Groups / Files switch). `titlebar` (EXPERIMENTAL): tabs in the title bar row (next to the sidebar button), one per normal group with agent icon, attention colour, `+`, double-click rename and a close button; overflow scrolls horizontally. The sidebar then has no Groups list or Groups/Files switch: it shows the file tree (and the BOTS list), and `Cmd+Shift+B` only opens / closes it. Bot groups never get a tab. `ui.mascot` needs `titlebar`. The `new_group` / `next_group` / `prev_group` shortcuts work in both. The topmost of the theme file and config.yaml that writes `tab_layout` or `group_tabs` decides (a built-in theme's `group_tabs: false` does not override your config.yaml); within one file `tab_layout` wins. |
| `ui.group_tabs` | boolean | - | `false` | immediate | DEPRECATED, use `ui.tab_layout`: `true` = `tab_layout: titlebar`, `false` = `sidebar`. Still read as before; `tab_layout` wins when both are written in the same file. |
| `ui.show_bots` | boolean | - | `true` | immediate | List the bots (experimental; `~/.minimal-terminal/bots/<name>/bot.yaml`, see docs/bot-spec.md) in a collapsible BOTS section under the group list; clicking one runs `bot run <name>`. The section is hidden while there are no bots. The list is re-read at launch, on config reload and when the section is opened. |
| `ui.show_bot_activity` | boolean | - | `true` | immediate | Show which bots are busy in the BOTS section: a pulsing green dot while a bot's claude is working, a steady amber dot (and the bot's name in `theme.attention`) while it waits for a permission prompt, nothing while idle. A bot with several open sessions shows the busiest one, and each session row shows its own. Needs the activity hooks that `bot run` passes to claude, so sessions that were already open before this version show nothing until reopened. The pulse is static when the OS "Reduce motion" setting is on. |
| `ui.notify_on_done` | boolean | - | `true` | immediate | Mark a group (or BOTS row and its session row) in the sidebar when its Claude Code finishes and waits for input: the name takes `theme.attention_done` (blue by default, distinct from the amber permission colour), and a bot row also gets a steady dot of that colour. The mark clears when you look at that pane (its group becomes the active one) or type into it, and is never shown for the group you are already looking at; a permission prompt wins over it. Bots report the finish through the `Stop` hook that `bot run` passes (sessions opened before this version show nothing until reopened and need `ui.show_bot_activity`); normal groups are detected from the screen (a pane that showed Claude Code's `esc to interrupt` line stops showing it), so a pane that was already idle when the app started is not marked. false: no finish marks. |
| `ui.corner_radius` | number | 0..16 | `12` | immediate | Corner radius in px of rows, buttons, menus and the tabs' top corners (the small and large radii scale with it; the tab bar's rounded tab shape too). 0 = square corners everywhere. Pane contents are not clipped (they share the window background), so this does not round the terminal area itself. |
| `ui.pane_padding` | number | 0..24 | `6` | immediate | Space in px around the content of every pane (the gap between the text and the pane edge / divider). Larger values give a roomier look; panes keep working at their minimum size because the space is inside the pane. Relates to `ui.pane_border`, which only chooses how the dividers between panes are drawn. |
| `ui.sidebar_padding` | number | 0..24 | `12` | immediate | Inner padding in px of the sidebar (around the group list / file tree). |
| `ui.tab_bar_height` | number | 30..56 | `42` | immediate | Height in px of the tab bar (shown with two or more tabs). |
| `ui.show_tab_meta` | boolean | - | `false` | immediate | Show a one-line summary on each group row (sidebar list and `group_tabs`): the git branch of the group's active terminal (read from `.git/HEAD`, no `git` process is run), the foreground command when something other than the shell runs, and a dot for a pending permission prompt (`theme.attention` amber) or an unseen finish (`theme.attention_done`, needs `ui.notify_on_done`). The text is shortened with `…` when the row is narrow and the dots do not animate, so Reduce Motion needs no special case. The foreground command rides on the same once-a-second poll as `show_group_icons`; the branch is read in the background too. false: group rows are shown as before. |
| `ui.show_claude_usage` | boolean | - | `true` | immediate | Show Claude Code's plan usage in the bottom status bar (the only other item besides the clock and transient notices), as `5h 23% · 週 41%` (the 5-hour window and the weekly one; each is read independently, there is no daily figure). The numbers come from the statusLine data Claude Code hands to `minimal-terminal usage tee`, which `bot run` sets up for bot sessions; for other claude sessions chain it into your own statusLine (see the user docs). Nothing is shown until data has arrived, for an expired window, or on plans that report no limits. 90% and above use `theme.attention`; otherwise `theme.usage`. |
| `ui.show_clock` | boolean | - | `true` | immediate | Show the local time as `HH:MM` at the right end of the bottom status bar (updated about once a minute). |
| `ui.mascot` | boolean | - | `false` | immediate | Show a small pixel-art cat at the right end of the group-tab bar (only with `ui.tab_layout: titlebar`; hidden in narrow windows). |
| `ui.pane_border` | string | normal \| highlight | `"normal"` | immediate | How the dividers between split panes are drawn. `normal`: the default thin divider. `highlight`: every divider is always drawn as a solid grey line (a little lighter under the pointer). A tab with a single pane looks the same in both. |
| `ui.group_icons` | object[] | - | `[{"name":"claude","match":["claude","args:claude-code","re:/claude/versions/"],"icon":"claude"},{"name":"antigravity","match":["agy","antigravity"],"icon":"antigravity"}]` | immediate | Agent detection rules; the first rule that matches wins. A group shows the icon of the first of its terminal panes (active pane first) that runs a matching process. An empty list disables the icons. An entry that only has a built-in `name` (claude, antigravity) uses that built-in's `match`/`icon`. Invalid entries are warned about and skipped one by one. |
| `ui.group_icons[].name` | string | - | - | immediate | Rule name (a built-in name such as `claude` or `antigravity` fills in what is left out). |
| `ui.group_icons[].match` | string[] | min 1 items | - | immediate | What identifies the agent; any entry matching any process of the pane's foreground group is enough. Plain text: case-insensitive part of the executable name (argv[0] or the real file name). `args:text`: case-insensitive part of the arguments (for `node .../claude-code/cli.js`). `re:pattern`: a regex searched in the full command line (executable path + arguments). |
| `ui.group_icons[].icon` | string | - | - | immediate | Built-in icon name (`claude`, `antigravity`) or an image file path (.svg/.png/.jpg/.jpeg/.webp/.gif; relative = to the file that contains it, `~` allowed). Single-colour SVGs are tinted with the sidebar's text colour; image files are drawn as they are. |
| `font.family` | string | - | `"Menlo"` | immediate | Font family name (the font must be installed; embedded: JetBrains Mono). |
| `font.fallback` | string[] | - | `["Symbols Nerd Font Mono"]` | immediate | Fallback font families, tried in order for missing glyphs. |
| `font.size` | number | > 0 | `11.0` | immediate | Font size in points (> 0). |
| `font.line_height` | number | > 0 | `1.2` | immediate | Line height as a multiplier of the font size (> 0). |
| `editor.tab_width` | integer | 1..16 | `2` | immediate | Tab stop width, and the number of spaces the Tab key inserts (1-16). |
| `editor.insert_spaces` | boolean | - | `true` | immediate | true: the Tab key inserts spaces; false: it inserts a tab character. |
| `editor.line_numbers` | boolean | - | `true` | immediate | Show the line number gutter. |
| `editor.wrap` | boolean | - | `false` | immediate | true: soft-wrap long lines; false: scroll horizontally. |
| `editor.font.family` | string | - | - | immediate | Font family for editor panes. |
| `editor.font.size` | number | > 0 | - | immediate | Font size in points (> 0). |
| `editor.font.line_height` | number | > 0 | - | immediate | Line height multiplier (> 0). |
| `editor.open_split` | string | auto \| right \| down \| left \| up | `"auto"` | immediate | Where `mt-edit` (and $EDITOR) opens a NEW editor split. auto: right, but below the calling pane when it already sits in a side-by-side split; right / down: always that direction; left / up: always that direction, with the editor on the left / top of the calling pane. |
| `editor.set_editor_env` | boolean | - | `false` | new_panes | true: shells in terminal panes get EDITOR/VISUAL="mt-edit --wait" (`terminal.env` wins). |
| `editor.syntax_highlight` | boolean | - | `true` | immediate | Tree-sitter syntax highlighting (chosen by file extension). |
| `editor.syntax_max_bytes` | integer | 1..1073741824 | `1048576` | immediate | Buffers larger than this many bytes are not highlighted (1 to 1073741824). |
| `editor.large_file_warn_bytes` | integer | 0..1099511627776 | `20971520` | immediate | Ask before opening a file larger than this many bytes (0 = never ask; max 1099511627776). |
| `session.restore` | boolean | - | `true` | immediate | true: save the layout (groups/tabs/splits, terminal cwd, editor files) to ~/.config/minimal-terminal/state/session.json and restore it at launch. Ignored while an explicit `startup` is set (the built-in default `startup` yields to a saved session). |
| `session.restore_window` | boolean | - | `true` | immediate | true: also restore the window size/position/maximized state and the sidebar (needs `restore`). false: open at window.columns/rows. |
| `session.resume_claude` | boolean | - | `true` | immediate | true: terminal panes that were running Claude Code when the app quit are restored with `claude --resume <session id>` typed in (needs `restore`). false: plain shells. |
| `session.save_interval_secs` | integer | 1..3600 | `2` | immediate | While the state changes it is written at most this often, in seconds (1-3600). |
| `ai.claude_skill.install` | string | ask \| always \| never | `"ask"` | restart | Whether the app installs the `minimal-terminal-config` Claude Code skill (lets Claude change these settings) into ~/.claude/skills/ (or $CLAUDE_CONFIG_DIR/skills/). ask: at the first launch, when that directory exists, a terminal tab asks once (yes / not now = ask again in 7 days / never). always: install at launch without asking. never: neither ask nor install. A directory you made or edited is never overwritten and a skill you deleted is not reinstalled. Manual install: `minimal-terminal config skill install` or the menu. Read only at launch. |
| `filetree.root` | string | pattern ^\s*([aA][uU][tT][oO]\|~.*\|/.*)\s*$ | `"auto"` | immediate | `auto` = the focused terminal pane's directory (the tree follows `cd` within ~2s), or an absolute path (`~` allowed). |
| `filetree.show_hidden` | boolean | - | `false` | immediate | Show dotfiles. |
| `filetree.respect_gitignore` | boolean | - | `true` | immediate | Hide what .gitignore / .ignore / global ignore files exclude. |
| `filetree.max_entries` | integer | 1..1000000 | `5000` | immediate | Entries shown per directory; the rest becomes "...and N more" (1-1000000). |
| `window.columns` | integer | 1..1000 | `129` | restart | Initial window width in terminal columns (1-1000). Not used when the previous window state is restored. |
| `window.rows` | integer | 1..1000 | `31` | restart | Initial window height in terminal rows (1-1000). Not used when the previous window state is restored. |
| `window.opacity` | number | 0..1 | `1.0` | immediate | Alpha of the background, 0.0 (clear) - 1.0 (opaque); text stays opaque. Below 1.0 the window itself becomes see-through; changes apply immediately, including crossing 1.0. |
| `window.blur` | boolean | - | `false` | immediate | Blur what is behind the window (macOS; only effective when opacity < 1). |
| `window.titlebar_style` | string | transparent \| hidden | `"transparent"` | immediate | Title bar look (macOS). `transparent`: the window content runs under a transparent title bar and the traffic-light buttons (close / minimise / zoom) sit at the top left of the top row (the look so far). `hidden`: the buttons are hidden and the row's left padding shrinks; the top row (sidebar button, and the group tabs with `ui.tab_layout: titlebar`) stays where it is and dragging its empty space still moves the window. Without the buttons use the `minimize_window` / `toggle_fullscreen` / `quit` actions (menu or keybindings). A native, non-transparent title bar is not offered: it needs the window to be created that way, so it could not apply without a restart. Other platforms ignore this. |
| `window.background_image.path` | string | - | - | immediate | Image file. A relative path is resolved from the directory of the file that contains this value (theme file or config.yaml); `~` and absolute paths work too. Must exist. |
| `window.background_image.fit` | string | cover \| contain \| stretch \| center | `"cover"` | immediate | How the image is fitted to the window. |
| `window.background_image.opacity` | number | 0..1 | `1.0` | immediate | Image opacity, 0.0-1.0. |
| `terminal.shell` | string | - | - | new_panes | Shell program. Default: $SHELL. |
| `terminal.args` | string[] | - | - | new_panes | Arguments passed to the shell, e.g. ["-l"]. |
| `terminal.working_directory` | string | - | `"~"` | new_panes | Directory of new tabs, and of split panes when the focused pane's directory is unknown (a split normally starts in the focused pane's directory); `~` is expanded. A missing directory => warning + home directory. |
| `terminal.new_tab_cwd` | string | fixed \| inherit | `"fixed"` | new_panes | Directory of a new tab (cmd-t). fixed: terminal.working_directory. inherit: the active pane's directory (the tab's first terminal when an editor pane is active); falls back to terminal.working_directory when unknown. Splits always use the focused pane's directory. |
| `terminal.scrollback` | integer | 0..1000000 | `10000` | new_panes | Scrollback lines (0-1000000). |
| `terminal.env` | map | - | `{"TERM":"xterm-256color","COLORTERM":"truecolor"}` | new_panes | Environment variables for the shell (values may be strings, numbers or booleans). |
| `keybindings.<action>` | string \| string[] \| null | key strings such as `cmd-shift-]`; `null` / `[]` disables | per action (`config actions`) | immediate | Rebind one action. Action names, scopes and default keys: `minimal-terminal config actions`. |
| `startup.groups` | object[] | max 20 items; min 1 items | `[{"name":"標準","active":true,"tabs":[{"cwd":"~"}]},{"name":"設定","tabs":[{"title":"config","layout":{"split":"right","ratio":0.5,"panes":[{"cwd":"${config_dir}","focus":true},{"editor":"${config_file}"}]}}]}]` | restart | Groups in sidebar order (1-20; more are ignored with a warning). The built-in default (groups "標準" and "設定") applies only without a saved session; writing this list replaces it and wins over the saved session. Paths accept ~, $HOME, ${config_dir}, ${config_file}. |
| `startup.groups[].name` | string | - | - | restart | Group name (default "Group N"; at most 40 characters). |
| `startup.groups[].active` | boolean | - | - | restart | true: this group is selected at launch (default: the first; the first `true` wins). |
| `startup.groups[].tabs` | object[] | max 20 items | - | restart | Tabs of the group (max 20). Omitted or empty = one plain tab. |
| `startup.groups[].tabs[].title` | string | - | - | restart | Fixed tab title (default: the shell's dynamic title; at most 40 characters). |
| `startup.groups[].tabs[].active` | boolean | - | - | restart | true: this tab is selected at launch (default: the first tab of the group). |
| `startup.groups[].tabs[].cwd` | string | - | - | restart | Absolute working directory (`~` allowed; must exist). Default: terminal.working_directory. |
| `startup.groups[].tabs[].command` | string | - | - | restart | Single-pane tab: command typed into the interactive shell after it starts. Ignored when `layout` is given. |
| `startup.groups[].tabs[].editor` | string | - | - | restart | Single-pane tab: open this file in an editor pane instead of a terminal (exclusive with `command`). |
| `startup.groups[].tabs[].layout.split` | string | right \| down | - | restart | right = side by side, down = stacked. |
| `startup.groups[].tabs[].layout.ratio` | number | 0.1..0.9 | - | restart | Share of the first child, 0.1-0.9 (default 0.5); the others share the rest equally. |
| `startup.groups[].tabs[].layout.panes` | object[] | min 1 items | - | restart | Children: panes or further splits. |
| `startup.groups[].tabs[].layout.cwd` | string | - | - | restart | Absolute working directory (`~`, `$HOME`, `${config_dir}` allowed; must exist). Inherits the tab's `cwd`. |
| `startup.groups[].tabs[].layout.command` | string | - | - | restart | Command typed into the interactive shell after it starts (exclusive with `editor`). |
| `startup.groups[].tabs[].layout.editor` | string | - | - | restart | Open this file in an editor pane (`~`, `$HOME`, `${config_dir}`, `${config_file}` allowed; relative paths use terminal.working_directory). |
| `startup.groups[].tabs[].layout.focus` | boolean | - | - | restart | true: this pane has focus at launch (the first `true` wins). |

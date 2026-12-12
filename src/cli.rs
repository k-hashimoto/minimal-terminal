//! `minimal-terminal config <subcommand>`: inspect and validate the settings without opening a
//! window. Meant for scripts and AI agents (`--json` everywhere). See docs/ai-config.md.
//!
//! Nothing here writes files or starts the GUI; settings are read with the same loader the app uses.

use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};

use crate::settings::config::{self, Config, Layers};
use crate::settings::keymap;
use crate::settings::schema::{self, KeyInfo};
use crate::editing::syntax::CATS;
use crate::settings::themes;

const USAGE: &str = "\
usage: minimal-terminal config <command> [options]

commands:
  validate [FILE] [--json]      check a settings file with the app's own loader
                                (default: the config file in use). Exit 0 = no problems,
                                1 = problems found (syntax error, invalid value, unknown key ...),
                                2 = usage / cannot read the file
  show [--resolved] [--json]    effective values, each marked default / theme / config
  keys [--json] [PREFIX]        every setting: type, allowed values, default, description, when it applies
                                (--markdown: the table used in docs/ai-config.md)
  actions [--json]              keybinding action names with scope and default keys
  path [--json]                 config file, config directory, schema file, themes directory
  themes [--json]               available theme names and where each resolves
                                (dir = theme_dirs, user = themes/, builtin = themes/builtin/, embedded = in the binary)
  theme-export <name>           print the theme (as resolved by `theme: <name>`) to stdout
  schema                        print the JSON Schema of the settings file
  skill install [--force]       install the Claude Code skill `minimal-terminal-config` into ~/.claude/skills/
                                (or $CLAUDE_CONFIG_DIR/skills/); --force overwrites an existing directory
  skill uninstall               remove it (only if it is exactly what this app wrote)
  skill path                    where it is (or would be) installed
  skill status [--json]         installed / outdated / removed / foreign / absent, and the recorded answer
  skill decline [--never]       record a no-answer (asked again in 7 days); --never = never ask
                                (all `skill` commands take --skill minimal-terminal-bot-send for the skill that lets a plain
                                pane's Claude Code message a bot; default minimal-terminal-config)

global option: --config PATH (or $MINIMAL_TERMINAL_CONFIG) selects the config file, as for the app.
";

/// Entry point: `args` are the arguments after `config`. Returns the process exit code.
pub fn run(args: &[String]) -> i32 {
    // Piping into `head` etc. must end quietly, not panic.
    unsafe { libc::signal(libc::SIGPIPE, libc::SIG_DFL) };
    let json = args.iter().any(|a| a == "--json");
    let markdown = args.iter().any(|a| a == "--markdown");
    // Positional arguments: everything that is not an option (or the value of --config).
    let mut pos: Vec<&str> = Vec::new();
    let mut skill_name: Option<&str> = None;
    let mut it = args.iter().skip(1);
    while let Some(a) = it.next() {
        if a == "--config" {
            it.next();
        } else if a == "--skill" {
            skill_name = it.next().map(String::as_str);
        } else if !a.starts_with("--") {
            pos.push(a);
        }
    }
    match args.first().map(String::as_str) {
        Some("validate") => validate_cmd(pos.first().copied(), json),
        Some("show") => show_cmd(json),
        Some("keys") if markdown => {
            print!("{}", schema::markdown_table());
            0
        }
        Some("keys") => keys_cmd(pos.first().copied(), json),
        Some("actions") => actions_cmd(json),
        Some("path") => path_cmd(json),
        Some("themes") => themes_cmd(json),
        Some("theme-export") => theme_export_cmd(pos.first().copied()),
        Some("skill") => skill_cmd(pos.first().copied(), skill_name, args.iter().any(|a| a == "--force"), args.iter().any(|a| a == "--never"), json),
        Some("schema") => {
            print!("{}", schema::schema_text());
            0
        }
        Some("help" | "--help" | "-h") | None => {
            print!("{USAGE}");
            if args.is_empty() { 2 } else { 0 }
        }
        Some(other) => {
            eprintln!("minimal-terminal config: unknown command `{other}`\n");
            eprint!("{USAGE}");
            2
        }
    }
}

/// `config skill ...`: explicit operations on the Claude Code skill (no confirmation; the user typed it).
fn skill_cmd(sub: Option<&str>, skill: Option<&str>, force: bool, never: bool, json: bool) -> i32 {
    use crate::skills::claude_skill as cs;
    let name = skill.unwrap_or(cs::SKILL_NAME);
    let Some(name) = cs::SKILLS.iter().copied().find(|s| *s == name) else {
        eprintln!("minimal-terminal config skill: unknown skill `{name}` (one of: {})", cs::SKILLS.join(", "));
        return 2;
    };
    let Some(env) = cs::Env::for_skill(name) else {
        eprintln!("minimal-terminal config skill: $HOME is not set");
        return 2;
    };
    let files = cs::files_of(name).unwrap_or(cs::SKILL_FILES);
    match sub {
        Some("install") => match cs::install_manual(&env, files, force) {
            Ok(done) => {
                let what = match done {
                    cs::Done::Installed => "installed",
                    cs::Done::Updated => "updated",
                    cs::Done::AlreadyCurrent => "already installed (up to date)",
                };
                println!("Claude Code skill {what}: {}", env.skill_dir().display());
                0
            }
            Err(e) => {
                eprintln!("minimal-terminal config skill: {e}");
                1
            }
        },
        Some("uninstall") => match cs::uninstall(&env, files) {
            Ok(true) => {
                println!("removed {}", env.skill_dir().display());
                0
            }
            Ok(false) => {
                println!("not installed: {}", env.skill_dir().display());
                0
            }
            Err(e) => {
                eprintln!("minimal-terminal config skill: {e}");
                1
            }
        },
        Some("path") => {
            println!("{}", env.skill_dir().display());
            0
        }
        Some("status") => {
            let mode = config::get().ai.claude_skill_install;
            let v = cs::status_json(&env, files, mode, cs::now_secs());
            if json {
                print_json(&v);
            } else {
                for k in ["state", "answer", "skill_dir", "install_setting", "on_launch"] {
                    let val = match &v[k] {
                        Value::String(s) => s.clone(),
                        Value::Null => "-".to_string(),
                        other => other.to_string(),
                    };
                    println!("{k}: {val}");
                }
            }
            0
        }
        Some("decline") => {
            let c = if never { cs::Choice::Never } else { cs::Choice::Later };
            match cs::decline(&env, c, cs::now_secs()) {
                Ok(()) => 0,
                Err(e) => {
                    eprintln!("minimal-terminal config skill: {e}");
                    1
                }
            }
        }
        _ => {
            eprintln!("usage: minimal-terminal config skill <install [--force] | uninstall | path | status [--json] | decline [--never]> [--skill NAME]");
            2
        }
    }
}

fn print_json(v: &Value) {
    println!("{}", serde_json::to_string_pretty(v).expect("serialize"));
}

// --- path -------------------------------------------------------------------------

fn path_cmd(json: bool) -> i32 {
    let src = config::resolve_path();
    let (cfg_path, explicit) = match &src {
        Some((p, e)) => (Some(p.clone()), *e),
        None => (None, false),
    };
    let dir = cfg_path.as_deref().map(config::config_dir);
    let info = json!({
        "config": cfg_path.as_ref().map(|p| p.display().to_string()),
        "exists": cfg_path.as_ref().is_some_and(|p| p.exists()),
        "explicit": explicit,
        "dir": dir.as_ref().map(|d| d.display().to_string()),
        "themes_dir": dir.as_ref().map(|d| d.join("themes").display().to_string()),
        "schema": dir.as_ref().map(|d| d.join(config::SCHEMA_FILE).display().to_string()),
        "docs_dir": dir.as_ref().map(|d| d.join("docs").display().to_string()),
    });
    if json {
        print_json(&info);
    } else {
        match &cfg_path {
            Some(p) => println!("{}", p.display()),
            None => {
                eprintln!("no config file path (HOME is not set)");
                return 2;
            }
        }
    }
    0
}

// --- themes -------------------------------------------------------------------------

/// Config directory and `theme_dirs` of the config file in use (read-only; problems go to stderr).
fn theme_search_setup() -> Option<(PathBuf, Vec<PathBuf>)> {
    let (path, _) = config::resolve_path()?;
    let dir = config::config_dir(&path);
    let root = std::fs::read_to_string(&path).ok().and_then(|t| serde_yaml_ng::from_str::<Value2>(&t).ok());
    let raw = root.as_ref().and_then(|r| r.get("theme_dirs"));
    let (dirs, warnings) = config::capture_warnings(|| config::read_theme_dirs(raw, Some(&dir)));
    for w in warnings {
        eprintln!("warning: {w}");
    }
    Some((dir, dirs))
}

fn themes_cmd(json: bool) -> i32 {
    let Some((dir, dirs)) = theme_search_setup() else {
        eprintln!("no config file path (HOME is not set)");
        return 2;
    };
    let list = themes::list(&dir, &dirs);
    if json {
        print_json(&Value::Array(
            list.iter()
                .map(|e| {
                    json!({
                        "name": e.name,
                        "kind": e.kind.name(),
                        "path": e.path.as_ref().map(|p| p.display().to_string()),
                        "shadows": e.shadows.iter().map(|k| k.name()).collect::<Vec<_>>(),
                    })
                })
                .collect(),
        ));
    } else {
        for e in &list {
            let place = e.path.as_ref().map(|p| p.display().to_string()).unwrap_or_else(|| "(built into the binary)".into());
            let shadows = if e.shadows.is_empty() {
                String::new()
            } else {
                format!("  [shadows: {}]", e.shadows.iter().map(|k| k.name()).collect::<Vec<_>>().join(", "))
            };
            println!("{:<20} {:<9} {}{}", e.name, e.kind.name(), place, shadows);
        }
    }
    0
}

fn theme_export_cmd(name: Option<&str>) -> i32 {
    let Some(name) = name else {
        eprintln!("usage: minimal-terminal config theme-export <name>");
        return 2;
    };
    let Some((dir, dirs)) = theme_search_setup() else {
        eprintln!("no config file path (HOME is not set)");
        return 2;
    };
    match themes::resolve_text(name, &dir, &dirs) {
        Some((_, _, text)) => {
            print!("{text}");
            0
        }
        None => {
            eprintln!("minimal-terminal config: theme `{name}` not found (see `minimal-terminal config themes`)");
            1
        }
    }
}

// --- keys / actions -----------------------------------------------------------------

fn fmt_default(v: &Option<Value>) -> String {
    match v {
        Some(v) => serde_json::to_string(v).unwrap_or_default(),
        None => "-".into(),
    }
}

fn keys_cmd(prefix: Option<&str>, json: bool) -> i32 {
    let keys: Vec<KeyInfo> = schema::keys().into_iter().filter(|k| prefix.is_none_or(|p| k.path.starts_with(p))).collect();
    if json {
        print_json(&Value::Array(keys.iter().map(KeyInfo::to_json).collect()));
    } else {
        for k in &keys {
            let c = if k.constraint.is_empty() { String::new() } else { format!(" ({})", k.constraint) };
            println!("{}  {}{}  default={}  apply={}\n    {}", k.path, k.ty, c, fmt_default(&k.default), k.apply, k.description);
        }
    }
    0
}

fn actions_cmd(json: bool) -> i32 {
    let defaults = Config::default();
    let list: Vec<Value> = keymap::ACTIONS
        .iter()
        .map(|d| {
            json!({
                "name": d.name,
                "scope": d.ctx.name(),
                "label": d.label,
                "default_keys": defaults.keybindings.keys(d.name),
            })
        })
        .collect();
    if json {
        print_json(&Value::Array(list));
    } else {
        for d in keymap::ACTIONS {
            let keys = defaults.keybindings.keys(d.name);
            let keys = if keys.is_empty() { "(none)".to_string() } else { keys.join(", ") };
            println!("{:<22} {:<9} {:<28} {}", d.name, d.ctx.name(), d.label, keys);
        }
    }
    0
}

// --- validate -----------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct Issue {
    /// `error` (the file cannot be used at all) or `warning` (the app would warn and ignore the item).
    pub severity: &'static str,
    pub message: String,
    /// Dotted key path the message is about, when it names one.
    pub path: Option<String>,
    pub line: Option<usize>,
    pub column: Option<usize>,
}

impl Issue {
    fn to_json(&self) -> Value {
        json!({
            "severity": self.severity,
            "message": self.message,
            "path": self.path,
            "line": self.line,
            "column": self.column,
        })
    }
}

/// Check `text` with the app's loader. `dir` resolves theme files and relative paths.
pub fn validate_text(text: &str, origin: &str, dir: &Path) -> (Vec<Issue>, Option<(Config, Layers)>) {
    let err = |message: String, line, column| Issue { severity: "error", message, path: None, line, column };
    if let Err(e) = serde_yaml_ng::from_str::<Value2>(text) {
        let (l, c) = e.location().map(|l| (Some(l.line()), Some(l.column()))).unwrap_or((None, None));
        return (vec![err(e.to_string(), l, c)], None);
    }
    let base = Config::default(); // outside the capture: built-in defaults never warn
    let (res, warnings) = config::capture_warnings(|| config::parse_layered(text, origin, base, Some(dir)));
    let (cfg, layers) = match res {
        Ok(x) => x,
        Err(e) => {
            // "origin:line:col: message" -> keep only the message
            let msg = e.strip_prefix(&format!("{origin}:")).map(str::to_string).unwrap_or(e);
            return (vec![err(msg, None, None)], None);
        }
    };
    let mut issues = Vec::new();
    for w in warnings {
        let path = key_path_in(&w);
        let (line, column) = path.as_deref().and_then(|p| locate(text, p)).map(|(l, c)| (Some(l), Some(c))).unwrap_or((None, None));
        issues.push(Issue { severity: "warning", message: w, path, line, column });
    }
    // Source order (the loader reports section by section); unlocated ones last.
    issues.sort_by_key(|i| (i.line.is_none(), i.line, i.column));
    (issues, Some((cfg, layers)))
}

// serde_yaml_ng::Value under another name (the `Value` imported above is serde_json's).
type Value2 = serde_yaml_ng::Value;

/// The first backtick-quoted token of a loader warning when it looks like a settings key path.
fn key_path_in(msg: &str) -> Option<String> {
    let start = msg.find('`')? + 1;
    let end = start + msg[start..].find('`')?;
    let tok = &msg[start..end];
    let ok = !tok.is_empty() && tok.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '[' | ']' | '-'));
    let top = tok.split(['.', '[']).next().unwrap_or("");
    let known = ["font", "window", "terminal", "theme", "theme_dirs", "ui", "editor", "startup", "session", "ai", "filetree", "github", "keybindings"];
    (ok && known.contains(&top)).then(|| tok.to_string())
}

#[derive(Debug, PartialEq)]
enum Seg {
    Key(String),
    Index(usize),
}

fn parse_path(p: &str) -> Vec<Seg> {
    let mut out = Vec::new();
    for part in p.split('.') {
        let (name, mut rest) = match part.find('[') {
            Some(i) => (&part[..i], &part[i..]),
            None => (part, ""),
        };
        if !name.is_empty() {
            out.push(Seg::Key(name.to_string()));
        }
        while let Some(r) = rest.strip_prefix('[') {
            let Some(end) = r.find(']') else { break };
            if let Ok(i) = r[..end].parse() {
                out.push(Seg::Index(i));
            }
            rest = &r[end + 1..];
        }
    }
    out
}

/// 1-based (line, column) of `path` in the YAML `text`; the deepest part that exists when the
/// full path does not (e.g. a missing key points at its parent).
pub fn locate(text: &str, path: &str) -> Option<(usize, usize)> {
    let mut parser = tree_sitter::Parser::new();
    parser.set_language(&tree_sitter_yaml::LANGUAGE.into()).ok()?;
    let tree = parser.parse(text, None)?;
    let src = text.as_bytes();
    let mut node = tree.root_node();
    let mut best: Option<tree_sitter::Node> = None;
    for seg in parse_path(path) {
        node = unwrap(node);
        let next = match &seg {
            Seg::Key(name) => pair_with_key(node, name, src).map(|(pair, key)| (key, pair.child_by_field_name("value"))),
            Seg::Index(i) => item(node, *i).map(|n| (n, Some(n))),
        };
        let Some((here, value)) = next else { break };
        best = Some(here);
        match value {
            Some(v) => node = v,
            None => break,
        }
    }
    best.map(|n| (n.start_position().row + 1, n.start_position().column + 1))
}

fn unwrap(mut n: tree_sitter::Node) -> tree_sitter::Node {
    while matches!(n.kind(), "stream" | "document" | "block_node" | "flow_node" | "block_sequence_item") {
        let mut c = n.walk();
        match n.named_children(&mut c).find(|c| c.kind() != "comment") {
            Some(child) => n = child,
            None => break,
        }
    }
    n
}

fn pair_with_key<'a>(map: tree_sitter::Node<'a>, name: &str, src: &[u8]) -> Option<(tree_sitter::Node<'a>, tree_sitter::Node<'a>)> {
    if !matches!(map.kind(), "block_mapping" | "flow_mapping") {
        return None;
    }
    let mut c = map.walk();
    for pair in map.named_children(&mut c) {
        if !matches!(pair.kind(), "block_mapping_pair" | "flow_pair") {
            continue;
        }
        let Some(key) = pair.child_by_field_name("key") else { continue };
        let text = key.utf8_text(src).ok()?.trim().trim_matches(['"', '\'']);
        if text == name {
            return Some((pair, key));
        }
    }
    None
}

fn item<'a>(seq: tree_sitter::Node<'a>, i: usize) -> Option<tree_sitter::Node<'a>> {
    let mut c = seq.walk();
    match seq.kind() {
        "block_sequence" => seq.named_children(&mut c).filter(|n| n.kind() == "block_sequence_item").nth(i),
        "flow_sequence" => seq.named_children(&mut c).filter(|n| n.kind() != "comment").nth(i),
        _ => None,
    }
}

fn validate_cmd(file: Option<&str>, json: bool) -> i32 {
    let path: PathBuf = match file {
        Some(f) => PathBuf::from(f),
        None => match config::resolve_path() {
            Some((p, _)) => p,
            None => {
                eprintln!("no config file path (HOME is not set); pass a FILE");
                return 2;
            }
        },
    };
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) => {
            if json {
                print_json(&json!({ "file": path.display().to_string(), "valid": false, "issues": [{
                    "severity": "error", "message": format!("cannot read: {e}"), "path": null, "line": null, "column": null }] }));
            } else {
                eprintln!("{}: cannot read: {e}", path.display());
            }
            return 2;
        }
    };
    let dir = config::config_dir(&path);
    let (issues, _) = validate_text(&text, &path.display().to_string(), &dir);
    if json {
        print_json(&json!({
            "file": path.display().to_string(),
            "valid": issues.is_empty(),
            "issues": issues.iter().map(Issue::to_json).collect::<Vec<_>>(),
        }));
    } else {
        for i in &issues {
            let at = match (i.line, i.column) {
                (Some(l), Some(c)) => format!("{}:{l}:{c}", path.display()),
                _ => path.display().to_string(),
            };
            println!("{at}: {}: {}", i.severity, i.message);
        }
        if issues.is_empty() {
            println!("{}: ok", path.display());
        } else {
            println!("{}: {} problem(s)", path.display(), issues.len());
        }
    }
    if issues.is_empty() { 0 } else { 1 }
}

// --- show --------------------------------------------------------------------------

fn hex(c: u32) -> Value {
    Value::String(format!("#{c:06x}"))
}

/// An f32 setting as a JSON number that prints as written (1.2, not 1.2000000476837158).
fn num(v: f32) -> Value {
    format!("{v}").parse::<f64>().map(Value::from).unwrap_or(Value::Null)
}

fn opt<T: Into<Value>>(v: Option<T>) -> Value {
    v.map(Into::into).unwrap_or(Value::Null)
}

/// Effective settings in the shape of the settings file.
pub fn effective_json(cfg: &Config, raw_startup: Option<&Value>) -> Value {
    use config::{ImageFit, NewTabCwd, OpenSplit};
    let t = &cfg.theme;
    let mut syntax = Map::new();
    for c in CATS {
        syntax.insert(c.key().to_string(), opt(t.editor.syntax.get(c).map(|v| hex(v).as_str().unwrap().to_string())));
    }
    let mut keybindings = Map::new();
    for d in keymap::ACTIONS {
        keybindings.insert(d.name.to_string(), json!(cfg.keybindings.keys(d.name)));
    }
    let env: Map<String, Value> = {
        let mut e: Vec<_> = cfg.terminal.env.iter().collect();
        e.sort();
        e.into_iter().map(|(k, v)| (k.clone(), json!(v))).collect()
    };
    let ef = &cfg.editor.font;
    json!({
        "theme": {
            "mode": match t.mode { config::ThemeModeSetting::Dark => "dark", config::ThemeModeSetting::Light => "light", config::ThemeModeSetting::System => "system" },
            "foreground": hex(t.foreground),
            "background": hex(t.background),
            "ansi": {
                "normal": t.ansi[..8].iter().map(|c| hex(*c)).collect::<Vec<_>>(),
                "bright": t.ansi[8..].iter().map(|c| hex(*c)).collect::<Vec<_>>(),
            },
            "editor": {
                "line_number": hex(t.editor.line_number),
                "current_line": hex(t.editor.current_line),
                "selection": hex(t.editor.selection),
                "cursor": hex(t.editor.cursor),
                "search_match": hex(t.editor.search_match),
                "search_current": hex(t.editor.search_current),
                "syntax": Value::Object(syntax),
            },
            "filetree": {
                "foreground": hex(t.filetree.foreground),
                "directory": hex(t.filetree.directory),
                "selection": hex(t.filetree.selection),
                "active_file": hex(t.filetree.active_file),
                "muted": hex(t.filetree.muted),
                "git_modified": hex(t.filetree.git_modified),
                "git_added": hex(t.filetree.git_added),
            },
            "attention": hex(t.attention),
            "attention_done": hex(t.attention_done),
            "usage": hex(t.usage),
            "surface_tint": t.surface_tint.map(hex),
            "accent": t.accent.map(hex),
            "sidebar_text": t.sidebar_text.map(hex),
            "sidebar_text_dim": t.sidebar_text_dim.map(hex),
            "sidebar_selected": t.sidebar_selected.map(hex),
            "working": t.working.map(hex),
            "sidebar_header": t.sidebar_header.map(hex),
            "sidebar_faint": t.sidebar_faint.map(hex),
            "minimized": { "background": hex(t.minimized.background), "foreground": hex(t.minimized.foreground) },
        },
        "theme_dirs": cfg.theme_dirs.iter().map(|p| p.display().to_string()).collect::<Vec<_>>(),
        "ui": {
            "sidebar_width": num(cfg.ui.sidebar_width),
            "show_group_icons": cfg.ui.show_group_icons,
            "tab_layout": cfg.ui.tab_layout.name(),
            "group_tabs": cfg.ui.group_tabs,
            "show_bots": cfg.ui.show_bots,
            "show_bot_activity": cfg.ui.show_bot_activity,
            "show_agent_sessions": cfg.ui.show_agent_sessions,
            "notify_on_done": cfg.ui.notify_on_done,
            "show_tab_meta": cfg.ui.show_tab_meta,
            "corner_radius": num(cfg.ui.corner_radius),
            "pane_padding": num(cfg.ui.pane_padding),
            "sidebar_padding": num(cfg.ui.sidebar_padding),
            "tab_bar_height": num(cfg.ui.tab_bar_height),
            "show_claude_usage": cfg.ui.show_claude_usage,
            "show_clock": cfg.ui.show_clock,
            "mascot": cfg.ui.mascot,
            "pane_border": cfg.ui.pane_border.name(),
            "group_icons": cfg.ui.group_icons.iter().map(|r| json!({
                "name": r.name,
                "match": r.matchers.iter().map(|m| m.to_text()).collect::<Vec<_>>(),
                "icon": match &r.icon { crate::ui::agent_icons::Icon::Builtin(n) => n.clone(), crate::ui::agent_icons::Icon::File(p) => p.display().to_string() },
            })).collect::<Vec<_>>(),
        },
        "font": {
            "family": cfg.font.family, "fallback": cfg.font.fallback,
            "size": num(cfg.font.size), "line_height": num(cfg.font.line_height),
        },
        "editor": {
            "tab_width": cfg.editor.tab_width,
            "insert_spaces": cfg.editor.insert_spaces,
            "line_numbers": cfg.editor.line_numbers,
            "wrap": cfg.editor.wrap,
            "font": { "family": opt(ef.family.clone()), "size": ef.size.map(num), "line_height": ef.line_height.map(num) },
            "open_split": match cfg.editor.open_split { OpenSplit::Auto => "auto", OpenSplit::Right => "right", OpenSplit::Down => "down", OpenSplit::Left => "left", OpenSplit::Up => "up" },
            "set_editor_env": cfg.editor.set_editor_env,
            "syntax_highlight": cfg.editor.syntax_highlight,
            "syntax_max_bytes": cfg.editor.syntax_max_bytes,
            "large_file_warn_bytes": cfg.editor.large_file_warn_bytes,
        },
        "session": {
            "restore": cfg.session.restore,
            "restore_window": cfg.session.restore_window,
            "resume_claude": cfg.session.resume_claude,
            "save_interval_secs": cfg.session.save_interval_secs,
        },
        "ai": { "claude_skill": { "install": cfg.ai.claude_skill_install.as_str() } },
        "filetree": {
            "root": cfg.filetree.root.as_ref().map(|p| p.display().to_string()).unwrap_or_else(|| "auto".into()),
            "show_hidden": cfg.filetree.show_hidden,
            "respect_gitignore": cfg.filetree.respect_gitignore,
            "max_entries": cfg.filetree.max_entries,
        },
        "github": { "repos": cfg.github.repos.iter().map(|r| r.to_string()).collect::<Vec<_>>() },
        "window": {
            "columns": cfg.window.columns,
            "rows": cfg.window.rows,
            "opacity": num(cfg.window.opacity),
            "blur": cfg.window.blur,
            "titlebar_style": cfg.window.titlebar_style.name(),
            "background_image": match &cfg.window.background_image {
                Some(b) => json!({
                    "path": b.path.display().to_string(),
                    "fit": match b.fit { ImageFit::Cover => "cover", ImageFit::Contain => "contain", ImageFit::Stretch => "stretch", ImageFit::Center => "center" },
                    "opacity": num(b.opacity),
                }),
                None => Value::Null,
            },
        },
        "terminal": {
            "shell": opt(cfg.terminal.shell.clone()),
            "args": cfg.terminal.args,
            "working_directory": opt(cfg.terminal.working_directory.as_ref().map(|p| p.display().to_string())),
            "new_tab_cwd": match cfg.terminal.new_tab_cwd { NewTabCwd::Fixed => "fixed", NewTabCwd::Inherit => "inherit" },
            "scrollback": cfg.terminal.scrollback,
            "env": Value::Object(env),
        },
        "keybindings": Value::Object(keybindings),
        "startup": { "groups": raw_startup.cloned().unwrap_or(Value::Null) },
    })
}

fn lookup<'a>(v: &'a Value, path: &str) -> Option<&'a Value> {
    path.split('.').try_fold(v, |cur, k| cur.get(k))
}

fn lookup_yaml<'a>(m: &'a serde_yaml_ng::Mapping, path: &str) -> Option<&'a Value2> {
    let mut cur: Option<&Value2> = None;
    for (i, k) in path.split('.').enumerate() {
        let next = if i == 0 { m.get(k) } else { cur?.as_mapping()?.get(k) };
        cur = Some(next?);
    }
    cur.filter(|v| !v.is_null())
}

/// Whether `layer` writes a usable `ui.tab_layout` / `ui.group_tabs` (the pair is resolved together, see
/// `config::layer_tab_layout`; no warnings here).
fn writes_tab_layout(layer: &serde_yaml_ng::Mapping) -> bool {
    let ui = lookup_yaml(layer, "ui").and_then(|v| v.as_mapping());
    ui.is_some_and(|ui| {
        ui.get("tab_layout").and_then(|v| v.as_str()).is_some_and(|s| s == "sidebar" || s == "titlebar") || ui.get("group_tabs").is_some_and(|v| v.is_bool())
    })
}

fn origin_of(path: &str, layers: &Layers) -> &'static str {
    if path == "ui.tab_layout" || path == "ui.group_tabs" {
        return if writes_tab_layout(&layers.config) {
            "config"
        } else if writes_tab_layout(&layers.theme) {
            "theme"
        } else {
            "default"
        };
    }
    if lookup_yaml(&layers.config, path).is_some() {
        "config"
    } else if lookup_yaml(&layers.theme, path).is_some() {
        "theme"
    } else {
        "default"
    }
}

fn show_cmd(json: bool) -> i32 {
    let Some((path, explicit)) = config::resolve_path() else {
        eprintln!("no config file path (HOME is not set)");
        return 2;
    };
    let dir = config::config_dir(&path);
    let (text, exists) = match std::fs::read_to_string(&path) {
        Ok(t) => (t, true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && !explicit => (String::new(), false),
        Err(e) => {
            eprintln!("{}: cannot read: {e}", path.display());
            return 2;
        }
    };
    let (issues, loaded) = validate_text(&text, &path.display().to_string(), &dir);
    let Some((cfg, layers)) = loaded else {
        for i in &issues {
            eprintln!("{}: {}: {}", path.display(), i.severity, i.message);
        }
        return 1;
    };
    // `startup` is applied at launch only; show the raw merged value (not a normalized one).
    let mut merged = layers.theme.clone();
    for (k, v) in &layers.config {
        if !v.is_null() {
            merged.insert(k.clone(), v.clone());
        }
    }
    let raw_startup = merged
        .get("startup")
        .and_then(|s| s.as_mapping())
        .and_then(|m| m.get("groups"))
        .and_then(|g| serde_json::to_value(g).ok());
    let eff = effective_json(&cfg, raw_startup.as_ref());

    let mut rows: Vec<Value> = Vec::new();
    for k in schema::keys() {
        if k.path.contains("[]") {
            continue;
        }
        let (value, origin) = if k.path == "theme" {
            (opt(cfg.theme_source.as_ref().map(|p| p.display().to_string())), if cfg.theme_source.is_some() { "config" } else { "default" })
        } else if k.path == "startup.groups" {
            (eff["startup"]["groups"].clone(), origin_of(&k.path, &layers))
        } else {
            (lookup(&eff, &k.path).cloned().unwrap_or(Value::Null), origin_of(&k.path, &layers))
        };
        rows.push(json!({ "path": k.path, "value": value, "origin": origin, "apply": k.apply }));
    }
    if json {
        print_json(&json!({
            "config": path.display().to_string(),
            "config_exists": exists,
            "theme_file": cfg.theme_source.as_ref().map(|p| p.display().to_string()),
            "warnings": issues.iter().map(Issue::to_json).collect::<Vec<_>>(),
            "values": rows,
        }));
    } else {
        println!("# config: {}{}", path.display(), if exists { "" } else { " (missing: defaults)" });
        if let Some(t) = &cfg.theme_source {
            println!("# theme file: {}", t.display());
        }
        for r in &rows {
            println!("{} = {}  # {}", r["path"].as_str().unwrap(), r["value"], r["origin"].as_str().unwrap());
        }
        for i in &issues {
            eprintln!("warning: {}", i.message);
        }
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locates_keys_in_block_and_flow_yaml() {
        let t = "theme: dark.yaml\nfont:\n  size: 13\n  family: { name: x }\nstartup:\n  groups:\n    - name: a\n    - name: b\n";
        assert_eq!(locate(t, "font.size"), Some((3, 3)));
        assert_eq!(locate(t, "startup.groups[1].name"), Some((8, 7)));
        // a missing key points at the deepest existing parent
        assert_eq!(locate(t, "font.nope"), Some((2, 1)));
        assert_eq!(locate(t, "window.opacity"), None);
    }

    #[test]
    fn issues_have_paths_and_positions() {
        let t = "font:\n  size: -1\n  sizee: 3\nkeybindings:\n  new_tab: \"x\"\n";
        let (issues, _) = validate_text(t, "t.yaml", Path::new("."));
        let find = |p: &str| issues.iter().find(|i| i.path.as_deref() == Some(p)).unwrap_or_else(|| panic!("{p}: {issues:?}"));
        assert_eq!(find("font.size").line, Some(2));
        assert_eq!(find("font.sizee").line, Some(3));
        assert_eq!(find("keybindings.new_tab").line, Some(5));
    }

    #[test]
    fn syntax_errors_carry_line_and_column() {
        let (issues, cfg) = validate_text("font:\n  size: [1\n", "t.yaml", Path::new("."));
        assert!(cfg.is_none());
        assert_eq!(issues[0].severity, "error");
        assert!(issues[0].line.is_some() && issues[0].column.is_some(), "{issues:?}");
    }

    #[test]
    fn embedded_files_validate_clean() {
        let mut files = vec![("config.example.yaml", config::INITIAL_CONFIG_YAML)];
        files.extend(crate::settings::themes::BUILTIN_THEMES.iter().copied());
        assert!(files.len() >= 10, "all built-in themes are embedded");
        for (name, text) in files {
            let (issues, cfg) = validate_text(text, name, Path::new("/nonexistent-dir"));
            // The default layout's `${config_dir}` cwd only exists where minimal-terminal was run.
            let issues: Vec<_> = issues.iter().filter(|i| i.path.as_deref() != Some("startup.groups[1].tabs[0].layout.panes[0].cwd")).collect();
            assert!(issues.is_empty(), "{name}: {issues:?}");
            assert!(cfg.is_some());
        }
    }

    #[test]
    fn effective_json_covers_every_listed_key() {
        let cfg = Config::default();
        let eff = effective_json(&cfg, None);
        for k in schema::keys().iter().filter(|k| !k.path.contains("[]") && k.path != "theme") {
            // an unset optional section (window.background_image) is null as a whole
            let mut cur = &eff;
            for part in k.path.split('.') {
                if cur.is_null() {
                    break;
                }
                cur = cur.get(part).unwrap_or_else(|| panic!("show would miss `{}`", k.path));
            }
        }
    }
}

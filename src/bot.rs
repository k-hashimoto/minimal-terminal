//! Experimental "bot" (stage 1): a configured Claude Code session opened in one go.
//! GUI-free; see docs/bot-spec.md. Files under `<root>/<name>/` are the source of truth.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Overrides the bots root (tests, sandboxes).
pub const ENV_BOTS_DIR: &str = "MINIMAL_TERMINAL_BOTS_DIR";
const MAX_NAME: usize = 64;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClaudeOpts {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permission_mode: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extra_args: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BotConfig {
    pub name: String,
    pub workdir: String,
    #[serde(default)]
    pub claude: ClaudeOpts,
}

/// `$MINIMAL_TERMINAL_BOTS_DIR`, else `<home>/.minimal-terminal/bots`.
pub fn bots_root(env_dir: Option<&Path>, home: Option<&Path>) -> Option<PathBuf> {
    match env_dir.filter(|p| p.is_absolute()) {
        Some(d) => Some(d.to_path_buf()),
        None => Some(home?.join(".minimal-terminal/bots")),
    }
}

pub fn default_root() -> Option<PathBuf> {
    let env = std::env::var_os(ENV_BOTS_DIR).map(PathBuf::from);
    let home = std::env::var_os("HOME").map(PathBuf::from);
    bots_root(env.as_deref(), home.as_deref())
}

pub fn validate_name(name: &str) -> Result<(), String> {
    if name.is_empty() {
        return Err("bot name is empty".into());
    }
    if name.len() > MAX_NAME {
        return Err(format!("bot name is too long (max {MAX_NAME})"));
    }
    if name.starts_with('-') {
        return Err("bot name must not start with `-`".into());
    }
    if !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') {
        return Err("bot name may contain only letters, digits, `-` and `_`".into());
    }
    Ok(())
}

/// `~` / `~/x` expanded, relative paths taken from `cwd`; must be an existing directory.
pub fn resolve_workdir(input: &str, home: Option<&Path>, cwd: &Path) -> Result<PathBuf, String> {
    let s = input.trim();
    if s.is_empty() {
        return Err("workdir is empty".into());
    }
    let p = if s == "~" {
        home.ok_or("$HOME is not set")?.to_path_buf()
    } else if let Some(rest) = s.strip_prefix("~/") {
        home.ok_or("$HOME is not set")?.join(rest)
    } else {
        cwd.join(s)
    };
    let p = crate::ipc_proto::lexical_clean(&p);
    if !p.is_dir() {
        return Err(format!("not a directory: {}", p.display()));
    }
    Ok(p)
}

const AGENTS_MD: &str = "\
# {name}

You are {name}, a Claude Code bot. This folder is your home.

- SOUL.md says who you are and how you work. Change it only when your owner asks.
- MEMORY.md is your memory index: one line per fact, each dated (YYYY-MM-DD). Never store secrets (tokens, passwords, keys).
- Details go in memory/<topic>.md; keep the MEMORY.md line short and point to it.
- When you finish a piece of work, add one dated line to memory/journal/YYYY-MM-DD.md.
- Write memory with absolute paths under this home, not under your working directory.
- Keep memory current: fix or remove lines that turn out to be wrong.

minimal-terminal writes this file, CLAUDE.md and bot.yaml at create time; you may edit bot.yaml only when asked.
";

const MEMORY_MD: &str = "# Memory\n\n<!-- one line per fact: `- YYYY-MM-DD fact (see memory/<topic>.md)`; no secrets -->\n";

/// Create the bot directory and its files. Fails if the bot exists.
pub fn create(root: &Path, name: &str, workdir: &Path) -> Result<PathBuf, String> {
    validate_name(name)?;
    let home = root.join(name);
    if home.exists() {
        return Err(format!("bot `{name}` already exists: {}", home.display()));
    }
    let cfg = BotConfig { name: name.into(), workdir: workdir.to_string_lossy().into_owned(), claude: ClaudeOpts::default() };
    let yaml = serde_yaml_ng::to_string(&cfg).map_err(|e| e.to_string())?;
    let io = |e: std::io::Error| format!("cannot write {}: {e}", home.display());
    std::fs::create_dir_all(home.join("memory/journal")).map_err(io)?;
    std::fs::write(home.join("bot.yaml"), yaml).map_err(io)?;
    std::fs::write(home.join("CLAUDE.md"), "@AGENTS.md\n").map_err(io)?;
    std::fs::write(home.join("AGENTS.md"), AGENTS_MD.replace("{name}", name)).map_err(io)?;
    std::fs::write(home.join("SOUL.md"), "").map_err(io)?;
    std::fs::write(home.join("MEMORY.md"), MEMORY_MD).map_err(io)?;
    std::fs::write(home.join("memory/journal/.gitkeep"), "").map_err(io)?;
    Ok(home)
}

pub fn load(root: &Path, name: &str) -> Result<BotConfig, String> {
    validate_name(name)?;
    let p = root.join(name).join("bot.yaml");
    let text = std::fs::read_to_string(&p).map_err(|_| format!("no such bot `{name}` ({})", p.display()))?;
    let cfg: BotConfig = serde_yaml_ng::from_str(&text).map_err(|e| format!("{}: {e}", p.display()))?;
    if cfg.name != name {
        return Err(format!("{}: name `{}` does not match the directory", p.display(), cfg.name));
    }
    Ok(cfg)
}

/// Cheap change signature of the bots dir (names + mtimes of the dir, `bot.yaml`, `SOUL.md`), so a poller
/// can tell when the list needs re-reading without parsing anything.
pub fn stamp(root: &Path) -> Vec<(String, Option<std::time::SystemTime>, Option<std::time::SystemTime>, Option<std::time::SystemTime>)> {
    let mt = |p: PathBuf| std::fs::metadata(p).ok()?.modified().ok();
    let mut v: Vec<_> = std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| {
            let p = e.path();
            (e.file_name().to_string_lossy().into_owned(), mt(p.clone()), mt(p.join("bot.yaml")), mt(p.join("SOUL.md")))
        })
        .collect();
    v.sort_by(|a, b| a.0.cmp(&b.0));
    v
}

/// All readable bots, sorted by name, with the first non-empty line of SOUL.md.
pub fn list(root: &Path) -> Vec<(BotConfig, String)> {
    let mut v: Vec<(BotConfig, String)> = std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let cfg = load(root, &name).ok()?;
            let soul = std::fs::read_to_string(e.path().join("SOUL.md")).unwrap_or_default();
            let first = soul.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("").to_string();
            Some((cfg, first))
        })
        .collect();
    v.sort_by(|a, b| a.0.name.cmp(&b.0.name));
    v
}

/// Where `delete` put the bot home.
#[derive(Debug, PartialEq, Eq)]
pub enum Deleted {
    Trashed(PathBuf),
    Removed,
}

/// `~/.Trash` on macOS (where a move is as good as Finder's delete, minus "Put Back"), nowhere else.
pub fn trash_dir() -> Option<PathBuf> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    let t = PathBuf::from(std::env::var_os("HOME")?).join(".Trash");
    t.is_dir().then_some(t)
}

/// Delete the bot home `<root>/<name>` and nothing else (the workdir is never touched): moved into `trash`
/// when given and possible, otherwise removed for good. The name is validated (no path traversal) and the
/// target must be a real directory (not a symlink) holding a `bot.yaml`.
pub fn delete(root: &Path, name: &str, trash: Option<&Path>) -> Result<Deleted, String> {
    validate_name(name)?;
    let home = root.join(name);
    let meta = std::fs::symlink_metadata(&home).map_err(|_| format!("no such bot `{name}`"))?;
    if !meta.is_dir() || !home.join("bot.yaml").is_file() {
        return Err(format!("{} is not a bot home (no bot.yaml); not deleting", home.display()));
    }
    if let Some(t) = trash {
        for n in 0..100 {
            let dest = t.join(if n == 0 { name.to_string() } else { format!("{name} {n}") });
            if dest.symlink_metadata().is_ok() {
                continue;
            }
            if std::fs::rename(&home, &dest).is_ok() {
                return Ok(Deleted::Trashed(dest));
            }
            break; // e.g. another volume: fall back to removing
        }
    }
    std::fs::remove_dir_all(&home).map_err(|e| format!("cannot delete {}: {e}", home.display()))?;
    Ok(Deleted::Removed)
}

/// Image shown for the bot in the sidebar: the first of `icon.{svg,png,jpg,jpeg,webp}` in the bot home.
pub fn icon_path(home: &Path) -> Option<PathBuf> {
    ["svg", "png", "jpg", "jpeg", "webp"].iter().map(|e| home.join(format!("icon.{e}"))).find(|p| p.is_file())
}

include!(concat!(env!("OUT_DIR"), "/bot_icons.rs"));

/// Index of the built-in icon assigned to `name`: a fixed pseudo-random pick (FNV-1a of the name), so a
/// bot keeps its icon across restarts without storing anything.
pub fn builtin_icon_index(name: &str, count: usize) -> Option<usize> {
    if count == 0 {
        return None;
    }
    let h = name.bytes().fold(0xcbf29ce484222325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3));
    Some((h % count as u64) as usize)
}

/// Icon of the bot for the sidebar, as a path for `svg()`/`img()`: the bot home's own `icon.*` if present,
/// else the built-in `icons/bots/<stem>.svg` picked for its name.
pub fn icon_for(home: &Path, name: &str) -> Option<String> {
    if let Some(p) = icon_path(home) {
        return Some(p.display().to_string());
    }
    let i = builtin_icon_index(name, BOT_ICONS.len())?;
    Some(format!("icons/bots/{}.svg", BOT_ICONS[i].0))
}

pub fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// Short, regenerated at every run; the files stay the source of truth.
/// SOUL.md / MEMORY.md arrive through the SessionStart hook (`settings_json`), not from this text.
pub fn intro(name: &str, home: &Path) -> String {
    let h = home.display();
    format!(
        "あなたは bot {name}。home は {h}。{h}/SOUL.md と {h}/MEMORY.md の内容は SessionStart フックで会話の冒頭に注入される(注入されていなければ自分で読む)。memory は {h}/memory/ に絶対パスで書く。"
    )
}

/// SOUL.md then MEMORY.md of the bot home, each under a heading. Read at call time (latest content);
/// a missing or empty file is skipped. Printed by `bot context` for the SessionStart hook.
pub fn context(home: &Path) -> String {
    let mut out = String::new();
    for f in ["SOUL.md", "MEMORY.md"] {
        let text = std::fs::read_to_string(home.join(f)).unwrap_or_default();
        if text.trim().is_empty() {
            continue;
        }
        out.push_str(&format!("# {f} ({})\n\n{}\n\n", home.join(f).display(), text.trim_end()));
    }
    out
}

/// `--settings` JSON: a SessionStart hook (startup/resume/clear/compact) running `<exe> bot context --home <home>`.
/// claude merges it with user/project settings; nothing is overwritten.
pub fn settings_json(exe: &Path, home: &Path) -> String {
    let command = format!("{} bot context --home {}", shell_quote(&exe.to_string_lossy()), shell_quote(&home.to_string_lossy()));
    serde_json::json!({
        "hooks": { "SessionStart": [ {
            "matcher": "startup|resume|clear|compact",
            "hooks": [ { "type": "command", "command": command } ]
        } ] }
    })
    .to_string()
}

/// Which earlier conversation `run_command` picks up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Resume<'a> {
    New,
    /// `--continue`: the latest conversation of the workdir.
    Last,
    /// `--resume <id>`: one of the bot's sessions (see bot_sessions).
    Id(&'a str),
}

/// The `--name` for a run: a fresh `mt-bot-<bot>-NN` (next number after the sessions on disk and the `open` names),
/// or, resuming a numbered session, its own name (a legacy unnumbered one gets a fresh number).
pub fn pick_session_name(cfg: &BotConfig, resume: Resume, open: &[String]) -> String {
    use crate::bot_sessions as bs;
    let on_disk = bs::projects_dir()
        .map(|p| bs::list(&p, Path::new(&cfg.workdir), &cfg.name, bs::SCAN_MAX))
        .unwrap_or_default();
    let used: Vec<&str> = on_disk.iter().map(|s| s.name.as_str()).chain(open.iter().map(String::as_str)).collect();
    match resume {
        Resume::Id(id) => match on_disk.iter().find(|s| s.id == id) {
            Some(s) => bs::resume_name(&cfg.name, &s.name, used),
            None => bs::next_name(&cfg.name, used),
        },
        _ => bs::next_name(&cfg.name, used),
    }
}

/// Command line typed into the new pane's shell (cwd = workdir). `exe` is this binary (hook runner).
/// Every run is named `session_name` (`--name`, `mt-bot-<name>-NN`), which is how the bot's sessions are told apart
/// from other sessions in the same workdir (bot_sessions).
pub fn run_command(cfg: &BotConfig, home: &Path, exe: &Path, resume: Resume, session_name: &str) -> String {
    let mut parts = vec![
        "claude".to_string(),
        "--name".into(),
        shell_quote(session_name),
        "--append-system-prompt".into(),
        shell_quote(&intro(&cfg.name, home)),
        "--settings".into(),
        shell_quote(&settings_json(exe, home)),
    ];
    if let Some(m) = &cfg.claude.model {
        parts.extend(["--model".into(), shell_quote(m)]);
    }
    if let Some(m) = &cfg.claude.permission_mode {
        parts.extend(["--permission-mode".into(), shell_quote(m)]);
    }
    parts.extend(cfg.claude.extra_args.iter().map(|a| shell_quote(a)));
    match resume {
        Resume::New => {}
        Resume::Last => parts.push("--continue".into()),
        Resume::Id(id) => parts.extend(["--resume".into(), shell_quote(id)]),
    }
    parts.join(" ")
}

/// Panes the sidebar started per bot, with the claude session name each runs; oldest first (the last one is the
/// most recently launched or activated). Generic over the pane id so the logic is unit-testable.
#[derive(Debug)]
pub struct PaneTracker<T: Copy + PartialEq> {
    panes: std::collections::HashMap<String, Vec<(String, T)>>,
}

impl<T: Copy + PartialEq> Default for PaneTracker<T> {
    fn default() -> Self {
        Self { panes: Default::default() }
    }
}

impl<T: Copy + PartialEq> PaneTracker<T> {
    pub fn add(&mut self, bot: &str, session: &str, id: T) {
        self.panes.entry(bot.to_string()).or_default().push((session.to_string(), id));
    }

    pub fn forget(&mut self, bot: &str) {
        self.panes.remove(bot);
    }

    /// Does the bot have at least one pane for which `alive` holds?
    pub fn any_live(&self, bot: &str, alive: impl Fn(T) -> bool) -> bool {
        self.panes.get(bot).is_some_and(|v| v.iter().any(|(_, id)| alive(*id)))
    }

    pub fn contains(&self, id: T) -> bool {
        self.panes.values().any(|v| v.iter().any(|(_, i)| *i == id))
    }

    /// Names of the bot's open sessions (panes for which `alive` holds), oldest first.
    pub fn open_names(&self, bot: &str, alive: impl Fn(T) -> bool) -> Vec<String> {
        self.panes.get(bot).map(|v| v.iter().filter(|(_, id)| alive(*id)).map(|(n, _)| n.clone()).collect()).unwrap_or_default()
    }

    /// The pane running session `name`, if open. It becomes the most recent.
    pub fn activate(&mut self, bot: &str, name: &str, alive: impl Fn(T) -> bool) -> Option<T> {
        let v = self.panes.get_mut(bot)?;
        v.retain(|(_, id)| alive(*id));
        let i = v.iter().position(|(n, _)| n == name)?;
        let e = v.remove(i);
        v.push(e.clone());
        Some(e.1)
    }

    /// The most recently used open pane (closed ones dropped), which becomes the most recent.
    pub fn latest(&mut self, bot: &str, alive: impl Fn(T) -> bool) -> Option<T> {
        let name = self.open_names(bot, &alive).pop()?;
        self.activate(bot, &name, alive)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("mt-bot-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn stamp_changes_when_bots_appear_or_soul_changes() {
        let root = tmp("stamp");
        let empty = stamp(&root);
        assert!(empty.is_empty() && list(&root).is_empty());
        create(&root, "a", &root).unwrap();
        let one = stamp(&root);
        assert_ne!(one, empty);
        assert_eq!(list(&root).len(), 1);
        assert_eq!(stamp(&root), one);
        // SOUL.md edits show up in the list line, so they must change the stamp too
        let soul = root.join("a/SOUL.md");
        std::fs::write(&soul, "x").unwrap();
        std::fs::File::options().write(true).open(&soul).unwrap()
            .set_modified(std::time::SystemTime::UNIX_EPOCH).unwrap();
        assert_ne!(stamp(&root), one);
        std::fs::remove_dir_all(root.join("a")).unwrap();
        assert_eq!(stamp(&root), empty);
    }

    #[test]
    fn delete_removes_only_the_bot_home() {
        let root = tmp("del");
        let wd = tmp("del-wd");
        std::fs::write(wd.join("keep.txt"), "x").unwrap();
        let trash = tmp("del-trash");
        create(&root, "a", &wd).unwrap();
        create(&root, "b", &wd).unwrap();
        create(&root, "c", &wd).unwrap();
        // invalid / traversing / missing names are rejected and nothing is touched
        for bad in ["..", "../x", "a/b", "", "-a", "nope"] {
            assert!(delete(&root, bad, Some(&trash)).is_err(), "{bad}");
        }
        assert!(root.join("a").is_dir());
        // trashed: moved, contents intact; the name in the trash is made unique
        std::fs::create_dir_all(trash.join("a")).unwrap();
        let Deleted::Trashed(dest) = delete(&root, "a", Some(&trash)).unwrap() else { panic!() };
        assert_eq!(dest, trash.join("a 1"));
        assert!(dest.join("bot.yaml").is_file() && !root.join("a").exists());
        // no trash: removed
        assert_eq!(delete(&root, "b", None).unwrap(), Deleted::Removed);
        assert!(!root.join("b").exists() && root.join("c").is_dir());
        // workdir untouched; list / stamp see the deletion
        assert!(wd.join("keep.txt").is_file());
        assert_eq!(list(&root).len(), 1);
        // a dir without bot.yaml (or a symlink) is not a bot home
        std::fs::create_dir_all(root.join("plain")).unwrap();
        assert!(delete(&root, "plain", None).is_err() && root.join("plain").is_dir());
        std::os::unix::fs::symlink(&wd, root.join("link")).unwrap();
        assert!(delete(&root, "link", None).is_err() && wd.join("keep.txt").is_file());
        for d in [root, wd, trash] {
            std::fs::remove_dir_all(d).unwrap();
        }
    }

    fn icon_is_found_by_file_name() {
        let root = tmp("icon");
        assert_eq!(icon_path(&root), None);
        std::fs::write(root.join("icon.png"), "").unwrap();
        assert_eq!(icon_path(&root), Some(root.join("icon.png")));
        std::fs::write(root.join("icon.svg"), "").unwrap();
        assert_eq!(icon_path(&root), Some(root.join("icon.svg")));
    }

    #[test]
    fn builtin_icon_is_stable_and_in_range() {
        assert_eq!(builtin_icon_index("a", 0), None);
        for n in ["a", "mt-dev", "x_1"] {
            let i = builtin_icon_index(n, 5).unwrap();
            assert!(i < 5);
            assert_eq!(builtin_icon_index(n, 5), Some(i));
        }
        let picks: std::collections::HashSet<_> = (0..40).map(|i| builtin_icon_index(&format!("bot{i}"), 5).unwrap()).collect();
        assert!(picks.len() > 1);
    }

    #[test]
    fn own_icon_file_wins_over_builtin() {
        let root = tmp("iconfor");
        assert!(icon_for(&root, "a").is_none_or(|p| p.starts_with("icons/bots/")));
        std::fs::write(root.join("icon.png"), "").unwrap();
        assert_eq!(icon_for(&root, "a"), Some(root.join("icon.png").display().to_string()));
    }

    #[test]
    fn names() {
        for ok in ["a", "my-bot_2", "ABC"] {
            assert!(validate_name(ok).is_ok(), "{ok}");
        }
        for bad in ["", "-x", "a b", "a/b", "..", "日本", "a.b", &"x".repeat(65)] {
            assert!(validate_name(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn root_selection() {
        let h = Path::new("/Users/me");
        assert_eq!(bots_root(None, Some(h)), Some(PathBuf::from("/Users/me/.minimal-terminal/bots")));
        assert_eq!(bots_root(Some(Path::new("/t")), Some(h)), Some(PathBuf::from("/t")));
        assert_eq!(bots_root(Some(Path::new("rel")), Some(h)), bots_root(None, Some(h)));
        assert_eq!(bots_root(None, None), None);
    }

    #[test]
    fn workdir_resolution() {
        let d = tmp("wd");
        std::fs::create_dir_all(d.join("proj")).unwrap();
        std::fs::write(d.join("file"), "").unwrap();
        assert_eq!(resolve_workdir("~/proj", Some(&d), Path::new("/")).unwrap(), d.join("proj"));
        assert_eq!(resolve_workdir("~", Some(&d), Path::new("/")).unwrap(), d);
        assert_eq!(resolve_workdir("proj", None, &d).unwrap(), d.join("proj"));
        assert!(resolve_workdir("~/nope", Some(&d), Path::new("/")).is_err());
        assert!(resolve_workdir("~/file", Some(&d), Path::new("/")).is_err());
        assert!(resolve_workdir("  ", Some(&d), Path::new("/")).is_err());
        assert!(resolve_workdir("~/x", None, Path::new("/")).is_err());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn create_load_list() {
        let root = tmp("root");
        let wd = tmp("work");
        let home = create(&root, "helper", &wd).unwrap();
        assert_eq!(std::fs::read_to_string(home.join("CLAUDE.md")).unwrap(), "@AGENTS.md\n");
        assert!(std::fs::read_to_string(home.join("AGENTS.md")).unwrap().contains("SOUL.md"));
        assert!(home.join("memory/journal").is_dir() && home.join("MEMORY.md").is_file());
        // duplicate / invalid names are rejected and leave nothing behind
        assert!(create(&root, "helper", &wd).unwrap_err().contains("already exists"));
        assert!(create(&root, "bad name", &wd).is_err());
        assert!(!root.join("bad name").exists());
        let cfg = load(&root, "helper").unwrap();
        assert_eq!(cfg.workdir, wd.to_string_lossy());
        assert!(load(&root, "missing").is_err());
        std::fs::write(home.join("SOUL.md"), "\n\n  Code reviewer\nmore\n").unwrap();
        create(&root, "alpha", &wd).unwrap();
        let l = list(&root);
        assert_eq!(l.iter().map(|(c, _)| c.name.as_str()).collect::<Vec<_>>(), ["alpha", "helper"]);
        assert_eq!(l[1].1, "Code reviewer");
        assert_eq!(l[0].1, "");
        assert!(list(&root.join("nonexistent")).is_empty());
        std::fs::remove_dir_all(&root).unwrap();
        std::fs::remove_dir_all(&wd).unwrap();
    }

    #[test]
    fn hook_settings_and_context() {
        let exe = Path::new("/app/Mini Terminal/it's");
        let home = Path::new("/h/my bot");
        let v: serde_json::Value = serde_json::from_str(&settings_json(exe, home)).unwrap();
        let e = &v["hooks"]["SessionStart"][0];
        assert_eq!(e["matcher"], "startup|resume|clear|compact");
        assert_eq!(e["hooks"][0]["type"], "command");
        assert_eq!(e["hooks"][0]["command"], r"'/app/Mini Terminal/it'\''s' bot context --home '/h/my bot'");
        // the whole --settings argument survives one level of shell quoting
        assert!(run_command(&BotConfig { name: "b".into(), workdir: "/w".into(), claude: ClaudeOpts::default() }, home, exe, Resume::New, "mt-bot-b-01")
            .contains(&shell_quote(&settings_json(exe, home))));

        let d = tmp("ctx");
        assert_eq!(context(&d), "");
        std::fs::write(d.join("MEMORY.md"), "- 2026-01-01 fact\n").unwrap();
        std::fs::write(d.join("SOUL.md"), "Reviewer\n").unwrap();
        let c = context(&d);
        assert!(c.find("# SOUL.md").unwrap() < c.find("# MEMORY.md").unwrap());
        assert!(c.contains("Reviewer") && c.contains("- 2026-01-01 fact"));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn run_command_line() {
        let mut cfg = BotConfig { name: "b".into(), workdir: "/w".into(), claude: ClaudeOpts::default() };
        let home = Path::new("/h/b");
        let exe = Path::new("/app/Mini Terminal/minimal-terminal");
        let c = run_command(&cfg, home, exe, Resume::New, "mt-bot-b-01");
        assert!(c.starts_with("claude --name 'mt-bot-b-01' --append-system-prompt '"));
        assert!(c.contains("/h/b/SOUL.md") && c.contains("/h/b/memory/") && !c.contains("--continue"));
        assert!(c.contains(" --settings '") && c.contains("SessionStart") && c.contains("bot context --home"));
        cfg.claude = ClaudeOpts { model: Some("opus".into()), permission_mode: None, extra_args: vec!["--verbose".into()] };
        let c = run_command(&cfg, home, exe, Resume::Last, "mt-bot-b-01");
        assert!(c.contains(" --model 'opus'") && c.contains(" '--verbose'") && c.ends_with(" --continue"));
        assert!(c.contains(" --name 'mt-bot-b-01' "));
        let c = run_command(&cfg, home, exe, Resume::Id("abc-1"), "mt-bot-b-01");
        assert!(c.ends_with(" --resume 'abc-1'") && !c.contains("--continue"));
        assert_eq!(shell_quote("it's"), r"'it'\''s'");
    }

    #[test]
    fn pane_tracker_activates_by_session_name() {
        let mut t = PaneTracker::<u32>::default();
        assert_eq!(t.latest("a", |_| true), None);
        t.add("a", "mt-bot-a-01", 1);
        t.add("a", "mt-bot-a-02", 2);
        t.add("b", "mt-bot-b-01", 9);
        assert!(t.any_live("a", |id| id == 1));
        assert!(!t.any_live("a", |id| id == 7));
        assert!(t.contains(9));
        assert_eq!(t.open_names("a", |_| true), ["mt-bot-a-01", "mt-bot-a-02"]);
        assert_eq!(t.latest("a", |_| true), Some(2));
        // activating a specific session never creates or duplicates one
        assert_eq!(t.activate("a", "mt-bot-a-01", |_| true), Some(1));
        assert_eq!(t.latest("a", |_| true), Some(1));
        assert_eq!(t.open_names("a", |_| true).len(), 2);
        assert_eq!(t.activate("a", "mt-bot-a-03", |_| true), None);
        // closed panes are dropped
        assert_eq!(t.activate("a", "mt-bot-a-02", |id| id == 1), None);
        assert!(!t.contains(2));
        assert!(t.open_names("a", |_| false).is_empty());
        t.forget("b");
        assert!(!t.contains(9));
    }
}

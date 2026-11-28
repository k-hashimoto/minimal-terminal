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

pub fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// Short, regenerated at every run; the files stay the source of truth.
pub fn intro(name: &str, home: &Path) -> String {
    let h = home.display();
    format!(
        "あなたは bot {name}。home は {h}。最初に {h}/SOUL.md と {h}/MEMORY.md を読む。memory は {h}/memory/ に絶対パスで書く。"
    )
}

/// Command line typed into the new pane's shell (cwd = workdir).
pub fn run_command(cfg: &BotConfig, home: &Path, resume: bool) -> String {
    let mut parts = vec!["claude".to_string(), "--append-system-prompt".into(), shell_quote(&intro(&cfg.name, home))];
    if let Some(m) = &cfg.claude.model {
        parts.extend(["--model".into(), shell_quote(m)]);
    }
    if let Some(m) = &cfg.claude.permission_mode {
        parts.extend(["--permission-mode".into(), shell_quote(m)]);
    }
    parts.extend(cfg.claude.extra_args.iter().map(|a| shell_quote(a)));
    if resume {
        parts.push("--continue".into());
    }
    parts.join(" ")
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
    fn run_command_line() {
        let mut cfg = BotConfig { name: "b".into(), workdir: "/w".into(), claude: ClaudeOpts::default() };
        let home = Path::new("/h/b");
        let c = run_command(&cfg, home, false);
        assert!(c.starts_with("claude --append-system-prompt '"));
        assert!(c.contains("/h/b/SOUL.md") && c.contains("/h/b/memory/") && !c.contains("--continue"));
        cfg.claude = ClaudeOpts { model: Some("opus".into()), permission_mode: None, extra_args: vec!["--verbose".into()] };
        let c = run_command(&cfg, home, true);
        assert!(c.contains(" --model 'opus'") && c.contains(" '--verbose'") && c.ends_with(" --continue"));
        assert_eq!(shell_quote("it's"), r"'it'\''s'");
    }
}

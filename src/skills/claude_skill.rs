//! The Claude Code skill `minimal-terminal-config` (skills/minimal-terminal-config/), embedded in
//! the binary and installed into `~/.claude/skills/` (or `$CLAUDE_CONFIG_DIR/skills/`).
//!
//! This writes into another application's directory, so everything here is conservative:
//! * the target directory (`~/.claude`) is never created -- it must already exist;
//! * a directory the app did not write, or that the user edited, is never overwritten;
//! * a skill the user deleted is not brought back;
//! * with `ai.claude_skill.install: ask` (default) the user is asked once, in a terminal tab running
//!   `skills/install.sh` (a thin wrapper around `config skill ...`), before anything is written;
//! * every failure is a warning only.
//!
//! The decision logic (`decide`, `answer_state`, `Facts`) is pure and unit-tested. The terminal tab
//! and the menu item live in workspace.rs and only call into this module; all the real work (copying,
//! hashing, state) is done here, reached from the script through `minimal-terminal config skill`.
//! State is kept in `~/.config/minimal-terminal/state/claude-skill.json`.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub const SKILL_NAME: &str = "minimal-terminal-config";
/// The second skill on this installer (issue #112): lets Claude Code in a plain pane message a bot.
pub const BOT_SEND_SKILL_NAME: &str = "minimal-terminal-bot-send";
/// Both skills follow `ai.claude_skill.install`; each has its own mark / answer in its own state file.
pub const SKILLS: &[&str] = &[SKILL_NAME, BOT_SEND_SKILL_NAME];

/// Embedded files of one of `SKILLS`.
pub fn files_of(name: &str) -> Option<&'static [(&'static str, &'static str)]> {
    match name {
        SKILL_NAME => Some(SKILL_FILES),
        BOT_SEND_SKILL_NAME => Some(BOT_SEND_SKILL_FILES),
        _ => None,
    }
}
/// How long answering "no" suppresses the installer.
pub const SNOOZE_SECS: u64 = 7 * 24 * 3600;

include!(concat!(env!("OUT_DIR"), "/claude_skill_files.rs"));

/// The interactive installer (POSIX sh), written to `scripts/claude-skill-install.sh` and run in a
/// terminal tab. It holds no logic of its own: it calls `$MINIMAL_TERMINAL_BIN config skill ...`.
pub const INSTALL_SCRIPT: &str = include_str!("../../skills/install.sh");
pub const INSTALL_SCRIPT_NAME: &str = "claude-skill-install.sh";

// --- settings ------------------------------------------------------------------

/// `ai.claude_skill.install`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstallMode {
    /// Ask once (installer in a terminal tab) before the first install.
    Ask,
    /// Install without asking.
    Always,
    /// Neither ask nor install (the CLI / menu still work).
    Never,
}

impl InstallMode {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "ask" => Some(Self::Ask),
            "always" => Some(Self::Always),
            "never" => Some(Self::Never),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ask => "ask",
            Self::Always => "always",
            Self::Never => "never",
        }
    }
}

// --- persisted state -----------------------------------------------------------

/// What the user answered to the dialog.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Answer {
    /// "yes" (or a manual install): updates happen without asking again.
    Installed,
    /// "no": ask again after `snooze_until`.
    Later,
    /// "never": no more questions, no automatic install.
    Never,
}

/// What the app wrote (the "mark"): where and which content.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Marker {
    pub dir: String,
    pub hash: String,
    pub version: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct State {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub install: Option<Marker>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<Answer>,
    /// Unix seconds; while `answer` is `Later` the dialog is not shown before this.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snooze_until: Option<u64>,
}

// --- where things are ----------------------------------------------------------

/// Target directory and state file. Built from the process environment, or explicitly in tests.
#[derive(Clone, Debug)]
pub struct Env {
    /// `$CLAUDE_CONFIG_DIR` or `$HOME/.claude`.
    pub claude_dir: PathBuf,
    pub state_file: PathBuf,
    /// Which skill (one of `SKILLS`): the directory under `skills/`.
    pub name: &'static str,
}

impl Env {
    pub fn from_process() -> Option<Env> {
        Self::for_skill(SKILL_NAME)
    }

    /// `name` is one of `SKILLS`. `minimal-terminal-config` keeps its original state file.
    pub fn for_skill(name: &'static str) -> Option<Env> {
        let home = crate::settings::config::home()?;
        let file = if name == SKILL_NAME { "claude-skill.json".to_string() } else { format!("claude-skill-{name}.json") };
        Some(Env {
            claude_dir: claude_dir_from(std::env::var_os("CLAUDE_CONFIG_DIR"), &home),
            state_file: home.join(".config/minimal-terminal/state").join(file),
            name,
        })
    }

    pub fn skill_dir(&self) -> PathBuf {
        self.claude_dir.join("skills").join(self.name)
    }
}

pub fn claude_dir_from(var: Option<std::ffi::OsString>, home: &Path) -> PathBuf {
    match var {
        Some(v) if !v.is_empty() => PathBuf::from(v),
        _ => home.join(".claude"),
    }
}

pub fn load_state(env: &Env) -> State {
    std::fs::read_to_string(&env.state_file)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

pub fn save_state(env: &Env, st: &State) -> Result<(), String> {
    let write = || -> std::io::Result<()> {
        if let Some(p) = env.state_file.parent() {
            std::fs::create_dir_all(p)?;
        }
        let mut text = serde_json::to_string_pretty(st).map_err(std::io::Error::other)?;
        text.push('\n');
        std::fs::write(&env.state_file, text)
    };
    write().map_err(|e| format!("cannot write {}: {e}", env.state_file.display()))
}

// --- content hash --------------------------------------------------------------

/// FNV-1a 64 over (path, content) of every file, sorted by path. Not cryptographic: it only has to
/// tell "what the app wrote" from "something else".
pub(crate) fn hash_files(files: &[(String, Vec<u8>)]) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut feed = |bytes: &[u8]| {
        for b in bytes {
            h ^= u64::from(*b);
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
    };
    for (path, content) in files {
        feed(path.as_bytes());
        feed(&[0]);
        feed(&(content.len() as u64).to_le_bytes());
        feed(content);
    }
    format!("{h:016x}")
}

pub fn embedded_hash(files: &[(&str, &str)]) -> String {
    let mut v: Vec<(String, Vec<u8>)> = files.iter().map(|(p, c)| (p.to_string(), c.as_bytes().to_vec())).collect();
    v.sort();
    hash_files(&v)
}

/// Hash of what is on disk under `dir`; `None` when it holds anything that is not a plain file or
/// directory (symlinks...) or cannot be read -- such a directory is never the app's own.
fn disk_hash(dir: &Path) -> Option<String> {
    disk_hash_skipping(dir, "")
}

/// `disk_hash` ignoring a file called `skip` directly in `dir` (the mark the builtin skills keep next to
/// their files, see builtin_skills.rs).
pub(crate) fn disk_hash_skipping(dir: &Path, skip: &str) -> Option<String> {
    fn walk(base: &Path, dir: &Path, skip: &str, out: &mut Vec<(String, Vec<u8>)>) -> Option<()> {
        for e in std::fs::read_dir(dir).ok()? {
            let e = e.ok()?;
            let ft = e.file_type().ok()?;
            let p = e.path();
            if ft.is_file() && dir == base && !skip.is_empty() && e.file_name() == skip {
                continue;
            }
            if ft.is_dir() {
                walk(base, &p, skip, out)?;
            } else if ft.is_file() {
                let rel = p.strip_prefix(base).ok()?.components().map(|c| c.as_os_str().to_str().map(str::to_string)).collect::<Option<Vec<_>>>()?.join("/");
                out.push((rel, std::fs::read(&p).ok()?));
            } else {
                return None;
            }
        }
        Some(())
    }
    let mut v = Vec::new();
    walk(dir, dir, skip, &mut v)?;
    v.sort();
    Some(hash_files(&v))
}

// --- facts and the pure decision -----------------------------------------------

/// What the skill directory looks like, relative to what the app wrote.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dir {
    Absent,
    /// Exactly what the app wrote earlier; `current` = it is also the embedded version.
    Pristine { current: bool },
    /// Anything else that exists: the user's own, edited, a symlink, no mark for this location.
    Foreign,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Facts {
    /// `~/.claude` (or `$CLAUDE_CONFIG_DIR`) exists as a directory.
    pub claude_dir_exists: bool,
    pub dir: Dir,
    /// The state has a mark for this very location (the app installed here before).
    pub marked: bool,
}

pub fn probe(env: &Env, st: &State, files: &[(&str, &str)]) -> Facts {
    let skill = env.skill_dir();
    let here = skill.display().to_string();
    let marker = st.install.as_ref().filter(|m| m.dir == here);
    let dir = match std::fs::symlink_metadata(&skill) {
        Err(_) => Dir::Absent,
        Ok(md) if md.is_dir() => match (marker, disk_hash(&skill)) {
            (Some(m), Some(h)) if m.hash == h => Dir::Pristine { current: h == embedded_hash(files) },
            _ => Dir::Foreign,
        },
        Ok(_) => Dir::Foreign,
    };
    Facts { claude_dir_exists: env.claude_dir.is_dir(), dir, marked: marker.is_some() }
}

/// What to do at app launch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Plan {
    Nothing,
    /// Write the skill without asking (`always`).
    Install,
    /// Replace an unedited, older copy the user already accepted.
    Update,
    /// Ask first: run the installer script in a terminal tab (`ask`).
    Installer,
}

pub fn decide(mode: InstallMode, f: &Facts, st: &State, now: u64) -> Plan {
    if mode == InstallMode::Never || !f.claude_dir_exists {
        return Plan::Nothing;
    }
    match f.dir {
        // user-made or edited: hands off, whatever the mode or the answers
        Dir::Foreign => Plan::Nothing,
        Dir::Pristine { current: true } => Plan::Nothing,
        // the user accepted the install earlier (dialog, `always` or the CLI/menu): keep it current
        Dir::Pristine { current: false } => Plan::Update,
        Dir::Absent => {
            // installed here before and now gone: the user removed it; never bring it back
            if f.marked {
                return Plan::Nothing;
            }
            match mode {
                InstallMode::Always => Plan::Install,
                InstallMode::Ask => match st.answer {
                    Some(Answer::Never) => Plan::Nothing,
                    Some(Answer::Later) if st.snooze_until.is_some_and(|t| now < t) => Plan::Nothing,
                    _ => Plan::Installer,
                },
                InstallMode::Never => Plan::Nothing,
            }
        }
    }
}

/// A "no" answer to the installer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    /// "n": not now (asked again after `SNOOZE_SECS`).
    Later,
    /// "never": no more questions.
    Never,
}

/// State after a "no" answer. (A "yes" is `write_skill`, which records `Installed`.)
pub fn answer_state(mut st: State, c: Choice, now: u64) -> State {
    match c {
        Choice::Later => {
            st.answer = Some(Answer::Later);
            st.snooze_until = Some(now + SNOOZE_SECS);
        }
        Choice::Never => {
            st.answer = Some(Answer::Never);
            st.snooze_until = None;
        }
    }
    st
}

pub fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

// --- actions -------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Done {
    Installed,
    Updated,
    AlreadyCurrent,
}

/// Write the files (replacing a previous copy of the directory) and record the mark + `Installed`.
fn write_skill(env: &Env, files: &[(&str, &str)]) -> Result<(), String> {
    let skill = env.skill_dir();
    let io = |what: &str, e: std::io::Error| format!("{what} {}: {e}", skill.display());
    if let Ok(md) = std::fs::symlink_metadata(&skill) {
        if md.is_dir() {
            std::fs::remove_dir_all(&skill).map_err(|e| io("cannot replace", e))?;
        } else {
            std::fs::remove_file(&skill).map_err(|e| io("cannot replace", e))?;
        }
    }
    for (rel, content) in files {
        let path = skill.join(rel);
        if let Some(p) = path.parent() {
            std::fs::create_dir_all(p).map_err(|e| io("cannot create", e))?;
        }
        std::fs::write(&path, content).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    }
    let mut st = load_state(env);
    st.install = Some(Marker { dir: skill.display().to_string(), hash: embedded_hash(files), version: env!("CARGO_PKG_VERSION").to_string() });
    st.answer = Some(Answer::Installed);
    st.snooze_until = None;
    save_state(env, &st)
}

/// Run what `decide` said, for `Install` / `Update` (no dialog needed).
pub fn run_plan(plan: Plan, env: &Env, files: &[(&str, &str)]) -> Result<Option<Done>, String> {
    match plan {
        Plan::Install => write_skill(env, files).map(|()| Some(Done::Installed)),
        Plan::Update => write_skill(env, files).map(|()| Some(Done::Updated)),
        Plan::Nothing | Plan::Installer => Ok(None),
    }
}

/// `config skill install` / the menu item: the user asked for it. Creates `~/.claude/skills` when
/// missing. Without `force` an existing directory that is not the app's own unedited copy is refused.
pub fn install_manual(env: &Env, files: &[(&str, &str)], force: bool) -> Result<Done, String> {
    let st = load_state(env);
    let f = probe(env, &st, files);
    match f.dir {
        Dir::Pristine { current: true } => {
            // make sure the answer is recorded even when the directory was copied by hand
            return Ok(Done::AlreadyCurrent);
        }
        Dir::Pristine { current: false } => write_skill(env, files).map(|()| Done::Updated)?,
        Dir::Foreign if !force => {
            return Err(format!(
                "{} already exists and was not written by minimal-terminal (or was edited); nothing changed. Use `--force` to overwrite it.",
                env.skill_dir().display()
            ));
        }
        Dir::Foreign | Dir::Absent => write_skill(env, files).map(|()| Done::Installed)?,
    };
    Ok(if matches!(f.dir, Dir::Pristine { .. }) { Done::Updated } else { Done::Installed })
}

/// `config skill uninstall`: remove the directory only when it is exactly what the app wrote. The mark
/// stays, so the app does not install it again by itself.
pub fn uninstall(env: &Env, files: &[(&str, &str)]) -> Result<bool, String> {
    let st = load_state(env);
    match probe(env, &st, files).dir {
        Dir::Absent => Ok(false),
        Dir::Foreign => Err(format!(
            "{} was not written by minimal-terminal, or was edited; not removing it (delete it yourself if you want it gone)",
            env.skill_dir().display()
        )),
        Dir::Pristine { .. } => std::fs::remove_dir_all(env.skill_dir())
            .map(|()| true)
            .map_err(|e| format!("cannot remove {}: {e}", env.skill_dir().display())),
    }
}

/// `config skill decline [--never]`: record a "no".
pub fn decline(env: &Env, c: Choice, now: u64) -> Result<(), String> {
    save_state(env, &answer_state(load_state(env), c, now))
}

/// `config skill status`: where things stand, for the installer script and for people.
pub fn status_json(env: &Env, files: &[(&str, &str)], mode: InstallMode, now: u64) -> serde_json::Value {
    let st = load_state(env);
    let f = probe(env, &st, files);
    let state = match f.dir {
        Dir::Absent if f.marked => "removed",
        Dir::Absent => "absent",
        Dir::Pristine { current: true } => "installed",
        Dir::Pristine { current: false } => "outdated",
        Dir::Foreign => "foreign",
    };
    serde_json::json!({
        "skill_dir": env.skill_dir().display().to_string(),
        "claude_dir_exists": f.claude_dir_exists,
        "state": state,
        "answer": st.answer,
        "snooze_until": st.snooze_until,
        "install_setting": mode.as_str(),
        "on_launch": format!("{:?}", decide(mode, &f, &st, now)).to_lowercase(),
        "embedded_hash": embedded_hash(files),
    })
}

// --- the installer script ------------------------------------------------------

/// `~/.config/minimal-terminal/scripts/` (app-managed; rewritten when its content differs).
pub fn script_path(env: &Env) -> Option<PathBuf> {
    env.state_file.parent()?.parent().map(|d| d.join("scripts").join(INSTALL_SCRIPT_NAME))
}

pub fn write_script(env: &Env) -> Result<PathBuf, String> {
    use std::os::unix::fs::PermissionsExt;
    let path = script_path(env).ok_or("no scripts directory")?;
    let w = || -> std::io::Result<()> {
        if std::fs::read_to_string(&path).is_ok_and(|c| c == INSTALL_SCRIPT) {
            return Ok(());
        }
        if let Some(p) = path.parent() {
            std::fs::create_dir_all(p)?;
        }
        std::fs::write(&path, INSTALL_SCRIPT)?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
    };
    w().map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static N: AtomicUsize = AtomicUsize::new(0);

    /// A fresh temp "HOME" with an optional existing `.claude`.
    fn env(with_claude: bool) -> Env {
        let root = std::env::temp_dir().join(format!("mt-skill-test-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        if with_claude {
            std::fs::create_dir_all(root.join(".claude")).unwrap();
        }
        Env { claude_dir: root.join(".claude"), state_file: root.join(".config/minimal-terminal/state/claude-skill.json"), name: SKILL_NAME }
    }

    const V1: &[(&str, &str)] = &[("SKILL.md", "one"), ("reference.md", "ref one")];
    const V2: &[(&str, &str)] = &[("SKILL.md", "two"), ("reference.md", "ref one"), ("extra/a.md", "new file")];

    fn plan(mode: InstallMode, env: &Env, files: &[(&str, &str)], now: u64) -> Plan {
        let st = load_state(env);
        decide(mode, &probe(env, &st, files), &st, now)
    }

    #[derive(Clone, Copy)]
    enum Reply {
        Yes,
        No,
        Never,
    }

    /// What the app does at launch; the installer is answered with `reply` (what the script does through
    /// `config skill install` / `decline`).
    fn launch(mode: InstallMode, env: &Env, files: &[(&str, &str)], now: u64, reply: Reply) -> Plan {
        let p = plan(mode, env, files, now);
        match p {
            Plan::Installer => match reply {
                Reply::Yes => write_skill(env, files).unwrap(),
                Reply::No => decline(env, Choice::Later, now).unwrap(),
                Reply::Never => decline(env, Choice::Never, now).unwrap(),
            },
            other => {
                run_plan(other, env, files).unwrap();
            }
        }
        p
    }

    #[test]
    fn embedded_skill_is_valid() {
        let skill = SKILL_FILES.iter().find(|(p, _)| *p == "SKILL.md").expect("SKILL.md").1;
        let rest = skill.strip_prefix("---\n").expect("frontmatter starts the file");
        let (front, body) = rest.split_once("\n---\n").expect("frontmatter is closed");
        let v: serde_yaml_ng::Value = serde_yaml_ng::from_str(front).expect("frontmatter is YAML");
        assert_eq!(v["name"].as_str(), Some(SKILL_NAME), "name matches the directory name");
        let d = v["description"].as_str().expect("description");
        assert!(d.contains("minimal-terminal") && d.contains("設定") && d.len() > 100);
        assert!(body.contains("config validate") && body.contains("config keys"));
        // aux files referenced from SKILL.md are shipped
        for (p, c) in SKILL_FILES {
            assert!(!c.trim().is_empty(), "{p}");
        }
        assert!(SKILL_FILES.iter().any(|(p, _)| *p == "reference.md") && skill.contains("reference.md"));
    }

    #[test]
    fn claude_dir_prefers_env_var() {
        let home = Path::new("/h");
        assert_eq!(claude_dir_from(None, home), Path::new("/h/.claude"));
        assert_eq!(claude_dir_from(Some("".into()), home), Path::new("/h/.claude"));
        assert_eq!(claude_dir_from(Some("/x/cc".into()), home), Path::new("/x/cc"));
    }

    #[test]
    fn always_installs_new_and_records_mark() {
        let e = env(true);
        assert_eq!(launch(InstallMode::Always, &e, V1, 0, Reply::Never), Plan::Install);
        assert_eq!(std::fs::read_to_string(e.skill_dir().join("SKILL.md")).unwrap(), "one");
        let st = load_state(&e);
        assert_eq!(st.install.as_ref().unwrap().hash, embedded_hash(V1));
        assert_eq!(st.answer, Some(Answer::Installed));
        // second launch: nothing to do
        assert_eq!(plan(InstallMode::Always, &e, V1, 0), Plan::Nothing);
    }

    #[test]
    fn skips_without_claude_dir_and_does_not_create_it() {
        let e = env(false);
        for mode in [InstallMode::Ask, InstallMode::Always] {
            assert_eq!(plan(mode, &e, V1, 0), Plan::Nothing);
        }
        assert!(!e.claude_dir.exists());
        assert!(!e.state_file.exists());
        // once it exists, the next launch proceeds
        std::fs::create_dir_all(&e.claude_dir).unwrap();
        assert_eq!(plan(InstallMode::Always, &e, V1, 0), Plan::Install);
        assert_eq!(plan(InstallMode::Ask, &e, V1, 0), Plan::Installer);
    }

    #[test]
    fn never_does_nothing() {
        let e = env(true);
        assert_eq!(plan(InstallMode::Never, &e, V1, 0), Plan::Nothing);
        // not even an update of an installed copy
        write_skill(&e, V1).unwrap();
        assert_eq!(plan(InstallMode::Never, &e, V2, 0), Plan::Nothing);
    }

    #[test]
    fn user_made_directory_is_never_overwritten() {
        let e = env(true);
        std::fs::create_dir_all(e.skill_dir()).unwrap();
        std::fs::write(e.skill_dir().join("SKILL.md"), "mine").unwrap();
        for mode in [InstallMode::Ask, InstallMode::Always] {
            assert_eq!(plan(mode, &e, V1, 0), Plan::Nothing, "{mode:?}");
        }
        assert_eq!(std::fs::read_to_string(e.skill_dir().join("SKILL.md")).unwrap(), "mine");
        assert!(!e.state_file.exists(), "no mark written");
    }

    #[test]
    fn edited_directory_is_not_overwritten_even_when_newer_is_embedded() {
        let e = env(true);
        launch(InstallMode::Always, &e, V1, 0, Reply::Yes);
        std::fs::write(e.skill_dir().join("SKILL.md"), "edited").unwrap();
        assert_eq!(plan(InstallMode::Always, &e, V2, 0), Plan::Nothing);
        // an extra file counts as an edit too
        let e2 = env(true);
        launch(InstallMode::Always, &e2, V1, 0, Reply::Yes);
        std::fs::write(e2.skill_dir().join("mine.md"), "x").unwrap();
        assert_eq!(plan(InstallMode::Always, &e2, V2, 0), Plan::Nothing);
        assert_eq!(std::fs::read_to_string(e.skill_dir().join("SKILL.md")).unwrap(), "edited");
    }

    #[test]
    fn unedited_copy_is_updated_when_embedded_changes() {
        let e = env(true);
        launch(InstallMode::Always, &e, V1, 0, Reply::Yes);
        // also under `ask`: the user accepted before
        assert_eq!(launch(InstallMode::Ask, &e, V2, 0, Reply::Never), Plan::Update);
        assert_eq!(std::fs::read_to_string(e.skill_dir().join("SKILL.md")).unwrap(), "two");
        assert_eq!(std::fs::read_to_string(e.skill_dir().join("extra/a.md")).unwrap(), "new file");
        assert_eq!(load_state(&e).install.unwrap().hash, embedded_hash(V2));
        assert_eq!(plan(InstallMode::Ask, &e, V2, 0), Plan::Nothing);
    }

    #[test]
    fn deleted_skill_is_not_reinstalled() {
        for mode in [InstallMode::Ask, InstallMode::Always] {
            let e = env(true);
            launch(InstallMode::Always, &e, V1, 0, Reply::Yes);
            std::fs::remove_dir_all(e.skill_dir()).unwrap();
            assert_eq!(plan(mode, &e, V1, 10_000_000), Plan::Nothing, "{mode:?}");
            assert_eq!(plan(mode, &e, V2, 10_000_000), Plan::Nothing, "{mode:?} newer version");
        }
    }

    #[test]
    fn ask_flow_install_later_never() {
        // first launch asks; "install" writes and records
        let e = env(true);
        assert_eq!(launch(InstallMode::Ask, &e, V1, 100, Reply::Yes), Plan::Installer);
        assert!(e.skill_dir().join("SKILL.md").exists());
        assert_eq!(load_state(&e).answer, Some(Answer::Installed));
        assert_eq!(plan(InstallMode::Ask, &e, V1, 101), Plan::Nothing);

        // "later" is silent for the snooze period, then asks again
        let e = env(true);
        assert_eq!(launch(InstallMode::Ask, &e, V1, 100, Reply::No), Plan::Installer);
        assert!(!e.skill_dir().exists());
        let until = load_state(&e).snooze_until.unwrap();
        assert_eq!(until, 100 + SNOOZE_SECS);
        assert_eq!(plan(InstallMode::Ask, &e, V1, until - 1), Plan::Nothing);
        assert_eq!(plan(InstallMode::Ask, &e, V1, until), Plan::Installer);
        // `always` ignores the snooze (the user chose "always" in config.yaml)
        assert_eq!(plan(InstallMode::Always, &e, V1, 101), Plan::Install);

        // "never" asks no more, forever, and installs nothing
        let e = env(true);
        assert_eq!(launch(InstallMode::Ask, &e, V1, 100, Reply::Never), Plan::Installer);
        assert_eq!(plan(InstallMode::Ask, &e, V1, u64::MAX), Plan::Nothing);
        assert!(!e.skill_dir().exists());
    }

    #[test]
    fn answer_state_transitions() {
        let s = answer_state(State::default(), Choice::Later, 5);
        assert_eq!((s.answer, s.snooze_until), (Some(Answer::Later), Some(5 + SNOOZE_SECS)));
        let s = answer_state(s, Choice::Never, 6);
        assert_eq!((s.answer, s.snooze_until), (Some(Answer::Never), None));
    }

    #[test]
    fn ask_does_not_prompt_over_a_user_directory() {
        let e = env(true);
        std::fs::create_dir_all(e.skill_dir()).unwrap();
        assert_eq!(plan(InstallMode::Ask, &e, V1, 0), Plan::Nothing);
    }

    #[test]
    fn different_claude_dir_is_a_fresh_location() {
        let e = env(true);
        launch(InstallMode::Always, &e, V1, 0, Reply::Yes);
        // CLAUDE_CONFIG_DIR now points elsewhere: the old mark does not apply there
        let other = e.claude_dir.with_file_name("other-claude");
        std::fs::create_dir_all(&other).unwrap();
        let e2 = Env { claude_dir: other, state_file: e.state_file.clone(), name: SKILL_NAME };
        assert_eq!(plan(InstallMode::Always, &e2, V1, 0), Plan::Install);
        // a same-named directory there is not ours
        std::fs::create_dir_all(e2.skill_dir()).unwrap();
        assert_eq!(plan(InstallMode::Always, &e2, V1, 0), Plan::Nothing);
    }

    #[test]
    fn write_failure_is_an_error_not_a_panic() {
        let e = env(true);
        // `skills` is a file, so the directory cannot be created
        std::fs::write(e.claude_dir.join("skills"), "x").unwrap();
        assert!(run_plan(Plan::Install, &e, V1).is_err());
    }

    #[test]
    fn manual_install_and_force() {
        // creates the missing ~/.claude too
        let e = env(false);
        assert_eq!(install_manual(&e, V1, false), Ok(Done::Installed));
        assert!(e.skill_dir().join("SKILL.md").exists());
        assert_eq!(install_manual(&e, V1, false), Ok(Done::AlreadyCurrent));
        assert_eq!(install_manual(&e, V2, false), Ok(Done::Updated));

        // a foreign directory is refused without --force, replaced with it
        std::fs::write(e.skill_dir().join("SKILL.md"), "mine").unwrap();
        assert!(install_manual(&e, V2, false).is_err());
        assert_eq!(std::fs::read_to_string(e.skill_dir().join("SKILL.md")).unwrap(), "mine");
        assert_eq!(install_manual(&e, V2, true), Ok(Done::Installed));
        assert_eq!(std::fs::read_to_string(e.skill_dir().join("SKILL.md")).unwrap(), "two");

        // manual install works after "never" and after a deletion
        let e = env(true);
        launch(InstallMode::Ask, &e, V1, 0, Reply::Never);
        assert_eq!(install_manual(&e, V1, false), Ok(Done::Installed));
        std::fs::remove_dir_all(e.skill_dir()).unwrap();
        assert_eq!(install_manual(&e, V1, false), Ok(Done::Installed));
    }

    #[test]
    fn uninstall_removes_only_the_apps_own_copy_and_is_final() {
        let e = env(true);
        assert_eq!(uninstall(&e, V1), Ok(false));
        install_manual(&e, V1, false).unwrap();
        assert_eq!(uninstall(&e, V1), Ok(true));
        assert!(!e.skill_dir().exists());
        // not revived at the next launch
        assert_eq!(plan(InstallMode::Always, &e, V2, 0), Plan::Nothing);

        install_manual(&e, V1, false).unwrap();
        std::fs::write(e.skill_dir().join("SKILL.md"), "edited").unwrap();
        assert!(uninstall(&e, V1).is_err());
        assert!(e.skill_dir().join("SKILL.md").exists());

        // a user-made directory without a mark
        let e = env(true);
        std::fs::create_dir_all(e.skill_dir()).unwrap();
        assert!(uninstall(&e, V1).is_err());
        assert!(e.skill_dir().exists());
    }

    #[test]
    fn embedded_install_roundtrip_matches_hash() {
        let e = env(true);
        install_manual(&e, SKILL_FILES, false).unwrap();
        assert_eq!(disk_hash(&e.skill_dir()).unwrap(), embedded_hash(SKILL_FILES));
        assert_eq!(plan(InstallMode::Ask, &e, SKILL_FILES, 0), Plan::Nothing);
    }

    #[test]
    fn corrupt_state_file_is_treated_as_empty() {
        let e = env(true);
        std::fs::create_dir_all(e.state_file.parent().unwrap()).unwrap();
        std::fs::write(&e.state_file, "{not json").unwrap();
        assert_eq!(load_state(&e), State::default());
        assert_eq!(plan(InstallMode::Ask, &e, V1, 0), Plan::Installer);
    }

    #[test]
    fn decline_records_and_status_reports() {
        let e = env(true);
        let st = status_json(&e, V1, InstallMode::Ask, 0);
        assert_eq!((st["state"].as_str(), st["on_launch"].as_str()), (Some("absent"), Some("installer")));
        decline(&e, Choice::Later, 10).unwrap();
        let st = status_json(&e, V1, InstallMode::Ask, 11);
        assert_eq!((st["answer"].as_str(), st["on_launch"].as_str()), (Some("later"), Some("nothing")));
        decline(&e, Choice::Never, 10).unwrap();
        assert_eq!(status_json(&e, V1, InstallMode::Ask, u64::MAX)["answer"], "never");
        install_manual(&e, V1, false).unwrap();
        assert_eq!(status_json(&e, V1, InstallMode::Ask, 0)["state"], "installed");
        assert_eq!(status_json(&e, V2, InstallMode::Ask, 0)["state"], "outdated");
        std::fs::remove_dir_all(e.skill_dir()).unwrap();
        assert_eq!(status_json(&e, V1, InstallMode::Ask, 0)["state"], "removed");
    }

    #[test]
    fn script_is_written_executable_and_only_when_changed() {
        use std::os::unix::fs::PermissionsExt;
        let e = env(true);
        let p = write_script(&e).unwrap();
        assert!(p.ends_with(".config/minimal-terminal/scripts/claude-skill-install.sh"));
        assert_eq!(std::fs::read_to_string(&p).unwrap(), INSTALL_SCRIPT);
        assert_eq!(std::fs::metadata(&p).unwrap().permissions().mode() & 0o111, 0o111);
        std::fs::write(&p, "old").unwrap();
        write_script(&e).unwrap();
        assert_eq!(std::fs::read_to_string(&p).unwrap(), INSTALL_SCRIPT);
    }

    #[test]
    fn bot_send_skill_is_embedded_valid_and_named_like_its_directory() {
        let files = files_of(BOT_SEND_SKILL_NAME).expect("embedded");
        let md = files.iter().find(|(p, _)| *p == "SKILL.md").expect("SKILL.md").1;
        let (front, _) = md.strip_prefix("---\n").expect("frontmatter").split_once("\n---\n").expect("closed");
        let v: serde_yaml_ng::Value = serde_yaml_ng::from_str(front).expect("YAML");
        assert_eq!(v["name"].as_str(), Some(BOT_SEND_SKILL_NAME));
        assert!(v["description"].as_str().is_some_and(|d| d.contains("bot")));
        assert!(files_of("nope").is_none());
        for n in SKILLS {
            assert!(files_of(n).is_some(), "{n}");
        }
    }

    #[test]
    fn skills_keep_separate_marks_answers_and_directories() {
        let cfg = env(true);
        let send = Env { name: BOT_SEND_SKILL_NAME, state_file: cfg.state_file.with_file_name("claude-skill-minimal-terminal-bot-send.json"), ..cfg.clone() };
        assert_ne!(cfg.skill_dir(), send.skill_dir());
        // installing / declining one does not touch the other
        assert_eq!(launch(InstallMode::Always, &send, V1, 0, Reply::Yes), Plan::Install);
        assert_eq!(plan(InstallMode::Ask, &cfg, V1, 0), Plan::Installer);
        decline(&cfg, Choice::Never, 0).unwrap();
        assert_eq!(plan(InstallMode::Always, &send, V1, 0), Plan::Nothing, "installed copy is current");
        assert_eq!(load_state(&send).answer, Some(Answer::Installed));
        assert_eq!(load_state(&cfg).answer, Some(Answer::Never));
        // the user deletes the send skill: it is not brought back, whatever the mode
        std::fs::remove_dir_all(send.skill_dir()).unwrap();
        assert_eq!(plan(InstallMode::Always, &send, V1, 0), Plan::Nothing);
        assert_eq!(plan(InstallMode::Ask, &send, V1, 0), Plan::Nothing);
    }

    #[test]
    fn script_is_a_thin_posix_wrapper() {
        assert!(INSTALL_SCRIPT.starts_with("#!/bin/sh\n"));
        // all work goes through the binary
        for sub in ["config skill status", "config skill install", "config skill decline", "config skill path"] {
            assert!(INSTALL_SCRIPT.contains(sub), "{sub}");
        }
        assert!(INSTALL_SCRIPT.contains("MINIMAL_TERMINAL_BIN") && INSTALL_SCRIPT.contains("-t 0"));
    }
}

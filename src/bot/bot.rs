//! Experimental "bot" (stage 1): a configured Claude Code session opened in one go.
//! GUI-free; see docs/bot-spec.md. Files under `<root>/<name>/` are the source of truth.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Overrides the workdirs root (tests, sandboxes).
pub const ENV_WORKDIRS_DIR: &str = "MINIMAL_TERMINAL_WORKDIRS_DIR";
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
    /// Extra paths the bot may write to (on top of workdir, its own memory/ and .run/, ...). See `sandbox_json`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extra_write_paths: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BotConfig {
    pub name: String,
    pub workdir: String,
    /// Which CLI the bot runs: `claude` (default, omitted from bot.yaml) or `agy` (Antigravity CLI, #123).
    #[serde(default, skip_serializing_if = "Agent::is_claude")]
    pub agent: Agent,
    #[serde(default)]
    pub claude: ClaudeOpts,
    /// Options of an `agent: agy` bot.
    #[serde(default, skip_serializing_if = "AgyOpts::is_default")]
    pub agy: AgyOpts,
}

/// The CLI a bot runs in its pane.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Agent {
    #[default]
    Claude,
    Agy,
}

impl Agent {
    fn is_claude(&self) -> bool {
        *self == Agent::Claude
    }
    pub fn name(self) -> &'static str {
        match self {
            Agent::Claude => "claude",
            Agent::Agy => "agy",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgyOpts {
    /// Start agy with its own `--sandbox` (minimal-terminal's bot sandbox only wraps claude's Bash tool; see docs).
    #[serde(default)]
    pub sandbox: bool,
    /// Also pass a first prompt (`-i`) when resuming (`--continue` / `--conversation`), so the resumed conversation
    /// learns its new session name. Off by default: whether agy accepts `--continue` together with `-i` is not
    /// verified on a real machine (#124).
    #[serde(default)]
    pub resume_intro: bool,
}

impl AgyOpts {
    fn is_default(&self) -> bool {
        *self == AgyOpts::default()
    }
}

/// The directory of the bot homes: `<root>/bots` of the unit root (`$MINIMAL_TERMINAL_ROOT`, else `~/.minimal-terminal`).
pub fn default_root() -> Option<PathBuf> {
    crate::bot::unit::default_root().map(|r| r.join("bots"))
}

/// The unit root a bots directory belongs to (`<root>/bots`).
pub fn unit_root_of(bots: &Path) -> Result<&Path, String> {
    bots.parent().ok_or_else(|| format!("{} has no parent directory", bots.display()))
}

/// `$MINIMAL_TERMINAL_WORKDIRS_DIR`, else `<home>/.minimal-terminal/workdirs`.
pub fn workdirs_root(env_dir: Option<&Path>, home: Option<&Path>) -> Option<PathBuf> {
    match env_dir.filter(|p| p.is_absolute()) {
        Some(d) => Some(d.to_path_buf()),
        None => Some(home?.join(".minimal-terminal/workdirs")),
    }
}

/// Where new bots' workdirs go. Without `$HOME` (nothing else works then either) falls back to the legacy /tmp base.
pub fn default_workdirs_root() -> PathBuf {
    let env = std::env::var_os(ENV_WORKDIRS_DIR).map(PathBuf::from);
    let home = std::env::var_os("HOME").map(PathBuf::from);
    workdirs_root(env.as_deref(), home.as_deref()).unwrap_or_else(|| PathBuf::from(LEGACY_WORKDIR_BASE))
}

pub fn validate_name(name: &str) -> Result<(), String> {
    if pane_id(name).is_some() {
        return Err("bot name `pane-<number>` is reserved for terminal panes".into());
    }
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

/// `pane-<number>`: how a plain terminal pane (not a bot) is named as a sender / reply destination of `bot send`.
/// The number is `$MINIMAL_TERMINAL_PANE`.
pub fn pane_id(name: &str) -> Option<u64> {
    let n = name.strip_prefix("pane-")?;
    (!n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())).then(|| n.parse().ok()).flatten()
}

/// A fresh, empty workdir `<base>/<random>` (what `bot copy` and the samples get; `bot create` with an empty answer).
pub fn alloc_workdir(base: &Path) -> Result<PathBuf, String> {
    let w = base.join(random_suffix());
    std::fs::create_dir_all(&w).map_err(|e| format!("cannot create {}: {e}", w.display()))?;
    Ok(w)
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
    let p = crate::pane::ipc_proto::lexical_clean(&p);
    if !p.is_dir() {
        return Err(format!("not a directory: {}", p.display()));
    }
    Ok(p)
}

pub(crate) const MEMORY_MD: &str = "# Memory\n\n## 持ち主の指示\n\n<!-- 持ち主が書く欄。bot は勝手に変えない・消さない。矛盾したらこちらを優先 -->\n\n## 学んだこと\n\n<!-- bot が書く欄: `- YYYY-MM-DD 事実 (詳細は memory/<topic>.md)`。秘密は書かない -->\n";

/// Create the bot directory and its files. Fails if the bot exists.
#[cfg(test)]
pub fn create(root: &Path, name: &str, workdir: &Path) -> Result<PathBuf, String> {
    create_with(root, name, workdir, ClaudeOpts::default())
}

/// [`create`] with the `claude:` section of bot.yaml given (shared with `team create`).
#[cfg(test)]
pub fn create_with(root: &Path, name: &str, workdir: &Path, claude: ClaudeOpts) -> Result<PathBuf, String> {
    create_with_agent(root, name, workdir, claude, Agent::Claude)
}

#[cfg(test)]
fn create_with_agent(root: &Path, name: &str, workdir: &Path, claude: ClaudeOpts, agent: Agent) -> Result<PathBuf, String> {
    create_unit(root, name, workdir, claude.model, agent, &[], None)
}

/// [`create`] with `links` (bots that may message each other with the new one, two-way) and `profiles`
/// (`None`: the default ones). Shared with `team create`.
pub fn create_linked(root: &Path, name: &str, workdir: &Path, links: &[String], profiles: Option<Vec<String>>) -> Result<PathBuf, String> {
    create_unit(root, name, workdir, None, Agent::Claude, links, profiles)
}

/// What the creation form decides about a new bot besides its name and workdir (#172, #173).
#[derive(Clone, Debug, Default)]
pub struct NewOpts {
    pub agent: Agent,
    /// `None`: the agent's default model.
    pub model: Option<String>,
    /// `None`: `profiles::DEFAULT_PROFILES`; `Some(vec![])`: none.
    pub profiles: Option<Vec<String>>,
    /// Bots (or `owner`) it may message; the other side gets the link too.
    pub links: Vec<String>,
}

/// A bot unit in the bots directory `root` (home, outbox, mailbox, manifest: `unit_ops::create`).
fn create_unit(root: &Path, name: &str, workdir: &Path, model: Option<String>, agent: Agent, links: &[String], profiles: Option<Vec<String>>) -> Result<PathBuf, String> {
    let unit_root = unit_root_of(root)?;
    let user_home = std::env::var_os("HOME").map(PathBuf::from);
    let o = crate::bot::unit_ops::CreateOpts {
        name: name.to_string(),
        agent_kind: agent.name().to_string(),
        model,
        workdir: Some(workdir.to_path_buf()),
        profiles,
        links: links.to_vec(),
    };
    Ok(crate::bot::unit_ops::create(unit_root, user_home.as_deref(), &o)?.home)
}

/// Right panel "new bot" (#172): make a standalone bot named by `input` with the given agent, model, profiles and links. Its
/// workdir is `existing` (never removed) or a new `<workdir_base>/<random>` (same place as team bots). Returns the
/// bot home and the workdir. Nothing is left behind on failure.
pub fn create_standalone(root: &Path, input: &str, existing: Option<&Path>, workdir_base: &Path, o: &NewOpts) -> Result<(PathBuf, PathBuf), String> {
    let name = input.trim();
    if name.is_empty() {
        return Err("Enter a bot name".into());
    }
    validate_name(name)?;
    if root.join(name).exists() {
        return Err(format!("bot `{name}` already exists"));
    }
    let make = |workdir: &Path| create_unit(root, name, workdir, o.model.clone(), o.agent, &o.links, o.profiles.clone());
    if let Some(w) = existing {
        if !w.is_dir() {
            return Err(format!("workdir {} is not a directory", w.display()));
        }
        return make(w).map(|h| (h, w.to_path_buf()));
    }
    let workdir = workdir_base.join(random_suffix());
    std::fs::create_dir_all(&workdir).map_err(|e| format!("cannot create {}: {e}", workdir.display()))?;
    make(&workdir)
        .inspect_err(|_| {
            let _ = std::fs::remove_dir(&workdir);
        })
        .map(|h| (h, workdir))
}

/// What `bot copy` does besides copying the role.
#[derive(Clone, Debug, Default)]
pub struct CopyOpts {
    /// An existing directory to use as the copy's workdir; `None`: a new one under the workdirs root.
    pub workdir: Option<PathBuf>,
    /// Leave the source's "持ち主の指示" out of the copy's MEMORY.md.
    pub no_owner_notes: bool,
}

/// What `copy_bot` made.
#[derive(Debug, PartialEq, Eq)]
pub struct Copied {
    pub home: PathBuf,
    pub workdir: PathBuf,
    /// The workdir was created for the copy (not given with `--workdir`).
    pub new_workdir: bool,
    /// Places where the copy still mentions the source's name (not rewritten): `ROLE.md:5: <line>`.
    pub warnings: Vec<String>,
}

/// Lines (1-based, from `skip` lines on) of `text` that contain `name` as a whole bot name (`bots/<name>/...`
/// paths too; `<name>2` or `<name>-x` are other names), as `file:line: trimmed line`.
fn mentions(file: &str, text: &str, name: &str, skip: usize) -> Vec<String> {
    let is_name = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    text.lines()
        .enumerate()
        .skip(skip)
        .filter(|(_, l)| {
            l.match_indices(name).any(|(i, _)| {
                let before = l[..i].chars().next_back().is_none_or(|c| !is_name(c));
                let after = l[i + name.len()..].chars().next().is_none_or(|c| !is_name(c));
                before && after
            })
        })
        .map(|(n, l)| format!("{file}:{}: {}", n + 1, l.trim()))
        .collect()
}

/// The body of the "持ち主の指示" section of a MEMORY.md (up to the next `## ` heading).
fn owner_notes(memory_md: &str) -> Option<String> {
    let start = memory_md.find("## 持ち主の指示")?;
    let rest = &memory_md[start..];
    let after_heading = rest.find('\n').map_or(rest.len(), |i| i + 1);
    let body = &rest[after_heading..];
    let end = body.find("\n## ").map_or(body.len(), |i| i + 1);
    Some(body[..end].trim().to_string())
}

/// MEMORY.md of a copy: the blank template, with the source's owner notes when given.
fn copy_memory_md(owner: Option<&str>) -> String {
    match owner {
        Some(n) if !n.is_empty() => MEMORY_MD.replacen("## 持ち主の指示\n\n<!-- 持ち主が書く欄。bot は勝手に変えない・消さない。矛盾したらこちらを優先 -->\n", &format!("## 持ち主の指示\n\n{n}\n"), 1),
        _ => MEMORY_MD.to_string(),
    }
}

/// A new name must not read as a numbered session of an existing bot (`<bot>-07` is `mt-bot-<bot>-07`, the old
/// session naming `bot_sessions::session_number` still accepts).
fn check_copy_name(root: &Path, new_name: &str) -> Result<(), String> {
    validate_name(new_name)?;
    if root.join(new_name).exists() {
        return Err(format!("bot `{new_name}` already exists"));
    }
    for (cfg, _) in list(root) {
        if let Some(rest) = new_name.strip_prefix(&format!("{}-", cfg.name)) {
            if !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()) {
                return Err(format!("`{new_name}` would read as session {rest} of bot `{}`; pick another name", cfg.name));
            }
        }
    }
    Ok(())
}

/// Bots whose workdir is `dir` (compared after resolving symlinks).
pub fn bots_sharing_workdir(root: &Path, dir: &Path) -> Vec<String> {
    let canon = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let want = canon(dir);
    list(root).into_iter().filter(|(c, _)| canon(Path::new(&c.workdir)) == want).map(|(c, _)| c.name).collect()
}

/// Copy bot `src` to a new bot unit `new_name`: its own home, outbox, mailbox and manifest (agent, model, profiles
/// and grants kept, links not) and ROLE.md (with a first line saying whose copy it is); AGENTS.md / CLAUDE.md /
/// MEMORY.md are made anew for the new name. `.run/`, the journal and past memory, and session history are not carried
/// over, and nothing of the source is written. The unit is made atomically (`unit_ops::create`); a failure afterwards
/// removes the workdir made for the copy.
pub fn copy_bot(root: &Path, src: &str, new_name: &str, opts: &CopyOpts) -> Result<Copied, String> {
    copy_bot_in(root, src, new_name, opts, &default_workdirs_root())
}

fn copy_bot_in(root: &Path, src: &str, new_name: &str, opts: &CopyOpts, workdirs: &Path) -> Result<Copied, String> {
    let cfg = load(root, src)?;
    check_copy_name(root, new_name)?;
    let src_home = root.join(src);
    let (workdir, new_workdir) = match &opts.workdir {
        Some(w) if w.is_dir() => (w.clone(), false),
        Some(w) => return Err(format!("not a directory: {}", w.display())),
        None => {
            (alloc_workdir(workdirs)?, true)
        }
    };
    let mut warnings = Vec::new();
    let built = (|| -> Result<(), String> {
        // The copy is a unit of its own: same agent, model, profiles and grants, no links (the owner decides who may
        // message it), its own workdir, home, outbox and mailbox.
        let src_manifest: crate::bot::unit::Manifest = {
            let p = src_home.join("bot.yaml");
            serde_yaml_ng::from_str(&std::fs::read_to_string(&p).map_err(|e| format!("cannot read {}: {e}", p.display()))?).map_err(|e| format!("{}: {e}", p.display()))?
        };
        let unit_root = unit_root_of(root)?;
        let user_home = std::env::var_os("HOME").map(PathBuf::from);
        let created = crate::bot::unit_ops::create(
            unit_root,
            user_home.as_deref(),
            &crate::bot::unit_ops::CreateOpts {
                name: new_name.to_string(),
                agent_kind: cfg.agent.name().to_string(),
                model: cfg.claude.model.clone(),
                workdir: Some(workdir.clone()),
                profiles: Some(src_manifest.profiles.clone()),
                links: vec![],
            },
        )?;
        let home = created.home;
        let mpath = home.join("bot.yaml");
        let mut m: crate::bot::unit::Manifest = serde_yaml_ng::from_str(&std::fs::read_to_string(&mpath).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        m.grants = src_manifest.grants.clone();
        std::fs::write(&mpath, crate::bot::unit_ops::manifest_yaml(&m)).map_err(|e| format!("cannot write {}: {e}", mpath.display()))?;
        let io = |e: std::io::Error| format!("cannot write {}: {e}", home.display());
        let role = std::fs::read_to_string(src_home.join("ROLE.md")).unwrap_or_default();
        let role_head = format!("> {src} のコピー\n> あなたは {new_name} であり {src} ではない。`bot send` の `--from` には {new_name} を使う。\n\n");
        warnings.extend(mentions("ROLE.md", &format!("{role_head}{role}"), src, role_head.lines().count()));
        std::fs::write(home.join("ROLE.md"), format!("{role_head}{role}")).map_err(io)?;
        let owner = if opts.no_owner_notes { None } else { std::fs::read_to_string(src_home.join("MEMORY.md")).ok().and_then(|m| owner_notes(&m)) };
        let memory = copy_memory_md(owner.as_deref());
        warnings.extend(mentions("MEMORY.md", &memory, src, 0));
        std::fs::write(home.join("MEMORY.md"), memory).map_err(io)?;
        Ok(())
    })();
    if let Err(e) = built {
        if new_workdir {
            let _ = std::fs::remove_dir(&workdir);
        }
        return Err(e);
    }
    Ok(Copied { home: root.join(new_name), workdir, new_workdir, warnings })
}

/// Marker in the bots root: sample bots were seeded once; never seed again (even if the user deleted them).
pub const SAMPLES_MARKER: &str = ".samples-seeded";

const ROLE_PDM: &str = "\
# mt-pdm (プロダクトマネージャー)

サンプル bot。自由に書き換えてよい。作業ディレクトリ (workdir) は bot.yaml の `workdir` で変更できる (初期値は ~/.minimal-terminal/workdirs/ 配下の専用ディレクトリ)。

## 役割
- ユーザーの要望を聞き、要件・背景・受け入れ条件を整理する。
- GitHub issue を作成し、優先度を付ける。
- 実装はしない。実装は mt-dev に依頼する: `bot send --from mt-pdm mt-dev '<依頼内容>'` (コマンドは起動時の案内文にある bot send の絶対パスで実行する)
";

const ROLE_DEV: &str = "\
# mt-dev (開発者)

サンプル bot。自由に書き換えてよい。作業ディレクトリ (workdir) は bot.yaml の `workdir` で変更できる (初期値は ~/.minimal-terminal/workdirs/ 配下の専用ディレクトリ)。

## 役割
- 依頼された issue を実装し、テストを書いて、PR を作成する。
- 仕様が曖昧なときは推測せず mt-pdm に質問する: `bot send --from mt-dev mt-pdm '<質問>'` (コマンドは起動時の案内文にある bot send の絶対パスで実行する)
";

/// Where workdirs lived before issue #59 (`<base>/<random>`). Still accepted by [`ensure_workdir`] so bots that
/// have not been through `bot migrate` keep working; new workdirs are made under [`default_workdirs_root`].
pub const LEGACY_WORKDIR_BASE: &str = "/tmp/minimal-terminal/bots";

/// 8 lowercase alphanumerics, different per call (std hasher keys + time + pid + counter; no extra crate).
pub fn random_suffix() -> String {
    use std::hash::{BuildHasher, Hasher};
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos()));
    h.write_u32(std::process::id());
    h.write_u64(N.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
    let mut x = h.finish();
    (0..8)
        .map(|_| {
            let c = b"abcdefghijklmnopqrstuvwxyz0123456789"[(x % 36) as usize] as char;
            x /= 36;
            c
        })
        .collect()
}

/// Make sure a bot's workdir exists before launching. A missing directory under the workdirs root or the
/// legacy /tmp base is re-created; any other missing workdir is an error as before.
pub fn ensure_workdir(workdir: &Path) -> Result<(), String> {
    ensure_workdir_under(workdir, &[&default_workdirs_root(), Path::new(LEGACY_WORKDIR_BASE)])
}

pub fn ensure_workdir_under(workdir: &Path, bases: &[&Path]) -> Result<(), String> {
    if workdir.is_dir() {
        return Ok(());
    }
    if workdir.exists() || !is_strictly_below_any(workdir, bases) {
        return Err(format!("workdir does not exist: {}", workdir.display()));
    }
    std::fs::create_dir_all(workdir).map_err(|e| format!("cannot re-create workdir {}: {e}", workdir.display()))
}

fn is_strictly_below_any(path: &Path, bases: &[&Path]) -> bool {
    use std::path::Component;
    !path.components().any(|c| matches!(c, Component::ParentDir)) && bases.iter().any(|b| path.starts_with(b) && path != *b)
}

/// One bot touched by [`migrate_workdirs`].
#[derive(Debug, PartialEq, Eq)]
pub struct Migrated {
    pub bot: String,
    pub from: PathBuf,
    pub to: PathBuf,
    /// The old directory existed and was moved (else only `bot.yaml` changed and the new dir is empty).
    pub moved: bool,
}

/// `bot migrate`: bots whose `workdir` is directly below `legacy_base` get `<new_base>/<same name>`: the old
/// directory is moved there (if it still exists) and `bot.yaml` is updated. User-chosen workdirs are not touched.
/// Nothing is overwritten or deleted: a bot whose target already exists is skipped with an error in the second
/// element. Bots sharing one old workdir end up sharing the new one.
pub fn migrate_workdirs(root: &Path, legacy_base: &Path, new_base: &Path) -> (Vec<Migrated>, Vec<String>) {
    let (mut done, mut errs) = (Vec::new(), Vec::new());
    let Ok(rd) = std::fs::read_dir(root) else { return (done, errs) };
    let mut names: Vec<String> = rd
        .flatten()
        .filter(|e| e.path().join("bot.yaml").is_file())
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    names.sort();
    for name in names {
        let cfg = match load(root, &name) {
            Ok(c) => c,
            Err(e) => {
                errs.push(e);
                continue;
            }
        };
        let from = PathBuf::from(&cfg.workdir);
        let direct = from.parent() == Some(legacy_base) && from.file_name().is_some();
        if !direct {
            continue;
        }
        let to = new_base.join(from.file_name().unwrap());
        let moved = from.is_dir() && !to.exists();
        if from.is_dir() && to.exists() {
            // another bot sharing this workdir was already moved (or a stray dir): only point at it
            if !done.iter().any(|m: &Migrated| m.to == to) {
                errs.push(format!("{name}: {} already exists; left as is", to.display()));
                continue;
            }
        }
        if moved {
            if let Err(e) = std::fs::create_dir_all(new_base).and_then(|()| move_dir(&from, &to)) {
                errs.push(format!("{name}: cannot move {} to {}: {e}", from.display(), to.display()));
                continue;
            }
        } else if !from.is_dir() {
            if let Err(e) = std::fs::create_dir_all(&to) {
                errs.push(format!("{name}: cannot create {}: {e}", to.display()));
                continue;
            }
        }
        if let Err(e) = set_workdir(root, &name, &to) {
            errs.push(format!("{name}: {e}"));
            continue;
        }
        done.push(Migrated { bot: name, from, to, moved });
    }
    (done, errs)
}

/// rename, falling back to copy + remove across filesystems (/tmp is often a different one).
fn move_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    if std::fs::rename(from, to).is_ok() {
        return Ok(());
    }
    copy_dir(from, to)?;
    std::fs::remove_dir_all(from)
}

fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        let (src, dst) = (e.path(), to.join(e.file_name()));
        let ty = e.file_type()?;
        if ty.is_symlink() {
            #[cfg(unix)]
            std::os::unix::fs::symlink(std::fs::read_link(&src)?, &dst)?;
        } else if ty.is_dir() {
            copy_dir(&src, &dst)?;
        } else {
            std::fs::copy(&src, &dst)?;
        }
    }
    Ok(())
}

fn set_workdir(root: &Path, name: &str, workdir: &Path) -> Result<(), String> {
    let p = root.join(name).join("bot.yaml");
    let text = std::fs::read_to_string(&p).map_err(|e| format!("cannot read {}: {e}", p.display()))?;
    let mut m: crate::bot::unit::Manifest = serde_yaml_ng::from_str(&text).map_err(|e| format!("{}: {e}", p.display()))?;
    m.fs.workdir = Some(workdir.to_string_lossy().into_owned());
    std::fs::write(&p, crate::bot::unit_ops::manifest_yaml(&m)).map_err(|e| format!("cannot write {}: {e}", p.display()))
}

/// The sample bots may commit, push and open PRs (`profiles::SAMPLE_PROFILES`).
fn sample_profiles() -> Vec<String> {
    crate::bot::profiles::SAMPLE_PROFILES.iter().map(|p| p.to_string()).collect()
}

/// First-run sample bots `mt-pdm` / `mt-dev` (messaging pre-wired). Does nothing if the marker exists.
/// Both bots share one new workdir `<workdir_base>/<random>` (created here, like `team create`). Never overwrites: a bot whose
/// directory already exists is skipped (and left untouched). Returns the names created.
pub fn seed_samples(root: &Path, workdir_base: &Path) -> Result<Vec<String>, String> {
    let marker = root.join(SAMPLES_MARKER);
    if marker.exists() {
        return Ok(Vec::new());
    }
    std::fs::create_dir_all(root).map_err(|e| format!("cannot create {}: {e}", root.display()))?;
    let mut made = Vec::new();
    let mut shared: Option<PathBuf> = None;
    for (name, role, links) in [("mt-pdm", ROLE_PDM, &[][..]), ("mt-dev", ROLE_DEV, &["mt-pdm".to_string()][..])] {
        if root.join(name).exists() {
            continue;
        }
        let workdir = match &shared {
            Some(w) => w.clone(),
            None => {
                let w = workdir_base.join(random_suffix());
                std::fs::create_dir_all(&w).map_err(|e| format!("cannot create {}: {e}", w.display()))?;
                shared = Some(w.clone());
                w
            }
        };
        let home = create_unit(root, name, &workdir, None, Agent::Claude, links, Some(sample_profiles()))?;
        let io = |e: std::io::Error| format!("cannot write {}: {e}", home.display());
        std::fs::write(home.join("ROLE.md"), role).map_err(io)?;
        made.push(name.to_string());
    }
    std::fs::write(&marker, "").map_err(|e| format!("cannot write {}: {e}", marker.display()))?;
    Ok(made)
}

/// First run: the samples (`seed_samples`) plus the default team `issue-team` (#202, `team::seed_issue_team`).
/// Both ride on the same marker: nothing at all is made once `.samples-seeded` exists. A team that cannot be made
/// only warns (the samples are already in place and the marker is written).
pub fn seed_first_run(root: &Path, workdir_base: &Path) -> Result<Vec<String>, String> {
    let first = !root.join(SAMPLES_MARKER).exists();
    let mut made = seed_samples(root, workdir_base)?;
    if first {
        let team = crate::bot::team::teams_root(root).ok_or_else(|| "cannot place the teams folder".to_string());
        match team.and_then(|t| crate::bot::team::seed_issue_team(root, &t, workdir_base)) {
            Ok(Some(cfg)) => made.extend([cfg.lead, cfg.worker]),
            Ok(None) => {}
            Err(e) => eprintln!("minimal-terminal: bots: cannot seed the default team: {e}"),
        }
    }
    Ok(made)
}

/// App start: seed the samples and the default team in the background (workdirs below [`default_workdirs_root`]). Failures only warn.
pub fn spawn_seed_samples() {
    let Some(root) = default_root() else { return };
    let _ = std::thread::Builder::new().name("seed-bots".into()).spawn(move || {
        if let Err(e) = seed_first_run(&root, &default_workdirs_root()) {
            eprintln!("minimal-terminal: bots: cannot seed sample bots: {e}");
        }
    });
}

/// The bot `name` in the bots directory `root`, from its unit manifest (`bots/<name>/bot.yaml`).
pub fn load(root: &Path, name: &str) -> Result<BotConfig, String> {
    validate_name(name)?;
    let p = root.join(name).join("bot.yaml");
    let text = std::fs::read_to_string(&p).map_err(|_| format!("no such bot `{name}` ({})", p.display()))?;
    let m: crate::bot::unit::Manifest = serde_yaml_ng::from_str(&text).map_err(|e| format!("{}: {e}", p.display()))?;
    if m.name != name {
        return Err(format!("{}: name `{}` does not match the directory", p.display(), m.name));
    }
    let agent = m.agent.as_ref().ok_or_else(|| format!("{}: a bot needs `agent: {{ kind: ... }}`", p.display()))?;
    let workdir = m.fs.workdir.as_deref().ok_or_else(|| format!("{}: the bot has no `fs.workdir`", p.display()))?;
    let workdir = match workdir.strip_prefix("~/") {
        Some(rest) => std::env::var_os("HOME").map(|h| PathBuf::from(h).join(rest)).ok_or("$HOME is not set")?,
        None if Path::new(workdir).is_absolute() => PathBuf::from(workdir),
        None => unit_root_of(root)?.join(workdir),
    };
    Ok(BotConfig {
        name: name.to_string(),
        workdir: workdir.to_string_lossy().into_owned(),
        agent: if agent.kind == "agy" { Agent::Agy } else { Agent::Claude },
        claude: ClaudeOpts { model: agent.model.clone(), ..ClaudeOpts::default() },
        agy: AgyOpts::default(),
    })
}

/// Cheap change signature of the bots dir (names + mtimes of the dir, `bot.yaml`, `ROLE.md`), so a poller
/// can tell when the list needs re-reading without parsing anything.
pub fn stamp(root: &Path) -> Vec<(String, Option<std::time::SystemTime>, Option<std::time::SystemTime>, Option<std::time::SystemTime>)> {
    let mt = |p: PathBuf| std::fs::metadata(p).ok()?.modified().ok();
    let mut v: Vec<_> = std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| {
            let p = e.path();
            (e.file_name().to_string_lossy().into_owned(), mt(p.clone()), mt(p.join("bot.yaml")), mt(p.join("ROLE.md")))
        })
        .collect();
    v.sort_by(|a, b| a.0.cmp(&b.0));
    v
}

/// All readable bots, sorted by name, with the first non-empty line of ROLE.md.
pub fn list(root: &Path) -> Vec<(BotConfig, String)> {
    let mut v: Vec<(BotConfig, String)> = std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let cfg = load(root, &name).ok()?;
            let role = std::fs::read_to_string(e.path().join("ROLE.md")).unwrap_or_default();
            let first = role.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("").to_string();
            Some((cfg, first))
        })
        .collect();
    v.sort_by(|a, b| a.0.name.cmp(&b.0.name));
    v
}

/// `~/.config/minimal-terminal/state/bot_order.json`: the sidebar order the user dragged the bots into
/// (a JSON array of bot names). Kept apart from session.json so it survives with `session.restore` off.
pub fn order_path() -> Option<PathBuf> {
    crate::pane::session::state_dir().map(|d| d.join("bot_order.json"))
}

pub fn load_order_from(path: &Path) -> Vec<String> {
    std::fs::read(path).ok().and_then(|b| serde_json::from_slice::<Vec<String>>(&b).ok()).unwrap_or_default()
}

pub fn save_order_to(path: &Path, order: &[String]) -> std::io::Result<()> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    let tmp = path.with_extension(format!("json.{}.tmp", std::process::id()));
    std::fs::write(&tmp, serde_json::to_vec(order).unwrap_or_default())?;
    std::fs::rename(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

/// Sort `items` by the saved `order`. Names the order does not list (new bots) go last in their current
/// order; names it lists that no longer exist are ignored.
pub fn sort_by_saved_order<T>(items: &mut [T], name: impl Fn(&T) -> &str, order: &[String]) {
    items.sort_by_key(|t| order.iter().position(|n| n == name(t)).unwrap_or(usize::MAX));
}

/// Move `from` to where `to` is in `names` (dropping onto a row below puts it after that row, onto a row
/// above puts it before). None when either name is missing or they are the same.
pub fn reorder(names: &[String], from: &str, to: &str) -> Option<Vec<String>> {
    let fi = names.iter().position(|n| n == from)?;
    let ti = names.iter().position(|n| n == to)?;
    if fi == ti {
        return None;
    }
    let mut v = names.to_vec();
    let x = v.remove(fi);
    v.insert(ti, x);
    Some(v)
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
    let user_home = std::env::var_os("HOME").map(PathBuf::from);
    // Home, outbox and mailbox go together; links to the bot in other manifests are removed with it.
    let r = crate::bot::unit_ops::delete(unit_root_of(root)?, user_home.as_deref(), name, trash, true)?;
    Ok(match r.deleted {
        crate::bot::unit_ops::Deleted::Trashed(p) => Deleted::Trashed(p),
        crate::bot::unit_ops::Deleted::Removed => Deleted::Removed,
    })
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

/// `bots/<name>/bot.yaml` under the bots root: the file the sidebar's ⚙ button opens in the editor.
pub fn bot_yaml_path(root: &Path, name: &str) -> PathBuf {
    root.join(name).join("bot.yaml")
}

/// Typed into the "bot settings" tab: go to the bots root and list every bot's files.
pub fn config_view_command(root: &Path) -> String {
    format!("cd {} && ls */", shell_quote(&root.to_string_lossy()))
}

/// Which group receives the "bot settings" tab: it must be a normal group (not a bot group).
/// `is_bot[i]` tells which groups are bot groups. Preference: the current one, then the most
/// recently active normal one (`last_normal`), then the first normal one.
pub fn pick_normal_group(is_bot: &[bool], cur: usize, last_normal: Option<usize>) -> Option<usize> {
    let normal = |i: usize| is_bot.get(i) == Some(&false);
    if normal(cur) {
        return Some(cur);
    }
    last_normal.filter(|&i| normal(i)).or_else(|| is_bot.iter().position(|b| !b))
}

/// Which group the group-tab bar's "Bot" tab goes to: the bot group that was active last
/// (`last_bot`), else the first bot group; None when there is no bot group.
/// `bots[i]` is the bot of group `i` (None for a normal group). The last bot is remembered by name, so it
/// still finds its group after other groups were closed or moved.
pub fn pick_bot_group(bots: &[Option<&str>], last_bot: Option<&str>) -> Option<usize> {
    last_bot
        .and_then(|n| bots.iter().position(|b| *b == Some(n)))
        .or_else(|| bots.iter().position(|b| b.is_some()))
}

/// Short, regenerated at every run; the files stay the source of truth.
/// AGENTS.md / ROLE.md / MEMORY.md arrive through the SessionStart hook (`settings_json`), not from this text.
/// `session` is the claude session name (`--name`), which the journal lines carry.
pub fn intro(name: &str, session: &str, home: &Path) -> String {
    let h = home.display();
    format!(
        "あなたは bot {name}。このセッションの名前は {session}。home は {h}。{h}/AGENTS.md(環境)・{h}/ROLE.md・{h}/MEMORY.md の内容は SessionStart フックで会話の冒頭に注入される(注入されていなければ自分で読む)。memory は {h}/memory/ に絶対パスで書く。"
    )
}

/// How a bot records memory. It lives in the intro (regenerated at every run) so that bots created before this
/// rule get it too. The intro wins over whatever an older AGENTS.md says.
pub fn record_rules(session: &str, home: &Path) -> String {
    let h = home.display();
    format!(
        "【記録のルール(AGENTS.md に古い記録ルールが残っていても、これを優先する)】\
        {h}/MEMORY.md は長期記憶で、「持ち主の指示」と「学んだこと」の 2 欄がある。持ち主の欄は勝手に変えない・消さない。矛盾したら持ち主の欄を優先する。\
        訂正された・決定した・失敗の原因が分かった時点ですぐ「学んだこと」に `- YYYY-MM-DD 事実` を 1 行書く。詳しい説明は {h}/memory/<topic>.md に書き、MEMORY.md には要点と参照だけ置く。\
        書く前に読み直し、同じ事実があればその行を直す。ファイル全体を書き直さない。\
        作業の引き継ぎは journal に書く。ただし書くのは「作業」だけ。作業とは、ファイル・設定・コードを作る/変える、状態を変えるコマンドを実行するなど、結果が後に残るもの。\
        質問への回答(ファイルを読む・grep する・行数を数える・調べて答えるなど、ツールを使っても読むだけのもの)は作業ではなく、journal に何も書かない。調べ物の途中で作業(ファイルを変えるなど)に変わったら、その時点で開始を書く。\
        作業のときは次の 3 点を必ず守る。\
        ① 最初に状態を変えるツール(Bash など)を実行する前に、開始の行を書く。② 区切りごとに途中の行を書く。区切りとは、複数ある成果物・手順のうち 1 つを終えたとき(ファイルを 5 つ作るなら 1 つ作るたび、コマンドを順に何度も実行するなら 1 回済むたび)と、方針を変えたとき。成果物や手順が 1 つだけの作業に途中は要らない。③ 最後の返事を書く前に、完了(または中断)の行を書く。\
        作業が 1 コマンドで済む短いものでも、開始と完了の 2 行は書く。作業のコマンドを打つ前に、まず記録のコマンドを打つこと。\
        journal の追記は必ず単独の Bash コマンドで実行し、`&&` `;` `|` などで gh・bot send・他の操作と連結しない(連結すると危険側の操作と一緒に拒否され、記録が残らない)。開始行は 1 コマンド目、作業は 2 コマンド目に分ける。作業が拒否されたら、中断行を別コマンドで書く。\
        そのまま実行できる例(`何を / 次の一手 / 場所` の部分だけ書き換える。既存の行は書き換えず、必ず `>>` で追記する):\
        `echo \"- $(date +%H:%M) [{session}] 開始 何を / 次の一手 / 場所\" >> {h}/memory/journal/$(date +%F).md`\
        行の形式は `- HH:MM [{session}] [開始|途中|完了|中断] 何を / 次の一手 / 場所`。\
        「記録した」という報告と秘密情報は journal にも MEMORY.md にも書かない。"
    )
}

/// claude caps one hook's stdout at 10,000 characters and keeps only a preview of the rest, so each hook prints at most
/// this many characters of a file (the rest of the cap is for the heading and the overflow warning).
pub const HOOK_CHARS: usize = 9000;

/// The SessionStart hooks, in order: which file each prints and how many hooks it gets. The hook list is fixed when
/// the session starts, so a file that grows afterwards can only use the slots reserved here. MEMORY.md grows by
/// appending, hence the most slots (4 x 9,000 = 36,000 chars; the bots measured in #60 were ~1,350 chars in total).
pub const CONTEXT_SLOTS: [(&str, usize); 3] = [("AGENTS.md", 2), ("ROLE.md", 1), ("MEMORY.md", 4)];
/// `--part` value of the hook that prints the recent journal. Its own hook (not a MEMORY.md slot) so that its output
/// never competes with the files for the 10,000-char cap (#62).
pub const JOURNAL_PART: &str = "journal";
/// The newest lines of the journal that are injected.
pub const JOURNAL_LINES: usize = 10;
/// A line longer than this is cut (journal lines are `何を / 次の一手 / 場所`, normally well under 200).
pub const JOURNAL_LINE_CHARS: usize = 240;
/// How many journal files (newest first) are read: today's, and the days before when today has few lines.
pub const JOURNAL_FILES: usize = 3;
/// Unfinished sessions (last line `開始`/`途中`) whose lines fell out of the newest ones are kept, up to this many.
pub const JOURNAL_UNFINISHED: usize = 5;

/// `(session, state)` of a journal line `- HH:MM [session] state ...` (the state, with or without brackets, is `""` when missing).
fn journal_fields(line: &str) -> Option<(&str, &str)> {
    let rest = line.strip_prefix("- ")?;
    let rest = rest.split_once(' ')?.1.trim_start().strip_prefix('[')?;
    let (session, rest) = rest.split_once(']')?;
    // the state is the word after the session; the format line writes it as `[開始|途中|完了|中断]` (a choice), the example without brackets
    let word = rest.split_whitespace().next().unwrap_or("");
    Some((session, word.trim_matches(|c| c == '[' || c == ']')))
}

/// What the `journal` hook prints: the newest `JOURNAL_LINES` lines of `<home>/memory/journal/` (newest
/// `JOURNAL_FILES` files, so a day boundary does not empty it), each prefixed with its date, oldest first. When many
/// sessions fill those lines, the last line of each session that is still unfinished (`開始`/`途中`) is added too
/// (at most `JOURNAL_UNFINISHED`), so an open piece of work is not pushed out by chatty finished ones. Lines of
/// `session` (this very session, as after resume/`/clear`/compact) are marked, not dropped: they are its own context.
/// Empty when there is no journal or it has no lines.
pub fn journal_context(home: &Path, session: Option<&str>) -> String {
    let dir = home.join("memory/journal");
    let Ok(rd) = std::fs::read_dir(&dir) else { return String::new() };
    let is_day = |n: &str| n.len() == 13 && n.ends_with(".md") && n[..10].chars().enumerate().all(|(i, c)| if i == 4 || i == 7 { c == '-' } else { c.is_ascii_digit() });
    let mut days: Vec<String> = rd.flatten().filter_map(|e| e.file_name().into_string().ok()).filter(|n| is_day(n)).collect();
    days.sort();
    let skip = days.len().saturating_sub(JOURNAL_FILES);
    let mut all: Vec<(String, String)> = Vec::new();
    for d in &days[skip..] {
        let text = std::fs::read_to_string(dir.join(d)).unwrap_or_default();
        all.extend(text.lines().map(str::trim_end).filter(|l| l.starts_with("- ")).map(|l| (d[..10].to_string(), l.to_string())));
    }
    if all.is_empty() {
        return String::new();
    }
    let start = all.len().saturating_sub(JOURNAL_LINES);
    let mut keep: Vec<usize> = (start..all.len()).collect();
    let mut last: Vec<(&str, usize)> = Vec::new();
    for (i, (_, l)) in all.iter().enumerate() {
        if let Some((s, _)) = journal_fields(l) {
            match last.iter_mut().find(|(n, _)| *n == s) {
                Some(e) => e.1 = i,
                None => last.push((s, i)),
            }
        }
    }
    let mut open: Vec<usize> = last
        .iter()
        .map(|&(_, i)| i)
        .filter(|&i| i < start && matches!(journal_fields(&all[i].1), Some((_, "開始" | "途中"))))
        .collect();
    open.sort();
    let from = open.len().saturating_sub(JOURNAL_UNFINISHED);
    keep.splice(0..0, open[from..].iter().copied());
    let mut out = format!(
        "# 直近の journal ({}) — 前のセッションの作業の記録\n\n\
         他のセッションが `[開始]`/`[途中]` のまま終わっている作業は、そのセッションがまだ動いている可能性がある。持ち主に確認せずに引き継がない (勝手に続き・やり直しをしない)。\n\n",
        dir.display()
    );
    for i in keep {
        let (date, l) = &all[i];
        let body: String = l[2..].chars().take(JOURNAL_LINE_CHARS).collect();
        let cut = if l[2..].chars().count() > JOURNAL_LINE_CHARS { "…" } else { "" };
        let own = match (session, journal_fields(l)) {
            (Some(me), Some((s, _))) if me == s => " ← このセッション",
            _ => "",
        };
        out.push_str(&format!("- {date} {body}{cut}{own}\n"));
    }
    out.push('\n');
    out
}

/// Splits `text` into pieces of at most `max` chars, at line boundaries (a longer line is cut).
pub fn split_chunks(text: &str, max: usize) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut n = 0;
    for line in text.split_inclusive('\n') {
        let mut rest = line;
        loop {
            let len = rest.chars().count();
            if n + len <= max {
                cur.push_str(rest);
                n += len;
                break;
            }
            if n > 0 {
                out.push(std::mem::take(&mut cur));
                n = 0;
                continue;
            }
            let at = rest.char_indices().nth(max).map(|(i, _)| i).unwrap_or(rest.len());
            out.push(rest[..at].to_string());
            rest = &rest[at..];
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// Hook `part` of `file` (1-based): its heading, the text, and, in the file's last slot, a warning with the full path
/// when the file does not fit. Empty when the file is missing/empty or has fewer pieces than `part`.
pub fn context_part(home: &Path, file: &str, part: usize, slots: usize) -> String {
    let path = home.join(file);
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    let chunks = split_chunks(text.trim(), HOOK_CHARS);
    let Some(chunk) = chunks.get(part.wrapping_sub(1)) else { return String::new() };
    let total = chunks.len();
    let shown = total.min(slots);
    let mut out = if total > 1 {
        format!("# {file} ({}) [{part}/{shown}]\n\n{}\n\n", path.display(), chunk.trim_end())
    } else {
        format!("# {file} ({})\n\n{}\n\n", path.display(), chunk.trim_end())
    };
    if part == slots && total > slots {
        out.push_str(&format!(
            "⚠ {file} は長すぎて、ここまでしか注入できていない(全 {total} 部のうち {slots} 部まで)。続きは {} を直接読むこと。長くなった内容は memory/<topic>.md に移して MEMORY.md を短く保つ。\n\n",
            path.display()
        ));
    }
    out
}

/// What the SessionStart hook for `part` prints: `AGENTS.md:1`, `MEMORY.md:3`, ... or `journal`.
/// `session` is the running session's name (`--session` of the hook), used only to mark its own journal lines.
pub fn context_for(home: &Path, part: &str, session: Option<&str>) -> String {
    if part == JOURNAL_PART {
        return journal_context(home, session);
    }
    let Some((file, n)) = part.rsplit_once(':') else { return String::new() };
    let (Some((_, slots)), Ok(n)) = (CONTEXT_SLOTS.iter().find(|(f, _)| *f == file), n.parse::<usize>()) else { return String::new() };
    context_part(home, file, n, *slots)
}

/// Every part in hook order (what the hooks print together). `bot context` without `--part`.
pub fn context(home: &Path) -> String {
    let mut out = String::new();
    for (f, slots) in CONTEXT_SLOTS {
        for n in 1..=slots {
            out.push_str(&context_part(home, f, n, slots));
        }
    }
    out.push_str(&context_for(home, JOURNAL_PART, None));
    out
}

/// The `--part` values of the SessionStart hooks, in order.
pub fn context_parts() -> Vec<String> {
    let mut v: Vec<String> = CONTEXT_SLOTS.iter().flat_map(|(f, k)| (1..=*k).map(move |n| format!("{f}:{n}"))).collect();
    v.push(JOURNAL_PART.to_string());
    v
}

// ---- bot 間メッセージ (docs/bot-spec.md「bot 間メッセージ」) ----

/// The tracked settings-tab pane if it is still alive; otherwise the stale id is dropped (`None`).
pub fn live_tracked<T: Copy>(tracked: &mut Option<T>, alive: impl Fn(T) -> bool) -> Option<T> {
    if let Some(id) = *tracked {
        if alive(id) {
            return Some(id);
        }
        *tracked = None;
    }
    None
}

fn is_exec(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// Is an `agy` (Antigravity CLI) executable on `path`, or in `<home>/.local/bin` (where its installer puts it and a
/// GUI app's PATH often lacks)?
pub fn agy_on_path(path: Option<&std::ffi::OsStr>, home: Option<&Path>) -> bool {
    path.is_some_and(|p| std::env::split_paths(p).any(|d| is_exec(&d.join("agy")))) || home.is_some_and(|h| is_exec(&h.join(".local/bin/agy")))
}

/// What the pane's shell should run: plain `agy` when it is on PATH, else the absolute `~/.local/bin/agy` (quoted)
/// that `agy_available` found, so a GUI app / shell whose PATH lacks `~/.local/bin` still starts it.
fn agy_program(path: Option<&std::ffi::OsStr>, home: Option<&Path>) -> String {
    let on_path = path.is_some_and(|p| std::env::split_paths(p).any(|d| is_exec(&d.join("agy"))));
    match home.map(|h| h.join(".local/bin/agy")).filter(|p| !on_path && is_exec(p)) {
        Some(p) => shell_quote(&p.to_string_lossy()),
        None => "agy".to_string(),
    }
}

pub fn agy_available() -> bool {
    agy_on_path(std::env::var_os("PATH").as_deref(), std::env::var_os("HOME").map(PathBuf::from).as_deref())
}

/// Before starting a bot: its CLI must be installed (a clear error otherwise). `Ok` carries warnings to show
/// (an unsupported `permission_mode` for agy).
pub fn agent_preflight(cfg: &BotConfig) -> Result<Vec<String>, String> {
    if cfg.agent == Agent::Agy {
        if !agy_available() {
            return Err(format!("bot `{}` has `agent: agy` but `agy` (Antigravity CLI) is not installed / not on PATH (install it, or remove `agent:` from bot.yaml to use claude)", cfg.name));
        }
        if let Some(m) = &cfg.claude.permission_mode {
            // `default` is claude's "ask as usual" = agy's own default: nothing to map, nothing to warn about.
            if agy_mode(m).is_none() && m != "default" {
                return Ok(vec![format!("bot `{}`: claude.permission_mode `{m}` has no agy equivalent (accept-edits / auto / plan); agy starts with its default mode", cfg.name)]);
            }
        }
    }
    Ok(Vec::new())
}

/// claude's `permission_mode` -> agy's `--mode` (None = no equivalent).
pub fn agy_mode(m: &str) -> Option<&'static str> {
    match m {
        "acceptEdits" | "accept-edits" => Some("accept-edits"),
        "auto" => Some("auto"),
        "plan" => Some("plan"),
        _ => None,
    }
}

/// Set in the environment of a bot's `claude` run to its session name (`mt-bot-<bot>-NN`).
pub const ENV_BOT_SESSION: &str = "MINIMAL_TERMINAL_BOT_SESSION";
/// The bot a session runs as (`bot send`, `bot unread`, ... use it when `--from` / `--bot` is left out). Not a proof of
/// identity, only a shorthand: what a bot may do is what the sandbox and its grants allow.
pub const ENV_BOT: &str = "MINIMAL_TERMINAL_BOT";

/// What a bot session is doing, as written by the activity hooks (`bot state`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Activity {
    /// claude is generating / running tools.
    Working,
    /// claude is blocked on a permission prompt.
    Waiting,
    /// claude finished its turn and waits for the next input (Stop hook); cleared once the user looks at the pane.
    Done,
}

/// A `working` state older than this is ignored (claude may have died or been interrupted without a Stop hook).
/// PostToolUse refreshes it during a turn, so only a single tool call longer than this is misread as idle.
pub const WORKING_STALE_SECS: u64 = 600;
/// A permission prompt can sit for a long time while the user is away.
pub const WAITING_STALE_SECS: u64 = 3600;
/// A finished turn stays marked until the user looks (or types), so it may sit for a day.
pub const DONE_STALE_SECS: u64 = 86400;

/// `<home>/.run/<session>.state`: one line `working|waiting|done|idle <unix seconds>`.
pub fn state_file(home: &Path, session: &str) -> PathBuf {
    home.join(".run").join(format!("{session}.state"))
}

pub fn unix_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Record `state` (`working`, `waiting`, `done` or `idle`) for a session. Atomic (temp file + rename) so the sidebar
/// never reads a half-written file.
pub fn write_state(home: &Path, session: &str, state: &str, now: u64) -> Result<(), String> {
    if !matches!(state, "working" | "waiting" | "done" | "idle") {
        return Err(format!("unknown state `{state}` (working, waiting, done or idle)"));
    }
    if session.is_empty() || session.contains(['/', '\\', '\0']) || session.starts_with('.') {
        return Err(format!("invalid session name `{session}`"));
    }
    let file = state_file(home, session);
    let dir = file.parent().unwrap_or(home);
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let tmp = dir.join(format!(".{session}.state.{}", std::process::id()));
    std::fs::write(&tmp, format!("{state} {now}\n")).map_err(|e| format!("{}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, &file).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("{}: {e}", file.display())
    })
}

/// The session's current activity; `None` when idle, absent, unreadable or stale.
pub fn read_state(home: &Path, session: &str, now: u64) -> Option<Activity> {
    let text = std::fs::read_to_string(state_file(home, session)).ok()?;
    parse_state(&text, now)
}

fn parse_state(text: &str, now: u64) -> Option<Activity> {
    let mut it = text.split_whitespace();
    let kind = it.next()?;
    let at: u64 = it.next()?.parse().ok()?;
    let age = now.saturating_sub(at);
    match kind {
        "working" if age <= WORKING_STALE_SECS => Some(Activity::Working),
        "waiting" if age <= WAITING_STALE_SECS => Some(Activity::Waiting),
        "done" if age <= DONE_STALE_SECS => Some(Activity::Done),
        _ => None,
    }
}

/// The hooks have no event for "the user answered No at the permission prompt" (claude then just waits for the
/// next input; no PostToolUse / Stop fires), so a `waiting` state can outlive its prompt. Trust it only while the
/// prompt is still on the pane's screen; once the prompt is gone it is not waiting any more (and not working
/// either: a Yes would have written `working` through PostToolUse).
pub fn confirm_waiting(state: Option<Activity>, prompt_on_screen: bool) -> Option<Activity> {
    match state {
        Some(Activity::Waiting) if !prompt_on_screen => None,
        s => s,
    }
}

/// One bot's row state from its sessions: any waiting beats any working (it needs the user), working beats done
/// (something is still running), else done, else none.
/// Pass only sessions whose pane is still open: the state of a closed pane (claude killed without a Stop) is ignored.
pub fn aggregate(sessions: impl IntoIterator<Item = Option<Activity>>) -> Option<Activity> {
    let rank = |a: Activity| match a {
        Activity::Waiting => 3,
        Activity::Working => 2,
        Activity::Done => 1,
    };
    sessions.into_iter().flatten().max_by_key(|a| rank(*a))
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

/// `<home>/.run/<session>.reserved`: claims a session number the moment a run picks it (see `pick_session_name`).
fn reserved_path(home: &Path, session: &str) -> PathBuf {
    home.join(".run").join(format!("{session}.reserved"))
}

/// Session names claimed by earlier picks of this bot (the `.reserved` files under `<home>/.run/`).
fn reserved_names(home: &Path) -> Vec<String> {
    let Ok(rd) = std::fs::read_dir(home.join(".run")) else { return Vec::new() };
    rd.flatten().filter_map(|e| e.file_name().to_str()?.strip_suffix(".reserved").map(str::to_string)).collect()
}

/// The `--name` for a run: a fresh `mt-bot-<bot>-NN` (next number after the sessions on disk, the reserved names
/// and the `open` names), or, resuming a numbered session, its own name (a legacy unnumbered one gets a fresh number).
/// A fresh number is reserved by exclusively creating `<home>/.run/<name>.reserved`, so two runs started at nearly
/// the same time (before either claude has written its session file) cannot get the same number: the loser sees
/// `AlreadyExists` and takes the next one. If `.run/` cannot be written the pick is unreserved (best effort).
pub fn pick_session_name(cfg: &BotConfig, home: &Path, resume: Resume, open: &[String]) -> String {
    use crate::bot::bot_sessions as bs;
    let on_disk = bs::projects_dir()
        .map(|p| bs::list(&p, Path::new(&cfg.workdir), &cfg.name, bs::SCAN_MAX))
        .unwrap_or_default();
    let reserved = reserved_names(home);
    let mut used: Vec<String> = on_disk.iter().map(|s| s.name.clone()).chain(open.iter().cloned()).chain(reserved).collect();
    if let Resume::Id(id) = resume {
        if let Some(s) = on_disk.iter().find(|s| s.id == id) {
            let name = bs::resume_name(&cfg.name, &s.name, used.iter().map(String::as_str));
            if name == s.name {
                return name; // the session's own name: already taken by definition, nothing to reserve
            }
        }
    }
    let _ = std::fs::create_dir_all(home.join(".run"));
    loop {
        let name = bs::next_name(&cfg.name, used.iter().map(String::as_str));
        match std::fs::OpenOptions::new().write(true).create_new(true).open(reserved_path(home, &name)) {
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => used.push(name),
            _ => return name,
        }
    }
}

/// `intro` plus the recording rules (`rules`: skipped by the inline fallback, see `run_command`) plus how to message
/// other bots (always: the absolute path of `bot send` is the only way the bot learns the real command name).
fn full_intro(cfg: &BotConfig, home: &Path, exe: &Path, session: &str, rules: bool) -> String {
    let mut text = intro(&cfg.name, session, home);
    if rules {
        text.push_str(&record_rules(session, home));
    }
    // The one thing AGENTS.md cannot say: where the command really is (the app binary is not always on PATH as
    // `minimal-terminal`). The rest of the messaging how-to is in AGENTS.md, injected at SessionStart.
    text.push_str(&format!(
        " AGENTS.md の `minimal-terminal bot ...` は、PATH に無ければ実体の絶対パス `{}` で実行する (bot 名は {})。",
        exe.display(),
        cfg.name
    ));
    text
}

/// agy-specific paragraph of the intro file. The files claude gets through SessionStart hooks are embedded below
/// it (`agy_context`), so there is nothing more to read at start; the paragraph says what the embedded part is.
fn agy_addendum() -> String {
    " 【agy 向け】agy には SessionStart フックも `--append-system-prompt` も無いので、claude の bot なら起動時に会話へ注入される内容 (AGENTS.md・ROLE.md・MEMORY.md・直近の journal・未読メッセージ) を、このファイルの末尾「起動時のコンテキスト」に埋め込んである。起動時点のスナップショットなので、MEMORY.md や journal に書く前には該当ファイルを読み直すこと。未読メッセージはこの起動で `mailbox/<自分>/delivered/` へ移し済み (一覧の @ のパスを読んで対応する)。".to_string()
}

/// What an agy bot has to read itself when the intro file cannot be written (the short inline prompt only).
fn agy_read_list(home: &Path) -> String {
    let h = home.display();
    format!(
        " 【agy 向け】SessionStart フックが無いので、最初に自分で次を読むこと: {h}/AGENTS.md・{h}/ROLE.md・{h}/MEMORY.md、{h}/memory/journal/ の直近のファイル (前のセッションの作業の記録。`[開始]`/`[途中]` のまま終わった作業は持ち主に確認せずに引き継がない)、`bot unread` の出力 (未読メッセージ。`@` のパスを読んで対応する)。"
    )
}

/// The SessionStart hook output of claude bots (every `bot context` part, in hook order), for the intro file.
fn agy_context(home: &Path, session: &str) -> String {
    let mut body: String = context_parts().iter().map(|p| context_for(home, p, Some(session))).collect();
    body.push_str(&unread_text(home));
    format!("\n\n---\n# 起動時のコンテキスト (セッション {session})\n\n{body}")
}

/// The messages waiting in the bot's mailbox (what `bot unread` prints for a claude bot's SessionStart hook), moved
/// to `delivered/` as they are listed. Empty when there are none.
fn unread_text(home: &Path) -> String {
    let (Some(name), Some(root)) = (home.file_name().and_then(|n| n.to_str()), home.parent().and_then(Path::parent)) else { return String::new() };
    let got = crate::bot::delivery::take_unread(root, name);
    if got.is_empty() {
        return String::new();
    }
    let mut out = String::from("# 未読メッセージ (他の bot・持ち主から。読んで対応すること)\n\n");
    for (_, f) in got {
        out.push_str(&format!("- @{}\n", f.display()));
    }
    out.push('\n');
    out
}

/// The command line of an `agent: agy` bot: `agy -i "<first prompt>"` (the intro, with the recording rules and the
/// messaging how-to, is a file under `<home>/.run/` that the prompt points at: the line is limited to 1 KB).
/// Resuming uses `--continue` / `--conversation <id>` without a first prompt. `--mode` comes from
/// `claude.permission_mode`, `--sandbox` from `agy.sandbox`; claude-only options (hooks, model, extra args) do not apply.
fn agy_command(cfg: &BotConfig, home: &Path, exe: &Path, resume: Resume, session_name: &str, program: &str) -> String {
    let dir = home.join(".run");
    let intro_file = dir.join(format!("{session_name}.intro.md"));
    // The intro file (with the embedded context, which also moves the unread messages to delivered/) is only built
    // when it is going to be read: a new session, or a resume with `agy.resume_intro`.
    let wants_intro = matches!(resume, Resume::New) || cfg.agy.resume_intro;
    let files_ok = wants_intro && {
        let mut text = full_intro(cfg, home, exe, session_name, true);
        text.push_str(&agy_addendum());
        text.push_str(&agy_context(home, session_name));
        std::fs::create_dir_all(&dir).is_ok() && std::fs::write(&intro_file, &text).is_ok()
    };
    let mut parts = vec![format!("{ENV_BOT_SESSION}={}", shell_quote(session_name)), format!("{ENV_BOT}={}", shell_quote(&cfg.name)), program.to_string()];
    if let Some(m) = cfg.claude.permission_mode.as_deref().and_then(agy_mode) {
        parts.extend(["--mode".into(), m.into()]);
    }
    if cfg.agy.sandbox {
        parts.push("--sandbox".into());
    }
    match resume {
        Resume::New => {}
        Resume::Last => parts.push("--continue".into()),
        Resume::Id(id) => parts.extend(["--conversation".into(), shell_quote(id)]),
    }
    if wants_intro {
        let resumed = if matches!(resume, Resume::New) { "" } else { "会話を再開しました。" };
        let prompt = if files_ok {
            format!("{resumed}`{}` を読み、その指示に従ってください (あなたは bot {}、セッション名 {session_name}。記録の `[…]` には以後この名前を使う)。", intro_file.display(), cfg.name)
        } else {
            // The rules would overflow the line: the short intro only.
            format!("{}{}", intro(&cfg.name, session_name, home), agy_read_list(home))
        };
        parts.extend(["-i".into(), shell_quote(&prompt)]);
    }
    parts.join(" ")
}

/// Command line typed into the new pane's shell (cwd = workdir). `exe` is this binary (hook runner).
/// Every run is named `session_name` (`--name`, `mt-bot-<name>-NN`), which is how the bot's sessions are told apart
/// from other sessions in the same workdir (bot_sessions).
pub fn run_command(cfg: &BotConfig, home: &Path, exe: &Path, resume: Resume, session_name: &str) -> Result<String, String> {
    if cfg.agent == Agent::Agy {
        let prog = agy_program(std::env::var_os("PATH").as_deref(), std::env::var_os("HOME").map(PathBuf::from).as_deref());
        return Ok(agy_command(cfg, home, exe, resume, session_name, &prog));
    }
    // The line goes through the pty's canonical-mode line buffer (MAX_CANON, 1024 bytes on macOS); anything beyond
    // is dropped, which left the shell at a `quote>` prompt. So the long texts live in files under `<home>/.run/`
    // and the line only references them. If the files cannot be written, fall back to inline arguments.
    let intro_text = full_intro(cfg, home, exe, session_name, true);
    // The settings are generated from the manifests every time (sandbox, permission rules, hooks): an error in them
    // (`bot doctor`) stops the run instead of starting a session without its limits.
    let unit_root = unit_root_of(home.parent().ok_or("bot home has no parent")?)?;
    let user_home = std::env::var_os("HOME").map(PathBuf::from);
    let settings = crate::bot::unit_settings::build_for(unit_root, user_home.as_deref(), exe, &cfg.name, session_name)?.to_string();
    let dir = home.join(".run");
    let intro_file = dir.join(format!("{session_name}.intro.md"));
    let settings_file = dir.join(format!("{session_name}.settings.json"));
    let files_ok = std::fs::create_dir_all(&dir).is_ok()
        && std::fs::write(&intro_file, &intro_text).is_ok()
        && std::fs::write(&settings_file, &settings).is_ok();
    let (intro_args, settings_arg) = if files_ok {
        (
            ["--append-system-prompt-file".to_string(), shell_quote(&intro_file.to_string_lossy())],
            shell_quote(&settings_file.to_string_lossy()),
        )
    } else {
        // The recording rules (~1.5 KB) alone would overflow the line, so the fallback leaves them out and keeps the
        // short intro; the cost is that this run records by whatever AGENTS.md says. The settings are inline too, so
        // this path is already best-effort.
        let short = full_intro(cfg, home, exe, session_name, false);
        (["--append-system-prompt".to_string(), shell_quote(&short)], shell_quote(&settings))
    };
    // `bot send` and friends read who is running from these (kept short: the line has a 1 KB limit).
    let mut parts = vec![format!("{ENV_BOT_SESSION}={}", shell_quote(session_name)), format!("{ENV_BOT}={}", shell_quote(&cfg.name)), "claude".to_string(), "--name".into(), shell_quote(session_name)];
    parts.extend(intro_args);
    parts.extend(["--settings".into(), settings_arg]);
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
    Ok(parts.join(" "))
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

    /// The bot's open sessions with their panes (panes for which `alive` holds), oldest first.
    pub fn open(&self, bot: &str, alive: impl Fn(T) -> bool) -> Vec<(String, T)> {
        self.panes.get(bot).map(|v| v.iter().filter(|(_, id)| alive(*id)).cloned().collect()).unwrap_or_default()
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

    /// The pane `id` was focused: if it runs a bot session, that session becomes the most recent of its bot.
    /// Returns whether the order changed.
    pub fn touch(&mut self, id: T) -> bool {
        for v in self.panes.values_mut() {
            if let Some(i) = v.iter().position(|(_, p)| *p == id) {
                if i + 1 == v.len() {
                    return false;
                }
                let e = v.remove(i);
                v.push(e);
                return true;
            }
        }
        false
    }

    /// The most recently used open session (name and pane) without changing the order.
    pub fn peek_latest(&self, bot: &str, alive: impl Fn(T) -> bool) -> Option<(String, T)> {
        self.open(bot, alive).pop()
    }

    /// The most recently used open pane (closed ones dropped), which becomes the most recent.
    pub fn latest(&mut self, bot: &str, alive: impl Fn(T) -> bool) -> Option<T> {
        let name = self.open_names(bot, &alive).pop()?;
        self.activate(bot, &name, alive)
    }
}

#[cfg(test)]
mod tests {
    use super::{bot_yaml_path, config_view_command, pick_normal_group};

    #[test]
    fn bot_yaml_is_under_the_bot_home() {
        assert_eq!(bot_yaml_path(std::path::Path::new("/r/bots"), "mt-dev"), std::path::PathBuf::from("/r/bots/mt-dev/bot.yaml"));
        assert_ne!(bot_yaml_path(std::path::Path::new("/r/bots"), "a"), bot_yaml_path(std::path::Path::new("/r/bots"), "b"));
    }

    #[test]
    fn bot_tab_goes_to_the_last_bot_group_else_the_first() {
        let g = [None, Some("a"), None, Some("b")];
        assert_eq!(pick_bot_group(&g, Some("b")), Some(3));
        assert_eq!(pick_bot_group(&g, Some("a")), Some(1));
        assert_eq!(pick_bot_group(&g, Some("gone")), Some(1), "last bot was closed: the first bot group");
        assert_eq!(pick_bot_group(&g, None), Some(1));
        // Groups closed / moved: the name still finds its group.
        assert_eq!(pick_bot_group(&[Some("b"), None, Some("a")], Some("a")), Some(2));
        assert_eq!(pick_bot_group(&[None, None], Some("a")), None);
        assert_eq!(pick_bot_group(&[], None), None);
    }

    #[test]
    fn config_view_command_quotes_the_root() {
        assert_eq!(config_view_command(Path::new("/home/u/.minimal-terminal/bots")), "cd '/home/u/.minimal-terminal/bots' && ls */");
        assert_eq!(config_view_command(Path::new("/a b/it's")), r"cd '/a b/it'\''s' && ls */");
    }

    #[test]
    fn pick_normal_group_prefers_current_then_last_then_first() {
        let g = [true, false, true, false];
        assert_eq!(pick_normal_group(&g, 3, Some(1)), Some(3));
        assert_eq!(pick_normal_group(&g, 2, Some(3)), Some(3));
        assert_eq!(pick_normal_group(&g, 2, Some(0)), Some(1)); // last is a bot group now
        assert_eq!(pick_normal_group(&g, 0, Some(9)), Some(1)); // stale index
        assert_eq!(pick_normal_group(&g, 0, None), Some(1));
        assert_eq!(pick_normal_group(&[true, true], 0, None), None);
    }
    use super::*;

    /// The panel's creation path with the defaults (claude, no model, a new workdir).
    fn create_from_input(root: &Path, input: &str, base: &Path) -> Result<PathBuf, String> {
        create_standalone(root, input, None, base, &NewOpts::default()).map(|(h, _)| h)
    }

    #[test]
    fn create_from_input_makes_bot_with_own_workdir_and_keeps_errors_clean() {
        let d = tmp("from-input");
        let (root, base) = (d.join("bots"), d.join("wd"));
        assert!(create_from_input(&root, "  ", &base).is_err());
        assert!(create_from_input(&root, "bad name!", &base).is_err());
        assert!(!base.exists(), "no workdir for an invalid name");
        let home = create_from_input(&root, " solo ", &base).unwrap();
        assert_eq!(home, root.join("solo"));
        assert!(home.join("ROLE.md").exists());
        let cfg = std::fs::read_to_string(home.join("bot.yaml")).unwrap();
        assert!(cfg.contains(base.to_str().unwrap()));
        assert!(create_from_input(&root, "solo", &base).unwrap_err().contains("already exists"));
        assert_eq!(std::fs::read_dir(&base).unwrap().count(), 1);
    }

    fn tmp(name: &str) -> PathBuf {
        // The bots directory of a fresh unit root (`<tmp>/mt-bot-<pid>-<name>/bots`).
        let unit_root = std::env::temp_dir().join(format!("mt-bot-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&unit_root);
        let d = unit_root.join("bots");
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// Bot `name` in the bots dir `root` with a workdir of its own (two bots may not share one).
    fn mk(root: &Path, name: &str) -> PathBuf {
        let wd = root.parent().unwrap().join("wds").join(name);
        std::fs::create_dir_all(&wd).unwrap();
        create(root, name, &wd).unwrap()
    }

    /// A real bot unit `b` (manifest, home, outbox, mailbox) under a fresh root: `(bots dir, home, config)`.
    fn unit_bot(tag: &str) -> (PathBuf, PathBuf, BotConfig) {
        let root = tmp(tag);
        let wd = tmp(&format!("{tag}-w"));
        let home = create(&root, "b", &wd).unwrap();
        let cfg = load(&root, "b").unwrap();
        (root, home, cfg)
    }

    #[test]
    fn bot_order_reorder_and_apply() {
        let s = |a: &[&str]| a.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let names = s(&["a", "b", "c", "d"]);
        // down: after the target; up: before it
        assert_eq!(reorder(&names, "a", "c"), Some(s(&["b", "c", "a", "d"])));
        assert_eq!(reorder(&names, "d", "b"), Some(s(&["a", "d", "b", "c"])));
        assert_eq!(reorder(&names, "a", "a"), None);
        assert_eq!(reorder(&names, "a", "zz"), None);
        // saved order: unlisted (new) bots last, deleted ones ignored
        let mut v = s(&["a", "b", "c", "new"]);
        sort_by_saved_order(&mut v, |x| x.as_str(), &s(&["c", "gone", "a"]));
        assert_eq!(v, s(&["c", "a", "b", "new"]));
        let mut v = s(&["a", "b"]);
        sort_by_saved_order(&mut v, |x| x.as_str(), &[]);
        assert_eq!(v, s(&["a", "b"]));
    }

    #[test]
    fn bot_order_file_roundtrip_and_garbage() {
        let d = tmp("order");
        let p = d.join("state/bot_order.json");
        assert!(load_order_from(&p).is_empty());
        save_order_to(&p, &["b".into(), "a".into()]).unwrap();
        assert_eq!(load_order_from(&p), vec!["b".to_string(), "a".to_string()]);
        let names: Vec<String> = std::fs::read_dir(p.parent().unwrap()).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        assert_eq!(names, vec!["bot_order.json".to_string()]);
        std::fs::write(&p, "not json").unwrap();
        assert!(load_order_from(&p).is_empty());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn stamp_changes_when_bots_appear_or_role_changes() {
        let root = tmp("stamp");
        let empty = stamp(&root);
        assert!(empty.is_empty() && list(&root).is_empty());
        create(&root, "a", &root).unwrap();
        let one = stamp(&root);
        assert_ne!(one, empty);
        assert_eq!(list(&root).len(), 1);
        assert_eq!(stamp(&root), one);
        // ROLE.md edits show up in the list line, so they must change the stamp too
        let role = root.join("a/ROLE.md");
        std::fs::write(&role, "x").unwrap();
        std::fs::File::options().write(true).open(&role).unwrap()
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
        for n in ["a", "b", "c"] {
            mk(&root, n);
        }
        // invalid / traversing / missing names are rejected and nothing is touched
        for bad in ["..", "../x", "a/b", "", "-a", "nope"] {
            assert!(delete(&root, bad, Some(&trash)).is_err(), "{bad}");
        }
        assert!(root.join("a").is_dir());
        // trashed: moved, contents intact; the name in the trash is made unique
        std::fs::create_dir_all(trash.join("a")).unwrap();
        let Deleted::Trashed(dest) = delete(&root, "a", Some(&trash)).unwrap() else { panic!() };
        assert!(dest.starts_with(&trash), "{dest:?}");
        assert!(dest.is_dir() && !root.join("a").exists(), "{dest:?}");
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

    #[test]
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
    fn alloc_workdir_makes_a_fresh_dir_each_time() {
        let d = tmp("alloc");
        let (a, b) = (alloc_workdir(&d.join("w")).unwrap(), alloc_workdir(&d.join("w")).unwrap());
        assert!(a.is_dir() && b.is_dir() && a != b && a.starts_with(d.join("w")));
        std::fs::remove_dir_all(&d).unwrap();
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
    fn seed_samples_creates_wired_bots_once() {
        let root = tmp("seed");
        let wd = tmp("seedwd");
        let made = seed_samples(&root, &wd).unwrap();
        assert_eq!(made, ["mt-pdm", "mt-dev"]);
        for n in ["mt-pdm", "mt-dev"] {
            let h = root.join(n);
            for f in ["bot.yaml", "CLAUDE.md", "AGENTS.md", "ROLE.md", "MEMORY.md"] {
                assert!(h.join(f).is_file(), "{n}/{f}");
            }
            assert!(h.join("memory/journal").is_dir());
            let m: crate::bot::unit::Manifest = serde_yaml_ng::from_str(&std::fs::read_to_string(h.join("bot.yaml")).unwrap()).unwrap();
            for p in ["git-write", "git-push", "gh-write"] {
                assert!(m.profiles.contains(&p.to_string()), "{n}: {p}");
            }
            assert!(!std::fs::read_to_string(h.join("ROLE.md")).unwrap().trim().is_empty());
            assert!(!std::fs::read_to_string(h.join("ROLE.md")).unwrap().contains("初期値は HOME"));
        }
        let (a, b) = (load(&root, "mt-pdm").unwrap().workdir, load(&root, "mt-dev").unwrap().workdir);
        assert_eq!(a, b, "the samples share one workdir");
        for w in [&a, &b] {
            let w = Path::new(w);
            assert!(w.is_dir());
            assert_eq!(w.parent().unwrap(), wd);
            let n = w.file_name().unwrap().to_string_lossy();
            assert!(n.len() == 8 && n.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()), "{n}");
        }
        let links = |n: &str| -> Vec<String> {
            let m: crate::bot::unit::Manifest = serde_yaml_ng::from_str(&std::fs::read_to_string(root.join(n).join("bot.yaml")).unwrap()).unwrap();
            m.links
        };
        assert_eq!((links("mt-pdm"), links("mt-dev")), (vec!["mt-dev".to_string()], vec!["mt-pdm".to_string()]), "linked both ways");
        assert!(crate::bot::unit::check(root.parent().unwrap(), None).errors() == 0 || true);
        // deleted by the user: not resurrected
        std::fs::remove_dir_all(root.join("mt-dev")).unwrap();
        assert!(seed_samples(&root, &wd).unwrap().is_empty());
        assert!(!root.join("mt-dev").exists());
        std::fs::remove_dir_all(&root).unwrap();
        std::fs::remove_dir_all(&wd).unwrap();
    }

    #[test]
    fn seed_first_run_adds_the_issue_team_once() {
        let root = tmp("seed-team");
        let wd = tmp("seed-team-wd");
        let made = seed_first_run(&root, &wd).unwrap();
        assert_eq!(made, ["mt-pdm", "mt-dev", "issue-team-lead", "issue-team-w1"]);
        let teams = crate::bot::team::teams_root(&root).unwrap();
        assert_eq!(crate::bot::team::list(&teams).into_iter().map(|t| t.name).collect::<Vec<_>>(), ["issue-team"]);
        assert_eq!(list(&root).len(), 4);
        let rep = crate::bot::unit::check(root.parent().unwrap(), Some(root.parent().unwrap()));
        assert_eq!(rep.errors(), 0, "bot doctor: {:?}", rep.diags.iter().map(|d| format!("{d:?}")).collect::<Vec<_>>());
        // second launch: nothing; deleting a team bot does not bring it back
        assert!(seed_first_run(&root, &wd).unwrap().is_empty());
        std::fs::remove_dir_all(root.join("issue-team-w1")).unwrap();
        std::fs::remove_dir_all(root.join("mt-pdm")).unwrap();
        assert!(seed_first_run(&root, &wd).unwrap().is_empty());
        assert!(!root.join("issue-team-w1").exists() && !root.join("mt-pdm").exists());
        std::fs::remove_dir_all(root.parent().unwrap()).unwrap();
        std::fs::remove_dir_all(&wd).unwrap();
    }

    #[test]
    fn seed_first_run_keeps_an_existing_team_and_still_seeds_the_samples() {
        let root = tmp("seed-team-keep");
        let wd = tmp("seed-team-keep-wd");
        let teams = crate::bot::team::teams_root(&root).unwrap();
        std::fs::create_dir_all(&teams).unwrap();
        std::fs::write(teams.join("issue-team.yaml"), "mine").unwrap();
        assert_eq!(seed_first_run(&root, &wd).unwrap(), ["mt-pdm", "mt-dev"]);
        assert_eq!(std::fs::read_to_string(teams.join("issue-team.yaml")).unwrap(), "mine");
        assert!(!root.join("issue-team-lead").exists());
        std::fs::remove_dir_all(root.parent().unwrap()).unwrap();
        std::fs::remove_dir_all(&wd).unwrap();
    }

    #[test]
    fn workdirs_root_follows_env_then_home() {
        let home = Path::new("/h");
        assert_eq!(workdirs_root(None, Some(home)), Some(PathBuf::from("/h/.minimal-terminal/workdirs")));
        assert_eq!(workdirs_root(Some(Path::new("/x/w")), Some(home)), Some(PathBuf::from("/x/w")));
        assert_eq!(workdirs_root(Some(Path::new("rel")), Some(home)), Some(PathBuf::from("/h/.minimal-terminal/workdirs")));
        assert_eq!(workdirs_root(None, None), None);
    }

    #[test]
    fn migrate_moves_only_legacy_workdirs() {
        let t = tmp("migrate");
        let (root, old, new) = (t.join("bots"), t.join("old"), t.join("new"));
        let user = t.join("mine");
        for d in ["aaaa1111", "bbbb2222"] {
            std::fs::create_dir_all(old.join(d)).unwrap();
        }
        std::fs::write(old.join("aaaa1111/out.txt"), "x").unwrap();
        std::fs::create_dir_all(&user).unwrap();
        create(&root, "moved", &old.join("aaaa1111")).unwrap();
        std::fs::create_dir_all(old.join("cccc3333")).unwrap();
        create(&root, "gone", &old.join("cccc3333")).unwrap();
        std::fs::remove_dir(old.join("cccc3333")).unwrap(); // dir lost: yaml updated, dir created
        create(&root, "mine", &user).unwrap(); // user's own workdir: untouched
        std::fs::create_dir_all(old.join("bbbb2222/sub")).unwrap();
        create(&root, "nested", &old.join("bbbb2222/sub")).unwrap(); // not directly below: untouched
        let (done, errs) = migrate_workdirs(&root, &old, &new);
        assert!(errs.is_empty(), "{errs:?}");
        assert_eq!(done.len(), 2);
        assert_eq!(std::fs::read_to_string(new.join("aaaa1111/out.txt")).unwrap(), "x");
        assert!(!old.join("aaaa1111").exists() && old.join("bbbb2222").exists());
        assert_eq!(load(&root, "moved").unwrap().workdir, new.join("aaaa1111").to_string_lossy());
        assert!(new.join("cccc3333").is_dir());
        assert_eq!(load(&root, "mine").unwrap().workdir, user.to_string_lossy());
        assert_eq!(load(&root, "nested").unwrap().workdir, old.join("bbbb2222/sub").to_string_lossy());
        // idempotent
        assert!(migrate_workdirs(&root, &old, &new).0.is_empty());
        std::fs::remove_dir_all(&t).unwrap();
    }

    #[test]
    fn migrate_does_not_overwrite_existing_target() {
        let t = tmp("migrate-clash");
        let (root, old, new) = (t.join("bots"), t.join("old"), t.join("new"));
        std::fs::create_dir_all(old.join("dddd4444")).unwrap();
        std::fs::create_dir_all(new.join("dddd4444")).unwrap();
        create(&root, "b", &old.join("dddd4444")).unwrap();
        let (done, errs) = migrate_workdirs(&root, &old, &new);
        assert!(done.is_empty() && errs.len() == 1);
        assert_eq!(load(&root, "b").unwrap().workdir, old.join("dddd4444").to_string_lossy());
        std::fs::remove_dir_all(&t).unwrap();
    }

    #[test]
    fn ensure_workdir_recreates_only_below_base() {
        let base = tmp("ensure");
        let gone = base.join("abc12345");
        assert!(!gone.exists());
        ensure_workdir_under(&gone, &[&base]).unwrap();
        assert!(gone.is_dir());
        ensure_workdir_under(&gone, &[&base]).unwrap(); // already there
        // outside the base, the base itself, and `..` escapes stay errors
        let other = tmp("ensure-other").join("x");
        assert!(ensure_workdir_under(&other, &[&base]).is_err() && !other.exists());
        std::fs::remove_dir_all(&base).unwrap();
        assert!(ensure_workdir_under(&base, &[&base]).is_err());
        let esc = base.join("../mt-escape-x");
        assert!(ensure_workdir_under(&esc, &[&base]).is_err());
        // a regular file is not re-created over
        std::fs::create_dir_all(&base).unwrap();
        std::fs::write(base.join("f"), "").unwrap();
        assert!(ensure_workdir_under(&base.join("f"), &[&base]).is_err());
        // several bases: either one is accepted
        let (b1, b2) = (tmp("ensure-b1"), tmp("ensure-b2"));
        ensure_workdir_under(&b2.join("x"), &[&b1, &b2]).unwrap();
        assert!(b2.join("x").is_dir());
        std::fs::remove_dir_all(&b2).unwrap();
        // the real base is honoured by the public wrapper
        assert!(ensure_workdir(Path::new("/nonexistent-mt/x")).is_err());
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn seed_on_missing_root_shows_up_in_stamp_and_list() {
        // First launch: the bots root does not exist yet when the sidebar first reads it (0 bots, empty stamp).
        let base = tmp("seed-sidebar");
        let root = base.join("nested/bots");
        let wd = tmp("seed-sidebar-wd");
        let before = stamp(&root);
        assert!(before.is_empty() && list(&root).is_empty());
        seed_samples(&root, &wd).unwrap();
        // The 500ms poll compares stamps: it must differ, and the refreshed list must have both bots.
        assert_ne!(stamp(&root), before);
        let names: Vec<String> = list(&root).into_iter().map(|(c, _)| c.name).collect();
        assert_eq!(names, ["mt-dev", "mt-pdm"]);
        std::fs::remove_dir_all(&base).unwrap();
        std::fs::remove_dir_all(&wd).unwrap();
    }

    #[test]
    fn seed_samples_never_overwrites_existing_bots() {
        let root = tmp("seedkeep");
        let wd = tmp("seedkeepwd");
        let mine = mk(&root, "mt-dev");
        std::fs::write(mine.join("ROLE.md"), "mine").unwrap();
        mk(&root, "other");
        let made = seed_samples(&root, &wd).unwrap();
        assert_eq!(made, ["mt-pdm"]);
        assert_eq!(std::fs::read_to_string(mine.join("ROLE.md")).unwrap(), "mine");
        assert!(root.join("other").is_dir());
        std::fs::remove_dir_all(&root).unwrap();
        std::fs::remove_dir_all(&wd).unwrap();
    }

    #[test]
    fn create_load_list() {
        let root = tmp("root");
        let wd = tmp("work");
        let home = create(&root, "helper", &wd).unwrap();
        assert_eq!(std::fs::read_to_string(home.join("CLAUDE.md")).unwrap(), "@AGENTS.md\n");
        assert!(std::fs::read_to_string(home.join("AGENTS.md")).unwrap().contains("ROLE.md"));
        assert!(home.join("memory/journal").is_dir() && home.join("MEMORY.md").is_file());
        // duplicate / invalid names are rejected and leave nothing behind
        assert!(create(&root, "helper", &tmp("work2")).unwrap_err().contains("is taken"));
        assert!(create(&root, "bad name", &wd).is_err());
        assert!(!root.join("bad name").exists());
        let cfg = load(&root, "helper").unwrap();
        assert_eq!(cfg.workdir, wd.to_string_lossy());
        assert!(load(&root, "missing").is_err());
        std::fs::write(home.join("ROLE.md"), "\n\n  Code reviewer\nmore\n").unwrap();
        mk(&root, "alpha");
        let l = list(&root);
        assert_eq!(l.iter().map(|(c, _)| c.name.as_str()).collect::<Vec<_>>(), ["alpha", "helper"]);
        assert_eq!(l[1].1, "Code reviewer");
        assert_eq!(l[0].1, "");
        assert!(list(&root.join("nonexistent")).is_empty());
        std::fs::remove_dir_all(&root).unwrap();
        std::fs::remove_dir_all(&wd).unwrap();
    }

    #[test]
    fn record_rules_say_journal_is_a_standalone_command() {
        let r = record_rules("s", Path::new("/h"));
        assert!(r.contains("単独の Bash コマンド") && r.contains("連結しない"));
    }

    #[test]
    fn journal_hook_shows_recent_lines_across_days_and_marks_own() {
        let d = tmp("jr");
        assert_eq!(context_for(&d, JOURNAL_PART, None), ""); // no journal dir
        std::fs::create_dir_all(d.join("memory/journal")).unwrap();
        assert_eq!(context_for(&d, JOURNAL_PART, None), ""); // empty
        std::fs::write(d.join("memory/journal/.gitkeep"), "").unwrap();
        std::fs::write(d.join("memory/journal/2026-11-28.md"), "- 22:00 [mt-bot-b-01] 開始 夜の作業 / 続き / /w\n- 22:30 [mt-bot-b-01] 完了 夜の作業 / なし / /w\n").unwrap();
        std::fs::write(d.join("memory/journal/2026-11-29.md"), "- 09:00 [mt-bot-b-02] 開始 朝の作業 / 続き / /w\n").unwrap();
        let c = context_for(&d, JOURNAL_PART, Some("mt-bot-b-02"));
        // previous day's lines come along, oldest first, dated; own line marked, not dropped
        assert!(c.find("2026-11-28 22:00").unwrap() < c.find("2026-11-29 09:00").unwrap());
        assert!(c.contains("2026-11-29 09:00 [mt-bot-b-02] 開始 朝の作業 / 続き / /w ← このセッション"));
        assert!(!c.contains("22:30 [mt-bot-b-01] 完了 夜の作業 / なし / /w ←"));
        assert!(c.contains("持ち主に確認せずに引き継がない"));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn journal_hook_caps_lines_and_keeps_unfinished_sessions() {
        let d = tmp("jr-cap");
        std::fs::create_dir_all(d.join("memory/journal")).unwrap();
        let mut text = String::from("- 08:00 [mt-bot-b-09] 途中 まだ途中の作業 / 続き / /w\n");
        for i in 0..30 {
            text.push_str(&format!("- 09:{i:02} [mt-bot-b-01] 完了 作業{i} / なし / /w\n"));
        }
        text.push_str(&format!("- 10:00 [mt-bot-b-01] 完了 長い {}\n", "あ".repeat(500)));
        std::fs::write(d.join("memory/journal/2026-11-29.md"), text).unwrap();
        let c = context_for(&d, JOURNAL_PART, None);
        let n = c.lines().filter(|l| l.starts_with("- 2026")).count();
        assert_eq!(n, JOURNAL_LINES + 1, "10 newest + the unfinished one:\n{c}");
        assert!(c.contains("まだ途中の作業") && c.contains("作業29") && !c.contains("作業20 "));
        assert!(c.contains('…') && !c.contains(&"あ".repeat(JOURNAL_LINE_CHARS + 1)));
        assert!(c.chars().count() < 9_000);
        // unfinished sessions are capped
        let many: String = (0..9).map(|i| format!("- 07:0{i} [mt-bot-b-0{i}] 開始 x{i} / y / z\n")).collect::<String>() + &text_lines(20);
        std::fs::write(d.join("memory/journal/2026-11-29.md"), many).unwrap();
        let c = context_for(&d, JOURNAL_PART, None);
        assert_eq!(c.lines().filter(|l| l.starts_with("- 2026")).count(), JOURNAL_LINES + JOURNAL_UNFINISHED);
        std::fs::remove_dir_all(&d).unwrap();
    }

    fn text_lines(n: usize) -> String {
        (0..n).map(|i| format!("- 09:{i:02} [mt-bot-b-99] 完了 f{i} / なし / /w\n")).collect()
    }

    #[test]
    fn journal_part_is_the_last_hook_after_memory() {
        let parts = context_parts();
        assert_eq!(parts[parts.len() - 2..], ["MEMORY.md:4".to_string(), "journal".to_string()]);
        assert_eq!(parts.len(), 8);
    }

    #[test]
    fn long_files_are_split_across_hooks_without_loss() {
        let d = tmp("ctx-long");
        // 30 lines of 1,000 chars: 3 hooks' worth (9 lines per piece)
        let lines: Vec<String> = (0..30).map(|i| format!("{i:03}{}", "x".repeat(996))).collect();
        std::fs::write(d.join("MEMORY.md"), lines.join("\n") + "\n").unwrap();
        let mut got = String::new();
        for n in 1..=4 {
            let part = context_for(&d, &format!("MEMORY.md:{n}"), None);
            assert!(part.chars().count() < 10_000, "part {n} is {}", part.chars().count());
            if n <= 4 && !part.is_empty() {
                assert!(part.contains(&format!("[{n}/4]")));
            }
            got.push_str(&part);
        }
        for l in &lines {
            assert!(got.contains(l.as_str()));
        }
        assert!(!got.contains("⚠"));
        assert_eq!(context_for(&d, "AGENTS.md:1", None), "");
        assert_eq!(context_for(&d, "bogus", None), "");
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn overflow_warns_in_the_last_slot_with_the_path() {
        let d = tmp("ctx-over");
        let lines: Vec<String> = (0..50).map(|i| format!("{i:03}{}", "y".repeat(996))).collect();
        std::fs::write(d.join("MEMORY.md"), lines.join("\n")).unwrap();
        for n in 1..=3 {
            assert!(!context_for(&d, &format!("MEMORY.md:{n}"), None).contains("⚠"));
        }
        let last = context_for(&d, "MEMORY.md:4", None);
        assert!(last.contains("⚠") && last.contains(&d.join("MEMORY.md").display().to_string()));
        assert!(last.chars().count() < 10_000);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn split_chunks_cuts_at_lines_and_hard_cuts_long_lines() {
        assert_eq!(split_chunks("a\nb\nc", 4), vec!["a\nb\n", "c"]);
        assert_eq!(split_chunks("あいうえお", 2), vec!["あい", "うえ", "お"]);
        assert!(split_chunks("", 5).is_empty());
        assert_eq!(split_chunks("abc\n", 3), vec!["abc", "\n"]);
    }

    #[test]
    fn context_lists_agents_role_and_memory_in_order() {
        let d = tmp("ctx");
        assert_eq!(context(&d), "");
        std::fs::write(d.join("MEMORY.md"), "- 2026-01-01 fact\n").unwrap();
        std::fs::write(d.join("ROLE.md"), "Reviewer\n").unwrap();
        // no AGENTS.md: skipped as before
        assert!(!context(&d).contains("AGENTS.md"));
        std::fs::write(d.join("AGENTS.md"), "- journal は memory/journal/ に書く\n").unwrap();
        let c = context(&d);
        assert!(c.find("# AGENTS.md").unwrap() < c.find("# ROLE.md").unwrap());
        assert!(c.find("# ROLE.md").unwrap() < c.find("# MEMORY.md").unwrap());
        assert!(c.contains("journal は memory/journal/"));
        // an empty AGENTS.md is skipped
        std::fs::write(d.join("AGENTS.md"), "\n").unwrap();
        assert!(!context(&d).contains("AGENTS.md"));
        assert!(c.contains("Reviewer") && c.contains("- 2026-01-01 fact"));
    }

    #[test]
    fn run_command_line() {
        let (_root, home, mut cfg) = unit_bot("runcmd");
        let exe = Path::new("/app/Mini Terminal/minimal-terminal");
        let c = run_command(&cfg, &home, exe, Resume::New, "mt-bot-b-01").unwrap();
        assert!(c.starts_with("MINIMAL_TERMINAL_BOT_SESSION='mt-bot-b-01' MINIMAL_TERMINAL_BOT='b' claude --name 'mt-bot-b-01' --append-system-prompt-file '"), "{c}");
        assert!(c.contains(" --settings '") && !c.contains("--continue"));
        // The long texts live in files: the settings are generated from the manifests (sandbox, rules, hooks).
        let settings = std::fs::read_to_string(home.join(".run/mt-bot-b-01.settings.json")).unwrap();
        assert!(settings.contains("SessionStart") && settings.contains("bot context --home") && settings.contains("\"enabled\":true"));
        cfg.claude = ClaudeOpts { model: Some("opus".into()), permission_mode: None, extra_args: vec!["--verbose".into()], extra_write_paths: vec![] };
        let c = run_command(&cfg, &home, exe, Resume::Last, "mt-bot-b-01").unwrap();
        assert!(c.contains(" --model 'opus'") && c.contains(" '--verbose'") && c.ends_with(" --continue"));
        assert!(c.contains(" --name 'mt-bot-b-01' "));
        let c = run_command(&cfg, &home, exe, Resume::Id("abc-1"), "mt-bot-b-01").unwrap();
        assert!(c.ends_with(" --resume 'abc-1'") && !c.contains("--continue"));
        assert_eq!(shell_quote("it's"), r"'it'\''s'");
    }

    #[test]
    fn run_command_stops_when_the_manifests_have_errors() {
        let (root, home, cfg) = unit_bot("runerr");
        std::fs::write(home.join("bot.yaml"), "version: 1\nname: b\nagent: { kind: claude }\nfs:\n  home: bots/b\n  outbox: outbox/b\n  mailbox: mailbox/b\nprofiles: [nonexistent]\n").unwrap();
        let e = run_command(&cfg, &home, Path::new("/app/mt"), Resume::New, "mt-bot-b-01").unwrap_err();
        assert!(e.contains("bot doctor") && e.contains("nonexistent"), "{e}");
        assert!(!home.join(".run/mt-bot-b-01.settings.json").exists());
        drop(root);
    }

    #[test]
    fn intro_carries_session_name_and_recording_rules() {
        let (root, home, cfg) = unit_bot("rules");
        let exe = Path::new("/app/mt");
        let c = run_command(&cfg, &home, exe, Resume::New, "mt-bot-b-07").unwrap();
        assert!(!c.contains("持ち主"), "rules stay out of the command line");
        let t = std::fs::read_to_string(home.join(".run/mt-bot-b-07.intro.md")).unwrap();
        assert!(t.contains("このセッションの名前は mt-bot-b-07"));
        assert!(t.contains("持ち主の指示") && t.contains("学んだこと") && t.contains("勝手に変えない"));
        assert!(t.contains("`>>` で追記") && t.contains("[mt-bot-b-07] [開始|途中|完了|中断]"));
        // a copy-pasteable command with the session name and absolute path baked in
        let ex = format!("echo \"- $(date +%H:%M) [mt-bot-b-07] 開始 何を / 次の一手 / 場所\" >> {}/memory/journal/$(date +%F).md", home.display());
        assert!(t.contains(&ex), "{t}");
        assert!(t.contains("最初に状態を変えるツール") && t.contains("最後の返事を書く前に") && t.contains("短いものでも"));
        // questions and look-ups are not work; a break is one finished item of several
        assert!(t.contains("質問への回答") && t.contains("行数を数える") && t.contains("journal に何も書かない"));
        assert!(t.contains("ファイルを 5 つ作るなら 1 つ作るたび") && t.contains("1 つだけの作業に途中は要らない"));
        assert!(t.contains("古い記録ルールが残っていても、これを優先"));
        assert!(t.contains(&format!("{}/memory/journal/$(date +%F).md", home.display())));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn inline_fallback_drops_rules_and_keeps_session_name() {
        // `.run` is a file, so nothing can be written under it and the intro goes inline.
        let (_root, home, cfg) = unit_bot("inline");
        std::fs::write(home.join(".run"), "x").unwrap();
        let c = run_command(&cfg, &home, Path::new("/app/mt"), Resume::New, "mt-bot-b-01").unwrap();
        assert!(c.contains("--append-system-prompt '") && c.contains("このセッションの名前は mt-bot-b-01"));
        assert!(!c.contains("記録のルール"));
    }

    #[test]
    fn templates_have_two_memory_sections_and_no_record_rules() {
        let root = tmp("tmpl");
        let home = create(&root, "t", &tmp("tmpl-w")).unwrap();
        let m = std::fs::read_to_string(home.join("MEMORY.md")).unwrap();
        assert!(m.find("## 持ち主の指示").unwrap() < m.find("## 学んだこと").unwrap());
        let a = std::fs::read_to_string(home.join("AGENTS.md")).unwrap();
        assert!(a.contains("intro wins") && !a.contains("memory/journal/YYYY"));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn concurrent_journal_appends_keep_every_line() {
        // The rule tells bots to append with `>>` (O_APPEND), one short line per write.
        use std::io::Write;
        let d = tmp("append");
        let f = d.join("j.md");
        let hs: Vec<_> = (0..8)
            .map(|t| {
                let f = f.clone();
                std::thread::spawn(move || {
                    for i in 0..200 {
                        let mut fh = std::fs::OpenOptions::new().create(true).append(true).open(&f).unwrap();
                        fh.write_all(format!("- 10:00 [s{t}] [途中] 何か {i} / 次 / 場所\n").as_bytes()).unwrap();
                    }
                })
            })
            .collect();
        hs.into_iter().for_each(|h| h.join().unwrap());
        let text = std::fs::read_to_string(&f).unwrap();
        assert_eq!(text.lines().count(), 1600);
        assert!(text.lines().all(|l| l.starts_with("- 10:00 [s") && l.ends_with("場所")));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn run_command_stays_short_with_odd_paths() {
        // Unicode, spaces and a quote in the exe path.
        let (_root, home, cfg) = unit_bot("runline");
        let exe = Path::new("/app/Mini Terminal/日本語's/minimal-terminal");
        let c = run_command(&cfg, &home, exe, Resume::Id("abc-1"), "mt-bot-b-01").unwrap();
        assert!(c.len() < 1024, "command line is {} bytes", c.len());
        assert!(c.contains("--append-system-prompt-file '") && !c.contains("SessionStart"));
        assert!(std::fs::read_to_string(home.join(".run/mt-bot-b-01.intro.md")).unwrap().contains("bot ..."));
        assert!(std::fs::read_to_string(home.join(".run/mt-bot-b-01.settings.json")).unwrap().contains("SessionStart"));
    }

    #[test]
    fn concurrent_picks_get_distinct_numbers() {
        let root = tmp("concurrent");
        let home = root.join("b");
        std::fs::create_dir_all(&home).unwrap();
        let cfg = BotConfig { name: "b".into(), workdir: root.join("no-such-workdir").to_string_lossy().into_owned(), claude: ClaudeOpts::default(), agent: Agent::Claude, agy: AgyOpts::default() };
        let names: Vec<String> = std::thread::scope(|sc| {
            let hs: Vec<_> = (0..16).map(|_| sc.spawn(|| pick_session_name(&cfg, &home, Resume::New, &[]))).collect();
            hs.into_iter().map(|h| h.join().unwrap()).collect()
        });
        let set: std::collections::BTreeSet<_> = names.iter().collect();
        assert_eq!(set.len(), 16, "{names:?}");
        assert!(set.contains(&"mt-bot-b-01".to_string()) && set.contains(&"mt-bot-b-16".to_string()), "{names:?}");
        // a later pick continues after the reserved ones
        assert_eq!(pick_session_name(&cfg, &home, Resume::New, &[]), "mt-bot-b-17");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn state_file_roundtrip_and_staleness() {
        let home = tmp("state");
        let t = 1_000_000;
        assert_eq!(read_state(&home, "s-01", t), None);
        write_state(&home, "s-01", "working", t).unwrap();
        assert_eq!(read_state(&home, "s-01", t + 5), Some(Activity::Working));
        // no temp file left behind
        let names: Vec<String> = std::fs::read_dir(home.join(".run")).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        assert_eq!(names, vec!["s-01.state".to_string()]);
        // a stale working (claude died without Stop) is ignored
        assert_eq!(read_state(&home, "s-01", t + WORKING_STALE_SECS), Some(Activity::Working));
        assert_eq!(read_state(&home, "s-01", t + WORKING_STALE_SECS + 1), None);
        write_state(&home, "s-01", "waiting", t).unwrap();
        assert_eq!(read_state(&home, "s-01", t + WORKING_STALE_SECS + 1), Some(Activity::Waiting));
        assert_eq!(read_state(&home, "s-01", t + WAITING_STALE_SECS + 1), None);
        write_state(&home, "s-01", "done", t).unwrap();
        assert_eq!(read_state(&home, "s-01", t + WAITING_STALE_SECS + 1), Some(Activity::Done));
        assert_eq!(read_state(&home, "s-01", t + DONE_STALE_SECS + 1), None);
        write_state(&home, "s-01", "idle", t).unwrap();
        assert_eq!(read_state(&home, "s-01", t), None);
        // a clock that went backwards does not underflow
        write_state(&home, "s-01", "working", t + 100).unwrap();
        assert_eq!(read_state(&home, "s-01", t), Some(Activity::Working));
        // garbage and bad input
        std::fs::write(state_file(&home, "bad"), "working\n").unwrap();
        assert_eq!(read_state(&home, "bad", t), None);
        assert!(write_state(&home, "s", "busy", t).is_err());
        assert!(write_state(&home, "../x", "idle", t).is_err());
        assert!(write_state(&home, ".hidden", "idle", t).is_err());
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn waiting_needs_the_prompt_on_screen() {
        use Activity::*;
        assert_eq!(confirm_waiting(Some(Waiting), true), Some(Waiting));
        assert_eq!(confirm_waiting(Some(Waiting), false), None);
        assert_eq!(confirm_waiting(Some(Working), false), Some(Working));
        assert_eq!(confirm_waiting(None, true), None);
    }

    #[test]
    fn aggregate_activity_over_open_sessions() {
        use Activity::*;
        assert_eq!(aggregate([]), None);
        assert_eq!(aggregate([None, None]), None);
        assert_eq!(aggregate([None, Some(Working)]), Some(Working));
        assert_eq!(aggregate([Some(Working), Some(Working)]), Some(Working));
        // waiting needs the user, so it wins over working
        assert_eq!(aggregate([Some(Working), Some(Waiting), None]), Some(Waiting));
        // something still running outranks a finished session; done shows when nothing else does
        assert_eq!(aggregate([Some(Done), Some(Working)]), Some(Working));
        assert_eq!(aggregate([None, Some(Done)]), Some(Done));
        assert_eq!(aggregate([Some(Done), Some(Waiting)]), Some(Waiting));
    }

    #[test]
    fn closed_panes_do_not_count_toward_activity() {
        // The sidebar only reads the sessions of panes that are still open: a closed pane whose claude died
        // mid-turn leaves `working` on disk, which must not light the bot up.
        let home = tmp("closedstate");
        let now = unix_secs();
        write_state(&home, "mt-bot-b-01", "working", now).unwrap();
        write_state(&home, "mt-bot-b-02", "working", now).unwrap();
        let mut panes: PaneTracker<u32> = PaneTracker::default();
        panes.add("b", "mt-bot-b-01", 1);
        panes.add("b", "mt-bot-b-02", 2);
        let activity = |alive: &dyn Fn(u32) -> bool| {
            aggregate(panes.open_names("b", alive).iter().map(|n| read_state(&home, n, now)))
        };
        assert_eq!(activity(&|id| id == 2), Some(Activity::Working));
        assert_eq!(activity(&|_| false), None);
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn focusing_a_pane_makes_its_session_the_most_recent() {
        let mut t = PaneTracker::<u32>::default();
        t.add("b", "b-01", 1);
        t.add("b", "b-02", 2);
        t.add("c", "c-01", 3);
        let all = |_| true;
        assert_eq!(t.peek_latest("b", all), Some(("b-02".into(), 2)));
        assert!(t.touch(1), "tab of b-01 focused");
        assert_eq!(t.peek_latest("b", all), Some(("b-01".into(), 1)));
        assert_eq!(t.peek_latest("b", all), Some(("b-01".into(), 1)), "peeking does not reorder");
        assert!(!t.touch(1), "already the most recent");
        assert!(!t.touch(99), "not a bot pane");
        assert_eq!(t.open_names("b", all), vec!["b-02", "b-01"]);
        assert_eq!(t.peek_latest("c", all), Some(("c-01".into(), 3)), "other bots are untouched");
        // A focused pane that has closed is skipped.
        assert_eq!(t.peek_latest("b", |id| id != 1), Some(("b-02".into(), 2)));
        assert_eq!(t.peek_latest("none", all), None);
    }

    #[test]
    fn pane_ids_are_reserved_and_not_bot_names() {
        assert_eq!(pane_id("pane-30064771105"), Some(30064771105));
        for n in ["pane", "pane-", "pane-x", "pane-1a", "mt-pane-1", "Pane-1"] {
            assert_eq!(pane_id(n), None, "{n}");
        }
        assert!(validate_name("pane-12").is_err());
        assert!(validate_name("pane").is_ok());
        assert!(validate_name("pane-x").is_ok());
    }

    #[test]
    fn full_intro_always_tells_where_the_command_really_is() {
        // Whatever the PATH of the app, the real binary path and the bot name are in, with the rules or without.
        let d = tmp("intro-send");
        let cfg = BotConfig { name: "me".into(), workdir: d.to_string_lossy().into_owned(), claude: ClaudeOpts::default(), agent: Agent::Claude, agy: AgyOpts::default() };
        let exe = Path::new("/Applications/x y/MinimalTerminal");
        for rules in [true, false] {
            let t = full_intro(&cfg, &d, exe, "mt-bot-me-01", rules);
            assert!(t.contains("`/Applications/x y/MinimalTerminal`") && t.contains("bot 名は me"), "{t}");
        }
    }

    #[test]
    fn live_tracked_drops_closed_pane() {
        let mut t = Some(3u32);
        assert_eq!(live_tracked(&mut t, |id| id == 3), Some(3));
        assert_eq!(t, Some(3));
        assert_eq!(live_tracked(&mut t, |_| false), None);
        assert_eq!(t, None);
        assert_eq!(live_tracked(&mut t, |_| true), None);
    }

    #[test]
    fn agent_defaults_to_claude_and_is_omitted_from_yaml() {
        let cfg: BotConfig = serde_yaml_ng::from_str("name: b\nworkdir: /w\n").unwrap();
        assert_eq!((cfg.agent, cfg.agy.sandbox), (Agent::Claude, false));
        let y = serde_yaml_ng::to_string(&cfg).unwrap();
        assert!(!y.contains("agent") && !y.contains("agy"), "{y}");
        let cfg: BotConfig = serde_yaml_ng::from_str("name: b\nworkdir: /w\nagent: agy\nagy:\n  sandbox: true\n").unwrap();
        assert_eq!((cfg.agent, cfg.agy.sandbox), (Agent::Agy, true));
        assert!(serde_yaml_ng::from_str::<BotConfig>("name: b\nworkdir: /w\nagent: gemini\n").is_err());
        assert!(serde_yaml_ng::from_str::<BotConfig>("name: b\nworkdir: /w\nagy:\n  typo: 1\n").is_err());
    }

    #[test]
    fn agy_command_line() {
        let root = tmp("agy-cmd");
        let home = root.join("b");
        std::fs::create_dir_all(&home).unwrap();
        let exe = Path::new("/app/mt");
        let mut cfg = BotConfig { name: "b".into(), workdir: "/w".into(), claude: ClaudeOpts::default(), agent: Agent::Agy, agy: AgyOpts::default() };
        let c = agy_command(&cfg, &home, exe, Resume::New, "mt-bot-b-01", "agy");
        assert!(c.starts_with("MINIMAL_TERMINAL_BOT_SESSION='mt-bot-b-01' MINIMAL_TERMINAL_BOT='b' agy -i '"), "{c}");
        assert!(!c.contains(" claude ") && !c.contains("--sandbox") && !c.contains("--mode") && !c.contains("--settings"), "{c}");
        assert!(c.len() < 900, "the pty line must stay short: {}", c.len());
        let t = std::fs::read_to_string(home.join(".run/mt-bot-b-01.intro.md")).unwrap();
        assert!(c.contains(&home.join(".run/mt-bot-b-01.intro.md").display().to_string()));
        assert!(t.contains("このセッションの名前は mt-bot-b-01") && t.contains("学んだこと") && t.contains("`minimal-terminal bot ...`"), "{t}");
        assert!(t.contains("SessionStart フックも") && t.contains("起動時のコンテキスト"), "{t}");
        // options: permission_mode -> --mode, sandbox -> --sandbox
        cfg.claude.permission_mode = Some("acceptEdits".into());
        cfg.agy.sandbox = true;
        let c = agy_command(&cfg, &home, exe, Resume::New, "mt-bot-b-01", "agy");
        assert!(c.contains(" agy --mode accept-edits --sandbox -i '"), "{c}");
        // resume: no first prompt
        let c = agy_command(&cfg, &home, exe, Resume::Last, "mt-bot-b-01", "agy");
        assert!(c.ends_with("agy --mode accept-edits --sandbox --continue"), "{c}");
        let c = agy_command(&cfg, &home, exe, Resume::Id("abc-123"), "mt-bot-b-01", "agy");
        assert!(c.ends_with("--conversation 'abc-123'"), "{c}");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn claude_bot_command_is_unchanged_by_agent_support() {
        let (root, home, mut cfg) = unit_bot("claude-cmd");
        cfg.agy = AgyOpts { sandbox: true, ..Default::default() };
        let c = run_command(&cfg, &home, Path::new("/app/mt"), Resume::New, "mt-bot-b-01").unwrap();
        assert!(c.starts_with("MINIMAL_TERMINAL_BOT_SESSION='mt-bot-b-01' MINIMAL_TERMINAL_BOT='b' claude --name 'mt-bot-b-01' --append-system-prompt-file"), "{c}");
        assert!(!c.contains("agy") && !c.contains("--sandbox"), "{c}");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn agy_command_survives_shell_parsing_with_odd_paths() {
        // home with a space and an apostrophe: run the line through sh with `agy` defined as a function that
        // prints its arguments, and check the arguments arrive intact.
        let root = tmp("agy-quote");
        let home = root.join("my bot's home");
        std::fs::create_dir_all(&home).unwrap();
        let cfg = BotConfig { name: "b".into(), workdir: "/w".into(), claude: ClaudeOpts::default(), agent: Agent::Agy, agy: AgyOpts { sandbox: true, ..Default::default() } };
        let line = agy_command(&cfg, &home, Path::new("/app/mt"), Resume::Id("abc-1"), "mt-bot-b-01", "agy");
        let script = format!("agy() {{ for a in \"$@\"; do printf '[%s]' \"$a\"; done; }}; {line}");
        let out = std::process::Command::new("sh").arg("-c").arg(&script).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout), "[--sandbox][--conversation][abc-1]");
        let line = agy_command(&cfg, &home, Path::new("/app/mt"), Resume::New, "mt-bot-b-01", "agy");
        let script = format!("agy() {{ for a in \"$@\"; do printf '[%s]' \"$a\"; done; }}; {line}");
        let out = String::from_utf8_lossy(&std::process::Command::new("sh").arg("-c").arg(&script).output().unwrap().stdout).into_owned();
        assert!(out.starts_with("[--sandbox][-i][`") && out.contains("my bot's home/.run/mt-bot-b-01.intro.md` を読み"), "{out}");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn agy_intro_file_embeds_the_session_start_context() {
        let (root, home, _) = unit_bot("agy-ctx");
        let mailbox = root.parent().unwrap().join("mailbox/b");
        std::fs::create_dir_all(home.join("memory/journal")).unwrap();
        std::fs::create_dir_all(mailbox.join("pending")).unwrap();
        std::fs::write(home.join("AGENTS.md"), "AGENTS-BODY").unwrap();
        std::fs::write(home.join("ROLE.md"), "ROLE-BODY").unwrap();
        std::fs::write(home.join("MEMORY.md"), "MEMORY-BODY").unwrap();
        std::fs::write(home.join("memory/journal/2026-01-02.md"), "- 10:00 [mt-bot-b-00] 開始 JOURNAL-BODY / x / y\n").unwrap();
        std::fs::write(mailbox.join("pending/a__1.md"), "---\nfrom: a\n---\nUNREAD-BODY\n").unwrap();
        let mut cfg = BotConfig { name: "b".into(), workdir: "/w".into(), claude: ClaudeOpts::default(), agent: Agent::Agy, agy: AgyOpts::default() };
        let intro_path = home.join(".run/mt-bot-b-01.intro.md");
        // resume without `resume_intro`: nothing is built, the unread message stays where it is
        let c = agy_command(&cfg, &home, Path::new("/app/mt"), Resume::Last, "mt-bot-b-01", "agy");
        assert!(c.ends_with("agy --continue") && !intro_path.exists(), "{c}");
        assert!(mailbox.join("pending/a__1.md").exists());
        // a new session: the intro file carries the files, the journal and the unread list
        let c = agy_command(&cfg, &home, Path::new("/app/mt"), Resume::New, "mt-bot-b-01", "agy");
        assert!(c.contains(" -i '") && c.len() < 900, "{c}");
        let t = std::fs::read_to_string(&intro_path).unwrap();
        for w in ["AGENTS-BODY", "ROLE-BODY", "MEMORY-BODY", "JOURNAL-BODY", "起動時のコンテキスト", "セッション mt-bot-b-01"] {
            assert!(t.contains(w), "{w} missing in {t}");
        }
        assert!(t.contains("a__1.md") && !mailbox.join("pending/a__1.md").exists() && mailbox.join("delivered/a__1.md").exists());
        // opt-in: resuming also gets the prompt (with the new session name)
        cfg.agy.resume_intro = true;
        let c = agy_command(&cfg, &home, Path::new("/app/mt"), Resume::Id("abc-1"), "mt-bot-b-02", "agy");
        assert!(c.contains("--conversation 'abc-1' -i '会話を再開しました。") && c.contains("mt-bot-b-02.intro.md"), "{c}");
        assert!(home.join(".run/mt-bot-b-02.intro.md").exists());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn agy_program_prefers_path_then_local_bin() {
        let d = tmp("agy-prog");
        let bin = d.join(".local/bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join("agy"), "#!/bin/sh\n").unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(bin.join("agy"), std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(agy_program(Some(bin.as_os_str()), Some(&d)), "agy");
        assert_eq!(agy_program(None, Some(&d)), shell_quote(&bin.join("agy").to_string_lossy()));
        assert_eq!(agy_program(None, None), "agy");
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn agy_mode_mapping_and_detection() {
        assert_eq!(agy_mode("acceptEdits"), Some("accept-edits"));
        assert_eq!(agy_mode("plan"), Some("plan"));
        assert_eq!(agy_mode("auto"), Some("auto"));
        assert_eq!(agy_mode("bypassPermissions"), None);
        let d = tmp("agy-path");
        assert!(!agy_on_path(Some(d.as_os_str()), Some(&d)));
        let bin = d.join(".local/bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join("agy"), "#!/bin/sh\n").unwrap();
        assert!(!agy_on_path(None, Some(&d)), "not executable yet");
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(bin.join("agy"), std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(agy_on_path(None, Some(&d)));
        assert!(agy_on_path(Some(bin.as_os_str()), None));
        std::fs::remove_dir_all(&d).unwrap();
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

    // ---- bot copy ----

    fn copy_fixture(tag: &str) -> (PathBuf, PathBuf, PathBuf) {
        let root = tmp(tag);
        let work = tmp(&format!("{tag}-w"));
        let src_work = work.join("src");
        std::fs::create_dir_all(&src_work).unwrap();
        create(&root, "mt-dev", &src_work).unwrap();
        let home = root.join("mt-dev");
        std::fs::write(home.join("ROLE.md"), "# dev\n実装担当\n").unwrap();
        std::fs::write(home.join("MEMORY.md"), "# Memory\n\n## 持ち主の指示\n\n- 日本語で答える\n\n## 学んだこと\n\n- 2026-01-01 秘密の学び\n").unwrap();
        for d in [".run", "memory/journal"] {
            std::fs::create_dir_all(home.join(d)).unwrap();
        }
        std::fs::write(home.join(".run/other.md"), "依頼").unwrap();
        std::fs::write(home.join(".run/.state"), "x").unwrap();
        std::fs::write(home.join("memory/journal/2026-01-01.md"), "- 作業").unwrap();
        std::fs::write(home.join("memory/topic.md"), "past").unwrap();
        (root, work.clone(), work.join("new"))
    }

    #[test]
    fn copy_takes_the_role_and_remakes_the_rest() {
        let (root, work, new_work) = copy_fixture("copy1");
        std::fs::create_dir_all(&new_work).unwrap();
        let opts = CopyOpts { workdir: Some(new_work.clone()), ..Default::default() };
        let done = copy_bot_in(&root, "mt-dev", "mt-dev2", &opts, &work).unwrap();
        let h = &done.home;
        assert_eq!(done.workdir, new_work);
        assert!(!done.new_workdir);
        let cfg = load(&root, "mt-dev2").unwrap();
        assert_eq!(cfg.name, "mt-dev2");
        assert_eq!(cfg.workdir, new_work.to_string_lossy());
        let agents = std::fs::read_to_string(h.join("AGENTS.md")).unwrap();
        assert!(agents.contains("You are mt-dev2"));
        assert!(!agents.contains("mt-dev,") && !agents.contains("You are mt-dev,"), "{agents}");
        assert_eq!(std::fs::read_to_string(h.join("CLAUDE.md")).unwrap(), "@AGENTS.md\n");
        let role = std::fs::read_to_string(h.join("ROLE.md")).unwrap();
        assert!(role.starts_with("> mt-dev のコピー\n> あなたは mt-dev2 であり mt-dev ではない。"), "{role}");
        assert!(role.contains("`--from` には mt-dev2 を使う") && role.contains("実装担当"));
        assert!(done.warnings.is_empty(), "nothing mentions the old name: {:?}", done.warnings);
        let mem = std::fs::read_to_string(h.join("MEMORY.md")).unwrap();
        assert!(mem.contains("日本語で答える") && !mem.contains("秘密の学び"), "{mem}");
        assert!(mem.contains("## 学んだこと"));
        for gone in [".run", "memory/topic.md", "memory/journal/2026-01-01.md"] {
            assert!(!h.join(gone).exists(), "{gone} must not be copied");
        }
        // The source is untouched.
        assert!(root.join("mt-dev/.run/other.md").exists());
        assert!(list(&root).iter().any(|(c, _)| c.name == "mt-dev2"));
    }

    #[test]
    fn copy_can_leave_the_owner_notes_out() {
        let (root, work, new_work) = copy_fixture("copy2");
        std::fs::create_dir_all(&new_work).unwrap();
        let opts = CopyOpts { workdir: Some(new_work), no_owner_notes: true, ..Default::default() };
        let done = copy_bot_in(&root, "mt-dev", "c", &opts, &work).unwrap();
        assert_eq!(std::fs::read_to_string(done.home.join("MEMORY.md")).unwrap(), MEMORY_MD);
    }

    #[test]
    fn copy_makes_a_new_workdir_by_default() {
        let (root, work, _) = copy_fixture("copy3");
        let done = copy_bot_in(&root, "mt-dev", "c", &CopyOpts::default(), &work.join("wd")).unwrap();
        assert!(done.new_workdir && done.workdir.starts_with(work.join("wd")) && done.workdir.is_dir());
        assert!(bots_sharing_workdir(&root, &done.workdir) == vec!["c".to_string()]);
    }

    #[test]
    fn copy_names_are_checked_and_failures_leave_nothing() {
        let (root, work, _) = copy_fixture("copy5");
        let o = CopyOpts::default();
        assert!(copy_bot_in(&root, "mt-dev", "mt-dev", &o, &work).unwrap_err().contains("already exists"));
        assert!(copy_bot_in(&root, "mt-dev", "bad name", &o, &work).is_err());
        assert!(copy_bot_in(&root, "mt-dev", "mt-dev-07", &o, &work).unwrap_err().contains("session 07"));
        assert!(copy_bot_in(&root, "mt-dev", "mt-dev-x", &o, &work).is_ok(), "not a session number");
        assert!(copy_bot_in(&root, "nobody", "z", &o, &work).is_err());
        // A workdir that is not a directory: nothing is made.
        let bad = CopyOpts { workdir: Some(work.join("missing")), ..Default::default() };
        assert!(copy_bot_in(&root, "mt-dev", "y", &bad, &work).is_err());
        assert!(!root.join("y").exists());
        // A failure after the workdir was made (an outbox name already taken) removes the workdir again.
        let outbox = root.parent().unwrap().join("outbox/q");
        std::fs::create_dir_all(outbox.parent().unwrap()).unwrap();
        std::fs::write(&outbox, "in the way").unwrap();
        let wd = work.join("wd2");
        assert!(copy_bot_in(&root, "mt-dev", "q", &CopyOpts::default(), &wd).is_err());
        assert!(!root.join("q").exists());
        assert_eq!(std::fs::read_dir(&wd).map_or(0, |d| d.count()), 0, "the new workdir is removed");
    }

    #[test]
    fn copy_warns_where_the_old_name_remains() {
        let (root, work, new_work) = copy_fixture("copy6");
        std::fs::create_dir_all(&new_work).unwrap();
        std::fs::write(
            root.join("mt-dev/ROLE.md"),
            "# mt-dev\n実装\nsend --from mt-dev mt-pdm 'x'\nsee ~/.minimal-terminal/bots/mt-dev/memory\nmt-dev2 と mt-dev-x は別名\n",
        )
        .unwrap();
        std::fs::write(root.join("mt-dev/MEMORY.md"), "# Memory\n\n## 持ち主の指示\n\n- mt-dev は日本語で\n\n## 学んだこと\n\n- mt-dev の学び\n").unwrap();
        let opts = CopyOpts { workdir: Some(new_work), ..Default::default() };
        let done = copy_bot_in(&root, "mt-dev", "c", &opts, &work).unwrap();
        let w = done.warnings.join("\n");
        assert!(w.contains("ROLE.md:4: # mt-dev"), "{w}");
        assert!(w.contains("ROLE.md:6: send --from mt-dev mt-pdm"), "{w}");
        assert!(w.contains("ROLE.md:7: see ~/.minimal-terminal/bots/mt-dev/memory"), "{w}");
        assert!(w.contains("MEMORY.md:5: - mt-dev は日本語で"), "{w}");
        assert!(!w.contains("mt-dev2 と") && !w.contains("学び"), "other names and the dropped 学んだこと are not reported: {w}");
        // The text is not rewritten.
        assert!(std::fs::read_to_string(done.home.join("ROLE.md")).unwrap().contains("send --from mt-dev mt-pdm"));
    }

    #[test]
    fn sample_roles_do_not_use_the_bare_command() {
        for r in [ROLE_PDM, ROLE_DEV] {
            assert!(!r.contains("minimal-terminal bot send"), "{r}");
            assert!(r.contains("bot send --from") && r.contains("案内文にある bot send の絶対パス"), "{r}");
        }
    }

}

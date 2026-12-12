//! Operations on a whole bot unit (#136 design chapter 5, #141): `bot create`, `bot rename`, `bot delete`.
//!
//! A unit is its home, outbox, mailbox and manifest (`bots/<name>/bot.yaml`), so each operation changes all of
//! them as one step: it either completes or puts everything back (a failed step undoes the earlier ones, and a
//! result that leaves more `bot doctor` errors than before is undone too). Afterwards the effective grants are
//! regenerated ([`unit::regenerate`]). Only the owner runs these (the session settings deny them to bots, #140).
//!
//! Manifests are rewritten from their parsed form, so comments in a manifest are not kept.

use std::path::{Path, PathBuf};

use serde_yaml_ng::{Mapping, Value};

use crate::bot::bot;
use crate::bot::profiles;
use crate::bot::shared;
use crate::bot::unit::{self, Grant, Manifest};

pub const AGENT_KINDS: [&str; 2] = ["claude", "agy"];

// ---------------------------------------------------------------- manifests

fn s(v: &str) -> Value {
    Value::String(v.to_string())
}

/// The manifest as YAML in the canonical order, leaving out what is empty.
pub fn manifest_yaml(m: &Manifest) -> String {
    let mut top = Mapping::new();
    top.insert(s("version"), Value::Number(m.version.into()));
    top.insert(s("name"), s(&m.name));
    if let Some(a) = &m.agent {
        let mut am = Mapping::new();
        am.insert(s("kind"), s(&a.kind));
        if let Some(model) = &a.model {
            am.insert(s("model"), s(model));
        }
        top.insert(s("agent"), Value::Mapping(am));
    }
    let mut fs = Mapping::new();
    for (k, v) in [("home", &m.fs.home), ("outbox", &m.fs.outbox), ("mailbox", &m.fs.mailbox), ("workdir", &m.fs.workdir)] {
        if let Some(v) = v {
            fs.insert(s(k), s(v));
        }
    }
    if !m.fs.shared.is_empty() {
        fs.insert(s("shared"), Value::Sequence(m.fs.shared.iter().map(|x| s(x)).collect()));
    }
    top.insert(s("fs"), Value::Mapping(fs));
    if !m.profiles.is_empty() {
        top.insert(s("profiles"), Value::Sequence(m.profiles.iter().map(|x| s(x)).collect()));
    }
    if !m.grants.is_empty() {
        let grants = m
            .grants
            .iter()
            .map(|g| {
                let mut gm = Mapping::new();
                gm.insert(s("path"), s(&g.path));
                gm.insert(s("verbs"), serde_yaml_ng::to_value(&g.verbs).unwrap_or(Value::Null));
                Value::Mapping(gm)
            })
            .collect();
        top.insert(s("grants"), Value::Sequence(grants));
    }
    if !m.links.is_empty() {
        top.insert(s("links"), Value::Sequence(m.links.iter().map(|x| s(x)).collect()));
    }
    if let Some(r) = &m.repo {
        top.insert(s("repo"), s(r));
    }
    serde_yaml_ng::to_string(&Value::Mapping(top)).unwrap_or_default()
}

fn manifest_path(root: &Path, name: &str) -> PathBuf {
    root.join("bots").join(name).join("bot.yaml")
}

/// Record `repo: <url>` in the bot.yaml of the bot home `home` (after a successful clone, #161).
pub fn set_repo(home: &Path, url: &str) -> Result<(), String> {
    let path = home.join("bot.yaml");
    let mut m = read_manifest(&path)?;
    m.repo = Some(url.to_string());
    std::fs::write(&path, manifest_yaml(&m)).map_err(|e| format!("cannot write {}: {e}", path.display()))
}

fn read_manifest(path: &Path) -> Result<Manifest, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    serde_yaml_ng::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))
}

/// The bots of `root`: the directories under `bots/` that hold a `bot.yaml`.
pub fn bot_names(root: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(root.join("bots"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| !n.starts_with('.') && manifest_path(root, n).is_file())
        .collect();
    v.sort();
    v
}

// -------------------------------------------------------------- transaction

enum Step {
    /// A directory this operation made (removed on undo).
    Created(PathBuf),
    Renamed { from: PathBuf, to: PathBuf },
    /// A file that was written (`None`: it did not exist).
    Wrote { path: PathBuf, old: Option<String> },
}

/// What an operation did, so that a failure can put it back.
#[derive(Default)]
struct Tx {
    steps: Vec<Step>,
}

impl Tx {
    fn create_dir(&mut self, dir: &Path) -> Result<(), String> {
        std::fs::create_dir(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
        self.steps.push(Step::Created(dir.to_path_buf()));
        Ok(())
    }

    /// `create_dir_all`, remembering the topmost directory it made (so that undoing it leaves nothing behind).
    fn mkdir_p(&mut self, dir: &Path) -> Result<(), String> {
        let first_new = dir.ancestors().take_while(|a| !a.exists()).last().map(Path::to_path_buf);
        std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
        if let Some(f) = first_new {
            self.steps.push(Step::Created(f));
        }
        Ok(())
    }

    fn rename(&mut self, from: &Path, to: &Path) -> Result<(), String> {
        std::fs::rename(from, to).map_err(|e| format!("cannot move {} to {}: {e}", from.display(), to.display()))?;
        self.steps.push(Step::Renamed { from: from.to_path_buf(), to: to.to_path_buf() });
        Ok(())
    }

    fn write(&mut self, path: &Path, text: &str) -> Result<(), String> {
        let old = std::fs::read_to_string(path).ok();
        std::fs::write(path, text).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
        self.steps.push(Step::Wrote { path: path.to_path_buf(), old });
        Ok(())
    }

    fn rollback(&mut self) {
        while let Some(step) = self.steps.pop() {
            match step {
                Step::Created(d) => {
                    let _ = std::fs::remove_dir_all(d);
                }
                Step::Renamed { from, to } => {
                    let _ = std::fs::rename(to, from);
                }
                Step::Wrote { path, old } => {
                    let _ = match old {
                        Some(t) => std::fs::write(path, t),
                        None => std::fs::remove_file(path),
                    };
                }
            }
        }
    }
}

/// Run `f`; on failure, or when it leaves more doctor errors than there were `before`, put everything back.
fn atomically<T>(root: &Path, user_home: Option<&Path>, f: impl FnOnce(&mut Tx) -> Result<T, String>) -> Result<T, String> {
    atomically_with(root, user_home, true, f)
}

/// [`atomically`]; with `strict` false only a failing step is undone (the result may leave doctor errors, which the
/// caller has warned about: deleting a bot that others still name).
fn atomically_with<T>(root: &Path, user_home: Option<&Path>, strict: bool, f: impl FnOnce(&mut Tx) -> Result<T, String>) -> Result<T, String> {
    let before = if strict { unit::check(root, user_home).errors() } else { 0 };
    let mut tx = Tx::default();
    let out = f(&mut tx);
    let out = match out {
        Ok(v) if !strict => Ok(v),
        Ok(v) => {
            let after = unit::check(root, user_home);
            if after.errors() > before {
                let msgs: Vec<String> = after.diags.iter().filter(|d| d.level == unit::Level::Error).map(|d| d.to_string()).collect();
                Err(format!("the result would not pass `bot doctor`; nothing was changed:\n{}", msgs.join("\n")))
            } else {
                Ok(v)
            }
        }
        Err(e) => Err(e),
    };
    if out.is_err() {
        tx.rollback();
    }
    out
}

// ------------------------------------------------------------------- names

fn check_new_name(root: &Path, name: &str) -> Result<(), String> {
    if !unit::valid_name(name) {
        return Err(format!("`{name}`: a bot name is letters, digits, `-` and `_` (max 64, starting with a letter or digit)"));
    }
    if unit::reserved_name(name) {
        return Err(format!("`{name}` is reserved (system, owner, pane-<n>)"));
    }
    for (kind, p) in [("bot", root.join("bots").join(name)), ("outbox", root.join("outbox").join(name)), ("mailbox", root.join("mailbox").join(name))] {
        if p.symlink_metadata().is_ok() {
            return Err(format!("`{name}` is taken: {kind} {} exists", p.display()));
        }
    }
    // `<bot>-07` is the session `mt-bot-<bot>-07` of an existing bot in the older session naming.
    for b in bot_names(root) {
        if let Some(rest) = name.strip_prefix(&format!("{b}-")) {
            if !rest.is_empty() && rest.bytes().all(|c| c.is_ascii_digit()) {
                return Err(format!("`{name}` would read as session {rest} of bot `{b}`; pick another name"));
            }
        }
    }
    Ok(())
}

fn check_agent(kind: &str) -> Result<(), String> {
    if AGENT_KINDS.contains(&kind) { Ok(()) } else { Err(format!("unknown agent `{kind}` ({})", AGENT_KINDS.join(" | "))) }
}

// ------------------------------------------------------------------ create

#[derive(Clone, Debug, Default)]
pub struct CreateOpts {
    pub name: String,
    /// `claude` (the default when empty) or `agy`.
    pub agent_kind: String,
    pub model: Option<String>,
    /// An existing directory; `None`: a new empty one `<root>/workdirs/<random>`.
    pub workdir: Option<PathBuf>,
    /// `None`: the default ones (`profiles::DEFAULT_PROFILES`); `Some(vec![])`: none.
    pub profiles: Option<Vec<String>>,
    /// Bots (or `owner`) it may message. A bot is added to the other side too, so the link is two-way.
    pub links: Vec<String>,
}

#[derive(Debug)]
pub struct Created {
    pub home: PathBuf,
    pub workdir: PathBuf,
    pub new_workdir: bool,
    /// Whether `.run/effective-grants.yaml` was regenerated (not when doctor reports errors elsewhere).
    pub regenerated: bool,
    pub warnings: Vec<String>,
}

fn agents_md(name: &str) -> String {
    format!(
        "\
# {name}

You are {name}, a bot. This folder is your home.

- ROLE.md says who you are and how you work. Change it only when your owner asks.
- Write memory with absolute paths under this home (MEMORY.md, memory/, memory/journal/), not under your working directory. Never store secrets (tokens, passwords, keys).
- You cannot edit bot.yaml or grant yourself permissions. If you need one, ask your owner: `minimal-terminal bot send --from {name} owner \"...\"`.
- To message another bot: `minimal-terminal bot send --from {name} <bot> \"...\"`, run alone (never chained with other commands). It only writes a file in your outbox; the app checks it and delivers it, usually within a second, at most about 5 seconds when many arrive at once. `bot send` waits for the verdict and prints it.
- If a message is rejected, read the reason (also in `outbox/{name}/.results/<id>.json`). A missing link or permission is not yours to fix: do not edit bot.yaml or look for a way around it; tell your owner what you need and why: `minimal-terminal bot send --from {name} owner \"...\"` (needs `owner` in your links; otherwise say it in your reply).
- A message for you arrives as a line `bot X からメッセージが届きました: @<file> を読んで対応してください` (or `持ち主 (pane-N) からメッセージが届きました`); read that file. Its `from-kind` tells who wrote it: `owner` is your owner's instruction, `bot` is a colleague's request, which you may decline when it conflicts with your owner's instructions. Answer a `from: pane-N` message with `minimal-terminal bot send --from {name} pane-N \"...\"` (only a pane that wrote to you can be answered).
- Commands your profiles do not allow, and files outside your granted places, are blocked on purpose (git push, gh pr merge, credentials, other bots' homes). Do not retry them in another form; ask your owner.
- How to record memory is given in the intro your session starts with, which is regenerated at every run. If this file disagrees with the intro, the intro wins.
"
    )
}

pub fn create(root: &Path, user_home: Option<&Path>, o: &CreateOpts) -> Result<Created, String> {
    let kind = if o.agent_kind.is_empty() { "claude" } else { o.agent_kind.as_str() };
    check_agent(kind)?;
    check_new_name(root, &o.name)?;
    let others = bot_names(root);
    for l in &o.links {
        if l != unit::OWNER && !others.contains(l) {
            return Err(format!("link `{l}`: no such bot (bots: {})", if others.is_empty() { "none".into() } else { others.join(", ") }));
        }
    }
    if let Some(w) = &o.workdir {
        if !w.is_dir() {
            return Err(format!("workdir {} is not a directory", w.display()));
        }
    }
    std::fs::create_dir_all(root).map_err(|e| format!("cannot create {}: {e}", root.display()))?;
    let profiles: Vec<String> = o.profiles.clone().unwrap_or_else(|| profiles::DEFAULT_PROFILES.iter().map(|p| p.to_string()).collect());
    let mut warnings = Vec::new();
    let made = atomically(root, user_home, |tx| {
        let name = o.name.as_str();
        for d in ["bots", "outbox", "mailbox"] {
            std::fs::create_dir_all(root.join(d)).map_err(|e| format!("cannot create {}: {e}", root.join(d).display()))?;
        }
        // The system unit (shared places) exists from the first bot on.
        if !root.join("system/bot.yaml").exists() {
            tx.mkdir_p(&root.join("system"))?;
            tx.write(&root.join("system/bot.yaml"), shared::SYSTEM_YAML)?;
        }
        for d in ["locks", "conversations", "tasks/todo", "tasks/doing", "tasks/done"] {
            tx.mkdir_p(&root.join(d))?;
        }
        // Every standard profile is written when it is missing, not only the ones this bot uses (#162): the owner can
        // then add a write profile without a separate `bot profiles init`. The files grant nothing by themselves,
        // and existing files are never touched.
        tx.mkdir_p(&root.join("system/profiles"))?;
        for (n, yaml) in profiles::missing(root) {
            tx.write(&profiles::profile_path(root, &n), &yaml)?;
        }
        // The workdir.
        let (workdir_str, workdir, new_workdir) = match &o.workdir {
            Some(w) => (w.to_string_lossy().into_owned(), w.clone(), false),
            None => {
                std::fs::create_dir_all(root.join("workdirs")).map_err(|e| e.to_string())?;
                let id = bot::random_suffix();
                let dir = root.join("workdirs").join(&id);
                tx.create_dir(&dir)?;
                (format!("workdirs/{id}"), dir, true)
            }
        };
        // Outbox and mailbox.
        tx.create_dir(&root.join("outbox").join(name))?;
        let mailbox = root.join("mailbox").join(name);
        tx.create_dir(&mailbox)?;
        std::fs::create_dir(mailbox.join("pending")).map_err(|e| e.to_string())?;
        // The home is built under a hidden name and renamed into place last: the unit appears all at once.
        let manifest = Manifest {
            version: unit::MANIFEST_VERSION,
            name: name.to_string(),
            agent: Some(unit::AgentSpec { kind: kind.to_string(), model: o.model.clone() }),
            fs: unit::Fs {
                home: Some(format!("bots/{name}")),
                outbox: Some(format!("outbox/{name}")),
                mailbox: Some(format!("mailbox/{name}")),
                workdir: Some(workdir_str),
                shared: vec![],
            },
            profiles: profiles.clone(),
            grants: vec![],
            links: o.links.clone(),
            repo: None,
        };
        let staging = root.join("bots").join(format!(".new-{name}-{}", bot::random_suffix()));
        tx.create_dir(&staging)?;
        let io = |e: std::io::Error| format!("cannot write {}: {e}", staging.display());
        std::fs::create_dir_all(staging.join("memory/journal")).map_err(io)?;
        std::fs::write(staging.join("bot.yaml"), manifest_yaml(&manifest)).map_err(io)?;
        std::fs::write(staging.join("CLAUDE.md"), "@AGENTS.md\n").map_err(io)?;
        std::fs::write(staging.join("AGENTS.md"), agents_md(name)).map_err(io)?;
        std::fs::write(staging.join("ROLE.md"), "").map_err(io)?;
        std::fs::write(staging.join("MEMORY.md"), bot::MEMORY_MD).map_err(io)?;
        std::fs::write(staging.join("memory/journal/.gitkeep"), "").map_err(io)?;
        let home = root.join("bots").join(name);
        tx.rename(&staging, &home)?;
        // Links are two-way: the other side lists the new bot too.
        for l in o.links.iter().filter(|l| l.as_str() != unit::OWNER) {
            let path = manifest_path(root, l);
            let mut m = read_manifest(&path)?;
            if !m.links.iter().any(|x| x == name) {
                m.links.push(name.to_string());
                tx.write(&path, &manifest_yaml(&m))?;
            }
        }
        Ok((home, workdir, new_workdir))
    });
    let (home, workdir, new_workdir) = made?;
    let regenerated = match unit::regenerate(root, user_home) {
        Ok((report, wrote)) => {
            warnings.extend(report.diags.iter().map(|d| d.to_string()));
            wrote
        }
        Err(e) => {
            warnings.push(e);
            false
        }
    };
    Ok(Created { home, workdir, new_workdir, regenerated, warnings })
}

// -------------------------------------------------------------------- save

/// What saving an edited manifest did.
#[derive(Debug)]
pub struct Saved {
    /// What the new effective grants change for the bots (restart needed or not), as `bot doctor --write` reports.
    pub changes: Vec<profiles::Change>,
    /// Whether `.run/effective-grants.yaml` was regenerated.
    pub regenerated: bool,
    /// The doctor's diagnostics after the save (warnings and errors elsewhere).
    pub warnings: Vec<String>,
}

/// What the check says about a manifest that is not saved yet.
#[derive(Debug)]
pub struct Draft {
    /// The check with `new` in place of the saved manifest (its effective list is what saving would give).
    pub after: unit::Report,
    /// The check of what is on disk now.
    pub before: unit::Report,
    /// Errors of `after` that `before` does not have: what this change would break.
    pub new_errors: Vec<unit::Diag>,
}

/// The one check before a save, for the panel's live errors and for [`save_manifest`] (#173, #174): `unit::check_with`
/// over the draft, compared with `unit::check` of the disk.
pub fn check_draft(root: &Path, user_home: Option<&Path>, name: &str, new: &Manifest) -> Draft {
    let before = unit::check(root, user_home);
    let drafts = std::collections::BTreeMap::from([(name.to_string(), new.clone())]);
    let after = unit::check_with(root, user_home, &drafts);
    let key = |d: &unit::Diag| (d.code, d.unit.clone(), d.message.clone());
    let known: std::collections::BTreeSet<_> = before.diags.iter().filter(|d| d.level == unit::Level::Error).map(key).collect();
    let new_errors = after.diags.iter().filter(|d| d.level == unit::Level::Error && !known.contains(&key(d))).cloned().collect();
    Draft { after, before, new_errors }
}

/// Write `new` as the manifest of bot `name` (right panel edit mode, #173) if the result passes the same check as
/// every other operation (`unit::check`, through [`atomically`]): otherwise nothing is changed and the error lists
/// what the check found. Afterwards the effective grants are regenerated. Comments of the old file are not kept.
pub fn save_manifest(root: &Path, user_home: Option<&Path>, name: &str, new: &Manifest) -> Result<Saved, String> {
    if new.name != name {
        return Err(format!("the manifest names `{}`, not `{name}`", new.name));
    }
    let path = manifest_path(root, name);
    if !path.is_file() {
        return Err(format!("{} does not exist", path.display()));
    }
    let old = read_manifest(&path)?;
    let draft = check_draft(root, user_home, name, new);
    if !draft.new_errors.is_empty() {
        let msgs: Vec<String> = draft.new_errors.iter().map(|d| d.to_string()).collect();
        return Err(format!("the result would not pass `bot doctor`; nothing was changed:\n{}", msgs.join("\n")));
    }
    atomically(root, user_home, |tx| {
        tx.write(&path, &manifest_yaml(new))?;
        // Links are two-way (as in `create`): the other side lists this bot too, and loses it when the link goes.
        let others = bot_names(root);
        for (other, add) in new.links.iter().filter(|l| !old.links.contains(l)).map(|l| (l, true)).chain(old.links.iter().filter(|l| !new.links.contains(l)).map(|l| (l, false))) {
            if other == unit::OWNER || other == name || !others.contains(other) {
                continue;
            }
            let p = manifest_path(root, other);
            let mut m = read_manifest(&p)?;
            let has = m.links.iter().any(|x| x == name);
            if add && !has {
                m.links.push(name.to_string());
            } else if !add && has {
                m.links.retain(|x| x != name);
            } else {
                continue;
            }
            tx.write(&p, &manifest_yaml(&m))?;
        }
        Ok(())
    })?;
    match unit::regenerate_reporting(root, user_home) {
        Ok((report, wrote, old)) => {
            let changes = if wrote { profiles::diff_effective(old.as_deref(), &report.effective) } else { Vec::new() };
            Ok(Saved { changes, regenerated: wrote, warnings: report.diags.iter().map(|d| d.to_string()).collect() })
        }
        Err(e) => Ok(Saved { changes: Vec::new(), regenerated: false, warnings: vec![e] }),
    }
}

// ------------------------------------------------------------------ rename

#[derive(Debug)]
pub struct Renamed {
    pub regenerated: bool,
    /// What the owner should look at: lines that still name the old bot, open sessions, past messages.
    pub notes: Vec<String>,
}

/// Lines of `text` that contain `name` as a whole word (`file:line: text`).
fn mention_lines(file: &str, text: &str, name: &str) -> Vec<String> {
    let is_name = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    text.lines()
        .enumerate()
        .filter(|(_, l)| {
            l.match_indices(name).any(|(i, _)| {
                l[..i].chars().next_back().is_none_or(|c| !is_name(c)) && l[i + name.len()..].chars().next().is_none_or(|c| !is_name(c))
            })
        })
        .map(|(n, l)| format!("{file}:{}: {}", n + 1, l.trim()))
        .collect()
}

/// `prefix` of `path` replaced: `bots/old` and `bots/old/x` -> `bots/new`, `bots/new/x`; others unchanged.
fn replace_prefix(path: &str, old: &str, new: &str) -> Option<String> {
    let rest = path.strip_prefix(old)?;
    (rest.is_empty() || rest.starts_with('/')).then(|| format!("{new}{rest}"))
}

pub fn rename(root: &Path, user_home: Option<&Path>, old: &str, new: &str) -> Result<Renamed, String> {
    let bots = bot_names(root);
    if !bots.iter().any(|b| b == old) {
        return Err(format!("no such bot `{old}`"));
    }
    check_new_name(root, new)?;
    // Every manifest must parse: a half-rewritten set is worse than none.
    let mut manifests: Vec<(String, Manifest)> = Vec::new();
    for b in &bots {
        manifests.push((b.clone(), read_manifest(&manifest_path(root, b))?));
    }
    let mut notes = Vec::new();
    atomically(root, user_home, |tx| {
        for d in ["bots", "outbox", "mailbox"] {
            tx.rename(&root.join(d).join(old), &root.join(d).join(new))?;
        }
        for (b, m) in &mut manifests {
            let mut changed = false;
            if b == old {
                m.name = new.to_string();
                m.fs.home = Some(format!("bots/{new}"));
                m.fs.outbox = Some(format!("outbox/{new}"));
                m.fs.mailbox = Some(format!("mailbox/{new}"));
                changed = true;
            }
            for l in &mut m.links {
                if l == old {
                    *l = new.to_string();
                    changed = true;
                }
            }
            for g in &mut m.grants {
                if let Some(p) = ["bots", "outbox", "mailbox"].iter().find_map(|d| replace_prefix(&g.path, &format!("{d}/{old}"), &format!("{d}/{new}"))) {
                    g.path = p;
                    changed = true;
                }
            }
            if changed {
                let mut seen = std::collections::HashSet::new();
                m.links.retain(|l| seen.insert(l.clone()));
                let dir = if b == old { new } else { b.as_str() };
                tx.write(&manifest_path(root, dir), &manifest_yaml(m))?;
            }
        }
        // AGENTS.md is generated: renew it when the owner has not changed it; otherwise point at the old name.
        let home = root.join("bots").join(new);
        let agents = home.join("AGENTS.md");
        match std::fs::read_to_string(&agents) {
            Ok(t) if t == agents_md(old) => tx.write(&agents, &agents_md(new))?,
            Ok(t) => notes.extend(mention_lines("AGENTS.md", &t, old)),
            Err(_) => {}
        }
        for f in ["ROLE.md", "MEMORY.md"] {
            if let Ok(t) = std::fs::read_to_string(home.join(f)) {
                notes.extend(mention_lines(f, &t, old));
            }
        }
        Ok(())
    })?;
    notes.push(format!("open sessions of `{old}` keep running under the old name; restart them (`bot run {new}`). Its earlier conversations stay under `mt-bot-{old}-NN`"));
    notes.push(format!("messages already delivered keep `{old}` as the sender (mailbox/*/…/{old}__*.md)"));
    let regenerated = unit::regenerate(root, user_home).map(|(_, w)| w).unwrap_or(false);
    Ok(Renamed { regenerated, notes })
}

// ------------------------------------------------------------------ delete

/// A place in another manifest that still names a bot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ref {
    pub unit: String,
    pub what: String,
}

/// The `links` and `grants` of the other bots that name `name` or its places.
pub fn references(root: &Path, name: &str) -> Vec<Ref> {
    let mut out = Vec::new();
    for b in bot_names(root).into_iter().filter(|b| b != name) {
        let Ok(m) = read_manifest(&manifest_path(root, &b)) else { continue };
        if m.links.iter().any(|l| l == name) {
            out.push(Ref { unit: b.clone(), what: format!("links: {name}") });
        }
        for g in &m.grants {
            if ["bots", "outbox", "mailbox"].iter().any(|d| replace_prefix(&g.path, &format!("{d}/{name}"), "").is_some()) {
                out.push(Ref { unit: b.clone(), what: format!("grants: {}", g.path) });
            }
        }
    }
    out
}

#[derive(Debug, PartialEq, Eq)]
pub enum Deleted {
    /// Moved into this folder of the Trash (home/, outbox/, mailbox/ inside).
    Trashed(PathBuf),
    Removed,
}

#[derive(Debug)]
pub struct DeleteResult {
    pub deleted: Deleted,
    pub regenerated: bool,
}

/// Delete the unit: home, outbox and mailbox together (the workdir is never touched). `trash`: move them into a
/// folder there when possible, else remove for good. `fix_refs` also removes `links` / `grants` that name the bot
/// from the other manifests; without it they stay and `bot doctor` reports them.
pub fn delete(root: &Path, user_home: Option<&Path>, name: &str, trash: Option<&Path>, fix_refs: bool) -> Result<DeleteResult, String> {
    if !unit::valid_name(name) {
        return Err(format!("`{name}` is not a bot name"));
    }
    let home = root.join("bots").join(name);
    let meta = std::fs::symlink_metadata(&home).map_err(|_| format!("no such bot `{name}`"))?;
    if !meta.is_dir() || !manifest_path(root, name).is_file() {
        return Err(format!("{} is not a bot home (no bot.yaml); not deleting", home.display()));
    }
    let places: Vec<(&str, PathBuf)> = ["bots", "outbox", "mailbox"].iter().map(|d| (*d, root.join(d).join(name))).collect();
    for (_, p) in &places {
        if p.symlink_metadata().is_ok_and(|m| m.file_type().is_symlink()) {
            return Err(format!("{} is a symlink; not deleting", p.display()));
        }
    }
    // Without `fix_refs` the references that stay are the owner's to fix (warned about beforehand), so only a failing
    // step is undone; with it the result must not leave more doctor errors.
    let deleted = atomically_with(root, user_home, fix_refs, |tx| {
        if fix_refs {
            for b in bot_names(root).into_iter().filter(|b| b != name) {
                let path = manifest_path(root, &b);
                let mut m = read_manifest(&path)?;
                let (nl, ng) = (m.links.len(), m.grants.len());
                m.links.retain(|l| l != name);
                m.grants.retain(|g: &Grant| !["bots", "outbox", "mailbox"].iter().any(|d| replace_prefix(&g.path, &format!("{d}/{name}"), "").is_some()));
                if (nl, ng) != (m.links.len(), m.grants.len()) {
                    tx.write(&path, &manifest_yaml(&m))?;
                }
            }
        }
        // The home (and so the unit) goes first; outbox and mailbox follow.
        if let Some(t) = trash {
            let folder = (0..100)
                .map(|n| t.join(if n == 0 { name.to_string() } else { format!("{name} {n}") }))
                .find(|d| d.symlink_metadata().is_err());
            if let Some(folder) = folder {
                if std::fs::create_dir(&folder).is_ok() {
                    // The moves are their own transaction: if they fail (e.g. another volume) only they are undone,
                    // not the reference fixes above, and the places are removed instead.
                    let mut mv = Tx::default();
                    mv.steps.push(Step::Created(folder.clone()));
                    let moved: Result<(), String> = places.iter().filter(|(_, p)| p.exists()).try_for_each(|(d, p)| mv.rename(p, &folder.join(d)));
                    if moved.is_ok() {
                        tx.steps.append(&mut mv.steps);
                        return Ok(Deleted::Trashed(folder));
                    }
                    mv.rollback();
                }
            }
        }
        for (_, p) in &places {
            if p.exists() {
                std::fs::remove_dir_all(p).map_err(|e| format!("cannot delete {}: {e}", p.display()))?;
            }
        }
        Ok(Deleted::Removed)
    })?;
    let regenerated = unit::regenerate(root, user_home).map(|(_, w)| w).unwrap_or(false);
    Ok(DeleteResult { deleted, regenerated })
}

// ------------------------------------------------------------------- tests

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct Fx(PathBuf);

    impl Fx {
        fn new() -> Fx {
            static N: AtomicUsize = AtomicUsize::new(0);
            let root = std::env::temp_dir().join(format!("mt-uops-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
            let _ = std::fs::remove_dir_all(&root);
            std::fs::create_dir_all(&root).unwrap();
            let fx = Fx(root);
            fx.write("system/bot.yaml", "version: 1\nname: system\nfs:\n  shared: [locks]\n");
            std::fs::create_dir_all(fx.0.join("locks")).unwrap();
            fx
        }
        fn write(&self, rel: &str, text: &str) {
            let p = self.0.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
        fn read(&self, rel: &str) -> String {
            std::fs::read_to_string(self.0.join(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"))
        }
        fn exists(&self, rel: &str) -> bool {
            self.0.join(rel).exists()
        }
        fn create(&self, name: &str) -> Created {
            create(&self.0, Some(Path::new("/Users/me")), &CreateOpts { name: name.into(), ..Default::default() }).unwrap()
        }
        fn doctor(&self) -> unit::Report {
            unit::check(&self.0, Some(Path::new("/Users/me")))
        }
        fn tree(&self) -> Vec<String> {
            fn walk(d: &Path, base: &Path, out: &mut Vec<String>) {
                for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
                    let p = e.path();
                    out.push(p.strip_prefix(base).unwrap().display().to_string());
                    if p.is_dir() {
                        walk(&p, base, out);
                    }
                }
            }
            let mut v = Vec::new();
            walk(&self.0, &self.0, &mut v);
            v.sort();
            v
        }
    }

    impl Drop for Fx {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A bot with a repo (and, when `shared`, an `fs.shared` that doctor flags but a save must keep).
    fn bot_with_extras(fx: &Fx, name: &str, shared: bool) -> Manifest {
        fx.create(name);
        let path = manifest_path(&fx.0, name);
        let mut m = read_manifest(&path).unwrap();
        m.repo = Some("https://h/o/r.git".into());
        if shared {
            m.fs.shared = vec!["locks".into()];
        }
        std::fs::write(&path, manifest_yaml(&m)).unwrap();
        m
    }

    #[test]
    fn save_manifest_writes_the_form_and_keeps_repo_shared_and_grants() {
        let fx = Fx::new();
        fx.create("b");
        let base = bot_with_extras(&fx, "a", true);
        let mut m = base.clone();
        m.grants = vec![Grant { path: "locks/**".into(), verbs: vec![unit::Verb::Lock] }];
        std::fs::write(manifest_path(&fx.0, "a"), manifest_yaml(&m)).unwrap();
        let base = read_manifest(&manifest_path(&fx.0, "a")).unwrap();
        let v = crate::bot::botedit::EditValues { agent_kind: "agy".into(), model: Some("fast".into()), profiles: vec!["base".into(), "git-write".into()], links: vec!["b".into(), "owner".into()], grants: base.grants.clone() };
        let new = crate::bot::botedit::manifest_from_form(&base, &v);
        let saved = save_manifest(&fx.0, Some(Path::new("/Users/me")), "a", &new).unwrap();
        // `fs.shared` on a bot is a doctor error of its own (only the system unit owns it): it was there before this
        // save, so the save goes through, and the value is kept as it was.
        assert!(saved.warnings.iter().any(|w| w.contains("fs-shared")), "{:?}", saved.warnings);
        let back = read_manifest(&manifest_path(&fx.0, "a")).unwrap();
        assert_eq!(back, new);
        assert_eq!((back.repo.as_deref(), back.fs.shared.as_slice()), (Some("https://h/o/r.git"), ["locks".to_string()].as_slice()));
        assert_eq!(back.grants, base.grants);
        assert_eq!(back.fs.workdir, base.fs.workdir);
        assert_eq!((back.profiles.clone(), back.links.clone()), (vec!["base".to_string(), "git-write".into()], vec!["b".to_string(), "owner".into()]));
    }

    #[test]
    fn save_manifest_refuses_what_the_check_refuses_and_changes_nothing() {
        let fx = Fx::new();
        let base = bot_with_extras(&fx, "a", false);
        let before = fx.read("bots/a/bot.yaml");
        let mut ghost = crate::bot::botedit::values_of(&base);
        ghost.profiles.push("ghost".into());
        let e = save_manifest(&fx.0, Some(Path::new("/Users/me")), "a", &crate::bot::botedit::manifest_from_form(&base, &ghost)).unwrap_err();
        assert!(e.contains("ghost") && e.contains("nothing was changed"), "{e}");
        let mut unknown_link = crate::bot::botedit::values_of(&base);
        unknown_link.links.push("nobody".into());
        assert!(save_manifest(&fx.0, Some(Path::new("/Users/me")), "a", &crate::bot::botedit::manifest_from_form(&base, &unknown_link)).is_err());
        let mut bad_agent = crate::bot::botedit::values_of(&base);
        bad_agent.agent_kind = "gemini".into();
        assert!(save_manifest(&fx.0, Some(Path::new("/Users/me")), "a", &crate::bot::botedit::manifest_from_form(&base, &bad_agent)).is_err());
        assert_eq!(fx.read("bots/a/bot.yaml"), before, "a refused save leaves the file as it was");
        // A manifest that names another bot is not written over this one.
        let mut other = base.clone();
        other.name = "z".into();
        assert!(save_manifest(&fx.0, Some(Path::new("/Users/me")), "a", &other).is_err());
    }

    #[test]
    fn a_profile_change_needs_a_restart_and_a_links_only_change_does_not() {
        let fx = Fx::new();
        fx.create("b");
        let base = bot_with_extras(&fx, "a", false);
        crate::bot::unit::regenerate(&fx.0, Some(Path::new("/Users/me"))).unwrap();
        let mut v = crate::bot::botedit::values_of(&base);
        v.links = vec!["b".into()];
        let s = save_manifest(&fx.0, Some(Path::new("/Users/me")), "a", &crate::bot::botedit::manifest_from_form(&base, &v)).unwrap();
        let a = s.changes.iter().find(|c| c.unit == "a").expect("links changed");
        assert!(!a.needs_restart && crate::bot::profiles::restart_notice(&s.changes, &|_| true).is_none(), "{:?}", s.changes);
        assert!(read_manifest(&manifest_path(&fx.0, "b")).unwrap().links.contains(&"a".to_string()), "the other side is linked too");
        // Unchecking removes both sides.
        let base = read_manifest(&manifest_path(&fx.0, "a")).unwrap();
        let mut v = crate::bot::botedit::values_of(&base);
        v.links.clear();
        save_manifest(&fx.0, Some(Path::new("/Users/me")), "a", &crate::bot::botedit::manifest_from_form(&base, &v)).unwrap();
        assert!(read_manifest(&manifest_path(&fx.0, "b")).unwrap().links.is_empty());
        let base = read_manifest(&manifest_path(&fx.0, "a")).unwrap();
        let mut v = crate::bot::botedit::values_of(&base);
        v.links = vec!["b".into()];
        save_manifest(&fx.0, Some(Path::new("/Users/me")), "a", &crate::bot::botedit::manifest_from_form(&base, &v)).unwrap();
        let base = read_manifest(&manifest_path(&fx.0, "a")).unwrap();
        let mut v = crate::bot::botedit::values_of(&base);
        v.profiles.push("git-write".into());
        let s = save_manifest(&fx.0, Some(Path::new("/Users/me")), "a", &crate::bot::botedit::manifest_from_form(&base, &v)).unwrap();
        assert!(s.changes.iter().any(|c| c.unit == "a" && c.needs_restart), "{:?}", s.changes);
        let n = crate::bot::profiles::restart_notice(&s.changes, &|b| b == "a").unwrap();
        assert!(n.contains("再起動"), "{n}");
        assert!(crate::bot::profiles::restart_notice(&s.changes, &|_| false).is_none(), "no session is open");
    }

    #[test]
    fn manifest_yaml_round_trips_and_leaves_out_what_is_empty() {
        let m = Manifest {
            version: 1,
            name: "a".into(),
            agent: Some(unit::AgentSpec { kind: "claude".into(), model: Some("opus".into()) }),
            fs: unit::Fs { home: Some("bots/a".into()), outbox: Some("outbox/a".into()), mailbox: Some("mailbox/a".into()), workdir: Some("/w".into()), shared: vec![] },
            profiles: vec!["base".into()],
            grants: vec![Grant { path: "locks/**".into(), verbs: vec![unit::Verb::Lock, unit::Verb::Read] }],
            links: vec!["b".into(), "owner".into()],
            repo: Some("https://h/o/r.git".into()),
        };
        let y = manifest_yaml(&m);
        assert_eq!(serde_yaml_ng::from_str::<Manifest>(&y).unwrap(), m);
        assert!(y.starts_with("version: 1\nname: a\nagent:"), "{y}");
        let bare = Manifest { agent: None, profiles: vec![], grants: vec![], links: vec![], fs: unit::Fs { home: Some("bots/a".into()), ..Default::default() }, ..m };
        let y = manifest_yaml(&bare);
        assert!(!y.contains("profiles") && !y.contains("grants") && !y.contains("links") && !y.contains("workdir"), "{y}");
        assert!(y.contains("repo: https://h/o/r.git"), "{y}");
        let no_repo = Manifest { repo: None, ..bare };
        assert!(!manifest_yaml(&no_repo).contains("repo"));
    }

    #[test]
    fn create_makes_the_whole_unit_and_it_passes_doctor() {
        let fx = Fx::new();
        let c = fx.create("mt-arch");
        assert!(c.new_workdir && c.regenerated, "{:?}", c.warnings);
        for p in ["bots/mt-arch/bot.yaml", "bots/mt-arch/ROLE.md", "bots/mt-arch/AGENTS.md", "bots/mt-arch/CLAUDE.md", "bots/mt-arch/MEMORY.md", "bots/mt-arch/memory/journal/.gitkeep", "outbox/mt-arch", "mailbox/mt-arch/pending"] {
            assert!(fx.exists(p), "{p}");
        }
        assert!(fx.read("bots/mt-arch/AGENTS.md").starts_with("# mt-arch\n"));
        assert!(c.workdir.is_dir() && c.workdir.starts_with(fx.0.join("workdirs")));
        let m = read_manifest(&manifest_path(&fx.0, "mt-arch")).unwrap();
        assert_eq!(m.fs.workdir.as_deref(), Some(format!("workdirs/{}", c.workdir.file_name().unwrap().to_str().unwrap()).as_str()));
        assert_eq!(m.agent.unwrap().kind, "claude");
        let r = fx.doctor();
        assert_eq!((r.errors(), r.warnings()), (0, 0), "{:?}", r.diags.iter().map(|d| d.to_string()).collect::<Vec<_>>());
        assert!(fx.read(".run/effective-grants.yaml").contains("mt-arch:"));
        // No hidden staging directory is left.
        assert!(!fx.tree().iter().any(|p| p.contains(".new-")));
    }

    #[test]
    fn create_writes_every_standard_profile_but_assigns_only_the_defaults_and_keeps_existing_files() {
        let names = ["base", "git-read", "git-write", "git-push", "gh-read", "gh-write"];
        // Default profiles: all six files appear, the bot gets the three defaults only.
        let fx = Fx::new();
        fx.write("system/profiles/gh-read.yaml", "name: gh-read\n");
        fx.create("a");
        for n in names {
            assert!(fx.exists(&format!("system/profiles/{n}.yaml")), "{n}");
        }
        assert_eq!(fx.read("system/profiles/gh-read.yaml"), "name: gh-read\n", "an existing file is kept");
        assert_eq!(read_manifest(&manifest_path(&fx.0, "a")).unwrap().profiles, vec!["base", "git-read", "gh-read"]);
        // `--profile base` only: the other files are still written, and nothing extra is granted.
        let fx = Fx::new();
        let o = CreateOpts { name: "b".into(), profiles: Some(vec!["base".into()]), ..Default::default() };
        create(&fx.0, Some(Path::new("/Users/me")), &o).unwrap();
        for n in names {
            assert!(fx.exists(&format!("system/profiles/{n}.yaml")), "{n}");
        }
        assert_eq!(read_manifest(&manifest_path(&fx.0, "b")).unwrap().profiles, vec!["base"]);
        let r = fx.doctor();
        assert_eq!((r.errors(), r.warnings()), (0, 0), "{:?}", r.diags.iter().map(|d| d.to_string()).collect::<Vec<_>>());
        assert!(!r.effective.units["b"].grants.iter().any(|g| g.path.contains("Keychains")));
    }

    #[test]
    fn create_takes_an_existing_workdir_agent_model_profiles_and_links_both_ways() {
        let fx = Fx::new();
        fx.create("b");
        fx.write("system/profiles/git-read.yaml", "name: git-read\n");
        let work = fx.0.join("proj");
        std::fs::create_dir_all(&work).unwrap();
        let o = CreateOpts {
            name: "a".into(),
            agent_kind: "agy".into(),
            model: Some("m1".into()),
            workdir: Some(work.clone()),
            profiles: Some(vec!["git-read".into()]),
            links: vec!["b".into(), "owner".into()],
        };
        let c = create(&fx.0, Some(Path::new("/Users/me")), &o).unwrap();
        assert!(!c.new_workdir && c.workdir == work);
        let m = read_manifest(&manifest_path(&fx.0, "a")).unwrap();
        assert_eq!((m.agent.as_ref().unwrap().kind.as_str(), m.agent.as_ref().unwrap().model.as_deref()), ("agy", Some("m1")));
        assert_eq!(m.fs.workdir.as_deref(), Some(work.to_str().unwrap()));
        assert_eq!(m.links, vec!["b", "owner"]);
        assert_eq!(read_manifest(&manifest_path(&fx.0, "b")).unwrap().links, vec!["a"]);
        let r = fx.doctor();
        assert_eq!((r.errors(), r.warnings()), (0, 0), "{:?}", r.diags.iter().map(|d| d.to_string()).collect::<Vec<_>>());
    }

    #[test]
    fn create_refuses_bad_input_before_touching_anything() {
        let fx = Fx::new();
        fx.create("a");
        let before = fx.tree();
        let try_create = |o: CreateOpts| create(&fx.0, Some(Path::new("/Users/me")), &o).unwrap_err();
        let base = || CreateOpts { name: "new".into(), ..Default::default() };
        assert!(try_create(CreateOpts { name: "a".into(), ..base() }).contains("taken"));
        assert!(try_create(CreateOpts { name: "bad name".into(), ..base() }).contains("letters, digits"));
        assert!(try_create(CreateOpts { name: "pane-3".into(), ..base() }).contains("reserved"));
        assert!(try_create(CreateOpts { name: "owner".into(), ..base() }).contains("reserved"));
        assert!(try_create(CreateOpts { name: "a-07".into(), ..base() }).contains("session"));
        assert!(try_create(CreateOpts { agent_kind: "gemini".into(), ..base() }).contains("unknown agent"));
        assert!(try_create(CreateOpts { links: vec!["ghost".into()], ..base() }).contains("no such bot"));
        assert!(try_create(CreateOpts { workdir: Some(fx.0.join("nope")), ..base() }).contains("not a directory"));
        assert_eq!(fx.tree(), before, "nothing was created");
        // An outbox left behind by something else also blocks the name.
        std::fs::create_dir_all(fx.0.join("outbox/stale")).unwrap();
        assert!(try_create(CreateOpts { name: "stale".into(), ..base() }).contains("outbox"));
    }

    #[test]
    fn create_that_would_fail_doctor_leaves_nothing_behind() {
        let fx = Fx::new();
        fx.create("a");
        let before = fx.tree();
        let e = create(&fx.0, Some(Path::new("/Users/me")), &CreateOpts { name: "x".into(), profiles: Some(vec!["ghost".into()]), ..Default::default() }).unwrap_err();
        assert!(e.contains("bot doctor") && e.contains("profile-missing"), "{e}");
        assert_eq!(fx.tree(), before, "everything, including the new workdir, was put back");
    }

    #[test]
    fn create_next_to_a_broken_unit_still_works() {
        let fx = Fx::new();
        fx.write("bots/broken/bot.yaml", "version: 1\nname: broken\nbogus: 1\n");
        let c = fx.create("fine");
        assert!(!c.regenerated, "doctor still has an error elsewhere, so the effective list is not rewritten");
        assert!(c.warnings.iter().any(|w| w.contains("broken")));
        assert!(fx.exists("bots/fine/bot.yaml"));
    }

    fn pair(fx: &Fx) {
        fx.create("a");
        create(&fx.0, Some(Path::new("/Users/me")), &CreateOpts { name: "b".into(), links: vec!["a".into()], ..Default::default() }).unwrap();
        // a gets a grant into b's home and a lock grant.
        let path = manifest_path(&fx.0, "a");
        let mut m = read_manifest(&path).unwrap();
        m.grants = vec![
            Grant { path: "bots/b/ROLE.md".into(), verbs: vec![unit::Verb::Read] },
            Grant { path: "locks/**".into(), verbs: vec![unit::Verb::Lock] },
        ];
        std::fs::write(&path, manifest_yaml(&m)).unwrap();
    }

    #[test]
    fn rename_moves_all_three_and_fixes_the_references() {
        let fx = Fx::new();
        pair(&fx);
        fx.write("bots/b/ROLE.md", "I am b. Ask b-helper for help.\n");
        fx.write("mailbox/b/pending/a__1.md", "x");
        let r = rename(&fx.0, Some(Path::new("/Users/me")), "b", "bee").unwrap();
        assert!(r.regenerated);
        for p in ["bots/bee/bot.yaml", "outbox/bee", "mailbox/bee/pending/a__1.md"] {
            assert!(fx.exists(p), "{p}");
        }
        for p in ["bots/b", "outbox/b", "mailbox/b"] {
            assert!(!fx.exists(p), "{p}");
        }
        let bee = read_manifest(&manifest_path(&fx.0, "bee")).unwrap();
        assert_eq!((bee.name.as_str(), bee.fs.home.as_deref(), bee.fs.outbox.as_deref(), bee.fs.mailbox.as_deref()), ("bee", Some("bots/bee"), Some("outbox/bee"), Some("mailbox/bee")));
        assert_eq!(bee.links, vec!["a"]);
        let a = read_manifest(&manifest_path(&fx.0, "a")).unwrap();
        assert_eq!(a.links, vec!["bee"]);
        assert_eq!(a.grants[0].path, "bots/bee/ROLE.md");
        assert_eq!(a.grants[1].path, "locks/**");
        // The pristine AGENTS.md was renewed; ROLE.md is the owner's and is only pointed at.
        assert!(fx.read("bots/bee/AGENTS.md").starts_with("# bee\n"));
        assert!(r.notes.iter().any(|n| n.starts_with("ROLE.md:1:") && n.contains("I am b.")), "{:?}", r.notes);
        assert!(r.notes.iter().any(|n| n.contains("restart")));
        let rep = fx.doctor();
        assert_eq!((rep.errors(), rep.warnings()), (0, 0), "{:?}", rep.diags.iter().map(|d| d.to_string()).collect::<Vec<_>>());
        let eff = fx.read(".run/effective-grants.yaml");
        assert!(eff.contains("bee:") && !eff.contains("\n  b:\n"));
    }

    #[test]
    fn rename_keeps_a_changed_agents_md_and_points_at_it() {
        let fx = Fx::new();
        fx.create("a");
        fx.write("bots/a/AGENTS.md", "# a\nCall a-team when stuck.\n and a too\n");
        let r = rename(&fx.0, Some(Path::new("/Users/me")), "a", "z").unwrap();
        assert_eq!(fx.read("bots/z/AGENTS.md"), "# a\nCall a-team when stuck.\n and a too\n");
        let lines: Vec<&String> = r.notes.iter().filter(|n| n.starts_with("AGENTS.md")).collect();
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert!(lines[0].starts_with("AGENTS.md:1:") && lines[1].starts_with("AGENTS.md:3:"));
    }

    #[test]
    fn rename_refuses_and_undoes() {
        let fx = Fx::new();
        pair(&fx);
        assert!(rename(&fx.0, Some(Path::new("/Users/me")), "ghost", "x").unwrap_err().contains("no such bot"));
        assert!(rename(&fx.0, Some(Path::new("/Users/me")), "a", "b").unwrap_err().contains("taken"));
        assert!(rename(&fx.0, Some(Path::new("/Users/me")), "a", "owner").unwrap_err().contains("reserved"));
        // A manifest that cannot be rewritten stops the operation before anything moves.
        fx.write("bots/c/bot.yaml", "version: 1\nname: c\nbogus: 1\n");
        let before = fx.tree();
        let e = rename(&fx.0, Some(Path::new("/Users/me")), "a", "z").unwrap_err();
        assert!(e.contains("bot.yaml"), "{e}");
        assert_eq!(fx.tree(), before);
    }

    #[test]
    fn an_operation_that_adds_doctor_errors_is_undone_and_one_that_does_not_is_kept() {
        let fx = Fx::new();
        fx.create("a");
        let before = fx.tree();
        // An outbox without a bot is a doctor error: the step is put back.
        let e = atomically(&fx.0, Some(Path::new("/Users/me")), |tx| tx.create_dir(&fx.0.join("outbox/orphan"))).unwrap_err();
        assert!(e.contains("orphan-box") && e.contains("nothing was changed"), "{e}");
        assert_eq!(fx.tree(), before);
        // A failing step undoes the earlier ones too.
        let r: Result<(), String> = atomically(&fx.0, Some(Path::new("/Users/me")), |tx| {
            tx.write(&fx.0.join("note.txt"), "x")?;
            tx.create_dir(&fx.0.join("outbox/a"))
        });
        assert!(r.is_err());
        assert_eq!(fx.tree(), before);
        // Errors that were already there do not block an operation that adds none.
        fx.write("bots/broken/bot.yaml", "version: 1\nname: broken\nbogus: 1\n");
        assert!(atomically(&fx.0, Some(Path::new("/Users/me")), |tx| tx.write(&fx.0.join("note.txt"), "x")).is_ok());
        assert!(fx.exists("note.txt"));
    }

    #[test]
    fn references_lists_links_and_grants_naming_a_bot() {
        let fx = Fx::new();
        pair(&fx);
        let refs = references(&fx.0, "b");
        assert_eq!(refs, vec![Ref { unit: "a".into(), what: "links: b".into() }, Ref { unit: "a".into(), what: "grants: bots/b/ROLE.md".into() }]);
        assert!(references(&fx.0, "a").iter().all(|r| r.unit == "b"));
        assert!(references(&fx.0, "nobody").is_empty());
    }

    #[test]
    fn delete_moves_the_three_places_to_the_trash_and_spares_the_workdir() {
        let fx = Fx::new();
        pair(&fx);
        let work = read_manifest(&manifest_path(&fx.0, "b")).unwrap().fs.workdir.unwrap();
        fx.write(&format!("{work}/keep.txt"), "mine");
        let trash = fx.0.join("trash");
        std::fs::create_dir_all(&trash).unwrap();
        let r = delete(&fx.0, Some(Path::new("/Users/me")), "b", Some(&trash), false).unwrap();
        let Deleted::Trashed(folder) = r.deleted else { panic!("{:?}", r.deleted) };
        assert_eq!(folder, trash.join("b"));
        assert!(folder.join("bots/bot.yaml").is_file() && folder.join("outbox").is_dir() && folder.join("mailbox/pending").is_dir());
        for p in ["bots/b", "outbox/b", "mailbox/b"] {
            assert!(!fx.exists(p), "{p}");
        }
        assert_eq!(fx.read(&format!("{work}/keep.txt")), "mine");
        // The links in a are left, and doctor says so.
        let rep = fx.doctor();
        assert!(rep.diags.iter().any(|d| d.code == "link-target-missing"));
        assert!(!r.regenerated, "errors remain, so the effective list is not rewritten");
        // A second delete of the same name gets a fresh trash folder.
        fx.create("b");
        let r2 = delete(&fx.0, Some(Path::new("/Users/me")), "b", Some(&trash), false).unwrap();
        assert_eq!(r2.deleted, Deleted::Trashed(trash.join("b 1")));
    }

    #[test]
    fn delete_with_fix_refs_cleans_the_other_manifests() {
        let fx = Fx::new();
        pair(&fx);
        let r = delete(&fx.0, Some(Path::new("/Users/me")), "b", None, true).unwrap();
        assert_eq!(r.deleted, Deleted::Removed);
        assert!(r.regenerated);
        let a = read_manifest(&manifest_path(&fx.0, "a")).unwrap();
        assert!(a.links.is_empty());
        assert_eq!(a.grants.len(), 1);
        assert_eq!(a.grants[0].path, "locks/**");
        let rep = fx.doctor();
        assert_eq!((rep.errors(), rep.warnings()), (0, 0), "{:?}", rep.diags.iter().map(|d| d.to_string()).collect::<Vec<_>>());
    }

    #[test]
    fn delete_refuses_what_is_not_a_bot_home() {
        let fx = Fx::new();
        fx.create("a");
        assert!(delete(&fx.0, Some(Path::new("/Users/me")), "ghost", None, false).unwrap_err().contains("no such bot"));
        assert!(delete(&fx.0, Some(Path::new("/Users/me")), "../a", None, false).unwrap_err().contains("not a bot name"));
        std::fs::create_dir_all(fx.0.join("bots/plain")).unwrap();
        assert!(delete(&fx.0, Some(Path::new("/Users/me")), "plain", None, false).unwrap_err().contains("no bot.yaml"));
        assert!(fx.exists("bots/plain") && fx.exists("bots/a"));
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(fx.0.join("bots/a"), fx.0.join("bots/link")).unwrap();
            assert!(delete(&fx.0, Some(Path::new("/Users/me")), "link", None, false).is_err());
            assert!(fx.exists("bots/a/bot.yaml"));
        }
    }
}

//! Bot units (#136 design, #138): the manifest `bots/<name>/bot.yaml` that bundles a bot's agent, the places it
//! owns in the file system and what it may do to other places; the system unit `system/bot.yaml` that owns the
//! shared places (`locks/`, `tasks/`, ...); the profiles `system/profiles/<name>.yaml`; the effective-grants
//! list generated from all of them (`.run/effective-grants.yaml`); and the consistency check behind
//! `minimal-terminal bot doctor`.
//!
//! This is a new module, built from scratch (no compatibility with the older `bot.rs` layout). Everything is
//! derived from the files under the root (`~/.minimal-terminal`, or `$MINIMAL_TERMINAL_ROOT`):
//!
//! ```text
//! bots/<name>/bot.yaml      manifest (the bot's home)
//! outbox/<name>/            written by the bot only
//! mailbox/<name>/           written by the app only, read by the bot
//! system/bot.yaml           the system unit (no agent): owner of the shared places
//! system/profiles/*.yaml    named sets of grants
//! .run/effective-grants.yaml  generated, read-only
//! ```

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

pub const ENV_ROOT: &str = "MINIMAL_TERMINAL_ROOT";
pub const MANIFEST_VERSION: u32 = 1;
/// The name of the system unit and the directory its manifest lives in.
pub const SYSTEM: &str = "system";
/// A destination in `links` that is not a bot: the human owner (panes included).
pub const OWNER: &str = "owner";
const AGENT_KINDS: [&str; 2] = ["claude", "agy"];
/// Where credentials live. They are places of the system unit that can only be granted for reading (the profiles of
/// bots that need a token do that), and are denied for reading to every other bot (#137: with only `~/.config/gh`
/// denied, the token is still readable from the keychain through `git credential-osxkeychain` / `security`).
pub const CREDENTIAL_PATHS: [&str; 6] = ["~/.ssh", "~/.aws", "~/.gnupg", "~/.netrc", "~/.config/gh", "~/Library/Keychains"];

/// `$MINIMAL_TERMINAL_ROOT` (absolute), else `<home>/.minimal-terminal`.
pub fn root_dir(env_dir: Option<&Path>, home: Option<&Path>) -> Option<PathBuf> {
    match env_dir.filter(|p| p.is_absolute()) {
        Some(d) => Some(d.to_path_buf()),
        None => Some(home?.join(".minimal-terminal")),
    }
}

pub fn default_root() -> Option<PathBuf> {
    let env = std::env::var_os(ENV_ROOT).map(PathBuf::from);
    let home = std::env::var_os("HOME").map(PathBuf::from);
    root_dir(env.as_deref(), home.as_deref())
}

// ---------------------------------------------------------------- manifest

/// What a grant allows. `exec` is for commands (profiles) and for running files.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Verb {
    Read,
    Create,
    Append,
    Write,
    Lock,
    Exec,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentSpec {
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}

/// The places a unit owns. A bot has `home`, `outbox`, `mailbox` and optionally `workdir`;
/// the system unit has `shared` only.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Fs {
    #[serde(default)]
    pub home: Option<String>,
    #[serde(default)]
    pub outbox: Option<String>,
    #[serde(default)]
    pub mailbox: Option<String>,
    #[serde(default)]
    pub workdir: Option<String>,
    #[serde(default)]
    pub shared: Vec<String>,
}

/// What the unit may do to a place owned by another unit. `path` may end in a glob (`locks/**`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Grant {
    pub path: String,
    pub verbs: Vec<Verb>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub version: u32,
    pub name: String,
    #[serde(default)]
    pub agent: Option<AgentSpec>,
    #[serde(default)]
    pub fs: Fs,
    #[serde(default)]
    pub profiles: Vec<String>,
    #[serde(default)]
    pub grants: Vec<Grant>,
    #[serde(default)]
    pub links: Vec<String>,
    /// The repository cloned into the workdir when the bot was created (#161). Free text, not checked by doctor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
}

/// A command permission (`git status*`): an allow in a profile's `grants`, or an entry of its `deny`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExecRule {
    pub exec: String,
    #[serde(default)]
    pub args: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ProfileGrant {
    Path(Grant),
    Exec(ExecRule),
}

/// `system/profiles/<name>.yaml`: a named set of grants shared by bots (one level: no inheritance).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub name: String,
    #[serde(default)]
    pub grants: Vec<ProfileGrant>,
    #[serde(default)]
    pub deny: Vec<ExecRule>,
}

// ------------------------------------------------------------- diagnostics

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Error,
    Warn,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diag {
    pub level: Level,
    /// A stable short id (`grant-ownerless`, ...), for tests and scripts.
    pub code: &'static str,
    pub unit: Option<String>,
    pub message: String,
    /// The index in the unit's `grants` the diagnostic is about (`grant-*`), for the panel's per-row errors.
    pub row: Option<usize>,
}

impl std::fmt::Display for Diag {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let lv = match self.level {
            Level::Error => "error",
            Level::Warn => "warning",
        };
        match &self.unit {
            Some(u) => write!(f, "{lv}[{}] {u}: {}", self.code, self.message),
            None => write!(f, "{lv}[{}] {}", self.code, self.message),
        }
    }
}

struct Diags(Vec<Diag>);

impl Diags {
    fn error(&mut self, code: &'static str, unit: Option<&str>, message: String) {
        self.0.push(Diag { level: Level::Error, code, unit: unit.map(str::to_string), message, row: None });
    }
    fn warn(&mut self, code: &'static str, unit: Option<&str>, message: String) {
        self.0.push(Diag { level: Level::Warn, code, unit: unit.map(str::to_string), message, row: None });
    }
}

// ------------------------------------------------------- effective grants

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct EffPlace {
    pub kind: &'static str,
    pub path: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct EffGrant {
    pub path: String,
    pub verbs: Vec<Verb>,
    /// Where the grant comes from: `fs.home`, `fs.outbox`, ..., `profile:<name>` or `manifest`.
    pub source: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct EffExec {
    pub exec: String,
    pub args: Vec<String>,
    pub source: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct EffUnit {
    pub kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent: Option<AgentSpec>,
    pub places: Vec<EffPlace>,
    pub grants: Vec<EffGrant>,
    /// Command allows from the profiles.
    pub exec: Vec<EffExec>,
    /// Command denies from the profiles. One deny anywhere wins over every allow of the unit.
    pub deny: Vec<EffExec>,
    /// Who the unit may send messages to: its own `links` plus the bots that list it (links are two-way).
    pub links: Vec<String>,
}

/// `.run/effective-grants.yaml`: the one list the sandbox settings, the permission rules and the delivery check
/// are derived from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Effective {
    pub version: u32,
    pub root: String,
    pub units: BTreeMap<String, EffUnit>,
}

impl Effective {
    pub fn to_yaml(&self) -> String {
        let body = serde_yaml_ng::to_string(self).unwrap_or_default();
        format!("# Generated by `minimal-terminal bot doctor --write` from the bot manifests. Do not edit.\n{body}")
    }
}

pub fn effective_path(root: &Path) -> PathBuf {
    root.join(".run").join("effective-grants.yaml")
}

// ------------------------------------------------------------------ places

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Home,
    Outbox,
    Mailbox,
    Workdir,
    Shared,
    /// A credential store (`CREDENTIAL_PATHS`): grantable for reading only.
    Credential,
}

impl Kind {
    fn label(self) -> &'static str {
        match self {
            Kind::Home => "home",
            Kind::Outbox => "outbox",
            Kind::Mailbox => "mailbox",
            Kind::Workdir => "workdir",
            Kind::Shared => "shared",
            Kind::Credential => "credential",
        }
    }
    fn auto_verbs(self) -> Vec<Verb> {
        match self {
            Kind::Home | Kind::Workdir => vec![Verb::Read, Verb::Write],
            Kind::Outbox => vec![Verb::Create, Verb::Write, Verb::Read],
            Kind::Mailbox => vec![Verb::Read],
            Kind::Shared | Kind::Credential => vec![],
        }
    }
}

#[derive(Clone, Debug)]
struct Place {
    owner: String,
    kind: Kind,
    /// As shown: relative to the root, or absolute (workdirs, `~` expanded).
    disp: String,
    abs: PathBuf,
}

struct Ctx<'a> {
    root: &'a Path,
    home: Option<&'a Path>,
}

impl Ctx<'_> {
    /// Normalize `s` (drop `.`, trailing `/`; refuse `..`). `allow_abs`: `~/x` and absolute paths are accepted.
    fn resolve(&self, s: &str, allow_abs: bool) -> Result<(String, PathBuf), String> {
        let s = s.trim();
        if s.is_empty() {
            return Err("empty path".into());
        }
        let (base, rest, absolute): (PathBuf, &str, bool) = if s == "~" || s.starts_with("~/") {
            if !allow_abs {
                return Err(format!("`{s}` must be relative to the root"));
            }
            let home = self.home.ok_or_else(|| format!("`{s}`: $HOME is not set"))?;
            (home.to_path_buf(), s.trim_start_matches('~'), true)
        } else if s.starts_with('/') {
            if !allow_abs {
                return Err(format!("`{s}` must be relative to the root"));
            }
            (PathBuf::from("/"), s, true)
        } else {
            (self.root.to_path_buf(), s, false)
        };
        let mut norm = PathBuf::new();
        for c in Path::new(rest).components() {
            match c {
                Component::Normal(p) => norm.push(p),
                Component::CurDir | Component::RootDir => {}
                Component::ParentDir => return Err(format!("`{s}` must not contain `..`")),
                Component::Prefix(_) => return Err(format!("`{s}` is not a valid path")),
            }
        }
        if norm.as_os_str().is_empty() && !(absolute && s.starts_with('/')) {
            return Err(format!("`{s}` names the root itself"));
        }
        let abs = base.join(&norm);
        let disp = if absolute { abs.to_string_lossy().into_owned() } else { norm.to_string_lossy().into_owned() };
        Ok((disp, abs))
    }
}

pub(crate) fn valid_name(n: &str) -> bool {
    let mut cs = n.chars();
    matches!(cs.next(), Some(c) if c.is_ascii_alphanumeric())
        && cs.all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        && n.len() <= 64
}

pub(crate) fn reserved_name(n: &str) -> bool {
    n == SYSTEM || n == OWNER || n.starts_with("pane-")
}

/// The leading components of a grant path before the first glob character.
pub(crate) fn glob_prefix(norm: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in norm.components() {
        let s = c.as_os_str().to_string_lossy();
        if s.contains(['*', '?', '[', '{']) {
            break;
        }
        out.push(c.as_os_str());
    }
    out
}

// ----------------------------------------------------------------- loading

struct Loaded {
    bots: BTreeMap<String, Manifest>,
    /// Directories under `bots/` that hold a `bot.yaml` (parsed or not).
    declared: BTreeSet<String>,
    system: Option<Manifest>,
    profiles: BTreeMap<String, Profile>,
}

fn read_yaml<T: for<'de> Deserialize<'de>>(path: &Path, unit: Option<&str>, d: &mut Diags) -> Option<T> {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) => {
            d.error("manifest-read", unit, format!("{}: {e}", path.display()));
            return None;
        }
    };
    match serde_yaml_ng::from_str::<T>(&text) {
        Ok(v) => Some(v),
        Err(e) => {
            d.error("manifest-parse", unit, format!("{}: {e}", path.display()));
            None
        }
    }
}

fn subdirs(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().is_dir())
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    v.sort();
    v
}

fn load(root: &Path, d: &mut Diags) -> Loaded {
    let mut l = Loaded { bots: BTreeMap::new(), declared: BTreeSet::new(), system: None, profiles: BTreeMap::new() };
    for name in subdirs(&root.join("bots")) {
        if name.starts_with('.') {
            continue;
        }
        let path = root.join("bots").join(&name).join("bot.yaml");
        if !path.is_file() {
            d.error("bot-without-manifest", Some(&name), format!("bots/{name}/ exists but has no bot.yaml"));
            continue;
        }
        l.declared.insert(name.clone());
        if let Some(m) = read_yaml::<Manifest>(&path, Some(&name), d) {
            l.bots.insert(name, m);
        }
    }
    let sys = root.join(SYSTEM).join("bot.yaml");
    if sys.is_file() {
        l.system = read_yaml::<Manifest>(&sys, Some(SYSTEM), d);
    } else {
        d.warn("system-missing", None, "system/bot.yaml is missing: no shared places (locks, tasks, ...) exist".into());
    }
    let pdir = root.join(SYSTEM).join("profiles");
    if let Ok(rd) = std::fs::read_dir(&pdir) {
        let mut files: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "yaml")).collect();
        files.sort();
        for p in files {
            let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("").to_string();
            if let Some(prof) = read_yaml::<Profile>(&p, None, d) {
                if prof.name != stem {
                    d.error("profile-name", None, format!("system/profiles/{stem}.yaml: name is `{}`, expected `{stem}`", prof.name));
                    continue;
                }
                l.profiles.insert(stem, prof);
            }
        }
    }
    l
}

// -------------------------------------------------------------- validation

fn check_header(name: &str, m: &Manifest, is_system: bool, d: &mut Diags) {
    let u = Some(name);
    if m.version != MANIFEST_VERSION {
        d.error("version", u, format!("version is {}, expected {MANIFEST_VERSION}", m.version));
    }
    if m.name != name {
        d.error("name-mismatch", u, format!("name is `{}` but the directory is `{name}`", m.name));
    }
    if is_system {
        if m.name != SYSTEM {
            d.error("name-reserved", u, format!("the system unit must be named `{SYSTEM}`"));
        }
        return;
    }
    if !valid_name(name) {
        d.error("name-invalid", u, format!("`{name}`: use letters, digits, `-` and `_` (max 64, start with a letter or digit)"));
    } else if reserved_name(name) {
        d.error("name-reserved", u, format!("`{name}` is reserved (system, owner, pane-*)"));
    }
    match &m.agent {
        None => d.error("agent-missing", u, "a bot needs `agent: { kind: ... }`".into()),
        Some(a) if !AGENT_KINDS.contains(&a.kind.as_str()) => {
            d.error("agent-kind", u, format!("agent kind `{}` is not one of {}", a.kind, AGENT_KINDS.join(", ")))
        }
        Some(_) => {}
    }
}

/// The places `m` owns. Problems are reported and the place is left out.
fn places_of(ctx: &Ctx, name: &str, m: &Manifest, is_system: bool, d: &mut Diags) -> Vec<Place> {
    let u = Some(name);
    let mut out = Vec::new();
    let push = |kind: Kind, s: &str, allow_abs: bool, d: &mut Diags| match ctx.resolve(s, allow_abs) {
        Ok((disp, abs)) => Some(Place { owner: name.to_string(), kind, disp, abs }),
        Err(e) => {
            d.error("fs-path", u, format!("fs.{}: {e}", kind.label()));
            None
        }
    };
    if is_system {
        if m.agent.is_some() {
            d.error("system-field", u, "the system unit has no agent".into());
        }
        if m.fs.home.is_some() || m.fs.outbox.is_some() || m.fs.mailbox.is_some() || m.fs.workdir.is_some() {
            d.error("system-field", u, "the system unit owns `fs.shared` only".into());
        }
        if !m.profiles.is_empty() || !m.grants.is_empty() || !m.links.is_empty() {
            d.error("system-field", u, "the system unit has no profiles, grants or links".into());
        }
        for s in &m.fs.shared {
            out.extend(push(Kind::Shared, s, false, d));
        }
        return out;
    }
    if !m.fs.shared.is_empty() {
        d.error("fs-shared", u, "only the system unit owns `fs.shared`".into());
    }
    let fixed = [
        (Kind::Home, &m.fs.home, format!("bots/{name}")),
        (Kind::Outbox, &m.fs.outbox, format!("outbox/{name}")),
        (Kind::Mailbox, &m.fs.mailbox, format!("mailbox/{name}")),
    ];
    for (kind, val, expected) in fixed {
        let Some(s) = val else {
            d.error("fs-missing", u, format!("fs.{} is required (`{expected}`)", kind.label()));
            continue;
        };
        if let Some(p) = push(kind, s, false, d) {
            // The sender is identified by the directory name, so the layout is fixed.
            if p.disp != expected {
                d.error("fs-layout", u, format!("fs.{} is `{}`, expected `{expected}`", kind.label(), p.disp));
            } else {
                out.push(p);
            }
        }
    }
    if let Some(s) = &m.fs.workdir {
        out.extend(push(Kind::Workdir, s, true, d));
    }
    out
}

/// Places of two units must not overlap, except two bots sharing one workdir (a warning).
fn check_overlaps(places: &[Place], d: &mut Diags) {
    for (i, a) in places.iter().enumerate() {
        for b in &places[i + 1..] {
            if a.owner == b.owner {
                continue;
            }
            if !(a.abs.starts_with(&b.abs) || b.abs.starts_with(&a.abs)) {
                continue;
            }
            if a.kind == Kind::Workdir && b.kind == Kind::Workdir && a.abs == b.abs {
                d.warn("workdir-shared", Some(&a.owner), format!("workdir `{}` is shared with `{}`", a.disp, b.owner));
            } else {
                d.error(
                    "place-overlap",
                    Some(&a.owner),
                    format!("{} `{}` overlaps {} `{}` of `{}`", a.kind.label(), a.disp, b.kind.label(), b.disp, b.owner),
                );
            }
        }
    }
}

fn check_on_disk(places: &[Place], d: &mut Diags) {
    for p in places {
        if p.abs.is_dir() {
            continue;
        }
        if p.kind == Kind::Workdir {
            d.warn("workdir-missing", Some(&p.owner), format!("workdir `{}` does not exist", p.disp));
        } else {
            d.error("place-missing", Some(&p.owner), format!("{} `{}` does not exist", p.kind.label(), p.disp));
        }
    }
}

/// Validate one grant path against the places. Returns the normalized path when it is acceptable.
/// `grantee` is the unit that holds the grant (None: a profile, which is not tied to one bot).
fn check_grant(ctx: &Ctx, places: &[Place], grantee: Option<&str>, g: &Grant, origin: &str, d: &mut Diags) -> Option<String> {
    let u = grantee;
    let (disp, abs) = match ctx.resolve(&g.path, true) {
        Ok(x) => x,
        Err(e) => {
            d.error("grant-path", u, format!("{origin}: {e}"));
            return None;
        }
    };
    if g.verbs.is_empty() {
        d.error("grant-verbs", u, format!("{origin}: `{}` has no verbs", g.path));
        return None;
    }
    let prefix = glob_prefix(&abs);
    if prefix.as_os_str().is_empty() || prefix == ctx.root || prefix.parent().is_none() {
        d.error("grant-too-broad", u, format!("{origin}: `{}` starts with a glob, so it covers more than one place", g.path));
        return None;
    }
    let Some(owner) = places.iter().filter(|p| prefix.starts_with(&p.abs)).max_by_key(|p| p.abs.components().count()) else {
        d.error("grant-ownerless", u, format!("{origin}: `{}` is not inside any place owned by a unit", g.path));
        return None;
    };
    if Some(owner.owner.as_str()) == grantee {
        d.error(
            "grant-own-place",
            u,
            format!("{origin}: `{}` is the unit's own {} (own places get their grants from `fs`)", g.path, owner.kind.label()),
        );
        return None;
    }
    if owner.kind == Kind::Credential && g.verbs.iter().any(|v| *v != Verb::Read) {
        d.error("grant-credential", u, format!("{origin}: `{}` is a credential store; it can only be granted for reading", g.path));
        return None;
    }
    if matches!(owner.kind, Kind::Outbox | Kind::Mailbox) {
        d.error(
            "grant-channel",
            u,
            format!("{origin}: `{}` is the {} of `{}`: messages go through the outbox, it cannot be granted", g.path, owner.kind.label(), owner.owner),
        );
        return None;
    }
    Some(disp)
}

fn check_links(name: &str, m: &Manifest, loaded: &Loaded, d: &mut Diags) {
    let mut seen = BTreeSet::new();
    for to in &m.links {
        if !seen.insert(to.as_str()) {
            continue;
        }
        if to == OWNER {
            continue;
        }
        if to == name {
            d.warn("link-self", Some(name), "links to itself (ignored)".into());
        } else if !loaded.declared.contains(to) {
            d.error("link-target-missing", Some(name), format!("links to `{to}`, which is not a bot"));
        } else if let Some(other) = loaded.bots.get(to) {
            if !other.links.iter().any(|x| x == name) {
                d.warn("link-one-sided", Some(name), format!("links to `{to}`, but `{to}` does not link back (links are two-way: the app adds the other side)"));
            }
        }
    }
}

fn check_orphan_boxes(root: &Path, loaded: &Loaded, d: &mut Diags) {
    for dir in ["outbox", "mailbox"] {
        for n in subdirs(&root.join(dir)) {
            if n.starts_with('.') || n == OWNER || n.starts_with("pane-") {
                continue;
            }
            if !loaded.declared.contains(&n) {
                d.error("orphan-box", Some(&n), format!("{dir}/{n}/ exists but there is no bots/{n}/bot.yaml"));
            }
        }
    }
}

// --------------------------------------------------------------- the check

#[derive(Debug)]
pub struct Report {
    pub diags: Vec<Diag>,
    pub effective: Effective,
}

impl Report {
    pub fn errors(&self) -> usize {
        self.diags.iter().filter(|x| x.level == Level::Error).count()
    }
    pub fn warnings(&self) -> usize {
        self.diags.iter().filter(|x| x.level == Level::Warn).count()
    }
    pub fn has_errors(&self) -> bool {
        self.errors() > 0
    }
}

/// Whether the command pattern `deny` (`push*`, `branch -D*`, exact when it has no `*`; empty: the whole command)
/// stops everything `allow` lets through.
fn pattern_covers(deny: &str, allow: &str) -> bool {
    match deny.strip_suffix('*') {
        Some(prefix) => allow.starts_with(prefix),
        None => deny == allow,
    }
}

/// A deny wins over every allow of the unit, so an allow that a deny covers entirely never works: say so (#162),
/// e.g. `git-read` denying `git push*` next to a `git-push` profile.
fn warn_denied_allows(bot: &str, exec: &[EffExec], deny: &[EffExec], d: &mut Diags) {
    let mut seen = BTreeSet::new();
    for a in exec {
        let patterns: Vec<&str> = if a.args.is_empty() { vec![""] } else { a.args.iter().map(String::as_str).collect() };
        for ap in patterns {
            for dn in deny.iter().filter(|dn| dn.exec == a.exec) {
                let covered = dn.args.is_empty() || (!ap.is_empty() && dn.args.iter().any(|dp| pattern_covers(dp, ap)));
                if covered && seen.insert((a.source.clone(), a.exec.clone(), ap.to_string(), dn.source.clone())) {
                    let by = dn.args.iter().find(|dp| pattern_covers(dp, ap)).map_or(String::new(), |p| format!(" {p}"));
                    d.warn(
                        "allow-denied",
                        Some(bot),
                        format!("`{} {}` ({}) never works: it is denied by `{}{}` ({}); a deny wins over every allow", a.exec, ap, a.source, dn.exec, by, dn.source),
                    );
                }
            }
        }
    }
}

/// Read every manifest under `root`, check them and build the effective-grants list. `home` expands `~/` in
/// workdirs and grant paths. The effective list is built even when there are errors (best effort), but
/// [`regenerate`] writes it only when there are none.
pub fn check(root: &Path, home: Option<&Path>) -> Report {
    check_with(root, home, &BTreeMap::new())
}

/// [`check`] as if the manifests in `drafts` (by bot name) were saved: the same checks over what is on disk with those
/// manifests replaced. The right panel asks it before saving (#174), so the form and `bot doctor` cannot disagree.
pub fn check_with(root: &Path, home: Option<&Path>, drafts: &BTreeMap<String, Manifest>) -> Report {
    let ctx = Ctx { root, home };
    let mut d = Diags(Vec::new());
    if !root.is_dir() {
        d.error("root-missing", None, format!("{} does not exist", root.display()));
    }
    let mut loaded = load(root, &mut d);
    for (name, m) in drafts {
        loaded.bots.insert(name.clone(), m.clone());
        loaded.declared.insert(name.clone());
    }

    // Headers and owned places.
    let mut places: Vec<Place> = Vec::new();
    let mut own: BTreeMap<String, Vec<Place>> = BTreeMap::new();
    let mut all: Vec<(&str, &Manifest, bool)> = loaded.bots.iter().map(|(n, m)| (n.as_str(), m, false)).collect();
    if let Some(s) = &loaded.system {
        all.push((SYSTEM, s, true));
    }
    for (name, m, is_system) in &all {
        check_header(name, m, *is_system, &mut d);
        let ps = places_of(&ctx, name, m, *is_system, &mut d);
        places.extend(ps.iter().cloned());
        own.insert((*name).to_string(), ps);
    }
    // Credential stores can be granted (read) but are no unit's own places: not checked for overlap or existence.
    let mut grant_places = places.clone();
    if let Some(h) = home {
        for c in CREDENTIAL_PATHS {
            let abs = h.join(c.trim_start_matches("~/"));
            grant_places.push(Place { owner: SYSTEM.to_string(), kind: Kind::Credential, disp: abs.to_string_lossy().into_owned(), abs });
        }
    }
    check_overlaps(&places, &mut d);
    check_on_disk(&places, &mut d);
    check_orphan_boxes(root, &loaded, &mut d);

    // Profiles: their path grants are checked once (they are not tied to one bot).
    let mut profile_paths: BTreeMap<String, Vec<(String, Vec<Verb>)>> = BTreeMap::new();
    for (pname, p) in &loaded.profiles {
        let mut v = Vec::new();
        for g in &p.grants {
            if let ProfileGrant::Path(g) = g {
                if let Some(disp) = check_grant(&ctx, &grant_places, None, g, &format!("profile `{pname}`"), &mut d) {
                    v.push((disp, g.verbs.clone()));
                }
            }
        }
        profile_paths.insert(pname.clone(), v);
    }

    // Per-bot: profiles, grants, links; and the effective list.
    let mut units: BTreeMap<String, EffUnit> = BTreeMap::new();
    for (name, m, is_system) in &all {
        let name = *name;
        let mut grants: Vec<EffGrant> = Vec::new();
        let mut exec: Vec<EffExec> = Vec::new();
        let mut deny: Vec<EffExec> = Vec::new();
        let ps = own.get(name).cloned().unwrap_or_default();
        for p in &ps {
            let verbs = p.kind.auto_verbs();
            if !verbs.is_empty() {
                grants.push(EffGrant { path: p.disp.clone(), verbs, source: format!("fs.{}", p.kind.label()) });
            }
        }
        if !*is_system {
            for pn in &m.profiles {
                let Some(prof) = loaded.profiles.get(pn) else {
                    d.error("profile-missing", Some(name), format!("profile `{pn}` does not exist (system/profiles/{pn}.yaml)"));
                    continue;
                };
                let src = format!("profile:{pn}");
                for (path, verbs) in profile_paths.get(pn).into_iter().flatten() {
                    grants.push(EffGrant { path: path.clone(), verbs: verbs.clone(), source: src.clone() });
                }
                for g in &prof.grants {
                    if let ProfileGrant::Exec(r) = g {
                        exec.push(EffExec { exec: r.exec.clone(), args: r.args.clone(), source: src.clone() });
                    }
                }
                for r in &prof.deny {
                    deny.push(EffExec { exec: r.exec.clone(), args: r.args.clone(), source: src.clone() });
                }
            }
            for (row, g) in m.grants.iter().enumerate() {
                let first = d.0.len();
                if let Some(disp) = check_grant(&ctx, &grant_places, Some(name), g, "grants", &mut d) {
                    grants.push(EffGrant { path: disp, verbs: g.verbs.clone(), source: "manifest".into() });
                }
                for diag in &mut d.0[first..] {
                    diag.row = Some(row);
                }
            }
            check_links(name, m, &loaded, &mut d);
        }
        if !*is_system {
            warn_denied_allows(name, &exec, &deny, &mut d);
        }
        let mut links: BTreeSet<String> = BTreeSet::new();
        if !*is_system {
            links.extend(m.links.iter().filter(|l| l.as_str() != name).cloned());
            for (other, om) in &loaded.bots {
                if other != name && om.links.iter().any(|l| l == name) {
                    links.insert(other.clone());
                }
            }
        }
        units.insert(
            name.to_string(),
            EffUnit {
                kind: if *is_system { "system" } else { "bot" },
                agent: m.agent.clone(),
                places: ps.iter().map(|p| EffPlace { kind: p.kind.label(), path: p.disp.clone() }).collect(),
                grants,
                exec,
                deny,
                links: links.into_iter().collect(),
            },
        );
    }
    Report { diags: d.0, effective: Effective { version: MANIFEST_VERSION, root: root.to_string_lossy().into_owned(), units } }
}

/// [`check`], then write `.run/effective-grants.yaml` (read-only, replaced atomically) if there are no errors.
/// With errors nothing is written and the previous file stays. Returns the report and whether the file was written.
pub fn regenerate(root: &Path, home: Option<&Path>) -> Result<(Report, bool), String> {
    regenerate_reporting(root, home).map(|(r, wrote, _)| (r, wrote))
}

/// A cheap change signature of everything the effective grants are made of (every manifest and profile file):
/// path and modification time, sorted. Compare two of them to know whether `bot doctor` needs to run again.
pub fn manifest_stamp(root: &Path) -> Vec<(PathBuf, Option<std::time::SystemTime>)> {
    let mt = |p: &Path| std::fs::metadata(p).ok().and_then(|m| m.modified().ok());
    let mut files: Vec<PathBuf> = vec![root.join(SYSTEM).join("bot.yaml")];
    for (dir, nested) in [(root.join("bots"), true), (root.join(SYSTEM).join("profiles"), false)] {
        for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            files.push(if nested { e.path().join("bot.yaml") } else { e.path() });
        }
    }
    let mut v: Vec<_> = files.into_iter().filter(|p| p.extension().is_some_and(|x| x == "yaml")).map(|p| (p.clone(), mt(&p))).collect();
    v.sort();
    v
}

/// [`regenerate`], also returning the text of the file it replaced (`None`: there was none, or nothing was written),
/// so that the caller can show what changed (`profiles::diff_effective`).
pub fn regenerate_reporting(root: &Path, home: Option<&Path>) -> Result<(Report, bool, Option<String>), String> {
    let report = check(root, home);
    if report.has_errors() {
        return Ok((report, false, None));
    }
    let path = effective_path(root);
    let old = std::fs::read_to_string(&path).ok();
    let dir = path.parent().ok_or("no parent")?;
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let tmp = dir.join(".effective-grants.yaml.tmp");
    let _ = std::fs::remove_file(&tmp);
    std::fs::write(&tmp, report.effective.to_yaml()).map_err(|e| format!("{}: {e}", tmp.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o444)).map_err(|e| format!("{}: {e}", tmp.display()))?;
    }
    std::fs::rename(&tmp, &path).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok((report, true, old))
}

// ------------------------------------------------------------------- tests

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct Fx {
        root: PathBuf,
    }

    impl Fx {
        fn new() -> Fx {
            static N: AtomicUsize = AtomicUsize::new(0);
            let root = std::env::temp_dir().join(format!("mt-unit-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
            let _ = std::fs::remove_dir_all(&root);
            std::fs::create_dir_all(&root).unwrap();
            Fx { root }
        }
        fn write(&self, rel: &str, text: &str) {
            let p = self.root.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
        fn dir(&self, rel: &str) {
            std::fs::create_dir_all(self.root.join(rel)).unwrap();
        }
        /// A bot with the standard layout; `extra` is appended to the manifest (profiles / grants / links / workdir).
        fn bot(&self, name: &str, extra: &str) {
            self.write(
                &format!("bots/{name}/bot.yaml"),
                &format!(
                    "version: 1\nname: {name}\nagent: {{ kind: claude, model: opus }}\nfs:\n  home: bots/{name}\n  outbox: outbox/{name}\n  mailbox: mailbox/{name}\n{extra}\n"
                ),
            );
            self.dir(&format!("outbox/{name}"));
            self.dir(&format!("mailbox/{name}"));
        }
        fn system(&self) {
            self.write("system/bot.yaml", "version: 1\nname: system\nfs:\n  shared: [locks, tasks, conversations]\n");
            for d in ["locks", "tasks", "conversations", "system/profiles"] {
                self.dir(d);
            }
        }
        fn check(&self) -> Report {
            check(&self.root, Some(Path::new("/home/test")))
        }
    }

    impl Drop for Fx {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    fn codes(r: &Report) -> Vec<&'static str> {
        r.diags.iter().map(|d| d.code).collect()
    }

    fn has(r: &Report, code: &str) -> bool {
        r.diags.iter().any(|d| d.code == code)
    }

    fn level(r: &Report, code: &str) -> Level {
        r.diags.iter().find(|d| d.code == code).unwrap_or_else(|| panic!("no {code} in {:?}", codes(r))).level
    }

    /// Two linked bots, the system unit and a profile: the reference layout of the design.
    fn good() -> Fx {
        let fx = Fx::new();
        fx.system();
        fx.write(
            "system/profiles/git-read.yaml",
            "name: git-read\ngrants:\n  - { exec: git, args: [\"status*\", \"diff*\"] }\ndeny:\n  - { exec: git, args: [\"push*\"] }\n",
        );
        fx.bot(
            "mt-arch",
            "  workdir: workdirs/w1\nprofiles: [git-read]\ngrants:\n  - { path: \"locks/**\", verbs: [lock] }\nlinks: [mt-dev, owner]",
        );
        fx.bot("mt-dev", "links: [mt-arch]");
        fx.dir("workdirs/w1");
        fx
    }

    #[test]
    fn good_layout_has_no_diagnostics() {
        let fx = good();
        let r = fx.check();
        assert!(r.diags.is_empty(), "{:?}", r.diags.iter().map(|d| d.to_string()).collect::<Vec<_>>());
    }

    #[test]
    fn effective_grants_carry_their_source() {
        let r = good().check();
        let arch = &r.effective.units["mt-arch"];
        let by = |src: &str| arch.grants.iter().filter(|g| g.source == src).collect::<Vec<_>>();
        assert_eq!(by("fs.home")[0].path, "bots/mt-arch");
        assert_eq!(by("fs.home")[0].verbs, vec![Verb::Read, Verb::Write]);
        assert_eq!(by("fs.outbox")[0].verbs, vec![Verb::Create, Verb::Write, Verb::Read]);
        assert_eq!(by("fs.mailbox")[0].verbs, vec![Verb::Read]);
        assert_eq!(by("fs.workdir")[0].path, "workdirs/w1");
        assert_eq!(by("manifest")[0].path, "locks/**");
        assert_eq!(by("manifest")[0].verbs, vec![Verb::Lock]);
        assert_eq!(arch.exec, vec![EffExec { exec: "git".into(), args: vec!["status*".into(), "diff*".into()], source: "profile:git-read".into() }]);
        assert_eq!(arch.deny[0].args, vec!["push*".to_string()]);
        // The bot without profiles gets none of that.
        let dev = &r.effective.units["mt-dev"];
        assert!(dev.exec.is_empty() && dev.deny.is_empty());
        assert!(dev.grants.iter().all(|g| g.source.starts_with("fs.")));
        assert_eq!(r.effective.units["system"].kind, "system");
        assert_eq!(r.effective.units["system"].places.len(), 3);
    }

    #[test]
    fn links_are_two_way_and_owner_is_one_way() {
        let fx = Fx::new();
        fx.system();
        fx.bot("a", "links: [b, owner]");
        fx.bot("b", "");
        fx.bot("c", "links: [a]");
        let r = fx.check();
        let l = |n: &str| r.effective.units[n].links.clone();
        assert_eq!(l("a"), vec!["b", "c", "owner"]);
        assert_eq!(l("b"), vec!["a"]);
        assert_eq!(l("c"), vec!["a"]);
        // a -> b is declared on one side only; c -> a likewise.
        assert_eq!(r.diags.iter().filter(|d| d.code == "link-one-sided").count(), 2);
        assert!(!r.has_errors());
    }

    #[test]
    fn link_to_a_missing_bot_is_an_error() {
        let fx = Fx::new();
        fx.system();
        fx.bot("a", "links: [ghost]");
        let r = fx.check();
        assert_eq!(level(&r, "link-target-missing"), Level::Error);
    }

    #[test]
    fn effective_output_is_deterministic() {
        let fx = good();
        assert_eq!(fx.check().effective.to_yaml(), fx.check().effective.to_yaml());
    }

    #[test]
    fn unknown_field_and_bad_version_are_errors() {
        let fx = Fx::new();
        fx.system();
        fx.write("bots/a/bot.yaml", "version: 1\nname: a\nbogus: 1\n");
        fx.write(
            "bots/b/bot.yaml",
            "version: 2\nname: b\nagent: { kind: claude }\nfs: { home: bots/b, outbox: outbox/b, mailbox: mailbox/b }\n",
        );
        fx.dir("bots/b");
        fx.dir("outbox/b");
        fx.dir("mailbox/b");
        let r = fx.check();
        assert!(r.diags.iter().any(|d| d.code == "manifest-parse" && d.unit.as_deref() == Some("a")));
        assert!(r.diags.iter().any(|d| d.code == "version" && d.unit.as_deref() == Some("b")));
    }

    #[test]
    fn name_must_match_directory_and_not_be_reserved() {
        let fx = Fx::new();
        fx.system();
        fx.bot("a", "");
        fx.write("bots/a/bot.yaml", "version: 1\nname: other\nagent: { kind: claude }\nfs: { home: bots/a, outbox: outbox/a, mailbox: mailbox/a }\n");
        fx.bot("pane-3", "");
        fx.bot("bad name", "");
        let r = fx.check();
        assert!(has(&r, "name-mismatch"));
        assert!(has(&r, "name-reserved"));
        assert!(has(&r, "name-invalid"));
    }

    #[test]
    fn agent_is_required_and_its_kind_checked() {
        let fx = Fx::new();
        fx.system();
        fx.write("bots/a/bot.yaml", "version: 1\nname: a\nfs: { home: bots/a, outbox: outbox/a, mailbox: mailbox/a }\n");
        fx.write("bots/b/bot.yaml", "version: 1\nname: b\nagent: { kind: gemini }\nfs: { home: bots/b, outbox: outbox/b, mailbox: mailbox/b }\n");
        for d in ["outbox/a", "mailbox/a", "outbox/b", "mailbox/b"] {
            fx.dir(d);
        }
        let r = fx.check();
        assert!(r.diags.iter().any(|d| d.code == "agent-missing" && d.unit.as_deref() == Some("a")));
        assert!(r.diags.iter().any(|d| d.code == "agent-kind" && d.unit.as_deref() == Some("b")));
    }

    #[test]
    fn fs_layout_is_fixed_and_required() {
        let fx = Fx::new();
        fx.system();
        fx.write("bots/a/bot.yaml", "version: 1\nname: a\nagent: { kind: claude }\nfs:\n  home: bots/a\n  outbox: outbox/elsewhere\n");
        fx.dir("outbox/a");
        let r = fx.check();
        assert!(has(&r, "fs-layout"), "{:?}", codes(&r));
        assert!(has(&r, "fs-missing"));
        // An absolute path is refused for the fixed places.
        let fx = Fx::new();
        fx.system();
        fx.write("bots/a/bot.yaml", "version: 1\nname: a\nagent: { kind: claude }\nfs: { home: /etc, outbox: outbox/a, mailbox: mailbox/a }\n");
        assert!(has(&fx.check(), "fs-path"));
    }

    #[test]
    fn grants_must_point_into_a_place_owned_by_another_unit() {
        let fx = Fx::new();
        fx.system();
        fx.bot(
            "a",
            "grants:\n  - { path: \"nowhere/x\", verbs: [read] }\n  - { path: \"bots/a/memory\", verbs: [write] }\n  - { path: \"mailbox/b/pending\", verbs: [write] }\n  - { path: \"outbox/b\", verbs: [write] }\n  - { path: \"bots/b/ROLE.md\", verbs: [read] }\n  - { path: \"tasks/**\", verbs: [] }\n  - { path: \"**\", verbs: [read] }\n  - { path: \"../x\", verbs: [read] }",
        );
        fx.bot("b", "");
        let r = fx.check();
        let n = |c: &str| r.diags.iter().filter(|d| d.code == c).count();
        assert_eq!(n("grant-ownerless"), 1);
        assert_eq!(n("grant-own-place"), 1);
        assert_eq!(n("grant-channel"), 2);
        assert_eq!(n("grant-verbs"), 1);
        assert_eq!(n("grant-too-broad"), 1);
        assert_eq!(n("grant-path"), 1);
        // `bots/b/ROLE.md` (read, inside b's home) is fine and ends up in the effective list.
        assert!(r.effective.units["a"].grants.iter().any(|g| g.path == "bots/b/ROLE.md" && g.source == "manifest"));
        assert!(!r.effective.units["a"].grants.iter().any(|g| g.path == "nowhere/x"));
    }

    #[test]
    fn grant_to_a_shared_place_needs_the_system_unit() {
        let fx = Fx::new();
        fx.bot("a", "grants:\n  - { path: \"locks/**\", verbs: [lock] }");
        let r = fx.check();
        assert!(has(&r, "system-missing"));
        assert_eq!(level(&r, "system-missing"), Level::Warn);
        assert!(has(&r, "grant-ownerless"));
    }

    #[test]
    fn profile_references_must_exist_and_profiles_are_checked() {
        let fx = Fx::new();
        fx.system();
        fx.write("system/profiles/bad.yaml", "name: bad\ngrants:\n  - { path: \"nowhere\", verbs: [read] }\n");
        fx.write("system/profiles/wrong.yaml", "name: right\n");
        fx.write("system/profiles/nested.yaml", "name: nested\nprofiles: [bad]\n");
        fx.bot("a", "profiles: [ghost, bad]");
        let r = fx.check();
        assert!(r.diags.iter().any(|d| d.code == "profile-missing" && d.unit.as_deref() == Some("a")));
        assert!(has(&r, "profile-name"));
        assert!(has(&r, "grant-ownerless"), "{:?}", codes(&r));
        // No inheritance: a `profiles` key inside a profile does not parse.
        assert!(r.diags.iter().any(|d| d.code == "manifest-parse" && d.message.contains("nested.yaml")));
    }

    #[test]
    fn outbox_or_mailbox_without_a_bot_is_an_error() {
        let fx = Fx::new();
        fx.system();
        fx.bot("a", "");
        fx.dir("outbox/ghost");
        fx.dir("mailbox/ghost2");
        fx.dir("bots/nomanifest");
        // These are not bots and are fine.
        fx.dir("outbox/pane-7");
        fx.dir("mailbox/owner");
        fx.dir("outbox/.hidden");
        let r = fx.check();
        let orphans: Vec<_> = r.diags.iter().filter(|d| d.code == "orphan-box").map(|d| d.unit.clone().unwrap()).collect();
        assert_eq!(orphans, vec!["ghost", "ghost2"]);
        assert!(r.diags.iter().any(|d| d.code == "bot-without-manifest" && d.unit.as_deref() == Some("nomanifest")));
        assert_eq!(r.errors(), 3);
    }

    #[test]
    fn missing_places_on_disk() {
        let fx = Fx::new();
        fx.system();
        fx.bot("a", "  workdir: workdirs/none");
        std::fs::remove_dir_all(fx.root.join("mailbox/a")).unwrap();
        std::fs::remove_dir_all(fx.root.join("locks")).unwrap();
        let r = fx.check();
        assert_eq!(r.diags.iter().filter(|d| d.code == "place-missing").count(), 2);
        assert_eq!(level(&r, "workdir-missing"), Level::Warn);
    }

    #[test]
    fn overlapping_places_are_errors_but_a_shared_workdir_is_a_warning() {
        let fx = Fx::new();
        fx.system();
        fx.bot("a", "  workdir: workdirs/shared");
        fx.bot("b", "  workdir: workdirs/shared");
        fx.dir("workdirs/shared");
        let r = fx.check();
        assert_eq!(level(&r, "workdir-shared"), Level::Warn);
        assert!(!r.has_errors(), "{:?}", codes(&r));
        // A workdir inside another bot's home is an error.
        let fx = Fx::new();
        fx.system();
        fx.bot("a", "");
        fx.bot("b", "  workdir: bots/a/work");
        fx.dir("bots/a/work");
        assert_eq!(level(&fx.check(), "place-overlap"), Level::Error);
        // So is a workdir inside a shared place; the same bot may nest its own places.
        let fx = Fx::new();
        fx.system();
        fx.bot("a", "  workdir: tasks/mine");
        fx.dir("tasks/mine");
        assert!(has(&fx.check(), "place-overlap"));
        let fx = Fx::new();
        fx.system();
        fx.bot("a", "  workdir: bots/a/work");
        fx.dir("bots/a/work");
        assert!(!fx.check().has_errors());
    }

    #[test]
    fn workdir_may_be_absolute_or_under_home() {
        let fx = Fx::new();
        fx.system();
        fx.bot("a", "  workdir: ~/projects/x");
        let r = fx.check();
        let wd = r.effective.units["a"].places.iter().find(|p| p.kind == "workdir").unwrap();
        assert_eq!(wd.path, "/home/test/projects/x");
        // Without $HOME `~` cannot be expanded.
        assert!(has(&check(&fx.root, None), "fs-path"));
    }

    #[test]
    fn system_unit_has_no_agent_or_bot_places() {
        let fx = Fx::new();
        fx.bot("a", "");
        fx.write("system/bot.yaml", "version: 1\nname: system\nagent: { kind: claude }\nfs:\n  home: bots/system\n  shared: [locks]\n");
        fx.dir("locks");
        let r = fx.check();
        assert!(r.diags.iter().filter(|d| d.code == "system-field").count() >= 2);
        // A bot cannot own shared places.
        let fx = Fx::new();
        fx.system();
        fx.bot("a", "  shared: [x]");
        assert!(has(&fx.check(), "fs-shared"));
    }

    #[test]
    fn a_missing_root_is_reported() {
        let r = check(Path::new("/nonexistent/mt-unit-root"), None);
        assert!(has(&r, "root-missing"));
    }

    #[test]
    fn regenerate_writes_a_read_only_file_and_replaces_it() {
        let fx = good();
        let (r, wrote) = regenerate(&fx.root, None).unwrap();
        assert!(wrote && !r.has_errors());
        let path = effective_path(&fx.root);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.starts_with("# Generated"));
        assert!(text.contains("source: profile:git-read"));
        // The file parses back as YAML and lists the units.
        let v: serde_yaml_ng::Value = serde_yaml_ng::from_str(&text).unwrap();
        assert!(v["units"]["mt-arch"]["grants"].is_sequence());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o222, 0);
        }
        // Regenerating over the read-only file works, and the temp file is gone.
        let (_, wrote) = regenerate(&fx.root, None).unwrap();
        assert!(wrote);
        assert!(!fx.root.join(".run/.effective-grants.yaml.tmp").exists());
    }

    #[test]
    fn regenerate_keeps_the_old_file_when_there_are_errors() {
        let fx = good();
        regenerate(&fx.root, None).unwrap();
        let before = std::fs::read_to_string(effective_path(&fx.root)).unwrap();
        fx.dir("outbox/ghost");
        let (r, wrote) = regenerate(&fx.root, None).unwrap();
        assert!(r.has_errors() && !wrote);
        assert_eq!(std::fs::read_to_string(effective_path(&fx.root)).unwrap(), before);
    }

    #[test]
    fn root_dir_prefers_the_environment() {
        assert_eq!(root_dir(Some(Path::new("/x/r")), Some(Path::new("/h"))), Some(PathBuf::from("/x/r")));
        assert_eq!(root_dir(Some(Path::new("rel")), Some(Path::new("/h"))), Some(PathBuf::from("/h/.minimal-terminal")));
        assert_eq!(root_dir(None, None), None);
    }
}

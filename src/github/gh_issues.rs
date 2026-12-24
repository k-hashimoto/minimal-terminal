//! GitHub Issues through the `gh` CLI (no GUI types).
//!
//! The app runs `gh` itself as a child process (like `repo_clone` runs `git clone`); authentication is whatever
//! `gh auth` already has and no token is stored. Every call runs on a worker thread so the UI never waits for it;
//! `GhClient::submit()` starts one and `poll()` returns what has finished (same shape as `gitstatus`).
//! `gh` is run through an injectable `Exec` function, so tests never touch the network.
//!
//! The JSON `gh` prints is parsed into typed values at this boundary (`parse_list` / `parse_detail`); a state
//! or a field that does not fit is an error, never a silent default.

// Nothing calls this yet: the Issue screens (#206, #207) are its users.
#![allow(dead_code)]

use std::ffi::OsStr;
use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::Deserialize;

/// How long one `gh` call may take before it is killed and reported as `GhError::Timeout`.
pub const GH_TIMEOUT: Duration = Duration::from_secs(30);
/// Default number of issues in a list.
pub const DEFAULT_LIMIT: u32 = 100;

// --- repository id ---------------------------------------------------------------

/// `owner/name` of a GitHub repository.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct RepoId {
    owner: String,
    name: String,
}

impl RepoId {
    /// `owner/name`; owner: letters, digits and `-`; name: letters, digits, `-`, `_`, `.`. Nothing else.
    pub fn parse(s: &str) -> Option<RepoId> {
        let (owner, name) = s.trim().split_once('/')?;
        let owner_ok = !owner.is_empty() && !owner.starts_with('-') && owner.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
        let name_ok = !name.is_empty()
            && name != "."
            && name != ".."
            && !name.starts_with('-')
            && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
        (owner_ok && name_ok).then(|| RepoId { owner: owner.to_string(), name: name.to_string() })
    }

    /// GitHub treats owner and name case-insensitively: the key two ids are compared by.
    pub fn key(&self) -> String {
        format!("{}/{}", self.owner, self.name).to_ascii_lowercase()
    }
}

impl std::fmt::Display for RepoId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}/{}", self.owner, self.name)
    }
}

// --- errors ----------------------------------------------------------------------

/// Why a `gh` call failed. The message of every variant carrying one is `gh`'s own output, unchanged.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GhError {
    /// `gh` is not installed (cannot be started).
    NotInstalled,
    /// Not logged in (`gh auth login`).
    NotAuthenticated(String),
    /// Logged in, but no access to the repository / issue (or it does not exist).
    PermissionDenied(String),
    /// Could not reach GitHub.
    Network(String),
    /// `gh` did not finish within `GH_TIMEOUT`.
    Timeout,
    /// `gh` answered, but not with JSON of the expected shape.
    Parse(String),
    /// Rejected before `gh` ran (bad repository, number, empty edit).
    Invalid(String),
    /// Any other failure of `gh`.
    Failed(String),
}

impl std::fmt::Display for GhError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            GhError::NotInstalled => write!(f, "gh is not installed"),
            GhError::NotAuthenticated(m) | GhError::PermissionDenied(m) | GhError::Network(m) | GhError::Failed(m) => write!(f, "{m}"),
            GhError::Timeout => write!(f, "gh timed out after {}s", GH_TIMEOUT.as_secs()),
            GhError::Parse(m) => write!(f, "unexpected gh output: {m}"),
            GhError::Invalid(m) => write!(f, "{m}"),
        }
    }
}

/// Sort a failed `gh` run (its stderr, or stdout when stderr is empty) into an error kind.
pub fn classify_failure(output: &str) -> GhError {
    let msg = output.trim().to_string();
    let l = msg.to_ascii_lowercase();
    let has = |needles: &[&str]| needles.iter().any(|n| l.contains(n));
    if has(&["gh auth login", "not logged in", "authentication required", "bad credentials", "http 401", "gh_token"]) {
        GhError::NotAuthenticated(msg)
    } else if has(&["http 403", "http 404", "resource not accessible", "could not resolve to a repository", "must have admin", "not found", "permission"]) {
        GhError::PermissionDenied(msg)
    } else if has(&[
        "error connecting",
        "could not resolve host",
        "no such host",
        "network is unreachable",
        "connection refused",
        "connection reset",
        "i/o timeout",
        "tls handshake",
        "dial tcp",
        "timed out",
    ]) {
        GhError::Network(msg)
    } else {
        GhError::Failed(msg)
    }
}

// --- typed values ----------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IssueState {
    Open,
    Closed,
}

impl IssueState {
    fn parse(s: &str) -> Result<IssueState, GhError> {
        match s.to_ascii_uppercase().as_str() {
            "OPEN" => Ok(IssueState::Open),
            "CLOSED" => Ok(IssueState::Closed),
            other => Err(GhError::Parse(format!("unknown issue state `{other}`"))),
        }
    }
}

/// Which issues a list asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StateFilter {
    Open,
    Closed,
    All,
}

impl StateFilter {
    fn arg(self) -> &'static str {
        match self {
            StateFilter::Open => "open",
            StateFilter::Closed => "closed",
            StateFilter::All => "all",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Label {
    pub name: String,
    /// `rrggbb`, when `gh` gave one.
    pub color: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IssueSummary {
    pub number: u64,
    pub title: String,
    pub state: IssueState,
    pub labels: Vec<Label>,
    /// Logins.
    pub assignees: Vec<String>,
    /// RFC 3339 as `gh` prints it.
    pub updated_at: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Comment {
    pub author: Option<String>,
    pub body: String,
    pub created_at: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IssueDetail {
    pub number: u64,
    pub title: String,
    pub body: String,
    pub state: IssueState,
    pub labels: Vec<Label>,
    pub assignees: Vec<String>,
    pub comments: Vec<Comment>,
    pub url: String,
    /// RFC 3339 as `gh` prints it; compared to notice a change made by someone else.
    pub updated_at: String,
}

#[derive(Deserialize)]
struct RawLabel {
    name: String,
    color: Option<String>,
}

#[derive(Deserialize)]
struct RawUser {
    login: String,
}

#[derive(Deserialize)]
struct RawComment {
    author: Option<RawUser>,
    #[serde(default)]
    body: String,
    #[serde(rename = "createdAt", default)]
    created_at: String,
}

#[derive(Deserialize)]
struct RawSummary {
    number: u64,
    title: String,
    state: String,
    #[serde(default)]
    labels: Vec<RawLabel>,
    #[serde(default)]
    assignees: Vec<RawUser>,
    #[serde(rename = "updatedAt", default)]
    updated_at: String,
}

#[derive(Deserialize)]
struct RawDetail {
    number: u64,
    title: String,
    // `gh` prints `null` for an empty body in some versions.
    body: Option<String>,
    state: String,
    #[serde(default)]
    labels: Vec<RawLabel>,
    #[serde(default)]
    assignees: Vec<RawUser>,
    #[serde(default)]
    comments: Vec<RawComment>,
    url: String,
    #[serde(rename = "updatedAt", default)]
    updated_at: String,
}

fn labels(v: Vec<RawLabel>) -> Vec<Label> {
    v.into_iter().map(|l| Label { name: l.name, color: l.color.filter(|c| !c.is_empty()) }).collect()
}

fn logins(v: Vec<RawUser>) -> Vec<String> {
    v.into_iter().map(|u| u.login).collect()
}

/// Parse `gh issue list --json number,title,state,labels,assignees,updatedAt`.
pub fn parse_list(json: &str) -> Result<Vec<IssueSummary>, GhError> {
    let raw: Vec<RawSummary> = serde_json::from_str(json).map_err(|e| GhError::Parse(e.to_string()))?;
    raw.into_iter()
        .map(|r| {
            Ok(IssueSummary {
                number: r.number,
                title: r.title,
                state: IssueState::parse(&r.state)?,
                labels: labels(r.labels),
                assignees: logins(r.assignees),
                updated_at: r.updated_at,
            })
        })
        .collect()
}

/// Parse `gh issue view --json number,title,body,state,labels,assignees,comments,url`.
pub fn parse_detail(json: &str) -> Result<IssueDetail, GhError> {
    let r: RawDetail = serde_json::from_str(json).map_err(|e| GhError::Parse(e.to_string()))?;
    Ok(IssueDetail {
        number: r.number,
        title: r.title,
        body: r.body.unwrap_or_default(),
        state: IssueState::parse(&r.state)?,
        labels: labels(r.labels),
        assignees: logins(r.assignees),
        comments: r.comments.into_iter().map(|c| Comment { author: c.author.map(|a| a.login), body: c.body, created_at: c.created_at }).collect(),
        url: r.url,
        updated_at: r.updated_at,
    })
}

// --- requests --------------------------------------------------------------------

/// Changes for `gh issue edit`. `None` / empty = leave as is.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EditOpts {
    pub title: Option<String>,
    pub body: Option<String>,
    pub add_labels: Vec<String>,
    pub remove_labels: Vec<String>,
}

impl EditOpts {
    fn is_empty(&self) -> bool {
        self.title.is_none() && self.body.is_none() && self.add_labels.is_empty() && self.remove_labels.is_empty()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    List { repo: RepoId, state: StateFilter, limit: u32 },
    View { repo: RepoId, number: u64 },
    Edit { repo: RepoId, number: u64, opts: EditOpts },
    Close { repo: RepoId, number: u64 },
    Reopen { repo: RepoId, number: u64 },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Response {
    List(Vec<IssueSummary>),
    Detail(IssueDetail),
    /// Edit / close / reopen went through.
    Done,
}

/// What `gh` is run with: the arguments and, when `Some`, text for its stdin.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Invocation {
    pub args: Vec<String>,
    pub stdin: Option<String>,
}

fn check_number(n: u64) -> Result<(), GhError> {
    if n == 0 {
        Err(GhError::Invalid("issue number must be positive".into()))
    } else {
        Ok(())
    }
}

fn inv(args: Vec<String>, stdin: Option<String>) -> Invocation {
    Invocation { args, stdin }
}

fn strs(a: &[&str]) -> Vec<String> {
    a.iter().map(|s| s.to_string()).collect()
}

/// The `gh` command line of a request (nothing is run).
pub fn invocation(req: &Request) -> Result<Invocation, GhError> {
    match req {
        Request::List { repo, state, limit } => {
            if *limit == 0 {
                return Err(GhError::Invalid("limit must be positive".into()));
            }
            let mut a = strs(&["issue", "list", "-R"]);
            a.push(repo.to_string());
            a.extend(strs(&["--state", state.arg(), "--json", "number,title,state,labels,assignees,updatedAt", "--limit"]));
            a.push(limit.to_string());
            Ok(inv(a, None))
        }
        Request::View { repo, number } => {
            check_number(*number)?;
            let mut a = strs(&["issue", "view"]);
            a.push(number.to_string());
            a.push("-R".into());
            a.push(repo.to_string());
            a.extend(strs(&["--json", "number,title,body,state,labels,assignees,comments,url,updatedAt"]));
            Ok(inv(a, None))
        }
        Request::Edit { repo, number, opts } => {
            check_number(*number)?;
            if opts.is_empty() {
                return Err(GhError::Invalid("nothing to change".into()));
            }
            if opts.title.as_deref().is_some_and(|t| t.trim().is_empty()) {
                return Err(GhError::Invalid("title is empty".into()));
            }
            let mut a = strs(&["issue", "edit"]);
            a.push(number.to_string());
            a.push("-R".into());
            a.push(repo.to_string());
            if let Some(t) = &opts.title {
                a.push(format!("--title={t}"));
            }
            // The body goes through stdin (`--body-file -`): no temp file, no argument length limit.
            let stdin = opts.body.clone();
            if stdin.is_some() {
                a.extend(strs(&["--body-file", "-"]));
            }
            for l in &opts.add_labels {
                a.push(format!("--add-label={l}"));
            }
            for l in &opts.remove_labels {
                a.push(format!("--remove-label={l}"));
            }
            Ok(inv(a, stdin))
        }
        Request::Close { repo, number } | Request::Reopen { repo, number } => {
            check_number(*number)?;
            let verb = if matches!(req, Request::Close { .. }) { "close" } else { "reopen" };
            let mut a = strs(&["issue", verb]);
            a.push(number.to_string());
            a.push("-R".into());
            a.push(repo.to_string());
            Ok(inv(a, None))
        }
    }
}

/// Run `gh` with `inv` and return its stdout. Injected into `GhClient` so tests need no network.
pub type Exec = Arc<dyn Fn(&Invocation) -> Result<String, GhError> + Send + Sync>;

/// Run a request through `exec` and parse the answer (blocking).
pub fn execute(req: &Request, exec: &Exec) -> Result<Response, GhError> {
    let out = exec(&invocation(req)?)?;
    match req {
        Request::List { .. } => parse_list(&out).map(Response::List),
        Request::View { .. } => parse_detail(&out).map(Response::Detail),
        _ => Ok(Response::Done),
    }
}

/// Where `gh` usually gets installed, tried after `PATH`. An app started from Finder / Dock only has
/// `/usr/bin:/bin:/usr/sbin:/sbin` there.
const GH_DIRS: [&str; 6] = [
    "/opt/homebrew/bin",
    "/usr/local/bin",
    "/opt/local/bin",
    "/run/current-system/sw/bin",
    "/nix/var/nix/profiles/default/bin",
    "/home/linuxbrew/.linuxbrew/bin",
];
/// Same, relative to the home directory.
const GH_HOME_DIRS: [&str; 3] = [".local/bin", "bin", ".nix-profile/bin"];

/// The first executable `gh` in `path` (a `PATH` value), then in `fallback`.
fn find_gh(path: Option<&OsStr>, fallback: impl IntoIterator<Item = PathBuf>) -> Option<PathBuf> {
    let from_path = path.into_iter().flat_map(std::env::split_paths);
    from_path.chain(fallback).map(|d| d.join("gh")).find(|f| {
        f.metadata().is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    })
}

/// The `gh` to run; the bare name when none is found, so that spawning it reports `NotInstalled`.
fn gh_program() -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let in_home = home.iter().flat_map(|h| GH_HOME_DIRS.iter().map(move |d| h.join(d)));
    let fallback = GH_DIRS.iter().map(PathBuf::from).chain(in_home);
    find_gh(std::env::var_os("PATH").as_deref(), fallback).unwrap_or_else(|| PathBuf::from("gh"))
}

/// The real `gh`: stdin from `inv`, never a terminal prompt, killed after `timeout`.
pub fn run_gh(inv: &Invocation, timeout: Duration) -> Result<String, GhError> {
    let mut child = Command::new(gh_program())
        .args(&inv.args)
        .env("GH_PROMPT_DISABLED", "1")
        .env("NO_COLOR", "1")
        .stdin(if inv.stdin.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                GhError::NotInstalled
            } else {
                GhError::Failed(format!("cannot run gh: {e}"))
            }
        })?;
    if let (Some(text), Some(mut si)) = (inv.stdin.clone(), child.stdin.take()) {
        // A thread: a large body must not block when gh has not started reading yet.
        std::thread::spawn(move || {
            let _ = si.write_all(text.as_bytes());
        });
    }
    let drain = |s: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(mut s) = s {
                let _ = s.read_to_end(&mut buf);
            }
            String::from_utf8_lossy(&buf).into_owned()
        })
    };
    let out = drain(child.stdout.take().map(|s| Box::new(s) as Box<dyn Read + Send>));
    let err = drain(child.stderr.take().map(|s| Box::new(s) as Box<dyn Read + Send>));
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(GhError::Timeout);
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            Err(e) => return Err(GhError::Failed(e.to_string())),
        }
    };
    let (out, err) = (out.join().unwrap_or_default(), err.join().unwrap_or_default());
    if status.success() {
        Ok(out)
    } else {
        Err(classify_failure(if err.trim().is_empty() { &out } else { &err }))
    }
}

/// `Exec` that runs the real `gh` with `GH_TIMEOUT`.
pub fn real_exec() -> Exec {
    Arc::new(|i| run_gh(i, GH_TIMEOUT))
}

// --- worker ----------------------------------------------------------------------

/// A finished call: the id `submit()` returned, the request, and its result.
#[derive(Debug)]
pub struct Finished {
    pub id: u64,
    pub request: Request,
    pub result: Result<Response, GhError>,
}

/// Background runner: `submit()` starts a call on its own thread, `poll()` returns the finished ones.
pub struct GhClient {
    exec: Exec,
    next_id: u64,
    pending: Vec<(u64, Request, Receiver<Result<Response, GhError>>)>,
}

impl GhClient {
    pub fn new(exec: Exec) -> GhClient {
        GhClient { exec, next_id: 1, pending: Vec::new() }
    }

    pub fn with_real_gh() -> GhClient {
        GhClient::new(real_exec())
    }

    /// Start `req`; the returned id comes back in `Finished`.
    pub fn submit(&mut self, req: Request) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        let (tx, rx) = channel();
        let exec = self.exec.clone();
        let r = req.clone();
        std::thread::spawn(move || {
            let _ = tx.send(execute(&r, &exec));
        });
        self.pending.push((id, req, rx));
        id
    }

    pub fn is_busy(&self) -> bool {
        !self.pending.is_empty()
    }

    /// Calls that have finished since the last poll, oldest first.
    pub fn poll(&mut self) -> Vec<Finished> {
        let mut done = Vec::new();
        self.pending.retain(|(id, req, rx)| match rx.try_recv() {
            Ok(result) => {
                done.push(Finished { id: *id, request: req.clone(), result });
                false
            }
            Err(TryRecvError::Empty) => true,
            Err(TryRecvError::Disconnected) => {
                done.push(Finished { id: *id, request: req.clone(), result: Err(GhError::Failed("gh worker stopped".into())) });
                false
            }
        });
        done
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    fn repo() -> RepoId {
        RepoId::parse("octo/hello-world").unwrap()
    }

    const LIST: &str = r#"[
      {"number":3,"title":"Bug","state":"OPEN","labels":[{"id":"x","name":"bug","description":"","color":"d73a4a"}],
       "assignees":[{"id":"u","login":"alice","name":"A","isBot":false}],"updatedAt":"2026-01-02T03:04:05Z"},
      {"number":1,"title":"Done","state":"CLOSED","labels":[],"assignees":[],"updatedAt":"2025-12-31T00:00:00Z"}]"#;

    #[test]
    fn parses_list_with_and_without_labels() {
        let v = parse_list(LIST).unwrap();
        assert_eq!(v.len(), 2);
        assert_eq!(v[0].number, 3);
        assert_eq!(v[0].state, IssueState::Open);
        assert_eq!(v[0].labels, vec![Label { name: "bug".into(), color: Some("d73a4a".into()) }]);
        assert_eq!(v[0].assignees, vec!["alice".to_string()]);
        assert_eq!(v[1].state, IssueState::Closed);
        assert!(v[1].labels.is_empty() && v[1].assignees.is_empty());
        // fields gh left out are empty, not an error
        let v = parse_list(r#"[{"number":9,"title":"t","state":"open"}]"#).unwrap();
        assert!(v[0].labels.is_empty() && v[0].updated_at.is_empty());
    }

    #[test]
    fn parses_empty_list_and_rejects_bad_json() {
        assert_eq!(parse_list("[]").unwrap(), vec![]);
        assert!(matches!(parse_list("not json"), Err(GhError::Parse(_))));
        assert!(matches!(parse_list(r#"{"number":1}"#), Err(GhError::Parse(_))));
        assert!(matches!(parse_list(r#"[{"number":1,"title":"t","state":"MERGED"}]"#), Err(GhError::Parse(_))));
        assert!(matches!(parse_list(r#"[{"title":"t","state":"OPEN"}]"#), Err(GhError::Parse(_))));
    }

    #[test]
    fn parses_detail() {
        let j = r#"{"number":5,"title":"T","body":"line1\nline2","state":"CLOSED","labels":[{"name":"a","color":""}],
          "assignees":[],"comments":[{"author":{"login":"bob"},"body":"hi","createdAt":"2026-01-01T00:00:00Z"},
          {"author":null,"body":"ghost","createdAt":"2026-01-02T00:00:00Z"}],"url":"https://github.com/o/r/issues/5","updatedAt":"2026-02-03T04:05:06Z"}"#;
        let d = parse_detail(j).unwrap();
        assert_eq!((d.number, d.state), (5, IssueState::Closed));
        assert_eq!(d.body, "line1\nline2");
        assert_eq!(d.labels[0].color, None);
        assert_eq!(d.comments[0].author.as_deref(), Some("bob"));
        assert_eq!(d.comments[1].author, None);
        assert_eq!(d.url, "https://github.com/o/r/issues/5");
        assert_eq!(d.updated_at, "2026-02-03T04:05:06Z");
        // a null body and no comments / labels
        let d = parse_detail(r#"{"number":1,"title":"t","body":null,"state":"OPEN","url":"u"}"#).unwrap();
        assert_eq!(d.body, "");
        assert!(d.comments.is_empty() && d.labels.is_empty());
        assert!(matches!(parse_detail("[]"), Err(GhError::Parse(_))));
    }

    #[test]
    fn repo_ids_are_validated() {
        assert_eq!(RepoId::parse(" octo/hello.world_1 ").unwrap().to_string(), "octo/hello.world_1");
        for bad in ["", "octo", "octo/", "/r", "a/b/c", "-x/r", "o/-r", "o/..", "o/r r", "o w/r", "o/r;rm"] {
            assert!(RepoId::parse(bad).is_none(), "{bad}");
        }
        assert_eq!(RepoId::parse("Octo/Hello").unwrap().key(), RepoId::parse("octo/hello").unwrap().key());
    }

    #[test]
    fn builds_gh_command_lines() {
        let l = invocation(&Request::List { repo: repo(), state: StateFilter::All, limit: 50 }).unwrap();
        assert_eq!(
            l.args.join(" "),
            "issue list -R octo/hello-world --state all --json number,title,state,labels,assignees,updatedAt --limit 50"
        );
        assert_eq!(l.stdin, None);
        let v = invocation(&Request::View { repo: repo(), number: 7 }).unwrap();
        assert_eq!(v.args.join(" "), "issue view 7 -R octo/hello-world --json number,title,body,state,labels,assignees,comments,url,updatedAt");
        let e = invocation(&Request::Edit {
            repo: repo(),
            number: 7,
            opts: EditOpts { title: Some("-new".into()), body: Some("b".into()), add_labels: vec!["a".into()], remove_labels: vec!["r".into()] },
        })
        .unwrap();
        assert_eq!(e.args.join(" "), "issue edit 7 -R octo/hello-world --title=-new --body-file - --add-label=a --remove-label=r");
        assert_eq!(e.stdin.as_deref(), Some("b"));
        assert_eq!(invocation(&Request::Close { repo: repo(), number: 2 }).unwrap().args.join(" "), "issue close 2 -R octo/hello-world");
        assert_eq!(invocation(&Request::Reopen { repo: repo(), number: 2 }).unwrap().args.join(" "), "issue reopen 2 -R octo/hello-world");
    }

    #[test]
    fn rejects_bad_requests_before_running_gh() {
        let bad = [
            Request::View { repo: repo(), number: 0 },
            Request::List { repo: repo(), state: StateFilter::Open, limit: 0 },
            Request::Edit { repo: repo(), number: 1, opts: EditOpts::default() },
            Request::Edit { repo: repo(), number: 1, opts: EditOpts { title: Some("  ".into()), ..Default::default() } },
            Request::Close { repo: repo(), number: 0 },
        ];
        for r in bad {
            assert!(matches!(invocation(&r), Err(GhError::Invalid(_))), "{r:?}");
        }
    }

    #[test]
    fn classifies_failures_and_keeps_the_message() {
        let cases = [
            ("To get started with GitHub CLI, please run:  gh auth login", "auth"),
            ("HTTP 401: Bad credentials (https://api.github.com/graphql)", "auth"),
            ("GraphQL: Could not resolve to a Repository with the name 'o/r'. (repository)", "perm"),
            ("HTTP 403: Resource not accessible by integration", "perm"),
            ("error connecting to api.github.com\ncheck your internet connection", "net"),
            ("dial tcp: lookup api.github.com: no such host", "net"),
            ("something odd", "other"),
        ];
        for (msg, kind) in cases {
            let e = classify_failure(&format!("{msg}\n"));
            let (k, m) = match &e {
                GhError::NotAuthenticated(m) => ("auth", m),
                GhError::PermissionDenied(m) => ("perm", m),
                GhError::Network(m) => ("net", m),
                GhError::Failed(m) => ("other", m),
                other => panic!("{other:?}"),
            };
            assert_eq!(k, kind, "{msg}");
            assert_eq!(m, msg.trim(), "message is gh's own output");
        }
    }

    fn fake(out: &'static str) -> (Exec, Arc<Mutex<Vec<Invocation>>>) {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let s = seen.clone();
        let exec: Exec = Arc::new(move |i| {
            s.lock().unwrap().push(i.clone());
            Ok(out.to_string())
        });
        (exec, seen)
    }

    #[test]
    fn execute_parses_through_the_injected_exec() {
        let (exec, seen) = fake(LIST);
        let r = execute(&Request::List { repo: repo(), state: StateFilter::Open, limit: 10 }, &exec).unwrap();
        assert!(matches!(&r, Response::List(v) if v.len() == 2));
        assert_eq!(seen.lock().unwrap().len(), 1);
        // an invalid request never reaches exec
        assert!(execute(&Request::View { repo: repo(), number: 0 }, &exec).is_err());
        assert_eq!(seen.lock().unwrap().len(), 1);
        // an edit needs no JSON
        let (exec, _) = fake("");
        let r = execute(&Request::Close { repo: repo(), number: 1 }, &exec).unwrap();
        assert_eq!(r, Response::Done);
        // exec errors pass through
        let exec: Exec = Arc::new(|_| Err(GhError::NotInstalled));
        assert_eq!(execute(&Request::Close { repo: repo(), number: 1 }, &exec), Err(GhError::NotInstalled));
    }

    #[test]
    fn client_runs_on_a_worker_and_polls() {
        let gate = Arc::new(Mutex::new(()));
        let held = gate.lock().unwrap();
        let g = gate.clone();
        let exec: Exec = Arc::new(move |_| {
            let _wait = g.lock().unwrap();
            Ok(LIST.to_string())
        });
        let mut c = GhClient::new(exec);
        let id = c.submit(Request::List { repo: repo(), state: StateFilter::Open, limit: 5 });
        assert!(c.is_busy());
        assert!(c.poll().is_empty(), "the worker is blocked: the UI thread did not wait");
        drop(held);
        let mut got = Vec::new();
        for _ in 0..200 {
            got.extend(c.poll());
            if !got.is_empty() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].id, id);
        assert!(matches!(&got[0].result, Ok(Response::List(v)) if v.len() == 2));
        assert!(!c.is_busy());
    }

    #[test]
    fn gh_is_found_on_path_first_then_in_the_usual_places() {
        let base = std::env::temp_dir().join(format!("mt-find-gh-{}", std::process::id()));
        let dir = |name: &str, mode: u32| {
            let d = base.join(name);
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("gh"), "").unwrap();
            std::fs::set_permissions(d.join("gh"), std::fs::Permissions::from_mode(mode)).unwrap();
            d
        };
        let (on_path, usual, plain) = (dir("path", 0o755), dir("usual", 0o755), dir("plain", 0o644));
        let path = std::env::join_paths([&plain, &on_path]).unwrap();

        assert_eq!(find_gh(Some(&path), [usual.clone()]), Some(on_path.join("gh")));
        assert_eq!(find_gh(Some(OsStr::new("/nonexistent")), [usual.clone()]), Some(usual.join("gh")));
        assert_eq!(find_gh(None, [plain]), None);
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn run_gh_reports_a_missing_binary_and_timeouts() {
        // `gh` itself may or may not exist here; the contract is: never panic, and a bad call is an error kind.
        let r = run_gh(&Invocation { args: vec!["--version".into()], stdin: None }, Duration::from_secs(20));
        assert!(matches!(r, Ok(_) | Err(GhError::NotInstalled)));
        let r = run_gh(&Invocation { args: vec!["issue".into(), "view".into(), "1".into(), "-R".into(), "not a repo".into()], stdin: None }, Duration::from_millis(1));
        assert!(r.is_err());
    }
}

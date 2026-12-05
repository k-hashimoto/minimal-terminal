//! Wire protocol between `mt-edit` (client) and the app's IPC server, plus the
//! small client used by `mt-edit`. Shared by both binaries via `#[path]`, so it
//! only depends on std + serde. See docs/editor-spec.md ("mt-edit").
//!
//! One connection = one request. The client sends a single JSON line:
//! `{"v":1,"op":"open","pane":123,"wait":true,"files":[{"path":"/abs/a.rs","line":12}]}`
//! The server answers with JSON lines: `{"ok":true}` (opened) or
//! `{"ok":false,"error":"..."}` (rejected), and - only for `wait` requests - a
//! final `{"event":"closed"}` once every requested editor pane has been closed.
//! The server closing the connection before `closed` means the app went away.

use std::{
    io::{BufRead, BufReader, Read, Write},
    os::unix::net::UnixStream,
    path::{Component, Path, PathBuf},
    time::Duration,
};

use serde::{Deserialize, Serialize};

pub const PROTOCOL_VERSION: u32 = 1;
/// Largest accepted request line (bytes, including the newline).
pub const MAX_REQUEST_BYTES: usize = 64 * 1024;
pub const MAX_FILES: usize = 8;
pub const MAX_PATH_BYTES: usize = 4096;
pub const MAX_COMMAND_BYTES: usize = 8 * 1024;
pub const MAX_LINE: u32 = 10_000_000;
/// Environment variables set in the shells of terminal panes.
pub const ENV_IPC: &str = "MINIMAL_TERMINAL_IPC";
pub const ENV_PANE: &str = "MINIMAL_TERMINAL_PANE";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileSpec {
    /// Absolute path (need not exist: a new file).
    pub path: String,
    /// 1-based line to put the cursor on.
    #[serde(default)]
    pub line: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub v: u32,
    pub op: String,
    /// Pane the request comes from (`MINIMAL_TERMINAL_PANE`); the editor opens next to it.
    #[serde(default)]
    pub pane: Option<u64>,
    #[serde(default)]
    pub wait: bool,
    #[serde(default)]
    pub files: Vec<FileSpec>,
    /// `term` only: absolute working directory of the new pane.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// `term` only: command line typed into the new pane's shell.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    /// `send` only: the bot whose open session receives `command` as typed input.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bot: Option<String>,
    /// `send` only: the claude session name (`mt-bot-<bot>-NN`) to deliver to; default = the bot's most recently used open session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    /// `open` only: open direction (`right|down|left|up`). Overrides `editor.open_split` for
    /// this request and always splits a new editor (never reuses one). See `SPLIT_DIRS`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub split: Option<String>,
    /// `open` only: show the (first) file in the calling terminal pane itself instead of a new
    /// editor pane. The shell keeps running behind the editor; closing the editor brings it back.
    /// Not combinable with `split`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub here: bool,
}

/// Values of `Request::split`.
pub const SPLIT_DIRS: [&str; 4] = ["right", "down", "left", "up"];

impl Request {
    pub fn open(files: Vec<FileSpec>, pane: Option<u64>, wait: bool) -> Self {
        Request { v: PROTOCOL_VERSION, op: "open".into(), pane, wait, files, cwd: None, command: None, bot: None, session: None, split: None, here: false }
    }

    /// Open a new terminal pane (split next to `pane`) in `cwd` running `command` (used by `bot run`).
    pub fn term(cwd: String, command: String, pane: Option<u64>) -> Self {
        Request { v: PROTOCOL_VERSION, op: "term".into(), pane, wait: false, files: Vec::new(), cwd: Some(cwd), command: Some(command), bot: None, session: None, split: None, here: false }
    }

    /// Type `line` + Enter into an open session of `bot` (used by `bot send`).
    pub fn send(bot: String, session: Option<String>, line: String) -> Self {
        Request { v: PROTOCOL_VERSION, op: "send".into(), pane: None, wait: false, files: Vec::new(), cwd: None, command: Some(line), bot: Some(bot), session, split: None, here: false }
    }

    /// Type `line` + Enter into the terminal pane `pane` (used by `bot send` to return a bot's reply to the pane that asked).
    pub fn send_pane(pane: u64, line: String) -> Self {
        Request { v: PROTOCOL_VERSION, op: "send".into(), pane: Some(pane), wait: false, files: Vec::new(), cwd: None, command: Some(line), bot: None, session: None, split: None, here: false }
    }

    /// One JSON line (with the trailing newline).
    pub fn to_line(&self) -> String {
        let mut s = serde_json::to_string(self).expect("request serializes");
        s.push('\n');
        s
    }
}

/// Parse and validate one request line (types, sizes, absolute paths).
pub fn parse_request(line: &[u8]) -> Result<Request, String> {
    if line.len() > MAX_REQUEST_BYTES {
        return Err("request too large".into());
    }
    let r: Request = serde_json::from_slice(line).map_err(|e| format!("invalid request: {e}"))?;
    if r.v != PROTOCOL_VERSION {
        return Err(format!("unsupported protocol version {}", r.v));
    }
    match r.op.as_str() {
        "open" => {}
        "term" => return validate_term(r),
        "send" => return validate_send(r),
        other => return Err(format!("unknown op `{other}`")),
    }
    if r.cwd.is_some() || r.command.is_some() || r.bot.is_some() || r.session.is_some() {
        return Err("`cwd` / `command` / `bot` / `session` are not valid for op `open`".into());
    }
    if r.split.as_deref().is_some_and(|s| !SPLIT_DIRS.contains(&s)) {
        return Err("`split` must be one of right|down|left|up".into());
    }
    if r.here && r.split.is_some() {
        return Err("`here` and `split` cannot be combined".into());
    }
    if r.files.is_empty() || r.files.len() > MAX_FILES {
        return Err(format!("`files` must contain 1..={MAX_FILES} entries"));
    }
    for f in &r.files {
        if f.path.is_empty() || f.path.len() > MAX_PATH_BYTES || f.path.contains('\0') {
            return Err("invalid path".into());
        }
        if !Path::new(&f.path).is_absolute() {
            return Err(format!("path must be absolute: {}", f.path));
        }
        if f.line.is_some_and(|l| l == 0 || l > MAX_LINE) {
            return Err(format!("line must be within 1..={MAX_LINE}"));
        }
    }
    Ok(r)
}

fn validate_send(r: Request) -> Result<Request, String> {
    if !r.files.is_empty() || r.wait || r.cwd.is_some() {
        return Err("op `send` takes only `bot`, `session`, `pane` and `command`".into());
    }
    let line = r.command.as_deref().unwrap_or("");
    // One line of plain text: no control characters (an ESC would be a terminal escape sequence).
    if line.trim().is_empty() || line.len() > MAX_COMMAND_BYTES || line.contains(|c: char| c.is_control()) {
        return Err("`command` must be a non-empty single line without control characters".into());
    }
    // `pane` without `bot`: type the line into that terminal pane (a bot's reply to the pane that asked).
    if r.bot.is_none() && r.pane.is_some() {
        if r.session.is_some() {
            return Err("`session` is only valid together with `bot`".into());
        }
        return Ok(r);
    }
    if r.pane.is_some() {
        return Err("`bot` and `pane` cannot be combined for op `send`".into());
    }
    let bot = r.bot.as_deref().unwrap_or("");
    // Same rule as bot names (bot.rs is not part of the mt-edit build): no path separators or `..`.
    let ok = !bot.is_empty() && bot.len() <= 64 && !bot.starts_with('-') && bot.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if !ok {
        return Err("invalid `bot`".into());
    }
    if let Some(s) = r.session.as_deref() {
        if s.is_empty() || s.len() > 128 || s.contains(|c: char| c.is_control()) {
            return Err("invalid `session`".into());
        }
    }
    Ok(r)
}

fn validate_term(r: Request) -> Result<Request, String> {
    if !r.files.is_empty() || r.wait {
        return Err("op `term` takes no `files` and cannot `wait`".into());
    }
    let cwd = r.cwd.as_deref().unwrap_or("");
    if cwd.is_empty() || cwd.len() > MAX_PATH_BYTES || cwd.contains('\0') || !Path::new(cwd).is_absolute() {
        return Err("`cwd` must be an absolute path".into());
    }
    let cmd = r.command.as_deref().unwrap_or("");
    if cmd.trim().is_empty() || cmd.len() > MAX_COMMAND_BYTES || cmd.contains(['\0', '\n', '\r']) {
        return Err("`command` must be a non-empty single line".into());
    }
    Ok(r)
}

/// What the server sends back (one JSON object per line).
#[derive(Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reply {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ok: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event: Option<String>,
    /// `send` only: the claude session the message was typed into.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
}

impl Reply {
    pub fn delivered(session: impl Into<String>) -> Self {
        Reply { ok: Some(true), session: Some(session.into()), ..Default::default() }
    }
    pub fn ack() -> Self {
        Reply { ok: Some(true), ..Default::default() }
    }
    pub fn err(msg: impl Into<String>) -> Self {
        Reply { ok: Some(false), error: Some(msg.into()), ..Default::default() }
    }
    pub fn closed() -> Self {
        Reply { event: Some("closed".into()), ..Default::default() }
    }
    pub fn to_line(&self) -> String {
        let mut s = serde_json::to_string(self).expect("reply serializes");
        s.push('\n');
        s
    }
}

/// Remove `.` and resolve `..` textually (no filesystem access).
pub fn lexical_clean(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push("..");
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Absolute, lexically cleaned path of `arg` (relative to `cwd`). Symlinks are
/// kept, the file need not exist.
pub fn resolve_path(cwd: &Path, arg: &str) -> PathBuf {
    lexical_clean(&cwd.join(arg))
}

/// Identity of a path for "is this file already open": symlinks of the file or
/// its directory resolved when they exist, else the cleaned path.
pub fn canon_key(p: &Path) -> PathBuf {
    let p = lexical_clean(p);
    if let Ok(c) = std::fs::canonicalize(&p) {
        return c;
    }
    match (p.parent().and_then(|d| std::fs::canonicalize(d).ok()), p.file_name()) {
        (Some(d), Some(n)) => d.join(n),
        _ => p,
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum ClientError {
    /// Socket missing / connection refused / write failed.
    Connect(String),
    /// The app answered with an error.
    Rejected(String),
    /// The connection ended before the editor was closed (app quit / crashed).
    Lost(String),
}

/// Send `req` to the socket and wait for the outcome (for `wait`, until closed).
pub fn send_request(sock: &Path, req: &Request) -> Result<(), ClientError> {
    send_request_reply(sock, req).map(|_| ())
}

/// Like `send_request`, returning the server's first (acknowledging) reply.
pub fn send_request_reply(sock: &Path, req: &Request) -> Result<Reply, ClientError> {
    let mut s = UnixStream::connect(sock)
        .map_err(|e| ClientError::Connect(format!("cannot connect to {}: {e}", sock.display())))?;
    s.write_all(req.to_line().as_bytes())
        .map_err(|e| ClientError::Connect(format!("cannot send the request: {e}")))?;
    let _ = s.set_read_timeout(Some(Duration::from_secs(15)));
    let mut r = BufReader::new(s.try_clone().map_err(|e| ClientError::Connect(e.to_string()))?);
    let first = read_reply(&mut r, 15)?;
    match (first.ok, &first.error) {
        (Some(true), _) => {}
        (_, e) => return Err(ClientError::Rejected(e.clone().unwrap_or_else(|| "request rejected".into()))),
    }
    if !req.wait {
        return Ok(first);
    }
    let _ = s.set_read_timeout(None);
    loop {
        let m = read_reply(&mut r, 0)?;
        if m.event.as_deref() == Some("closed") {
            return Ok(first);
        }
        if m.ok == Some(false) {
            return Err(ClientError::Rejected(m.error.unwrap_or_default()));
        }
    }
}

fn read_reply(r: &mut impl BufRead, timeout_s: u64) -> Result<Reply, ClientError> {
    let mut line = Vec::new();
    let n = r
        .by_ref()
        .take(MAX_REQUEST_BYTES as u64 + 1)
        .read_until(b'\n', &mut line)
        .map_err(|e| {
            if timeout_s > 0 && matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) {
                ClientError::Lost(format!("no answer from the app within {timeout_s}s"))
            } else {
                ClientError::Lost(format!("connection lost: {e}"))
            }
        })?;
    if n == 0 {
        return Err(ClientError::Lost("the app closed the connection".into()));
    }
    serde_json::from_slice(&line).map_err(|e| ClientError::Lost(format!("bad reply from the app: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req(files: &str) -> String {
        format!("{{\"v\":1,\"op\":\"open\",\"wait\":false,\"files\":{files}}}")
    }

    #[test]
    fn roundtrip() {
        let r = Request::open(vec![FileSpec { path: "/a/b.txt".into(), line: Some(3) }], Some(7), true);
        let line = r.to_line();
        assert!(line.ends_with('\n') && !line[..line.len() - 1].contains('\n'));
        assert_eq!(parse_request(line.as_bytes()).unwrap(), r);
    }

    #[test]
    fn accepts_minimal_and_defaults() {
        let r = parse_request(br#"{"v":1,"op":"open","files":[{"path":"/x"}]}"#).unwrap();
        assert_eq!((r.pane, r.wait, r.files[0].line), (None, false, None));
    }

    #[test]
    fn split_is_validated() {
        let mut r = Request::open(vec![FileSpec { path: "/x".into(), line: None }], None, false);
        assert!(parse_request(r.to_line().as_bytes()).is_ok());
        for d in SPLIT_DIRS {
            r.split = Some(d.into());
            assert_eq!(parse_request(r.to_line().as_bytes()).unwrap().split.as_deref(), Some(d));
        }
        r.split = Some("sideways".into());
        assert!(parse_request(r.to_line().as_bytes()).is_err());
    }

    #[test]
    fn here_roundtrips_and_excludes_split() {
        let mut r = Request::open(vec![FileSpec { path: "/x".into(), line: None }], Some(3), false);
        assert!(!r.to_line().contains("here"), "false is not serialized");
        r.here = true;
        assert!(parse_request(r.to_line().as_bytes()).unwrap().here);
        r.split = Some("right".into());
        assert!(parse_request(r.to_line().as_bytes()).is_err());
    }

    #[test]
    fn rejects_bad_types_and_values() {
        let bad: Vec<String> = vec![
            "".into(),
            "not json".into(),
            "[]".into(),
            r#"{"v":2,"op":"open","files":[{"path":"/x"}]}"#.into(),
            r#"{"v":1,"op":"nuke","files":[{"path":"/x"}]}"#.into(),
            r#"{"v":1,"op":"open","files":[]}"#.into(),
            r#"{"v":1,"op":"open","files":"/x"}"#.into(),
            r#"{"v":1,"op":"open","wait":"yes","files":[{"path":"/x"}]}"#.into(),
            r#"{"v":1,"op":"open","pane":"abc","files":[{"path":"/x"}]}"#.into(),
            r#"{"v":1,"op":"open","pane":-1,"files":[{"path":"/x"}]}"#.into(),
            r#"{"v":1,"op":"open","extra":1,"files":[{"path":"/x"}]}"#.into(),
            req(r#"[{"path":"relative/x"}]"#),
            req(r#"[{"path":""}]"#),
            req(r#"[{"path":"/x\u0000y"}]"#),
            req(r#"[{"path":"/x","line":0}]"#),
            req(r#"[{"path":"/x","line":-3}]"#),
            req(r#"[{"path":"/x","line":99999999}]"#),
            req(r#"[{"path":123}]"#),
            req(&format!("[{}]", vec![r#"{"path":"/x"}"#; MAX_FILES + 1].join(","))),
            req(&format!("[{{\"path\":\"/{}\"}}]", "a".repeat(MAX_PATH_BYTES))),
        ];
        for b in bad {
            assert!(parse_request(b.as_bytes()).is_err(), "should reject: {b}");
        }
        let huge = vec![b' '; MAX_REQUEST_BYTES + 1];
        assert_eq!(parse_request(&huge), Err("request too large".into()));
    }

    #[test]
    fn term_requests() {
        let r = Request::term("/w".into(), "claude --continue".into(), Some(3));
        assert_eq!(parse_request(r.to_line().as_bytes()).unwrap(), r);
        for bad in [
            r#"{"v":1,"op":"term","cwd":"rel","command":"x"}"#,
            r#"{"v":1,"op":"term","cwd":"/w"}"#,
            r#"{"v":1,"op":"term","cwd":"/w","command":"  "}"#,
            r#"{"v":1,"op":"term","cwd":"/w","command":"a\nb"}"#,
            r#"{"v":1,"op":"term","cwd":"/w","command":"x","wait":true}"#,
            r#"{"v":1,"op":"term","cwd":"/w","command":"x","files":[{"path":"/a"}]}"#,
            r#"{"v":1,"op":"open","cwd":"/w","files":[{"path":"/a"}]}"#,
        ] {
            assert!(parse_request(bad.as_bytes()).is_err(), "should reject: {bad}");
        }
    }

    #[test]
    fn send_requests() {
        let r = Request::send("alice".into(), Some("mt-bot-alice-01".into()), "@/m.md 読んで".into());
        assert_eq!(parse_request(r.to_line().as_bytes()).unwrap(), r);
        let p = Request::send_pane(30064771105, "@/m.md 読んで".into());
        assert_eq!(parse_request(p.to_line().as_bytes()).unwrap(), p);
        for bad in [
            r#"{"v":1,"op":"send","command":"x"}"#,
            r#"{"v":1,"op":"send","bot":"../x","command":"x"}"#,
            r#"{"v":1,"op":"send","bot":"a","command":"a\nb"}"#,
            r#"{"v":1,"op":"send","bot":"a","command":"a\u001b[31m"}"#,
            r#"{"v":1,"op":"send","bot":"a","command":" "}"#,
            r#"{"v":1,"op":"send","bot":"a","session":"","command":"x"}"#,
            r#"{"v":1,"op":"send","bot":"a","command":"x","cwd":"/w"}"#,
            r#"{"v":1,"op":"send","bot":"a","pane":5,"command":"x"}"#,
            r#"{"v":1,"op":"send","pane":5,"session":"s","command":"x"}"#,
            r#"{"v":1,"op":"send","pane":5,"command":"a\nb"}"#,
            r#"{"v":1,"op":"open","bot":"a","files":[{"path":"/a"}]}"#,
        ] {
            assert!(parse_request(bad.as_bytes()).is_err(), "should reject: {bad}");
        }
    }

    #[test]
    fn path_resolution() {
        let cwd = Path::new("/work/proj");
        assert_eq!(resolve_path(cwd, "a.txt"), PathBuf::from("/work/proj/a.txt"));
        assert_eq!(resolve_path(cwd, "./a/../b.txt"), PathBuf::from("/work/proj/b.txt"));
        assert_eq!(resolve_path(cwd, "../x/y"), PathBuf::from("/work/x/y"));
        assert_eq!(resolve_path(cwd, "/etc/hosts"), PathBuf::from("/etc/hosts"));
        assert_eq!(resolve_path(cwd, "日本語 file.md"), PathBuf::from("/work/proj/日本語 file.md"));
        assert_eq!(resolve_path(Path::new("/"), "../../x"), PathBuf::from("/x"));
        // a file that does not exist is fine
        assert_eq!(canon_key(Path::new("/nonexistent-dir-zzz/new.txt")), PathBuf::from("/nonexistent-dir-zzz/new.txt"));
    }

    #[test]
    fn canon_key_resolves_existing_parents() {
        let d = std::env::temp_dir().join(format!("mt-canon-{}", std::process::id()));
        std::fs::create_dir_all(d.join("real")).unwrap();
        let _ = std::os::unix::fs::symlink(d.join("real"), d.join("link"));
        assert_eq!(canon_key(&d.join("link/new.txt")), canon_key(&d.join("real/new.txt")));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn reply_lines() {
        assert_eq!(Reply::ack().to_line(), "{\"ok\":true}\n");
        assert_eq!(Reply::closed().to_line(), "{\"event\":\"closed\"}\n");
        let e: Reply = serde_json::from_str(&Reply::err("x").to_line()).unwrap();
        assert_eq!((e.ok, e.error.as_deref()), (Some(false), Some("x")));
    }
}

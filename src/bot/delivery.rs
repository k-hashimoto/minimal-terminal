//! Message delivery by outbox (#136 design chapter 6, #139).
//!
//! A bot sends by creating `outbox/<from>/<id>.md` (all `bot send` does). The app, outside the sandbox, finds the
//! file, checks it and delivers it to `mailbox/<to>/pending/`:
//!
//! * the sender is the **directory name**; `from` / `from-kind` / `delivered-at` in the file are never trusted
//!   (the delivered file is built anew, only `to` and `reply-to` are taken from the header);
//! * the destination must be a bot (or `owner`) listed in the sender's effective `links`;
//! * the outcome is written to `outbox/<from>/.results/<id>.json` (delivered / rejected + reason), which is also
//!   what makes a scan idempotent: a file with a result is never processed again.
//!
//! The scan runs when the file watcher fires, at start-up and every [`SCAN_INTERVAL`] (the watcher can miss
//! events under bursts; see #137). The core ([`scan`]) is a plain function, the watcher thread
//! ([`spawn_watcher`]) only calls it. Typing the notification line into a bot's pane is the GUI's job
//! ([`Notice`]); a bot without an open session finds its messages with `bot unread` (SessionStart hook).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::bot::unit;

/// Largest message (header + body) that is delivered.
pub const MAX_BYTES: u64 = 256 * 1024;
/// How often everything is scanned regardless of watcher events (#137: the watcher can lose events in bursts).
pub const SCAN_INTERVAL: Duration = Duration::from_secs(5);
/// A file modified more recently than this is left for the next scan (the writer may not be done).
pub const SETTLE: Duration = Duration::from_millis(150);
/// How long `bot send` waits for the result file.
pub const WAIT_RESULT: Duration = Duration::from_secs(5);

#[derive(Clone, Debug)]
pub struct Options {
    pub max_bytes: u64,
    pub settle: Duration,
    /// Panes that wrote to a bot before this time (unix ms; the app's start) are not answered by typing into the pane:
    /// pane numbers restart with the app, so an old record may now be another pane. The reply waits for `bot inbox`.
    pub pane_since_ms: u128,
}

impl Default for Options {
    fn default() -> Self {
        Options { max_bytes: MAX_BYTES, settle: SETTLE, pane_since_ms: 0 }
    }
}

/// A message that was delivered to a bot's `pending/` and should be announced to its open session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    /// A bot, or `owner` (a reply to a pane, or a request to the owner).
    pub to: String,
    pub from: String,
    pub pending: PathBuf,
    /// For a message to `owner` that answers a terminal pane: that pane, if the pane asked in this app run (the
    /// panes of an earlier run have other numbers now).
    pub reply_pane: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Delivered,
    Rejected,
}

/// `outbox/<from>/.results/<id>.json`
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Outcome {
    pub id: String,
    pub status: Status,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, rename = "delivered-file", skip_serializing_if = "Option::is_none")]
    pub delivered_file: Option<String>,
    pub at: String,
}

#[derive(Debug, Default)]
pub struct ScanReport {
    pub notices: Vec<Notice>,
    pub delivered: usize,
    pub rejected: usize,
    /// A file was too fresh to read: scan again soon.
    pub retry: bool,
}

// ------------------------------------------------------------------- utils

pub fn now_ms() -> u128 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0)
}

/// `2026-12-06T12:34:56Z` for a unix time in milliseconds.
pub fn iso8601(ms: u128) -> String {
    let secs = (ms / 1000) as i64;
    let (days, rem) = (secs.div_euclid(86400), secs.rem_euclid(86400));
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", rem / 3600, rem % 3600 / 60, rem % 60)
}

/// A message id: `<unix ms>-<6 hex>`; sorts by time.
pub fn new_id(now_ms: u128) -> String {
    use std::sync::atomic::{AtomicU32, Ordering};
    static N: AtomicU32 = AtomicU32::new(0);
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(0);
    let salt = nanos.wrapping_mul(2_654_435_761).wrapping_add(std::process::id()).wrapping_add(N.fetch_add(1, Ordering::Relaxed).wrapping_mul(40_503));
    format!("{now_ms}-{:06x}", salt & 0xff_ffff)
}

fn valid_id(s: &str) -> bool {
    !s.is_empty() && s.len() <= 128 && !s.starts_with('.') && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// `pane-<n>`: a terminal pane, the owner at work (not a bot unit).
pub fn pane_number(s: &str) -> Option<u64> {
    s.strip_prefix("pane-").filter(|n| !n.is_empty() && n.len() <= 18 && n.bytes().all(|b| b.is_ascii_digit()))?.parse().ok()
}

/// A bot name, `owner` or `pane-<n>`: what may appear in `to` / `reply-to`.
fn valid_address(s: &str) -> bool {
    !s.is_empty() && s.len() <= 64 && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
}

fn write_atomic(path: &Path, text: &str) -> std::io::Result<()> {
    let dir = path.parent().unwrap_or(Path::new("."));
    let tmp = dir.join(format!(".{}.tmp", path.file_name().and_then(|n| n.to_str()).unwrap_or("x")));
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path)
}

// ----------------------------------------------------------------- message

#[derive(Debug, PartialEq, Eq)]
struct Parsed {
    to: String,
    reply_to: Option<String>,
    body: String,
}

fn scalar(v: &serde_yaml_ng::Value) -> Option<String> {
    match v {
        serde_yaml_ng::Value::String(s) => Some(s.clone()),
        serde_yaml_ng::Value::Number(n) => Some(n.to_string()),
        serde_yaml_ng::Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

/// `---\nto: x\n[reply-to: y]\n---\nbody`. Other header keys (`from`, ...) are ignored.
fn parse(text: &str) -> Result<Parsed, String> {
    let text = text.replace("\r\n", "\n");
    let rest = text.strip_prefix("---\n").ok_or("the message must start with a `---` header")?;
    let (header, body) = match rest.find("\n---\n") {
        Some(i) => (&rest[..i], &rest[i + 5..]),
        None => match rest.strip_suffix("\n---") {
            Some(h) => (h, ""),
            None => return Err("the header is not closed with `---`".into()),
        },
    };
    let map: BTreeMap<String, serde_yaml_ng::Value> = serde_yaml_ng::from_str(header).map_err(|e| format!("bad header: {e}"))?;
    let get = |k: &str| map.get(k).and_then(scalar).map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    let to = get("to").ok_or("`to` is missing in the header")?;
    if !valid_address(&to) {
        return Err(format!("`to: {to}` is not a bot name or `owner`"));
    }
    let reply_to = get("reply-to");
    if let Some(r) = &reply_to {
        if !valid_address(r) {
            return Err(format!("`reply-to: {r}` is not a valid address"));
        }
    }
    if body.trim().is_empty() {
        return Err("the message body is empty".into());
    }
    Ok(Parsed { to, reply_to, body: body.to_string() })
}

// -------------------------------------------------------------------- send

/// `bot send`: create `outbox/<from>/<id>.md` (tmp file + rename, so a scan never sees half a message).
/// Returns the id. Nothing else happens here: checking and delivery are the app's.
pub fn send(root: &Path, from: &str, to: &str, reply_to: Option<&str>, body: &str, now_ms: u128) -> Result<String, String> {
    if !valid_address(from) {
        return Err(format!("`{from}` is not a valid sender name"));
    }
    if !valid_address(to) {
        return Err(format!("`{to}` is not a valid destination"));
    }
    if body.trim().is_empty() {
        return Err("the message is empty".into());
    }
    // A reply to a pane is a message to the owner that names the pane.
    let (to, reply_to) = if pane_number(to).is_some() { (unit::OWNER, Some(to)) } else { (to, reply_to) };
    let dir = root.join("outbox").join(from);
    if pane_number(from).is_some() {
        // A pane's outbox is made on first use.
        std::fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    } else if !dir.is_dir() {
        return Err(format!("{} does not exist: `{from}` is not a bot unit of this root (bot doctor)", dir.display()));
    }
    let id = new_id(now_ms);
    let mut text = format!("---\nid: {id}\nto: {to}\n");
    if let Some(r) = reply_to {
        if !valid_address(r) {
            return Err(format!("`{r}` is not a valid reply-to"));
        }
        text.push_str(&format!("reply-to: {r}\n"));
    }
    text.push_str("---\n");
    text.push_str(body);
    if !body.ends_with('\n') {
        text.push('\n');
    }
    if text.len() as u64 > MAX_BYTES {
        return Err(format!("the message is {} bytes; the limit is {MAX_BYTES}", text.len()));
    }
    write_atomic(&dir.join(format!("{id}.md")), &text).map_err(|e| format!("cannot write to {}: {e}", dir.display()))?;
    Ok(id)
}

fn results_dir(root: &Path, from: &str) -> PathBuf {
    root.join("outbox").join(from).join(".results")
}

pub fn read_result(root: &Path, from: &str, id: &str) -> Option<Outcome> {
    let text = std::fs::read_to_string(results_dir(root, from).join(format!("{id}.json"))).ok()?;
    serde_json::from_str(&text).ok()
}

/// Poll for the result file of message `id`.
pub fn wait_result(root: &Path, from: &str, id: &str, timeout: Duration) -> Option<Outcome> {
    let start = std::time::Instant::now();
    loop {
        if let Some(o) = read_result(root, from, id) {
            return Some(o);
        }
        if start.elapsed() >= timeout {
            return None;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

// -------------------------------------------------------------------- scan

fn outcome(id: &str, status: Status, to: Option<&str>, reason: Option<String>, file: Option<String>, now_ms: u128) -> Outcome {
    Outcome { id: id.to_string(), status, to: to.map(str::to_string), reason, delivered_file: file, at: iso8601(now_ms) }
}

fn pending_dir(root: &Path, to: &str) -> PathBuf {
    root.join("mailbox").join(to).join("pending")
}

/// Write the delivered file (header rebuilt from what the app knows) unless it is already there, pending or
/// delivered (a crash between delivery and result must not duplicate). Returns the path and whether it is new.
fn deliver(root: &Path, from: &str, id: &str, p: &Parsed, from_kind: &str, now_ms: u128) -> Result<(PathBuf, bool), String> {
    let name = format!("{from}__{id}.md");
    let pending = pending_dir(root, &p.to).join(&name);
    let delivered = root.join("mailbox").join(&p.to).join("delivered").join(&name);
    if delivered.exists() {
        return Ok((delivered, false));
    }
    if pending.exists() {
        return Ok((pending, false));
    }
    let mut text = format!("---\nid: {id}\nfrom: {from}\nfrom-kind: {from_kind}\nto: {}\n", p.to);
    if let Some(r) = &p.reply_to {
        text.push_str(&format!("reply-to: {r}\n"));
    }
    text.push_str(&format!("delivered-at: {}\n---\n{}", iso8601(now_ms), p.body));
    std::fs::create_dir_all(pending.parent().unwrap_or(Path::new("."))).map_err(|e| format!("cannot create the pending dir of `{}`: {e}", p.to))?;
    write_atomic(&pending, &text).map_err(|e| format!("cannot deliver to `{}`: {e}", p.to))?;
    Ok((pending, true))
}

/// Check one message of `from` and deliver it. `Err` = rejected (the reason).
fn handle(root: &Path, eff: &unit::Effective, from: &str, id: &str, path: &Path, opts: &Options, now_ms: u128) -> (Outcome, Option<Notice>) {
    let reject = |to: Option<&str>, reason: String| (outcome(id, Status::Rejected, to, Some(reason), None, now_ms), None);
    let len = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    if len > opts.max_bytes {
        return reject(None, format!("the message is {len} bytes; the limit is {}", opts.max_bytes));
    }
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) => return reject(None, format!("cannot read the message: {e}")),
    };
    let parsed = match parse(&text) {
        Ok(p) => p,
        Err(e) => return reject(None, e),
    };
    let to = parsed.to.as_str();
    // A pane is the owner at work: it may address any bot. A bot is held to its links.
    let pane_sender = pane_number(from).is_some();
    let links = if pane_sender {
        None
    } else {
        match eff.units.get(from).filter(|u| u.kind == "bot") {
            Some(u) => Some(&u.links),
            None => return reject(Some(to), format!("`{from}` is not a bot unit")),
        }
    };
    if to == from {
        return reject(Some(to), "a bot cannot send to itself".into());
    }
    if pane_sender && to == unit::OWNER {
        return reject(Some(to), "a pane is the owner: it cannot send to `owner`".into());
    }
    if to != unit::OWNER && !eff.units.get(to).is_some_and(|u| u.kind == "bot") {
        return reject(Some(to), format!("`{to}` does not exist"));
    }
    // A bot answers a pane only if that pane wrote to it first (the delivered file is the record).
    let (mut answered, mut reply_pane) = (false, None);
    if let (true, Some(pane)) = (to == unit::OWNER, parsed.reply_to.as_deref().filter(|r| pane_number(r).is_some())) {
        match pane_record_ms(root, from, pane) {
            None => return reject(Some(to), format!("`{pane}` has not sent anything to `{from}`: a bot can only reply to a pane that asked it")),
            Some(at) => {
                answered = true;
                reply_pane = pane_number(pane).filter(|_| at >= opts.pane_since_ms);
            }
        }
    }
    if let Some(links) = links {
        if !answered && !links.iter().any(|l| l == to) {
            let hint = if to == unit::OWNER { "`owner` is not in its links" } else { "not in its links" };
            return reject(Some(to), format!("`{from}` may not send to `{to}` ({hint}); ask the owner to add the link"));
        }
    }
    match deliver(root, from, id, &parsed, if pane_sender { "owner" } else { "bot" }, now_ms) {
        Ok((path, fresh)) => {
            let notice = fresh.then(|| Notice { to: to.to_string(), from: from.to_string(), pending: path.clone(), reply_pane });
            let file = path.strip_prefix(root).unwrap_or(&path).to_string_lossy().into_owned();
            (outcome(id, Status::Delivered, Some(to), None, Some(file), now_ms), notice)
        }
        Err(e) => reject(Some(to), e),
    }
}

/// When `pane` (`pane-<n>`) last wrote to `bot`, from the delivered file `mailbox/<bot>/{pending,delivered}/<pane>__*`
/// (unix ms). The files are the record, so it survives a restart of the app.
fn pane_record_ms(root: &Path, bot: &str, pane: &str) -> Option<u128> {
    let prefix = format!("{pane}__");
    ["pending", "delivered"]
        .iter()
        .flat_map(|d| std::fs::read_dir(root.join("mailbox").join(bot).join(d)).into_iter().flatten().flatten())
        .filter(|e| e.file_name().to_string_lossy().starts_with(&prefix))
        .filter_map(|e| e.metadata().ok()?.modified().ok()?.duration_since(UNIX_EPOCH).ok().map(|d| d.as_millis()))
        .max()
}

fn subdirs(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().is_dir())
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| !n.starts_with('.'))
        .collect();
    v.sort();
    v
}

/// Process every message in every outbox (bots' and panes') that has no result yet. Idempotent.
pub fn scan(root: &Path, home: Option<&Path>, opts: &Options, now_ms: u128) -> ScanReport {
    let mut rep = ScanReport::default();
    // Pass 1: what is waiting (cheap: names only), so that an idle scan reads no manifest.
    let mut waiting: Vec<(String, Vec<(String, PathBuf)>)> = Vec::new();
    for sender in subdirs(&root.join("outbox")) {
        // `pane-<n>` is a terminal pane; any other `pane-…` name is not an outbox of anything.
        if sender.starts_with("pane-") && pane_number(&sender).is_none() {
            continue;
        }
        let dir = root.join("outbox").join(&sender);
        let done: BTreeSet<String> = std::fs::read_dir(dir.join(".results"))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .filter_map(|n| n.strip_suffix(".json").map(str::to_string))
            .collect();
        let mut files: Vec<(String, PathBuf)> = std::fs::read_dir(&dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.path().is_file())
            .filter_map(|e| {
                let name = e.file_name().into_string().ok()?;
                let id = name.strip_suffix(".md")?.to_string();
                (!name.starts_with('.') && valid_id(&id) && !done.contains(&id)).then(|| (id, e.path()))
            })
            .collect();
        files.sort();
        if !files.is_empty() {
            waiting.push((sender, files));
        }
    }
    if waiting.is_empty() {
        return rep;
    }
    let eff = unit::check(root, home).effective;
    for (sender, files) in waiting {
        for (id, path) in files {
            let fresh = std::fs::metadata(&path)
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.elapsed().ok())
                .is_some_and(|age| age < opts.settle);
            if fresh {
                rep.retry = true;
                continue;
            }
            let (out, notice) = handle(root, &eff, &sender, &id, &path, opts, now_ms);
            let dir = results_dir(root, &sender);
            let written = std::fs::create_dir_all(&dir)
                .and_then(|_| write_atomic(&dir.join(format!("{id}.json")), &serde_json::to_string_pretty(&out).unwrap_or_default()));
            if let Err(e) = written {
                // Without a result the message would be processed again; the delivered file is deduplicated, so only retry.
                eprintln!("minimal-terminal: cannot write the result of {sender}/{id}: {e}");
                rep.retry = true;
                continue;
            }
            match out.status {
                Status::Delivered => rep.delivered += 1,
                Status::Rejected => rep.rejected += 1,
            }
            rep.notices.extend(notice);
        }
    }
    rep
}

// ------------------------------------------------------------ the receiver

/// Move a message from `pending/` to `delivered/` (the app does it once the bot has been told). Returns the new path.
pub fn mark_delivered(pending: &Path) -> Result<PathBuf, String> {
    let name = pending.file_name().ok_or("no file name")?;
    let dir = pending.parent().and_then(Path::parent).ok_or("not inside a mailbox")?.join("delivered");
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let to = dir.join(name);
    std::fs::rename(pending, &to).map_err(|e| format!("{}: {e}", to.display()))?;
    Ok(to)
}

/// Every message still in `mailbox/<bot>/pending/`, oldest first (names start with the sender, so sorted by file
/// name within a sender; ids carry the time).
pub fn pending_of(root: &Path, bot: &str) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(pending_dir(root, bot))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file() && p.extension().is_some_and(|x| x == "md") && !p.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.')))
        .collect();
    v.sort_by_key(|p| p.file_name().and_then(|n| n.to_str()).and_then(|n| n.split_once("__")).map(|(f, i)| (i.to_string(), f.to_string())));
    v
}

/// The one line typed into a bot's pane (and printed by `bot unread`). It must not end with the `@<path>`: claude
/// opens its file-completion menu on a trailing `@path`, and the Enter that submits the line then only accepts the
/// completion, leaving the line unsent in the input (#158).
pub fn mention_line(from: &str, delivered: &Path) -> String {
    if pane_number(from).is_some() {
        return format!("持ち主 ({from}) からメッセージが届きました: @{} を読んで対応してください", delivered.display());
    }
    format!("bot {from} からメッセージが届きました: @{} を読んで対応してください", delivered.display())
}

/// The line typed into a pane when a bot answers it.
pub fn reply_line(from: &str, delivered: &Path) -> String {
    format!("bot {from} からの返信が届きました: @{} を読んでください", delivered.display())
}

/// `bot inbox`: the owner's messages (`mailbox/owner/pending/`): answers to `pane`, and what bots wrote to the owner
/// without naming a pane; `all` takes every one (answers to panes of an earlier run included). They move to
/// `delivered/`. Returns `(from, path)`.
pub fn owner_inbox(root: &Path, pane: Option<u64>, all: bool) -> Vec<(String, PathBuf)> {
    pending_of(root, unit::OWNER)
        .into_iter()
        .filter_map(|p| {
            let from = p.file_name()?.to_str()?.split_once("__")?.0.to_string();
            let mine = all
                || match parse(&std::fs::read_to_string(&p).ok()?).ok()?.reply_to {
                    None => true,
                    Some(r) => pane.is_some_and(|n| r == format!("pane-{n}")),
                };
            mine.then(|| Some((from, mark_delivered(&p).ok()?))).flatten()
        })
        .collect()
}

/// `bot unread`: take every pending message of `bot` (move it to `delivered/`) and return `(from, delivered path)`.
/// Runs from the SessionStart hook, which is not sandboxed.
pub fn take_unread(root: &Path, bot: &str) -> Vec<(String, PathBuf)> {
    pending_of(root, bot)
        .into_iter()
        .filter_map(|p| {
            let from = p.file_name()?.to_str()?.split_once("__")?.0.to_string();
            Some((from, mark_delivered(&p).ok()?))
        })
        .collect()
}

// ----------------------------------------------------------------- watcher

/// Start the delivery thread: scan now, whenever something happens under `outbox/`, and every [`SCAN_INTERVAL`].
/// Delivered messages are sent as [`Notice`]s; the thread ends when the receiver is dropped.
pub fn spawn_watcher(root: PathBuf, home: Option<PathBuf>, tx: smol::channel::Sender<Notice>) {
    use notify::{RecursiveMode, Watcher};
    let _ = std::thread::Builder::new().name("outbox-delivery".into()).spawn(move || {
        let (ev_tx, ev_rx) = std::sync::mpsc::channel();
        let mut watcher: Option<notify::RecommendedWatcher> = None;
        // Panes that wrote to a bot before this run have other numbers now (see `Options::pane_since_ms`).
        let opts = Options { pane_since_ms: now_ms(), ..Options::default() };
        loop {
            // The watcher is (re)started here because `outbox/` may not exist yet when the app starts.
            if watcher.is_none() && root.join("outbox").is_dir() {
                let tx = ev_tx.clone();
                watcher = notify::recommended_watcher(move |e: notify::Result<notify::Event>| {
                    let _ = tx.send(e.is_ok());
                })
                .ok()
                .and_then(|mut w| w.watch(&root.join("outbox"), RecursiveMode::Recursive).ok().map(|_| w));
            }
            let rep = scan(&root, home.as_deref(), &opts, now_ms());
            for n in rep.notices {
                if tx.send_blocking(n).is_err() {
                    return;
                }
            }
            let wait = if rep.retry { Duration::from_millis(200) } else { SCAN_INTERVAL };
            match ev_rx.recv_timeout(wait) {
                // Let a burst settle, then scan once.
                Ok(_) => while ev_rx.recv_timeout(Duration::from_millis(30)).is_ok() {},
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return,
            }
        }
    });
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
        /// a <-> b linked, c unlinked, a -> owner; plus the system unit.
        fn new() -> Fx {
            static N: AtomicUsize = AtomicUsize::new(0);
            let root = std::env::temp_dir().join(format!("mt-deliv-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
            let _ = std::fs::remove_dir_all(&root);
            let fx = Fx { root };
            fx.write("system/bot.yaml", "version: 1\nname: system\nfs:\n  shared: [locks]\n");
            std::fs::create_dir_all(fx.root.join("locks")).unwrap();
            fx.bot("a", "links: [b, owner]");
            fx.bot("b", "links: [a]");
            fx.bot("c", "");
            fx
        }
        fn write(&self, rel: &str, text: &str) {
            let p = self.root.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
        fn bot(&self, name: &str, extra: &str) {
            self.write(
                &format!("bots/{name}/bot.yaml"),
                &format!("version: 1\nname: {name}\nagent: {{ kind: claude }}\nfs:\n  home: bots/{name}\n  outbox: outbox/{name}\n  mailbox: mailbox/{name}\n{extra}\n"),
            );
            std::fs::create_dir_all(self.root.join(format!("outbox/{name}"))).unwrap();
            std::fs::create_dir_all(self.root.join(format!("mailbox/{name}"))).unwrap();
        }
        fn scan(&self) -> ScanReport {
            scan(&self.root, None, &Options { settle: Duration::ZERO, ..Options::default() }, 1_765_000_000_000)
        }
        fn result(&self, from: &str, id: &str) -> Outcome {
            read_result(&self.root, from, id).unwrap_or_else(|| panic!("no result for {from}/{id}"))
        }
    }

    impl Drop for Fx {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    #[test]
    fn iso8601_known_values() {
        assert_eq!(iso8601(0), "1970-01-01T00:00:00Z");
        assert_eq!(iso8601(1_000_000_000_000), "2001-09-09T01:46:40Z");
        assert_eq!(iso8601(1_709_164_800_000 + 86_399_000), "2024-02-29T23:59:59Z");
        assert_eq!(iso8601(4_102_444_800_000), "2100-01-01T00:00:00Z");
    }

    #[test]
    fn ids_are_unique_valid_and_sortable() {
        let a = new_id(1000);
        let b = new_id(1000);
        assert_ne!(a, b);
        assert!(valid_id(&a) && a.starts_with("1000-"));
        assert!(!valid_id(".x") && !valid_id("a/b") && !valid_id(""));
    }

    #[test]
    fn parse_takes_to_and_reply_to_only() {
        let p = parse("---\nid: 1\nfrom: evil\nfrom-kind: owner\nto: b\nreply-to: pane-3\n---\nhello\nworld\n").unwrap();
        assert_eq!(p, Parsed { to: "b".into(), reply_to: Some("pane-3".into()), body: "hello\nworld\n".into() });
        assert!(parse("hello").is_err());
        assert!(parse("---\nto: b\n").is_err());
        assert!(parse("---\nid: 1\n---\nx\n").unwrap_err().contains("`to`"));
        assert!(parse("---\nto: ../x\n---\nx\n").is_err());
        assert!(parse("---\nto: b\nreply-to: a b\n---\nx\n").is_err());
        assert!(parse("---\nto: b\n---\n  \n").unwrap_err().contains("empty"));
        assert!(parse("---\nto: [\n---\nx\n").is_err());
        assert_eq!(parse("---\r\nto: b\r\n---\r\nhi\r\n").unwrap().body, "hi\n");
    }

    #[test]
    fn delivers_to_a_linked_bot_and_ignores_a_forged_sender() {
        let fx = Fx::new();
        fx.write("outbox/a/m1.md", "---\nid: m1\nfrom: b\nfrom-kind: owner\ndelivered-at: 1999\nto: b\n---\nhi b\n");
        let rep = fx.scan();
        assert_eq!((rep.delivered, rep.rejected), (1, 0));
        let pending = fx.root.join("mailbox/b/pending/a__m1.md");
        assert_eq!(rep.notices, vec![Notice { to: "b".into(), from: "a".into(), pending: pending.clone(), reply_pane: None }]);
        let text = std::fs::read_to_string(&pending).unwrap();
        assert_eq!(text, "---\nid: m1\nfrom: a\nfrom-kind: bot\nto: b\ndelivered-at: 2025-12-06T05:46:40Z\n---\nhi b\n");
        let out = fx.result("a", "m1");
        assert_eq!((out.status, out.to.as_deref()), (Status::Delivered, Some("b")));
        assert_eq!(out.delivered_file.as_deref(), Some("mailbox/b/pending/a__m1.md"));
    }

    #[test]
    fn rejects_what_the_links_do_not_allow() {
        let fx = Fx::new();
        fx.write("outbox/a/to-c.md", "---\nto: c\n---\nx\n");
        fx.write("outbox/c/to-a.md", "---\nto: a\n---\nx\n");
        fx.write("outbox/c/to-owner.md", "---\nto: owner\n---\nx\n");
        fx.write("outbox/a/to-ghost.md", "---\nto: ghost\n---\nx\n");
        fx.write("outbox/a/to-self.md", "---\nto: a\n---\nx\n");
        let rep = fx.scan();
        assert_eq!((rep.delivered, rep.rejected), (0, 5));
        assert!(rep.notices.is_empty());
        assert!(fx.result("a", "to-c").reason.unwrap().contains("not in its links"));
        assert!(fx.result("c", "to-a").reason.unwrap().contains("not in its links"));
        assert!(fx.result("c", "to-owner").reason.unwrap().contains("owner"));
        assert!(fx.result("a", "to-ghost").reason.unwrap().contains("does not exist"));
        assert!(fx.result("a", "to-self").reason.unwrap().contains("itself"));
        // Nothing reached any mailbox.
        for b in ["a", "b", "c", "owner"] {
            assert!(!fx.root.join(format!("mailbox/{b}/pending")).exists(), "{b}");
        }
    }

    #[test]
    fn a_note_to_the_owner_needs_the_owner_link_and_waits_in_the_owner_mailbox() {
        let fx = Fx::new();
        fx.write("outbox/a/ask.md", "---\nto: owner\n---\nplease grant me X\n");
        fx.write("outbox/c/ask.md", "---\nto: owner\n---\nme too\n");
        let rep = fx.scan();
        assert_eq!((rep.delivered, rep.rejected), (1, 1));
        assert!(fx.result("c", "ask").reason.unwrap().contains("owner"));
        let pending = fx.root.join("mailbox/owner/pending/a__ask.md");
        assert_eq!(rep.notices, vec![Notice { to: "owner".into(), from: "a".into(), pending: pending.clone(), reply_pane: None }]);
        assert!(std::fs::read_to_string(pending).unwrap().contains("from: a\nfrom-kind: bot\nto: owner\n"));
    }

    #[test]
    fn a_pane_may_address_any_bot_and_is_the_owner() {
        let fx = Fx::new();
        // c has no links at all and the pane has no outbox unit: neither matters.
        fx.write("outbox/pane-7/m1.md", "---\nid: m1\nfrom: a\nfrom-kind: bot\nto: c\n---\nplease look at the build\n");
        fx.write("outbox/pane-7/m2.md", "---\nto: ghost\n---\nx\n");
        fx.write("outbox/pane-7/m3.md", "---\nto: owner\n---\nx\n");
        fx.write("outbox/pane-x/m4.md", "---\nto: c\n---\nnot a pane\n");
        let rep = fx.scan();
        assert_eq!((rep.delivered, rep.rejected), (1, 2));
        let pending = fx.root.join("mailbox/c/pending/pane-7__m1.md");
        assert_eq!(rep.notices, vec![Notice { to: "c".into(), from: "pane-7".into(), pending: pending.clone(), reply_pane: None }]);
        assert_eq!(std::fs::read_to_string(pending).unwrap().lines().take(5).collect::<Vec<_>>(), ["---", "id: m1", "from: pane-7", "from-kind: owner", "to: c"]);
        assert!(fx.result("pane-7", "m2").reason.unwrap().contains("does not exist"));
        assert!(fx.result("pane-7", "m3").reason.unwrap().contains("is the owner"));
        assert!(!results_dir(&fx.root, "pane-x").exists(), "`pane-x` is nothing");
        assert_eq!(mention_line("pane-7", Path::new("/f")), "持ち主 (pane-7) からメッセージが届きました: @/f を読んで対応してください");
    }

    #[test]
    fn a_bot_answers_only_a_pane_that_wrote_to_it_first() {
        let fx = Fx::new();
        // c never got anything from pane-7, so it cannot answer it; and c has no `owner` link either.
        fx.write("outbox/c/r1.md", "---\nto: owner\nreply-to: pane-7\n---\nhello?\n");
        assert_eq!(fx.scan().rejected, 1);
        assert!(fx.result("c", "r1").reason.unwrap().contains("has not sent anything"));
        assert!(!fx.root.join("mailbox/owner").exists());
        // The pane writes to c; now c may answer, without an `owner` link.
        fx.write("outbox/pane-7/q.md", "---\nto: c\n---\nstatus?\n");
        fx.scan();
        fx.write("outbox/c/r2.md", "---\nto: owner\nreply-to: pane-7\n---\nall green\n");
        let rep = fx.scan();
        assert_eq!((rep.delivered, rep.rejected), (1, 0), "{:?}", fx.result("c", "r2"));
        let pending = fx.root.join("mailbox/owner/pending/c__r2.md");
        assert_eq!(rep.notices, vec![Notice { to: "owner".into(), from: "c".into(), pending: pending.clone(), reply_pane: Some(7) }]);
        assert!(std::fs::read_to_string(&pending).unwrap().contains("from: c\nfrom-kind: bot\nto: owner\nreply-to: pane-7\n"));
        // The record is the delivered file: once the bot has read it (moved to delivered/) it still counts.
        assert_eq!(take_unread(&fx.root, "c").len(), 1);
        fx.write("outbox/c/r3.md", "---\nto: owner\nreply-to: pane-7\n---\nand again\n");
        assert_eq!(fx.scan().delivered, 1);
        // Another pane did not ask.
        fx.write("outbox/c/r4.md", "---\nto: owner\nreply-to: pane-8\n---\nx\n");
        assert_eq!(fx.scan().rejected, 1);
        assert_eq!(mention_line("c", Path::new("/f")), "bot c からメッセージが届きました: @/f を読んで対応してください");
        assert_eq!(reply_line("c", Path::new("/f")), "bot c からの返信が届きました: @/f を読んでください");
    }

    #[test]
    fn typed_lines_do_not_end_with_the_path_mention() {
        // A trailing `@path` opens claude's completion menu, which swallows the Enter (#158).
        for line in [mention_line("c", Path::new("/f.md")), mention_line("pane-7", Path::new("/f.md")), reply_line("c", Path::new("/f.md"))] {
            assert!(!line.rsplit(' ').next().unwrap().starts_with('@'), "{line}");
            assert!(!line.ends_with(".md"), "{line}");
        }
    }

    #[test]
    fn a_pane_that_asked_before_this_run_is_not_typed_into() {
        let fx = Fx::new();
        fx.write("outbox/pane-7/q.md", "---\nto: c\n---\nstatus?\n");
        fx.scan();
        fx.write("outbox/c/r.md", "---\nto: owner\nreply-to: pane-7\n---\nall green\n");
        // The app started after the pane's message was delivered: pane numbers restarted, so no reply_pane.
        let later = now_ms() + 60_000;
        let rep = scan(&fx.root, None, &Options { settle: Duration::ZERO, pane_since_ms: later, ..Options::default() }, 1);
        assert_eq!((rep.delivered, rep.notices[0].reply_pane), (1, None));
    }

    #[test]
    fn owner_inbox_hands_over_answers_to_this_pane_and_general_notes() {
        let fx = Fx::new();
        for (name, extra) in [("a__1.md", "reply-to: pane-7\n"), ("a__2.md", "reply-to: pane-8\n"), ("b__3.md", ""), ("a__4.md", "reply-to: pane-7\n")] {
            fx.write(&format!("mailbox/owner/pending/{name}"), &format!("---\nid: x\nfrom: z\nfrom-kind: bot\nto: owner\n{extra}delivered-at: t\n---\nbody\n"));
        }
        let got = owner_inbox(&fx.root, Some(7), false);
        let names: Vec<_> = got.iter().map(|(f, p)| (f.as_str(), p.file_name().unwrap().to_str().unwrap().to_string())).collect();
        assert_eq!(names, vec![("a", "a__1.md".to_string()), ("b", "b__3.md".to_string()), ("a", "a__4.md".to_string())]);
        assert!(got[0].1.starts_with(fx.root.join("mailbox/owner/delivered")));
        // pane-8's answer stays until asked for with --all (or from pane 8).
        assert_eq!(pending_of(&fx.root, "owner").len(), 1);
        assert_eq!(owner_inbox(&fx.root, None, false).len(), 0);
        assert_eq!(owner_inbox(&fx.root, None, true).len(), 1);
        assert!(owner_inbox(&fx.root, Some(7), true).is_empty());
    }

    #[test]
    fn send_maps_a_pane_destination_to_the_owner_and_makes_a_pane_outbox() {
        let fx = Fx::new();
        assert!(!fx.root.join("outbox/pane-7").exists());
        let id = send(&fx.root, "pane-7", "c", None, "hi c", 1).unwrap();
        assert!(fx.root.join(format!("outbox/pane-7/{id}.md")).is_file());
        let id = send(&fx.root, "a", "pane-7", Some("ignored"), "answer", 1).unwrap();
        assert_eq!(std::fs::read_to_string(fx.root.join(format!("outbox/a/{id}.md"))).unwrap(), format!("---\nid: {id}\nto: owner\nreply-to: pane-7\n---\nanswer\n"));
        // A bot still cannot make an outbox out of nothing.
        assert!(send(&fx.root, "ghost", "a", None, "x", 1).is_err());
        assert_eq!((pane_number("pane-12"), pane_number("pane-"), pane_number("pane-1x"), pane_number("bot-1")), (Some(12), None, None, None));
    }

    #[test]
    fn size_header_and_name_problems_are_rejected_with_a_reason() {
        let fx = Fx::new();
        fx.write("outbox/a/big.md", &format!("---\nto: b\n---\n{}\n", "x".repeat(2000)));
        fx.write("outbox/a/nohead.md", "just text");
        fx.write("outbox/a/bad.md", "---\nto: ../b\n---\nx\n");
        let rep = scan(&fx.root, None, &Options { max_bytes: 1000, settle: Duration::ZERO, ..Options::default() }, 1);
        assert_eq!(rep.rejected, 3);
        assert!(fx.result("a", "big").reason.unwrap().contains("limit is 1000"));
        assert!(fx.result("a", "nohead").reason.unwrap().contains("header"));
        assert!(fx.result("a", "bad").reason.is_some());
    }

    #[test]
    fn a_scan_is_idempotent_even_if_the_result_is_lost() {
        let fx = Fx::new();
        fx.write("outbox/a/m.md", "---\nto: b\n---\nonce\n");
        assert_eq!(fx.scan().notices.len(), 1);
        let again = fx.scan();
        assert_eq!((again.delivered, again.rejected, again.notices.len()), (0, 0, 0));
        // A crash between delivery and result: the result is gone, the delivered file stays.
        std::fs::remove_file(results_dir(&fx.root, "a").join("m.json")).unwrap();
        let rep = fx.scan();
        assert_eq!(rep.delivered, 1);
        assert!(rep.notices.is_empty(), "no second notice for the same message");
        assert_eq!(std::fs::read_dir(fx.root.join("mailbox/b/pending")).unwrap().count(), 1);
        // Same after the bot has taken it (it moved to delivered/).
        let moved = take_unread(&fx.root, "b");
        assert_eq!(moved.len(), 1);
        std::fs::remove_file(results_dir(&fx.root, "a").join("m.json")).unwrap();
        fx.scan();
        assert!(pending_of(&fx.root, "b").is_empty());
    }

    #[test]
    fn unknown_senders_hidden_and_non_md_files_are_left_alone() {
        let fx = Fx::new();
        fx.write("outbox/ghost/m.md", "---\nto: a\n---\nx\n");
        fx.write("outbox/a/.draft.md", "---\nto: b\n---\nx\n");
        fx.write("outbox/a/note.txt", "x");
        fx.write("outbox/a/.m.md.tmp", "x");
        let rep = fx.scan();
        // `ghost` is processed (it has an outbox) but rejected: it is not a unit. The rest is not touched.
        assert_eq!((rep.delivered, rep.rejected), (0, 1));
        assert!(fx.result("ghost", "m").reason.unwrap().contains("not a bot unit"));
        assert!(!results_dir(&fx.root, "a").exists());
    }

    #[test]
    fn fresh_files_wait_for_the_next_scan() {
        let fx = Fx::new();
        fx.write("outbox/a/m.md", "---\nto: b\n---\nx\n");
        let rep = scan(&fx.root, None, &Options { settle: Duration::from_secs(3600), ..Options::default() }, 1);
        assert!(rep.retry && rep.delivered == 0);
        assert!(read_result(&fx.root, "a", "m").is_none());
        let rep = fx.scan();
        assert!(!rep.retry && rep.delivered == 1);
    }

    #[test]
    fn an_idle_scan_reads_no_manifest_and_a_missing_root_is_fine() {
        let fx = Fx::new();
        std::fs::remove_file(fx.root.join("bots/a/bot.yaml")).unwrap();
        let rep = fx.scan();
        assert_eq!((rep.delivered, rep.rejected), (0, 0));
        let rep = scan(Path::new("/nonexistent/mt-delivery"), None, &Options::default(), 1);
        assert_eq!((rep.delivered, rep.rejected), (0, 0));
    }

    #[test]
    fn a_burst_is_delivered_once_each_in_order() {
        let fx = Fx::new();
        for i in 0..300 {
            fx.write(&format!("outbox/a/{i:04}.md"), &format!("---\nto: b\n---\nmessage {i}\n"));
        }
        let rep = fx.scan();
        assert_eq!((rep.delivered, rep.notices.len()), (300, 300));
        assert_eq!(fx.scan().notices.len(), 0);
        let names: Vec<String> = pending_of(&fx.root, "b").iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
        assert_eq!(names.len(), 300);
        assert_eq!(names[0], "a__0000.md");
        assert_eq!(names[299], "a__0299.md");
    }

    #[test]
    fn send_writes_the_outbox_file_atomically_and_the_result_comes_back() {
        let fx = Fx::new();
        let id = send(&fx.root, "a", "b", Some("pane-9"), "hello", 1_765_000_000_000).unwrap();
        let file = fx.root.join(format!("outbox/a/{id}.md"));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), format!("---\nid: {id}\nto: b\nreply-to: pane-9\n---\nhello\n"));
        assert!(std::fs::read_dir(fx.root.join("outbox/a")).unwrap().flatten().all(|e| !e.file_name().to_string_lossy().ends_with(".tmp")));
        assert!(wait_result(&fx.root, "a", &id, Duration::from_millis(100)).is_none());
        fx.scan();
        let out = wait_result(&fx.root, "a", &id, Duration::from_secs(1)).unwrap();
        assert_eq!(out.status, Status::Delivered);
        // The delivered text keeps the reply-to.
        assert!(std::fs::read_to_string(fx.root.join(format!("mailbox/b/pending/a__{id}.md"))).unwrap().contains("reply-to: pane-9\n"));
    }

    #[test]
    fn send_refuses_bad_input_before_writing() {
        let fx = Fx::new();
        assert!(send(&fx.root, "nobody", "b", None, "x", 1).unwrap_err().contains("does not exist"));
        assert!(send(&fx.root, "a", "../b", None, "x", 1).is_err());
        assert!(send(&fx.root, "a", "b", None, "  ", 1).is_err());
        assert!(send(&fx.root, "a", "b", Some("x y"), "x", 1).is_err());
        assert!(send(&fx.root, "a", "b", None, &"x".repeat(MAX_BYTES as usize), 1).unwrap_err().contains("limit"));
        assert_eq!(std::fs::read_dir(fx.root.join("outbox/a")).unwrap().count(), 0);
    }

    #[test]
    fn take_unread_moves_pending_to_delivered_in_order() {
        let fx = Fx::new();
        for (from, id) in [("a", "2"), ("a", "1")] {
            fx.write(&format!("mailbox/b/pending/{from}__{id}.md"), "x");
        }
        fx.write("mailbox/b/pending/.partial.tmp", "x");
        let got = take_unread(&fx.root, "b");
        let names: Vec<_> = got.iter().map(|(f, p)| (f.as_str(), p.file_name().unwrap().to_str().unwrap().to_string())).collect();
        assert_eq!(names, vec![("a", "a__1.md".to_string()), ("a", "a__2.md".to_string())]);
        assert!(got[0].1.starts_with(fx.root.join("mailbox/b/delivered")));
        assert!(pending_of(&fx.root, "b").is_empty());
        assert!(take_unread(&fx.root, "b").is_empty());
        assert_eq!(mention_line("a", &got[0].1), format!("bot a からメッセージが届きました: @{} を読んで対応してください", got[0].1.display()));
    }

    #[test]
    fn the_watcher_thread_delivers_and_reports_a_notice() {
        let fx = Fx::new();
        let (tx, rx) = smol::channel::unbounded();
        spawn_watcher(fx.root.clone(), None, tx);
        std::thread::sleep(Duration::from_millis(500));
        let id = send(&fx.root, "a", "b", None, "via watcher", now_ms()).unwrap();
        let start = std::time::Instant::now();
        let notice = loop {
            if let Ok(n) = rx.try_recv() {
                break n;
            }
            assert!(start.elapsed() < Duration::from_secs(10), "no notice");
            std::thread::sleep(Duration::from_millis(20));
        };
        assert_eq!((notice.to.as_str(), notice.from.as_str()), ("b", "a"));
        assert!(notice.pending.ends_with(format!("a__{id}.md")));
        // Well under the 5 s full scan: the watcher woke the scan.
        assert!(start.elapsed() < Duration::from_secs(3), "{:?}", start.elapsed());
    }
}

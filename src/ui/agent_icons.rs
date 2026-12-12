//! Sidebar group icons: which AI agent CLI (Claude Code, Antigravity, ...) runs in a group.
//!
//! Detection: the foreground process group of each terminal pane's PTY (`tcgetpgrp`) is
//! listed and every member's executable / command line is read (macOS: `proc_pidpath` +
//! `sysctl KERN_PROCARGS2`). Rules (`ui.group_icons`) are matched against that. Probing
//! runs on a background executor about once a second; rendering only reads the cache.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use regex::Regex;
use serde_yaml_ng::{Mapping, Value};

use crate::settings::config::{expand_tilde, warn};

/// One process of a foreground group: real executable path and `argv`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ProcInfo {
    /// Process id (0 = unknown).
    pub pid: i32,
    pub exe: String,
    pub argv: Vec<String>,
}

fn basename(s: &str) -> &str {
    s.rsplit('/').next().unwrap_or(s)
}

/// Program name for a tab: the name of the foreground group's first process, minus a login shell's `-`.
pub fn program_name(procs: &[ProcInfo]) -> Option<String> {
    let n = procs.iter().find_map(|p| p.names().next())?;
    let n = n.trim_start_matches('-');
    (!n.is_empty()).then(|| n.to_string())
}

impl ProcInfo {
    /// Names the process goes by: basename of `argv[0]` and of the real executable.
    fn names(&self) -> impl Iterator<Item = &str> {
        self.argv.first().map(|a| basename(a)).into_iter().chain((!self.exe.is_empty()).then(|| basename(&self.exe)))
    }
}

/// One entry of `match:`.
#[derive(Clone, Debug)]
pub enum Matcher {
    /// Plain text: case-insensitive substring of an executable name.
    Exe(String),
    /// `args:text`: case-insensitive substring of the arguments (everything after `argv[0]`).
    Args(String),
    /// `re:pattern`: regex searched in the full command line (real executable path + argv).
    Regex(Regex),
}

impl Matcher {
    pub fn parse(s: &str) -> Result<Matcher, String> {
        if let Some(p) = s.strip_prefix("re:") {
            return Regex::new(p).map(Matcher::Regex).map_err(|e| format!("invalid regex `{p}`: {e}"));
        }
        let (kind_args, text) = match s.strip_prefix("args:") {
            Some(t) => (true, t),
            None => (false, s),
        };
        if text.is_empty() {
            return Err(format!("empty match `{s}`"));
        }
        let t = text.to_lowercase();
        Ok(if kind_args { Matcher::Args(t) } else { Matcher::Exe(t) })
    }

    /// The `match:` text this was parsed from (lower-cased for plain / `args:`).
    pub fn to_text(&self) -> String {
        match self {
            Matcher::Exe(t) => t.clone(),
            Matcher::Args(t) => format!("args:{t}"),
            Matcher::Regex(r) => format!("re:{}", r.as_str()),
        }
    }

    pub fn is_match(&self, p: &ProcInfo) -> bool {
        match self {
            Matcher::Exe(t) => p.names().any(|n| n.to_lowercase().contains(t.as_str())),
            Matcher::Args(t) => p.argv.iter().skip(1).any(|a| a.to_lowercase().contains(t.as_str())),
            Matcher::Regex(r) => {
                let mut full = p.exe.clone();
                for a in &p.argv {
                    full.push(' ');
                    full.push_str(a);
                }
                r.is_match(&full)
            }
        }
    }
}

/// Where an icon comes from.
#[derive(Clone, Debug, PartialEq)]
pub enum Icon {
    /// Embedded mark (`assets/icons/<name>.svg`).
    Builtin(String),
    /// Image / SVG file (absolute).
    File(PathBuf),
}

#[derive(Clone, Debug)]
pub struct IconRule {
    pub name: String,
    pub matchers: Vec<Matcher>,
    pub icon: Icon,
}

impl IconRule {
    pub fn matches(&self, p: &ProcInfo) -> bool {
        self.matchers.iter().any(|m| m.is_match(p))
    }

    /// Whether any of `procs` matches.
    pub fn matches_any(&self, procs: &[ProcInfo]) -> bool {
        procs.iter().any(|p| self.matches(p))
    }
}

/// Embedded marks: (name, svg). Replace the files in `assets/icons/` to change them.
pub const BUILTIN_ICONS: &[(&str, &[u8])] = &[
    ("claude", include_bytes!("../../assets/icons/claude.svg")),
    ("antigravity", include_bytes!("../../assets/icons/antigravity.svg")),
];

/// The title bar's Bot button mark (served as `icons/ui/robot.svg`; not an agent icon, so not selectable in `icons:`).
pub const UI_ROBOT: &[u8] = include_bytes!("../../assets/icons/ui/robot.svg");

/// Built-in rule of this name (what `{ name: claude }` alone means, and what the themes list).
pub fn builtin_rule(name: &str) -> Option<IconRule> {
    let (matches, icon): (&[&str], &str) = match name {
        // `claude`: native binary / symlink name; `claude-code` in the arguments (node cli.js);
        // the native installer's versioned path `.../claude/versions/<ver>`.
        "claude" => (&["claude", "args:claude-code", "re:/claude/versions/"], "claude"),
        // Antigravity CLI is installed as `agy`.
        "antigravity" => (&["agy", "antigravity"], "antigravity"),
        _ => return None,
    };
    Some(IconRule {
        name: name.into(),
        matchers: matches.iter().map(|m| Matcher::parse(m).expect("built-in matcher")).collect(),
        icon: Icon::Builtin(icon.into()),
    })
}

fn looks_like_path(s: &str) -> bool {
    s.contains('/') || s.contains('.') || s.starts_with('~')
}

const IMAGE_EXTS: &[&str] = &["svg", "png", "jpg", "jpeg", "webp", "gif"];

/// Parse `ui.group_icons`. Invalid items are warned about and skipped. Fields left out of an
/// item whose `name` is a built-in rule come from that rule (`- name: claude` = the built-in).
pub fn parse_rules(v: &Value) -> Vec<IconRule> {
    let Value::Sequence(seq) = v else {
        warn("invalid `ui.group_icons`: must be a list; using default");
        return default_rules();
    };
    seq.iter().enumerate().filter_map(|(i, item)| parse_rule(i, item)).collect()
}

fn default_rules() -> Vec<IconRule> {
    ["claude", "antigravity"].iter().filter_map(|n| builtin_rule(n)).collect()
}

fn parse_rule(i: usize, item: &Value) -> Option<IconRule> {
    let key = format!("ui.group_icons[{i}]");
    let bad = |msg: String| {
        warn(format!("invalid `{key}`: {msg}; ignored"));
        None::<IconRule>
    };
    let Value::Mapping(m) = item else { return bad("must be a mapping".into()) };
    for k in m.keys() {
        match k.as_str() {
            Some("name" | "match" | "icon") => {}
            Some(s) => warn(format!("unknown key `{key}.{s}` (ignored)")),
            None => warn(format!("non-string key under `{key}` (ignored)")),
        }
    }
    let name = match m.get("name") {
        Some(Value::String(s)) if !s.trim().is_empty() => s.trim().to_string(),
        _ => return bad("`name` must be a non-empty string".into()),
    };
    let base = builtin_rule(&name);

    let matchers = match m.get("match") {
        None | Some(Value::Null) => match &base {
            Some(b) => b.matchers.clone(),
            None => return bad("`match` is required".into()),
        },
        Some(v) => {
            let items: Vec<&Value> = match v {
                Value::Sequence(s) => s.iter().collect(),
                other => vec![other],
            };
            if items.is_empty() {
                return bad("`match` is empty".into());
            }
            let mut out = Vec::new();
            for it in items {
                let Value::String(s) = it else { return bad("`match` entries must be strings".into()) };
                match Matcher::parse(s) {
                    Ok(mt) => out.push(mt),
                    Err(e) => return bad(format!("`match`: {e}")),
                }
            }
            out
        }
    };

    let icon = match m.get("icon") {
        None | Some(Value::Null) => match &base {
            Some(b) => b.icon.clone(),
            None => return bad("`icon` is required".into()),
        },
        Some(Value::String(s)) if !s.trim().is_empty() => {
            let s = s.trim();
            if !looks_like_path(s) {
                if BUILTIN_ICONS.iter().any(|(n, _)| *n == s) {
                    Icon::Builtin(s.into())
                } else {
                    let known: Vec<&str> = BUILTIN_ICONS.iter().map(|(n, _)| *n).collect();
                    return bad(format!("`icon` `{s}` is not a built-in name ({}) nor a file path", known.join("|")));
                }
            } else {
                let p = expand_tilde(s);
                let ext_ok = p.extension().and_then(|e| e.to_str()).is_some_and(|e| IMAGE_EXTS.contains(&e.to_lowercase().as_str()));
                if !p.is_absolute() {
                    return bad(format!("`icon` {s}: relative path cannot be resolved here"));
                }
                if !ext_ok {
                    return bad(format!("`icon` {}: expected an {} file", p.display(), IMAGE_EXTS.join("/")));
                }
                if !p.is_file() {
                    return bad(format!("`icon` {} is not a readable file", p.display()));
                }
                Icon::File(p)
            }
        }
        Some(_) => return bad("`icon` must be a string".into()),
    };
    Some(IconRule { name, matchers, icon })
}

/// Resolve relative `icon` paths of `ui.group_icons` against `dir` (the file they were written in).
pub fn absolutize(ui: &mut Mapping, dir: &Path) {
    let Some(Value::Sequence(seq)) = ui.get_mut("group_icons") else { return };
    for item in seq {
        let Value::Mapping(m) = item else { continue };
        let Some(Value::String(p)) = m.get_mut("icon") else { continue };
        if looks_like_path(p) && !p.starts_with('/') && !p.starts_with('~') {
            *p = dir.join(&*p).display().to_string();
        }
    }
}

/// The interactive Claude Code session running among `procs`: `(session id, its cwd)`.
/// Claude Code records each live process in `~/.claude/sessions/<pid>.json`.
pub fn claude_session(procs: &[ProcInfo], home: &Path) -> Option<(String, PathBuf)> {
    let rule = builtin_rule("claude")?;
    procs.iter().filter(|p| p.pid > 0 && rule.matches(p)).find_map(|p| {
        let text = std::fs::read_to_string(home.join(".claude/sessions").join(format!("{}.json", p.pid))).ok()?;
        parse_claude_session(&text, p.pid)
    })
}

/// `(sessionId, cwd)` of a `sessions/<pid>.json` body, if it is that process's interactive session.
fn parse_claude_session(text: &str, pid: i32) -> Option<(String, PathBuf)> {
    let v: serde_json::Value = serde_json::from_str(text).ok()?;
    if v.get("pid")?.as_i64()? != i64::from(pid) || v.get("kind").and_then(|k| k.as_str()).is_some_and(|k| k != "interactive") {
        return None;
    }
    let id = v.get("sessionId")?.as_str()?;
    let cwd = v.get("cwd")?.as_str()?;
    (valid_session_id(id) && cwd.starts_with('/')).then(|| (id.to_string(), PathBuf::from(cwd)))
}

/// Session ids are typed into a shell: accept only what a UUID is made of.
pub fn valid_session_id(id: &str) -> bool {
    (8..=64).contains(&id.len()) && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

/// First rule matching any process of `procs`.
pub fn first_match<'a>(rules: &'a [IconRule], procs: &[ProcInfo]) -> Option<&'a IconRule> {
    rules.iter().find(|r| procs.iter().any(|p| r.matches(p)))
}

/// Rule for a group: `panes` are the foreground processes of its terminal panes in priority
/// order (active pane first); the first pane with a matching rule decides.
pub fn pick<'a>(rules: &'a [IconRule], panes: &[Vec<ProcInfo>]) -> Option<&'a IconRule> {
    panes.iter().find_map(|procs| first_match(rules, procs))
}

/// Whether the bottom of a Claude Code screen shows a permission / approval prompt: a numbered menu whose
/// first choice is "Yes" and which also offers a "No" (`1. Yes` ... `3. No, and tell Claude ...`). Plain
/// numbered lists in output do not match because both choices must be there, as menu items, in order.
pub fn claude_asks_permission(lines: &[String]) -> bool {
    // `❯ 1. Yes`, `  2. Yes, allow ...`, `3. No, ...`: optional cursor glyph, number, dot, text.
    let item = |l: &str| -> Option<(u32, String)> {
        // The prompt may sit in a box (`│ ❯ 1. Yes   │`): drop the border and the cursor glyph.
        let t = l.trim_start_matches(|c: char| c.is_whitespace() || matches!(c, '│' | '┃' | '|' | '❯' | '>' | '›')).trim_end_matches(|c: char| c.is_whitespace() || matches!(c, '│' | '┃' | '|'));
        let (num, rest) = t.split_once(". ")?;
        Some((num.parse().ok().filter(|n| (1..=9).contains(n))?, rest.trim_end().to_string()))
    };
    let items: Vec<(u32, String)> = lines.iter().filter_map(|l| item(l)).collect();
    let yes = items.iter().position(|(n, t)| *n == 1 && t.starts_with("Yes"));
    let no = items.iter().rposition(|(n, t)| *n >= 2 && (t == "No" || t.starts_with("No,") || t.starts_with("No ")));
    if matches!((yes, no), (Some(y), Some(n)) if y < n) {
        return true;
    }
    // The selection menu (AskUserQuestion etc., which also raises the permission_prompt notification):
    // numbered choices under a `Enter to select · ↑/↓ to navigate · Esc to cancel` footer.
    items.len() >= 2 && lines.iter().any(|l| l.contains("Enter to select") && l.contains("Esc to cancel"))
}

/// Whether the bottom of a Claude Code screen shows the "working" status line, e.g.
/// `✻ Thinking… (12s · ↑ 1.2k tokens · esc to interrupt)`. It depends on that wording (like the permission menu
/// check), so a Claude Code release that rewords it silently disables the done notification of normal groups;
/// the unit tests pin the wording we know.
pub fn claude_is_working(lines: &[String]) -> bool {
    lines.iter().any(|l| l.to_ascii_lowercase().contains("esc to interrupt"))
}

/// Turns the per-poll "is claude working in this pane" observations into "just finished" events: a pane that was
/// seen working and then shows no working line for two polls in a row (so the gap between two tool calls is not
/// mistaken for a finish) is done. A pane never seen working (a fresh empty prompt) never is. A permission
/// prompt on screen is not a finish: the turn is only paused.
pub struct DoneDetector<T> {
    working: std::collections::HashSet<T>,
    quiet: std::collections::HashMap<T, u8>,
}

impl<T: Copy + Eq + std::hash::Hash> Default for DoneDetector<T> {
    fn default() -> Self {
        Self { working: Default::default(), quiet: Default::default() }
    }
}

impl<T: Copy + Eq + std::hash::Hash> DoneDetector<T> {
    /// Feed one poll of pane `id`; true exactly when it just finished.
    pub fn step(&mut self, id: T, working: bool, asks_permission: bool) -> bool {
        if working {
            self.working.insert(id);
            self.quiet.remove(&id);
            return false;
        }
        if asks_permission || !self.working.contains(&id) {
            self.quiet.remove(&id);
            return false;
        }
        let n = self.quiet.entry(id).or_insert(0);
        *n += 1;
        if *n < 2 {
            return false;
        }
        self.working.remove(&id);
        self.quiet.remove(&id);
        true
    }

    /// Forget a pane that no longer runs claude (or was closed).
    pub fn forget(&mut self, id: T) {
        self.working.remove(&id);
        self.quiet.remove(&id);
    }
}

// --- process probing ------------------------------------------------------

/// A terminal pane's PTY, probed for its foreground process group. Shared with the
/// background poller; the latest result is cached in `procs`.
pub struct Probe {
    fd: std::os::fd::OwnedFd,
    procs: Mutex<Vec<ProcInfo>>,
}

impl Probe {
    /// Duplicate `fd` (so the PTY closing never leaves a stale number behind).
    pub fn new(fd: std::os::fd::RawFd) -> Option<Probe> {
        // SAFETY: dup of a descriptor that is open right now.
        let d = unsafe { libc::dup(fd) };
        if d < 0 {
            return None;
        }
        // SAFETY: `d` is a fresh descriptor owned by nobody else.
        let fd = unsafe { std::os::fd::FromRawFd::from_raw_fd(d) };
        Some(Probe { fd, procs: Mutex::new(Vec::new()) })
    }

    /// Query the OS (blocking syscalls; call off the UI thread).
    pub fn scan(&self) -> Vec<ProcInfo> {
        use std::os::fd::AsRawFd;
        // SAFETY: plain query on an owned descriptor.
        let pgid = unsafe { libc::tcgetpgrp(self.fd.as_raw_fd()) };
        if pgid <= 0 {
            return Vec::new();
        }
        group_procs(pgid)
    }

    /// Store a scan result; true when it changed.
    pub fn store(&self, procs: Vec<ProcInfo>) -> bool {
        let mut cur = self.procs.lock().unwrap_or_else(|e| e.into_inner());
        if *cur == procs {
            return false;
        }
        *cur = procs;
        true
    }

    pub fn procs(&self) -> Vec<ProcInfo> {
        self.procs.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

/// `PROC_PGRP_ONLY` of libproc.h (`proc_listpids` returns the byte length of the pid list).
#[cfg(target_os = "macos")]
const PROC_PGRP_ONLY: u32 = 2;

#[cfg(target_os = "macos")]
fn group_procs(pgid: libc::pid_t) -> Vec<ProcInfo> {
    let mut pids = [0 as libc::pid_t; 64];
    // SAFETY: the buffer is valid for the stated size.
    let n = unsafe { libc::proc_listpids(PROC_PGRP_ONLY, pgid as u32, pids.as_mut_ptr() as *mut libc::c_void, std::mem::size_of_val(&pids) as libc::c_int) };
    if n <= 0 {
        return Vec::new();
    }
    let count = (n as usize / std::mem::size_of::<libc::pid_t>()).min(pids.len());
    pids[..count].iter().filter(|p| **p > 0).filter_map(|p| proc_info(*p)).collect()
}

#[cfg(not(target_os = "macos"))]
fn group_procs(_pgid: i32) -> Vec<ProcInfo> {
    Vec::new()
}

/// Executable path and arguments of `pid` (None when it vanished or is not readable).
#[cfg(target_os = "macos")]
pub fn proc_info(pid: libc::pid_t) -> Option<ProcInfo> {
    let mut path = vec![0u8; 4096];
    // SAFETY: buffer valid for its length.
    let n = unsafe { libc::proc_pidpath(pid, path.as_mut_ptr() as *mut libc::c_void, path.len() as u32) };
    let exe = if n > 0 { String::from_utf8_lossy(&path[..n as usize]).into_owned() } else { String::new() };

    let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid];
    let mut size: libc::size_t = 0;
    // SAFETY: size query, then a read into a buffer of that size.
    let ok = unsafe { libc::sysctl(mib.as_mut_ptr(), 3, std::ptr::null_mut(), &mut size, std::ptr::null_mut(), 0) };
    if ok != 0 || size == 0 {
        return (!exe.is_empty()).then(|| ProcInfo { pid, exe, argv: Vec::new() });
    }
    let mut buf = vec![0u8; size];
    // SAFETY: as above.
    let ok = unsafe { libc::sysctl(mib.as_mut_ptr(), 3, buf.as_mut_ptr() as *mut libc::c_void, &mut size, std::ptr::null_mut(), 0) };
    if ok != 0 {
        return (!exe.is_empty()).then(|| ProcInfo { pid, exe, argv: Vec::new() });
    }
    buf.truncate(size);
    let argv = parse_procargs2(&buf).unwrap_or_default();
    Some(ProcInfo { pid, exe, argv })
}

#[cfg(not(target_os = "macos"))]
pub fn proc_info(_pid: i32) -> Option<ProcInfo> {
    None
}

/// Parse a `KERN_PROCARGS2` buffer: `argc: i32`, exec path, NUL padding, `argv[0..argc]`, env.
pub fn parse_procargs2(buf: &[u8]) -> Option<Vec<String>> {
    let argc = i32::from_ne_bytes(buf.get(..4)?.try_into().ok()?) as usize;
    let mut rest = &buf[4..];
    // exec path, then the NUL padding up to argv[0]
    let end = rest.iter().position(|b| *b == 0)?;
    rest = &rest[end..];
    let start = rest.iter().position(|b| *b != 0).unwrap_or(rest.len());
    rest = &rest[start..];
    let mut argv = Vec::new();
    for part in rest.split(|b| *b == 0).take(argc) {
        argv.push(String::from_utf8_lossy(part).into_owned());
    }
    Some(argv)
}

// --- asset source (icons for `svg().path(..)`) ------------------------------

/// Serves the embedded icons as `icons/<name>.svg` and user SVG files by absolute path.
pub struct IconAssets;

impl gpui_kit::AssetSource for IconAssets {
    fn load(&self, path: &str) -> gpui_kit::Result<Option<std::borrow::Cow<'static, [u8]>>> {
        if let Some(stem) = path.strip_prefix("icons/bots/").and_then(|p| p.strip_suffix(".svg")) {
            return Ok(crate::bot::bot::BOT_ICONS.iter().find(|(n, _)| *n == stem).map(|(_, b)| std::borrow::Cow::Borrowed(*b)));
        }
        if path == "icons/ui/robot.svg" {
            return Ok(Some(std::borrow::Cow::Borrowed(UI_ROBOT)));
        }
        if let Some(name) = path.strip_prefix("icons/").and_then(|p| p.strip_suffix(".svg")) {
            return Ok(BUILTIN_ICONS.iter().find(|(n, _)| *n == name).map(|(_, b)| std::borrow::Cow::Borrowed(*b)));
        }
        if path.starts_with('/') {
            return Ok(std::fs::read(path).ok().map(std::borrow::Cow::Owned));
        }
        Ok(None)
    }

    fn list(&self, _path: &str) -> gpui_kit::Result<Vec<gpui_kit::SharedString>> {
        Ok(Vec::new())
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn permission_prompt_detection() {
        let v = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let bash = v(&[" Bash command", "   rm -rf x", " Do you want to proceed?", " ❯ 1. Yes", "   2. Yes, and don't ask again for rm commands", "   3. No, and tell Claude what to do differently (esc)"]);
        assert!(super::claude_asks_permission(&bash));
        assert!(super::claude_asks_permission(&v(&["  1. Yes", "  2. No"])));
        // idle prompt / ordinary lists
        assert!(!super::claude_asks_permission(&v(&["❯ ", "  ? for shortcuts"])));
        assert!(!super::claude_asks_permission(&v(&["1. Yes we can", "2. Maybe", "3. Later"])));
        assert!(!super::claude_asks_permission(&v(&["1. No", "2. Yes"])));
        assert!(!super::claude_asks_permission(&[]));
        // boxed prompt, edit prompt
        assert!(super::claude_asks_permission(&v(&["│ Do you want to make this edit to a.rs? │", "│ ❯ 1. Yes                               │", "│   2. Yes, allow all edits during this session (shift+tab) │", "│   3. No, and tell Claude what to do differently (esc)     │"])));
        assert!(super::claude_asks_permission(&v(&["│ ❯ 1. Yes │", "│   2. No  │"])));
        // selection menu (no Yes/No)
        let menu = v(&["  3. 確認項目を変える", "     今は確認を始めない", "  4. Type something.", "────", "  5. Chat about this", "Enter to select · ↑/↓ to navigate · Esc to cancel"]);
        assert!(super::claude_asks_permission(&menu));
        assert!(!super::claude_asks_permission(&v(&["Enter to select · ↑/↓ to navigate · Esc to cancel"])), "footer alone is not enough");
        assert!(!super::claude_asks_permission(&v(&["1. a", "2. b"])), "numbered list alone is not enough");
    }

    #[test]
    fn claude_working_line() {
        let v = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(super::claude_is_working(&v(&["", "✻ Thinking… (12s · ↑ 1.2k tokens · esc to interrupt)", "❯ "])));
        assert!(super::claude_is_working(&v(&["* Running… (esc to interrupt)"])));
        assert!(super::claude_is_working(&v(&["✽ Pondering… (3s · Esc to interrupt)"])));
        assert!(!super::claude_is_working(&v(&["❯ ", "  ? for shortcuts"])));
        assert!(!super::claude_is_working(&[]));
    }

    #[test]
    fn done_detector_transitions() {
        let mut d: super::DoneDetector<u32> = Default::default();
        // fresh empty prompt: never seen working, never done
        for _ in 0..5 {
            assert!(!d.step(1, false, false));
        }
        // working, a one-poll gap (between tool calls), working again: not done
        assert!(!d.step(1, true, false));
        assert!(!d.step(1, false, false));
        assert!(!d.step(1, true, false));
        // working then stopped for two polls: done exactly once
        assert!(!d.step(1, false, false));
        assert!(d.step(1, false, false));
        assert!(!d.step(1, false, false));
        assert!(!d.step(1, false, false));
        // a permission prompt pauses the turn without finishing it
        assert!(!d.step(2, true, false));
        for _ in 0..4 {
            assert!(!d.step(2, false, true));
        }
        // panes are independent; forget drops the history
        assert!(!d.step(3, true, false));
        d.forget(3);
        assert!(!d.step(3, false, false));
        assert!(!d.step(3, false, false));
    }

    use super::*;
    use gpui_kit::AssetSource as _;

    fn p(exe: &str, argv: &[&str]) -> ProcInfo {
        ProcInfo { pid: 0, exe: exe.into(), argv: argv.iter().map(|s| s.to_string()).collect() }
    }

    fn yaml(s: &str) -> Value {
        serde_yaml_ng::from_str(s).unwrap()
    }

    fn rules() -> Vec<IconRule> {
        default_rules()
    }

    fn name_of(procs: &[ProcInfo]) -> Option<String> {
        first_match(&rules(), procs).map(|r| r.name.clone())
    }

    #[test]
    fn reads_claude_session_file() {
        let ok = r#"{"pid":42,"sessionId":"3c622307-9517-423e-a76b-96095ec8beb2","cwd":"/a/b","kind":"interactive"}"#;
        assert_eq!(parse_claude_session(ok, 42), Some(("3c622307-9517-423e-a76b-96095ec8beb2".into(), "/a/b".into())));
        assert_eq!(parse_claude_session(ok, 43), None, "pid mismatch (stale file)");
        assert_eq!(parse_claude_session(&ok.replace("interactive", "daemon"), 42), None);
        assert_eq!(parse_claude_session(&ok.replace("3c62", "; rm "), 42), None, "ids are shell-typed");
    }

    #[test]
    fn matches_by_executable_name_and_args() {
        assert_eq!(name_of(&[p("/x/versions/2.1.3", &["claude", "--resume"])]).as_deref(), Some("claude"));
        assert_eq!(name_of(&[p("/Users/u/.local/bin/agy", &["agy"])]).as_deref(), Some("antigravity"));
        // via node: only the arguments say claude-code
        let node = p("/opt/homebrew/bin/node", &["node", "/lib/node_modules/@anthropic-ai/claude-code/cli.js"]);
        assert_eq!(name_of(&[node]).as_deref(), Some("claude"));
        // the native installer's versioned path, with an unrelated argv[0]
        assert_eq!(name_of(&[p("/home/u/.local/share/claude/versions/2.1.332", &["2.1.332"])]).as_deref(), Some("claude"));
        // an editor merely opening a file with such a name is not an agent
        assert_eq!(name_of(&[p("/usr/bin/vim", &["vim", "claude.md"])]), None);
        assert_eq!(name_of(&[p("/bin/zsh", &["-zsh"])]), None);
        assert_eq!(name_of(&[]), None);
    }

    #[test]
    fn matchers_args_regex_and_case() {
        let m = Matcher::parse("args:Foo").unwrap();
        assert!(m.is_match(&p("/bin/node", &["node", "/x/foo/cli.js"])));
        assert!(!m.is_match(&p("/bin/foo", &["foo"])), "args: never looks at argv[0]");
        let r = Matcher::parse(r"re:\bcodex(-cli)?$").unwrap();
        assert!(r.is_match(&p("/bin/codex-cli", &["codex-cli"])));
        assert!(!r.is_match(&p("/bin/codexx", &["codexx"])));
        assert!(Matcher::parse("re:(").is_err());
        assert!(Matcher::parse("").is_err());
        assert!(Matcher::parse("args:").is_err());
        assert!(Matcher::Exe("claude".into()).is_match(&p("/bin/CLAUDE", &["CLAUDE"])));
    }

    #[test]
    fn group_prefers_the_first_pane_with_a_match() {
        let r = rules();
        let claude = vec![p("/x", &["claude"])];
        let agy = vec![p("/x", &["agy"])];
        let sh = vec![p("/bin/zsh", &["zsh"])];
        // active pane first
        assert_eq!(pick(&r, &[agy.clone(), claude.clone()]).unwrap().name, "antigravity");
        assert_eq!(pick(&r, &[claude.clone(), agy.clone()]).unwrap().name, "claude");
        // the active pane runs nothing: the next pane that does decides
        assert_eq!(pick(&r, &[sh.clone(), agy]).unwrap().name, "antigravity");
        assert!(pick(&r, &[sh, vec![]]).is_none());
        assert!(pick(&r, &[]).is_none());
    }

    #[test]
    fn rule_order_decides_within_a_pane() {
        let r = parse_rules(&yaml("[{name: a, match: [foo], icon: claude}, {name: b, match: [foo], icon: antigravity}]"));
        assert_eq!(first_match(&r, &[p("/x/foo", &["foo"])]).unwrap().name, "a");
    }

    #[test]
    fn parses_custom_and_builtin_shorthand_rules() {
        let (r, warns) = crate::settings::config::capture_warnings(|| {
            parse_rules(&yaml(
                r#"
- name: claude
- { name: mine, match: "my-agent", icon: antigravity }
- { name: both, match: [one, "re:two$", "args:three"], icon: claude }
"#,
            ))
        });
        assert!(warns.is_empty(), "{warns:?}");
        assert_eq!(r.len(), 3);
        assert_eq!(r[0].icon, Icon::Builtin("claude".into()));
        assert_eq!(r[0].matchers.len(), builtin_rule("claude").unwrap().matchers.len());
        assert_eq!(r[1].matchers.len(), 1);
        assert_eq!(r[2].matchers.len(), 3);
    }

    #[test]
    fn invalid_items_are_warned_and_skipped_individually() {
        let (r, warns) = crate::settings::config::capture_warnings(|| {
            parse_rules(&yaml(
                r#"
- name: ok
  match: x
  icon: claude
- 5
- { match: x, icon: claude }
- { name: nomatch, icon: claude }
- { name: noicon, match: x }
- { name: badre, match: ["re:("], icon: claude }
- { name: emptymatch, match: [], icon: claude }
- { name: badicon, match: x, icon: nosuchbuiltin }
- { name: relative, match: x, icon: some/dir/a.svg }
- { name: ext, match: x, icon: /etc/hosts.txt }
- { name: missing, match: x, icon: /no/such/file.svg }
- { name: typo, match: x, icon: claude, nmae: y }
"#,
            ))
        });
        assert_eq!(r.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["ok", "typo"]);
        assert!(warns.len() >= 10, "{warns:?}");
        assert!(warns.iter().any(|w| w.contains("ui.group_icons[1]")));
        let (r, w) = crate::settings::config::capture_warnings(|| parse_rules(&yaml("not-a-list")));
        assert_eq!(r.len(), 2, "falls back to the defaults");
        assert_eq!(w.len(), 1);
        let (r, w) = crate::settings::config::capture_warnings(|| parse_rules(&yaml("[]")));
        assert!(r.is_empty() && w.is_empty(), "[] disables every rule");
    }

    #[test]
    fn icon_file_paths_are_checked_and_resolved() {
        let dir = std::env::temp_dir().join(format!("mt-icons-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.svg"), "<svg/>").unwrap();
        let mut ui: Mapping = serde_yaml_ng::from_str("group_icons: [{name: a, match: x, icon: a.svg}, {name: b, match: x, icon: claude}]").unwrap();
        absolutize(&mut ui, &dir);
        let (r, w) = crate::settings::config::capture_warnings(|| parse_rules(ui.get("group_icons").unwrap()));
        assert!(w.is_empty(), "{w:?}");
        assert_eq!(r[0].icon, Icon::File(dir.join("a.svg")));
        assert_eq!(r[1].icon, Icon::Builtin("claude".into()));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn builtin_icons_are_svg_and_themes_list_the_builtin_rules() {
        for (name, bytes) in BUILTIN_ICONS {
            let s = std::str::from_utf8(bytes).unwrap();
            assert!(s.contains("<svg"), "{name}");
        }
        assert!(IconAssets.load("icons/claude.svg").unwrap().is_some());
        assert!(IconAssets.load("icons/none.svg").unwrap().is_none());
        assert!(IconAssets.load("icons/ui/robot.svg").unwrap().is_some());
        assert!(IconAssets.load("../etc").unwrap().is_none());
    }

    #[test]
    fn default_config_lists_the_builtin_rules() {
        let c = crate::settings::config::Config::default();
        assert!(c.ui.show_group_icons);
        let names: Vec<&str> = c.ui.group_icons.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["claude", "antigravity"]);
        for r in &c.ui.group_icons {
            let b = builtin_rule(&r.name).unwrap();
            assert_eq!(r.icon, b.icon);
            let t = |r: &IconRule| r.matchers.iter().map(|m| m.to_text()).collect::<Vec<_>>();
            assert_eq!(t(r), t(&b), "themes/*.yaml and builtin_rule drifted for {}", r.name);
        }
    }

    #[test]
    fn procargs2_layout() {
        let mut b = 3i32.to_ne_bytes().to_vec();
        b.extend(b"/usr/bin/node\0\0\0");
        b.extend(b"node\0/x/claude-code/cli.js\0--flag\0ENV=1\0");
        assert_eq!(parse_procargs2(&b).unwrap(), ["node", "/x/claude-code/cli.js", "--flag"]);
        assert!(parse_procargs2(&[1, 0]).is_none());
    }

    /// Spawn `exe` (argv[0] = `argv0`, then `args`) as the foreground group of a fresh PTY and
    /// return the first scan that matches a rule (name) plus the last scan seen.
    #[cfg(target_os = "macos")]
    fn scan_under_pty(exe: &std::path::Path, argv0: &str, args: &[&str]) -> (Option<String>, Vec<ProcInfo>) {
        use std::os::unix::process::CommandExt;
        let (mut master, mut slave) = (0, 0);
        // SAFETY: openpty fills both descriptors.
        let rc = unsafe { libc::openpty(&mut master, &mut slave, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut()) };
        assert_eq!(rc, 0);
        let mut cmd = std::process::Command::new(exe);
        cmd.arg0(argv0).args(args);
        // SAFETY (pre_exec): setsid + TIOCSCTTY make the slave the controlling terminal; the child
        // is then the foreground process group of that PTY.
        unsafe {
            cmd.pre_exec(move || {
                libc::setsid();
                libc::ioctl(slave, libc::TIOCSCTTY as _, 0);
                libc::dup2(slave, 0);
                Ok(())
            });
        }
        let mut child = cmd.spawn().unwrap();
        // SAFETY: close our copy of the slave end
        unsafe { libc::close(slave) };
        let probe = Probe::new(master).unwrap();
        let (mut found, mut last) = (None, Vec::new());
        for _ in 0..50 {
            last = probe.scan();
            if let Some(r) = first_match(&rules(), &last) {
                found = Some(r.name.clone());
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let _ = child.kill();
        let _ = child.wait();
        // SAFETY: close the master
        unsafe { libc::close(master) };
        (found, last)
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn detects_a_foreground_process_started_under_an_agent_name() {
        let dir = std::env::temp_dir().join(format!("mt-agent-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // `sleep` under the agent's name, like a `claude` symlink on PATH (argv[0] = .../claude)
        let link = dir.join("claude");
        std::os::unix::fs::symlink("/bin/sleep", &link).unwrap();
        let (found, _) = scan_under_pty(&link, &link.display().to_string(), &["5"]);
        assert_eq!(found.as_deref(), Some("claude"));

        // the native installer's layout: `~/.local/bin/claude` -> `.../claude/versions/<ver>`,
        // a version-number-named binary whose argv[0] is `claude` (or the bare version).
        let vdir = dir.join(".local/share/claude/versions");
        std::fs::create_dir_all(&vdir).unwrap();
        let real = vdir.join("2.1.332");
        std::fs::copy("/bin/sleep", &real).unwrap();
        // a copied system binary has a broken signature, which arm64 macOS kills on exec
        let signed = std::process::Command::new("codesign").args(["--force", "-s", "-"]).arg(&real).output().unwrap();
        assert!(signed.status.success(), "{signed:?}");
        for argv0 in ["claude", "2.1.332"] {
            let (found, last) = scan_under_pty(&real, argv0, &["5"]);
            assert_eq!(found.as_deref(), Some("claude"), "argv0 {argv0}: {last:?}");
        }
        // an unrelated program is not an agent
        let (found, _) = scan_under_pty(Path::new("/bin/sleep"), "sleep", &["1"]);
        assert_eq!(found, None);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// The real Claude Code on this machine (skipped when `claude` is not on PATH): its
    /// foreground group on a PTY must match the default `claude` rule.
    #[cfg(target_os = "macos")]
    #[test]
    fn real_claude_cli_is_detected_when_installed() {
        let Some(path) = std::env::var_os("PATH").and_then(|p| std::env::split_paths(&p).map(|d| d.join("claude")).find(|f| f.is_file())) else {
            eprintln!("claude not installed; skipped");
            return;
        };
        let (found, last) = scan_under_pty(&path, "claude", &["--version"]);
        // `--version` may exit before the first scan; only a live process can be judged.
        if last.is_empty() {
            eprintln!("claude exited before it could be scanned; skipped");
            return;
        }
        assert_eq!(found.as_deref(), Some("claude"), "{last:?}");
    }
}

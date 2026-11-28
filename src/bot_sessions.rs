//! Past Claude Code sessions that belong to a bot (docs/bot-spec.md, "セッション").
//!
//! Claude stores sessions per cwd under `<claude config>/projects/<munged cwd>/<session id>.jsonl`, so a bot's
//! sessions are mixed with every other session in its workdir. `bot run` therefore starts claude with
//! `--name mt-bot-<name>`; claude then writes a `custom-title` / `agent-name` line (first line of the file)
//! carrying that name, and a session is "the bot's" when that name matches. Nothing is recorded by us.
//! Only the head and tail of the newest few files are read, so a big history stays cheap.

use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// Files inspected (newest first) and sessions returned at most.
const SCAN_MAX: usize = 40;
pub const LIST_MAX: usize = 10;
const HEAD: u64 = 64 * 1024;
const TAIL: u64 = 32 * 1024;
const SUMMARY_CHARS: usize = 80;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Session {
    pub id: String,
    pub modified: SystemTime,
    pub summary: String,
}

/// The `--name` given to claude for this bot.
pub fn session_name(bot: &str) -> String {
    format!("mt-bot-{bot}")
}

/// `$CLAUDE_CONFIG_DIR/projects`, else `~/.claude/projects`.
pub fn projects_dir() -> Option<PathBuf> {
    let base = std::env::var_os("CLAUDE_CONFIG_DIR")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".claude")))?;
    Some(base.join("projects"))
}

/// Claude's directory name for a cwd: every non-alphanumeric character becomes `-`.
pub fn project_dir_name(workdir: &Path) -> String {
    workdir.to_string_lossy().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect()
}

/// A session id as accepted by `--resume`: only `[0-9A-Za-z-]`, so it is safe as an argument and file name.
pub fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && !id.starts_with('-') && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// The bot's sessions, newest first, at most `limit`. `workdir` is the bot's workdir.
pub fn list(projects: &Path, workdir: &Path, bot: &str, limit: usize) -> Vec<Session> {
    let mut dirs = vec![projects.join(project_dir_name(workdir))];
    if let Ok(real) = workdir.canonicalize() {
        let d = projects.join(project_dir_name(&real));
        if !dirs.contains(&d) {
            dirs.push(d);
        }
    }
    let mut files: Vec<(SystemTime, PathBuf)> = dirs
        .iter()
        .flat_map(|d| std::fs::read_dir(d).into_iter().flatten().flatten())
        .filter(|e| e.path().extension().is_some_and(|x| x == "jsonl"))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    files.sort_by(|a, b| b.0.cmp(&a.0));
    let want = session_name(bot);
    let mut out = Vec::new();
    for (modified, path) in files.into_iter().take(SCAN_MAX) {
        if out.len() >= limit {
            break;
        }
        let Some(id) = path.file_stem().and_then(|s| s.to_str()).filter(|s| valid_id(s)) else { continue };
        if let Some(summary) = inspect(&path, &want) {
            out.push(Session { id: id.to_string(), modified, summary });
        }
    }
    out
}

fn read_range(f: &mut std::fs::File, start: u64, len: u64) -> String {
    let mut buf = Vec::new();
    if f.seek(SeekFrom::Start(start)).is_ok() {
        let _ = f.take(len).read_to_end(&mut buf);
    }
    String::from_utf8_lossy(&buf).into_owned()
}

/// `Some(summary)` when the file is a session named `want`; `None` otherwise.
fn inspect(path: &Path, want: &str) -> Option<String> {
    let mut f = std::fs::File::open(path).ok()?;
    let size = f.metadata().ok()?.len();
    let head = read_range(&mut f, 0, HEAD);
    let tail = if size > HEAD { read_range(&mut f, size.saturating_sub(TAIL).max(HEAD), TAIL) } else { String::new() };
    let (mut named, mut title, mut prompt) = (false, None, None);
    for line in head.lines().chain(tail.lines()) {
        // The first/last line of a window can be cut in the middle; those fail to parse and are skipped.
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else { continue };
        match v["type"].as_str() {
            Some("custom-title") if v["customTitle"].as_str() == Some(want) => named = true,
            Some("agent-name") if v["agentName"].as_str() == Some(want) => named = true,
            Some("ai-title") => title = v["aiTitle"].as_str().map(str::to_string),
            Some("user") if prompt.is_none() => prompt = user_text(&v),
            _ => {}
        }
    }
    named.then(|| one_line(&title.or(prompt).unwrap_or_default()))
}

/// Text of a real user prompt (not a system-injected `<...>` block).
fn user_text(v: &serde_json::Value) -> Option<String> {
    let c = &v["message"]["content"];
    let t = match c {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Array(a) => a.iter().find_map(|b| (b["type"] == "text").then(|| b["text"].as_str().map(str::to_string))?)?,
        _ => return None,
    };
    let t = t.trim();
    (!t.is_empty() && !t.starts_with('<')).then(|| t.to_string())
}

fn one_line(s: &str) -> String {
    let s: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.chars().count() > SUMMARY_CHARS {
        format!("{}…", s.chars().take(SUMMARY_CHARS).collect::<String>())
    } else {
        s
    }
}

/// "5m" / "3h" / "2d" style age.
pub fn ago(modified: SystemTime, now: SystemTime) -> String {
    let s = now.duration_since(modified).map(|d| d.as_secs()).unwrap_or(0);
    match s {
        0..=59 => "now".into(),
        60..=3599 => format!("{}m", s / 60),
        3600..=86399 => format!("{}h", s / 3600),
        _ => format!("{}d", s / 86400),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("mt-botsess-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn write(dir: &Path, id: &str, lines: &[&str], age_secs: u64) {
        std::fs::create_dir_all(dir).unwrap();
        let p = dir.join(format!("{id}.jsonl"));
        std::fs::write(&p, lines.join("\n") + "\n").unwrap();
        let t = SystemTime::now() - std::time::Duration::from_secs(age_secs);
        std::fs::File::options().write(true).open(&p).unwrap().set_modified(t).unwrap();
    }

    #[test]
    fn dir_name_and_ids() {
        assert_eq!(project_dir_name(Path::new("/Users/a.b/orca/x_y")), "-Users-a-b-orca-x-y");
        assert!(valid_id("d75b5cd5-4c9f-498d-a06c-f614db92fcd9"));
        for bad in ["", "-x", "a/b", "../x", "a b", "a'b"] {
            assert!(!valid_id(bad), "{bad}");
        }
    }

    #[test]
    fn lists_only_this_bots_sessions_newest_first() {
        let root = tmp("list");
        let wd = Path::new("/w/proj");
        let dir = root.join(project_dir_name(wd));
        let named = |n: &str| format!(r#"{{"type":"custom-title","customTitle":"{n}","sessionId":"x"}}"#);
        let prompt = r#"{"type":"user","message":{"role":"user","content":"  fix the\nbug  "}}"#;
        write(&dir, "aaa", &[&named("mt-bot-alpha"), prompt], 300);
        write(&dir, "bbb", &[&named("mt-bot-alpha"), r#"{"type":"user","message":{"content":[{"type":"text","text":"<system-reminder>x"}]}}"#,
            r#"{"type":"user","message":{"content":[{"type":"text","text":"second"}]}}"#, r#"{"type":"ai-title","aiTitle":"Nice title"}"#], 100);
        write(&dir, "ccc", &[&named("mt-bot-beta"), prompt], 50); // other bot
        write(&dir, "ddd", &[prompt], 10); // unnamed session of the same workdir
        write(&dir, "eee", &[r#"{"type":"agent-name","agentName":"mt-bot-alpha"}"#, "not json"], 400); // agent-name only
        let l = list(&root, wd, "alpha", 10);
        assert_eq!(l.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["bbb", "aaa", "eee"]);
        assert_eq!(l[0].summary, "Nice title");
        assert_eq!(l[1].summary, "fix the bug");
        assert_eq!(l[2].summary, "");
        assert_eq!(list(&root, wd, "alpha", 2).len(), 2);
        assert!(list(&root, wd, "gamma", 10).is_empty());
        assert!(list(&root, Path::new("/w/other"), "alpha", 10).is_empty());
        assert!(list(&root.join("missing"), wd, "alpha", 10).is_empty());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn long_files_are_bounded_and_title_comes_from_tail() {
        let root = tmp("big");
        let wd = Path::new("/w/big");
        let dir = root.join(project_dir_name(wd));
        let filler = format!(r#"{{"type":"assistant","x":"{}"}}"#, "z".repeat(1000));
        let mut lines = vec![r#"{"type":"custom-title","customTitle":"mt-bot-a"}"#.to_string()];
        lines.extend(std::iter::repeat(filler).take(500)); // ~500KB, far past HEAD
        lines.push(r#"{"type":"ai-title","aiTitle":"late title"}"#.into());
        let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
        write(&dir, "big", &refs, 5);
        assert_eq!(list(&root, wd, "a", 10)[0].summary, "late title");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn summary_is_truncated_and_age_formats() {
        assert_eq!(one_line(&"あ".repeat(100)).chars().count(), SUMMARY_CHARS + 1);
        let now = SystemTime::now();
        let ago_s = |s| ago(now - std::time::Duration::from_secs(s), now);
        assert_eq!((ago_s(5), ago_s(120), ago_s(7200), ago_s(200000)), ("now".into(), "2m".into(), "2h".into(), "2d".into()));
    }
}

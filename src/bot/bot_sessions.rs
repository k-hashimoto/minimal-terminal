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
pub const SCAN_MAX: usize = 40;
pub const LIST_MAX: usize = 10;
const HEAD: u64 = 64 * 1024;
const TAIL: u64 = 32 * 1024;
const SUMMARY_CHARS: usize = 80;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Session {
    pub id: String,
    pub modified: SystemTime,
    pub summary: String,
    /// The claude session name (`mt-bot-<bot>-NN`, or the legacy unnumbered `mt-bot-<bot>`).
    pub name: String,
    /// Older files of the same session name (`/clear` and resume start a new file but keep the name): `(id, modified)`,
    /// newest first. Folded into this row; `id` / `modified` / `summary` above are the newest file's.
    pub earlier: Vec<(String, SystemTime)>,
}

/// The unnumbered name older versions gave every run (still recognised as the bot's, counted as number 1).
pub fn session_name(bot: &str) -> String {
    format!("mt-bot-{bot}")
}

/// The `--name` of the `n`th session of a bot: `mt-bot-<bot>-01`, `-02` ...
pub fn numbered_name(bot: &str, n: u32) -> String {
    format!("mt-bot-{bot}-{n:02}")
}

/// `Some(n)` when `name` is a session name of `bot`: `mt-bot-<bot>-<digits>` is `n`, the legacy `mt-bot-<bot>` is 1.
pub fn session_number(bot: &str, name: &str) -> Option<u32> {
    if name == session_name(bot) {
        return Some(1);
    }
    let rest = name.strip_prefix(&session_name(bot))?.strip_prefix('-')?;
    if rest.is_empty() || !rest.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    rest.parse().ok()
}

/// The next free name: one past the highest number among `used` names (legacy counts as 1; none used -> `-01`).
pub fn next_name<'a>(bot: &str, used: impl IntoIterator<Item = &'a str>) -> String {
    let max = used.into_iter().filter_map(|n| session_number(bot, n)).max().unwrap_or(0);
    numbered_name(bot, max + 1)
}

/// The name a resumed session runs under: its own when numbered, else (legacy) a fresh number so the
/// old unnumbered sessions stop sharing one name.
pub fn resume_name<'a>(bot: &str, current: &str, used: impl IntoIterator<Item = &'a str>) -> String {
    if current != session_name(bot) && session_number(bot, current).is_some() {
        current.to_string()
    } else {
        next_name(bot, used)
    }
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

/// Closed sessions shown by default under a bot; the rest sit behind "もっと見る".
pub const PAST_DEFAULT: usize = 3;

/// Split `list` (newest first) into the open sessions (always all shown, first) and the closed ones, of which only
/// `PAST_DEFAULT` are kept unless `all`. Returns `(open, past, hidden)`; `hidden` is how many closed rows were cut.
pub fn arrange(list: Vec<Session>, open: &[String], all: bool) -> (Vec<Session>, Vec<Session>, usize) {
    let (open_rows, mut past): (Vec<_>, Vec<_>) = list.into_iter().partition(|s| open.contains(&s.name));
    let hidden = if all { 0 } else { past.len().saturating_sub(PAST_DEFAULT) };
    past.truncate(past.len() - hidden);
    (open_rows, past, hidden)
}

/// The bot's sessions, one per session name, newest first, at most `limit` rows. `workdir` is the bot's workdir.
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
    let mut out = Vec::new();
    for (modified, path) in files.into_iter().take(SCAN_MAX) {
        let Some(id) = path.file_stem().and_then(|s| s.to_str()).filter(|s| valid_id(s)) else { continue };
        let Some((name, summary)) = inspect(&path, bot) else { continue };
        // Newest first, so the first file of a name is its row; later ones only fold into it.
        match out.iter().position(|s: &Session| s.name == name) {
            Some(i) => out[i].earlier.push((id.to_string(), modified)),
            None if out.len() < limit => out.push(Session { id: id.to_string(), modified, summary, name, earlier: Vec::new() }),
            None => {}
        }
    }
    out
}

/// One session file of a bot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OwnFile {
    pub id: String,
    pub name: String,
    pub modified: SystemTime,
    pub path: PathBuf,
}

/// Every session file of `bot` in its workdir's project directories (no cap, unlike `list`), newest first.
pub fn own_files(projects: &Path, workdir: &Path, bot: &str) -> Vec<OwnFile> {
    let mut dirs = vec![projects.join(project_dir_name(workdir))];
    if let Ok(real) = workdir.canonicalize() {
        let d = projects.join(project_dir_name(&real));
        if !dirs.contains(&d) {
            dirs.push(d);
        }
    }
    let mut out: Vec<OwnFile> = dirs
        .iter()
        .flat_map(|d| std::fs::read_dir(d).into_iter().flatten().flatten())
        .filter(|e| e.path().extension().is_some_and(|x| x == "jsonl"))
        .filter_map(|e| {
            let path = e.path();
            let id = path.file_stem()?.to_str().filter(|s| valid_id(s))?.to_string();
            let modified = e.metadata().ok()?.modified().ok()?;
            let (name, _) = inspect(&path, bot)?;
            Some(OwnFile { id, name, modified, path })
        })
        .collect();
    out.sort_by(|a, b| b.modified.cmp(&a.modified));
    out
}

fn read_range(f: &mut std::fs::File, start: u64, len: u64) -> String {
    let mut buf = Vec::new();
    if f.seek(SeekFrom::Start(start)).is_ok() {
        let _ = f.take(len).read_to_end(&mut buf);
    }
    String::from_utf8_lossy(&buf).into_owned()
}

/// `Some((name, summary))` when the file is a session of `bot` (its last matching name); `None` otherwise.
fn inspect(path: &Path, bot: &str) -> Option<(String, String)> {
    let mut f = std::fs::File::open(path).ok()?;
    let size = f.metadata().ok()?.len();
    let head = read_range(&mut f, 0, HEAD);
    let tail = if size > HEAD { read_range(&mut f, size.saturating_sub(TAIL).max(HEAD), TAIL) } else { String::new() };
    let (mut named, mut title, mut prompt) = (None::<String>, None, None);
    for line in head.lines().chain(tail.lines()) {
        // The first/last line of a window can be cut in the middle; those fail to parse and are skipped.
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else { continue };
        match v["type"].as_str() {
            Some("custom-title") => named = own(bot, v["customTitle"].as_str()).or(named),
            Some("agent-name") => named = own(bot, v["agentName"].as_str()).or(named),
            Some("ai-title") => title = v["aiTitle"].as_str().map(str::to_string),
            Some("user") if prompt.is_none() => prompt = user_text(&v),
            _ => {}
        }
    }
    named.map(|n| (n, one_line(&title.or(prompt).unwrap_or_default())))
}

fn own(bot: &str, name: Option<&str>) -> Option<String> {
    name.filter(|n| session_number(bot, n).is_some()).map(str::to_string)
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
        write(&dir, "aaa", &[&named("mt-bot-alpha-02"), prompt], 300);
        write(&dir, "bbb", &[&named("mt-bot-alpha-01"), r#"{"type":"user","message":{"content":[{"type":"text","text":"<system-reminder>x"}]}}"#,
            r#"{"type":"user","message":{"content":[{"type":"text","text":"second"}]}}"#, r#"{"type":"ai-title","aiTitle":"Nice title"}"#], 100);
        write(&dir, "ccc", &[&named("mt-bot-beta"), prompt], 50); // other bot
        write(&dir, "ddd", &[prompt], 10); // unnamed session of the same workdir
        write(&dir, "eee", &[r#"{"type":"agent-name","agentName":"mt-bot-alpha-03"}"#, "not json"], 400); // agent-name only
        let l = list(&root, wd, "alpha", 10);
        assert_eq!(l.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["bbb", "aaa", "eee"]);
        assert_eq!(l[0].summary, "Nice title");
        assert_eq!(l[1].summary, "fix the bug");
        assert_eq!(l[2].summary, "");
        assert_eq!(l[0].name, "mt-bot-alpha-01");
        assert_eq!(list(&root, wd, "alpha", 2).len(), 2);
        assert!(list(&root, wd, "gamma", 10).is_empty());
        assert!(list(&root, Path::new("/w/other"), "alpha", 10).is_empty());
        assert!(list(&root.join("missing"), wd, "alpha", 10).is_empty());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn same_name_files_fold_into_one_row_with_the_newest_as_representative() {
        let root = tmp("fold");
        let wd = Path::new("/w/f");
        let dir = root.join(project_dir_name(wd));
        let t = |n: &str| format!(r#"{{"type":"custom-title","customTitle":"{n}"}}"#);
        let ai = |s: &str| format!(r#"{{"type":"ai-title","aiTitle":"{s}"}}"#);
        write(&dir, "old1", &[&t("mt-bot-a-01"), &ai("first")], 300);
        write(&dir, "old2", &[&t("mt-bot-a-01"), &ai("after clear")], 200); // /clear: same name, new file
        write(&dir, "new1", &[&t("mt-bot-a-01"), &ai("latest")], 100);
        write(&dir, "other", &[&t("mt-bot-a-02")], 150);
        let l = list(&root, wd, "a", 10);
        assert_eq!(l.iter().map(|s| (s.id.as_str(), s.summary.as_str())).collect::<Vec<_>>(), [("new1", "latest"), ("other", "")]);
        assert_eq!(l[0].earlier.iter().map(|e| e.0.as_str()).collect::<Vec<_>>(), ["old2", "old1"]);
        assert!(l[1].earlier.is_empty());
        // limit counts rows (names), not files
        assert_eq!(list(&root, wd, "a", 1).len(), 1);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn arrange_puts_open_first_and_caps_past() {
        let s = |n: &str| Session { id: n.into(), modified: SystemTime::now(), summary: String::new(), name: n.into(), earlier: vec![] };
        let list: Vec<Session> = ["a", "b", "c", "d", "e", "f"].iter().map(|n| s(n)).collect();
        let (open, past, hidden) = arrange(list.clone(), &["d".to_string(), "b".to_string()], false);
        assert_eq!(open.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(), ["b", "d"]);
        assert_eq!(past.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(), ["a", "c", "e"]);
        assert_eq!(hidden, 1);
        let (_, past, hidden) = arrange(list, &["d".to_string()], true);
        assert_eq!((past.len(), hidden), (5, 0));
        assert_eq!(arrange(vec![], &[], false).2, 0);
    }

    #[test]
    fn numbering() {
        assert_eq!(numbered_name("a", 3), "mt-bot-a-03");
        assert_eq!(session_number("a", "mt-bot-a"), Some(1));
        assert_eq!(session_number("a", "mt-bot-a-07"), Some(7));
        assert_eq!(session_number("a", "mt-bot-a-x"), None);
        assert_eq!(session_number("a", "mt-bot-a-"), None);
        assert_eq!(session_number("a", "mt-bot-ab-01"), None);
        assert_eq!(session_number("a", "mt-bot-b-01"), None);
        assert_eq!(next_name("a", []), "mt-bot-a-01");
        assert_eq!(next_name("a", ["mt-bot-a"]), "mt-bot-a-02"); // legacy first session
        assert_eq!(next_name("a", ["mt-bot-a-01", "mt-bot-a-04", "mt-bot-b-09", "other"]), "mt-bot-a-05");
        assert_eq!(next_name("a", ["mt-bot-a-99"]), "mt-bot-a-100");
        assert_eq!(resume_name("a", "mt-bot-a-02", ["mt-bot-a-02", "mt-bot-a-03"]), "mt-bot-a-02");
        assert_eq!(resume_name("a", "mt-bot-a", ["mt-bot-a", "mt-bot-a-03"]), "mt-bot-a-04");
    }

    #[test]
    fn numbered_and_renamed_sessions_are_listed_with_their_last_name() {
        let root = tmp("num");
        let wd = Path::new("/w/n");
        let dir = root.join(project_dir_name(wd));
        let t = |n: &str| format!(r#"{{"type":"custom-title","customTitle":"{n}"}}"#);
        write(&dir, "s1", &[&t("mt-bot-a-01")], 30);
        write(&dir, "s2", &[&t("mt-bot-a"), &t("mt-bot-a-03")], 20);
        write(&dir, "s3", &[&t("mt-bot-a-02"), &t("my own name")], 10);
        let l = list(&root, wd, "a", 10);
        assert_eq!(l.iter().map(|s| (s.id.as_str(), s.name.as_str())).collect::<Vec<_>>(), [("s3", "mt-bot-a-02"), ("s2", "mt-bot-a-03"), ("s1", "mt-bot-a-01")]);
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

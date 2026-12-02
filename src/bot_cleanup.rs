//! `bot cleanup <bot>`: list what has piled up for a bot (old sessions, workdir leftovers, memory notes), let the
//! user pick, and move it to the Trash (or delete it for good). Nothing is touched without a confirmation
//! (`--dry-run` only lists). Protected, always: sessions that are running, git repositories in the workdir (and a
//! workdir that is one itself), MEMORY.md's "持ち主の指示" section, bot.yaml / ROLE.md / peers.yaml / inbox.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::bot::MEMORY_MD;

/// "Old" when `--older-than` is not given.
pub const DEFAULT_AGE: Duration = Duration::from_secs(30 * 86400);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Session,
    Workdir,
    Memory,
    /// The "学んだこと" section of MEMORY.md, emptied (only with `--clear-learned`).
    Learned,
}

impl Kind {
    fn label(self) -> &'static str {
        match self {
            Kind::Session => "session",
            Kind::Workdir => "workdir",
            Kind::Memory => "memory",
            Kind::Learned => "memory",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub kind: Kind,
    pub path: PathBuf,
    pub bytes: u64,
    pub modified: SystemTime,
    pub note: String,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Plan {
    pub items: Vec<Item>,
    /// Things that would qualify but are protected: `(what, why)`.
    pub protected: Vec<(String, String)>,
}

pub struct PlanInput<'a> {
    pub bot: &'a str,
    pub home: &'a Path,
    pub workdir: &'a Path,
    /// `<claude config>/projects`.
    pub projects: &'a Path,
    /// Session ids of running claude processes.
    pub live_ids: &'a [String],
    pub now: SystemTime,
    pub older_than: Duration,
    pub clear_learned: bool,
}

/// `30d`, `12h`, `2w`, `90m`; a bare number is days.
pub fn parse_age(s: &str) -> Result<Duration, String> {
    let s = s.trim();
    let (num, unit) = match s.char_indices().find(|(_, c)| !c.is_ascii_digit()) {
        Some((i, _)) => s.split_at(i),
        None => (s, "d"),
    };
    let n: u64 = num.parse().map_err(|_| format!("bad age `{s}` (examples: 30d, 12h, 2w)"))?;
    let secs = match unit {
        "m" => 60,
        "h" => 3600,
        "d" => 86400,
        "w" => 7 * 86400,
        _ => return Err(format!("bad age `{s}` (examples: 30d, 12h, 2w)")),
    };
    Ok(Duration::from_secs(n.saturating_mul(secs)))
}

/// Running claude sessions: `<claude config>/sessions/<pid>.json` files whose process is alive.
pub fn live_session_ids(claude_dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(claude_dir.join("sessions")).into_iter().flatten().flatten() {
        let Ok(text) = std::fs::read_to_string(e.path()) else { continue };
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else { continue };
        let (Some(pid), Some(id)) = (v["pid"].as_i64(), v["sessionId"].as_str()) else { continue };
        if pid_alive(pid as i32) {
            out.push(id.to_string());
        }
    }
    out
}

fn pid_alive(pid: i32) -> bool {
    // SAFETY: signal 0 only checks that the process exists.
    pid > 0 && (unsafe { libc::kill(pid, 0) } == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM))
}

fn tree_bytes(p: &Path) -> u64 {
    let Ok(m) = std::fs::symlink_metadata(p) else { return 0 };
    if m.is_dir() {
        std::fs::read_dir(p).into_iter().flatten().flatten().map(|e| tree_bytes(&e.path())).sum()
    } else {
        m.len()
    }
}

fn modified(p: &Path) -> Option<SystemTime> {
    std::fs::symlink_metadata(p).and_then(|m| m.modified()).ok()
}

fn is_old(m: SystemTime, now: SystemTime, older: Duration) -> bool {
    now.duration_since(m).map(|d| d >= older).unwrap_or(false)
}

/// The "学んだこと" section emptied back to the template, when it holds anything.
fn emptied_learned(memory_md: &str) -> Option<String> {
    let head = "## 学んだこと";
    let at = memory_md.find(head)?;
    let tail = &MEMORY_MD[MEMORY_MD.find(head)?..];
    let new = format!("{}{}", &memory_md[..at], tail);
    (new != memory_md).then_some(new)
}

pub fn build_plan(i: &PlanInput) -> Plan {
    let mut plan = Plan::default();

    // 1. Sessions of this bot (not the other sessions that share the workdir).
    let files = crate::bot_sessions::own_files(i.projects, i.workdir, i.bot);
    let live_names: Vec<&str> = files.iter().filter(|f| i.live_ids.contains(&f.id)).map(|f| f.name.as_str()).collect();
    for f in &files {
        if !is_old(f.modified, i.now, i.older_than) {
            continue;
        }
        if i.live_ids.contains(&f.id) || live_names.contains(&f.name.as_str()) {
            plan.protected.push((format!("session {} ({})", f.name, f.id), "running".into()));
            continue;
        }
        plan.items.push(Item { kind: Kind::Session, path: f.path.clone(), bytes: tree_bytes(&f.path), modified: f.modified, note: f.name.clone() });
    }

    // 2. What sits in the workdir: top-level entries only; git repositories are left alone.
    if i.workdir.join(".git").exists() {
        plan.protected.push((format!("workdir {}", i.workdir.display()), "is a git repository".into()));
    } else {
        let mut entries: Vec<PathBuf> = std::fs::read_dir(i.workdir).into_iter().flatten().flatten().map(|e| e.path()).collect();
        entries.sort();
        for p in entries {
            let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            if name == ".claude" {
                continue;
            }
            let Some(m) = modified(&p) else { continue };
            if !is_old(m, i.now, i.older_than) {
                continue;
            }
            if p.join(".git").exists() {
                plan.protected.push((format!("workdir/{name}"), "is a git repository".into()));
                continue;
            }
            plan.items.push(Item { kind: Kind::Workdir, bytes: tree_bytes(&p), modified: m, note: String::new(), path: p });
        }
    }

    // 3. Memory: journal days and memory/*.md. MEMORY.md itself is never listed (see `clear_learned`).
    let mem = i.home.join("memory");
    let mut notes: Vec<PathBuf> = std::fs::read_dir(mem.join("journal")).into_iter().flatten().flatten().map(|e| e.path()).collect();
    notes.extend(std::fs::read_dir(&mem).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "md")));
    notes.sort();
    for p in notes {
        let is_file = std::fs::symlink_metadata(&p).is_ok_and(|m| m.is_file());
        if !is_file || p.file_name().is_some_and(|n| n == ".gitkeep") {
            continue;
        }
        let Some(m) = modified(&p) else { continue };
        if is_old(m, i.now, i.older_than) {
            plan.items.push(Item { kind: Kind::Memory, bytes: tree_bytes(&p), modified: m, note: String::new(), path: p });
        }
    }
    if i.clear_learned {
        let path = i.home.join("MEMORY.md");
        if let Some(text) = std::fs::read_to_string(&path).ok().filter(|t| emptied_learned(t).is_some()) {
            plan.items.push(Item {
                kind: Kind::Learned,
                bytes: text.len() as u64,
                modified: modified(&path).unwrap_or(i.now),
                note: "「学んだこと」を空にする (持ち主の指示は残す)".into(),
                path,
            });
        }
    }
    plan
}

pub fn human_bytes(n: u64) -> String {
    const U: [&str; 4] = ["B", "KB", "MB", "GB"];
    let (mut v, mut u) = (n as f64, 0);
    while v >= 1024.0 && u < U.len() - 1 {
        v /= 1024.0;
        u += 1;
    }
    if u == 0 { format!("{n} B") } else { format!("{v:.1} {}", U[u]) }
}

/// The list shown before asking: `  1. [session] 12d  3.1 MB  <path>  <note>`.
pub fn render(plan: &Plan, now: SystemTime, home_dir: Option<&Path>) -> String {
    let mut out = String::new();
    for (n, it) in plan.items.iter().enumerate() {
        let shown = match home_dir.and_then(|h| it.path.strip_prefix(h).ok()) {
            Some(rel) => format!("~/{}", rel.display()),
            None => it.path.display().to_string(),
        };
        out.push_str(&format!(
            "{:>3}. [{}] {:>5}  {:>9}  {}{}\n",
            n + 1,
            it.kind.label(),
            crate::bot_sessions::ago(it.modified, now),
            human_bytes(it.bytes),
            shown,
            if it.note.is_empty() { String::new() } else { format!("  ({})", it.note) }
        ));
    }
    for (what, why) in &plan.protected {
        out.push_str(&format!("      kept: {what} ({why})\n"));
    }
    out
}

/// `all` / `a` / `y`, `none` / `n` / empty, or `1,3-5`: the 0-based indexes picked out of `len` items.
pub fn parse_selection(s: &str, len: usize) -> Result<Vec<usize>, String> {
    let s = s.trim().to_ascii_lowercase();
    if matches!(s.as_str(), "" | "n" | "no" | "none") {
        return Ok(Vec::new());
    }
    if matches!(s.as_str(), "a" | "all" | "y" | "yes") {
        return Ok((0..len).collect());
    }
    let mut out = Vec::new();
    for part in s.split(',') {
        let part = part.trim();
        let (a, b) = match part.split_once('-') {
            Some((a, b)) => (a.trim(), b.trim()),
            None => (part, part),
        };
        let (a, b): (usize, usize) = (a.parse().map_err(|_| format!("bad selection `{part}`"))?, b.parse().map_err(|_| format!("bad selection `{part}`"))?);
        if a == 0 || b < a || b > len {
            return Err(format!("`{part}` is out of range (1-{len})"));
        }
        out.extend(a - 1..b);
    }
    out.sort_unstable();
    out.dedup();
    Ok(out)
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Outcome {
    pub done: usize,
    pub bytes: u64,
    pub failed: Vec<String>,
    /// Where the items went (`None`: deleted for good).
    pub trashed_to: Option<PathBuf>,
}

/// Remove the picked items: moved under `<trash>/mt-bot-cleanup <bot> <unix secs>/` when `trash` is given (a move that
/// fails, e.g. across volumes, leaves the item where it is and is reported), else deleted for good.
pub fn execute(items: &[&Item], bot: &str, trash: Option<&Path>, now_secs: u64) -> Outcome {
    let mut out = Outcome::default();
    let batch = trash.map(|t| t.join(format!("mt-bot-cleanup {bot} {now_secs}")));
    for (n, it) in items.iter().enumerate() {
        let r: Result<(), String> = (|| {
            if it.kind == Kind::Learned {
                let text = std::fs::read_to_string(&it.path).map_err(|e| e.to_string())?;
                let new = emptied_learned(&text).ok_or("nothing to empty")?;
                if let Some(b) = &batch {
                    std::fs::create_dir_all(b).map_err(|e| e.to_string())?;
                    std::fs::write(b.join("MEMORY.md"), &text).map_err(|e| e.to_string())?;
                }
                return std::fs::write(&it.path, new).map_err(|e| e.to_string());
            }
            match &batch {
                Some(b) => {
                    let dir = b.join(it.kind.label());
                    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
                    let name = it.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    std::fs::rename(&it.path, dir.join(format!("{n:02}-{name}"))).map_err(|e| e.to_string())
                }
                None => {
                    let m = std::fs::symlink_metadata(&it.path).map_err(|e| e.to_string())?;
                    if m.is_dir() { std::fs::remove_dir_all(&it.path) } else { std::fs::remove_file(&it.path) }.map_err(|e| e.to_string())
                }
            }
        })();
        match r {
            Ok(()) => {
                out.done += 1;
                out.bytes += it.bytes;
            }
            Err(e) => out.failed.push(format!("{}: {e}", it.path.display())),
        }
    }
    if out.done > 0 {
        out.trashed_to = batch;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("mt-cleanup-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn set_age(p: &Path, days: u64) {
        let t = SystemTime::now() - Duration::from_secs(days * 86400);
        let f = std::fs::OpenOptions::new().write(true).open(p).or_else(|_| std::fs::File::open(p)).unwrap();
        f.set_modified(t).unwrap();
    }

    struct Fx {
        home: PathBuf,
        work: PathBuf,
        projects: PathBuf,
    }

    /// bot `b`: an old and a new session of its own, an old foreign one, memory notes, a workdir with leftovers.
    fn fx(tag: &str) -> Fx {
        let d = tmp(tag);
        let (home, work, projects) = (d.join("b"), d.join("work"), d.join("projects"));
        std::fs::create_dir_all(home.join("memory/journal")).unwrap();
        std::fs::create_dir_all(&work).unwrap();
        let pd = projects.join(crate::bot_sessions::project_dir_name(&work));
        std::fs::create_dir_all(&pd).unwrap();
        let sess = |id: &str, name: &str, days: u64| {
            let p = pd.join(format!("{id}.jsonl"));
            std::fs::write(&p, format!("{{\"type\":\"custom-title\",\"customTitle\":\"{name}\"}}\n")).unwrap();
            set_age(&p, days);
        };
        sess("old-1", "mt-bot-b-01", 60);
        sess("old-live", "mt-bot-b-02", 60);
        sess("new-1", "mt-bot-b-03", 1);
        let foreign = pd.join("foreign.jsonl");
        std::fs::write(&foreign, "{\"type\":\"custom-title\",\"customTitle\":\"other\"}\n").unwrap();
        set_age(&foreign, 90);
        std::fs::write(home.join("MEMORY.md"), "# Memory\n\n## 持ち主の指示\n\n- 大事\n\n## 学んだこと\n\n- 古い学び\n").unwrap();
        for (f, days) in [("memory/journal/old.md", 60), ("memory/journal/new.md", 1), ("memory/topic.md", 60), ("memory/journal/.gitkeep", 60)] {
            std::fs::write(home.join(f), "x").unwrap();
            set_age(&home.join(f), days);
        }
        std::fs::write(home.join("ROLE.md"), "role").unwrap();
        set_age(&home.join("ROLE.md"), 90);
        std::fs::write(work.join("scratch.txt"), "tmp").unwrap();
        set_age(&work.join("scratch.txt"), 60);
        std::fs::write(work.join("fresh.txt"), "tmp").unwrap();
        std::fs::create_dir_all(work.join("repo/.git")).unwrap();
        std::fs::write(work.join("repo/a.rs"), "fn main(){}").unwrap();
        set_age(&work.join("repo"), 90);
        Fx { home, work, projects }
    }

    fn input<'a>(f: &'a Fx, live: &'a [String]) -> PlanInput<'a> {
        PlanInput { bot: "b", home: &f.home, workdir: &f.work, projects: &f.projects, live_ids: live, now: SystemTime::now(), older_than: DEFAULT_AGE, clear_learned: false }
    }

    fn names(plan: &Plan) -> Vec<String> {
        plan.items.iter().map(|i| i.path.file_name().unwrap().to_string_lossy().into_owned()).collect()
    }

    #[test]
    fn ages_parse() {
        assert_eq!(parse_age("30d").unwrap(), Duration::from_secs(30 * 86400));
        assert_eq!(parse_age("12h").unwrap(), Duration::from_secs(12 * 3600));
        assert_eq!(parse_age("2w").unwrap(), Duration::from_secs(14 * 86400));
        assert_eq!(parse_age("7").unwrap(), Duration::from_secs(7 * 86400));
        assert!(parse_age("x").is_err() && parse_age("3y").is_err() && parse_age("").is_err());
    }

    #[test]
    fn plan_lists_old_things_and_protects_the_rest() {
        let f = fx("plan");
        let live = vec!["old-live".to_string()];
        let plan = build_plan(&input(&f, &live));
        let mut n = names(&plan);
        n.sort();
        // Old own session, old workdir leftover, old journal day and memory note. Not: the new ones, the other
        // session in the workdir, the running session, the git repo, MEMORY.md / ROLE.md, .gitkeep.
        assert_eq!(n, vec!["old-1.jsonl", "old.md", "scratch.txt", "topic.md"], "{n:?}");
        let prot: Vec<&str> = plan.protected.iter().map(|p| p.1.as_str()).collect();
        assert!(prot.contains(&"running") && prot.contains(&"is a git repository"), "{:?}", plan.protected);
        assert!(plan.items.iter().all(|i| i.bytes > 0));
    }

    #[test]
    fn a_git_workdir_is_never_listed() {
        let f = fx("gitwork");
        std::fs::create_dir_all(f.work.join(".git")).unwrap();
        let plan = build_plan(&input(&f, &[]));
        assert!(plan.items.iter().all(|i| i.kind != Kind::Workdir), "{:?}", plan.items);
        assert!(plan.protected.iter().any(|p| p.0.starts_with("workdir ")));
    }

    #[test]
    fn age_limit_decides() {
        let f = fx("age");
        let mut i = input(&f, &[]);
        i.older_than = Duration::from_secs(0);
        assert!(names(&build_plan(&i)).contains(&"new.md".to_string()));
        i.older_than = Duration::from_secs(365 * 86400);
        assert!(build_plan(&i).items.is_empty());
    }

    #[test]
    fn learned_section_is_emptied_only_on_request_and_owner_notes_survive() {
        let f = fx("learned");
        assert!(build_plan(&input(&f, &[])).items.iter().all(|i| i.kind != Kind::Learned));
        let mut i = input(&f, &[]);
        i.clear_learned = true;
        let plan = build_plan(&i);
        let item = plan.items.iter().find(|i| i.kind == Kind::Learned).expect("listed");
        let out = execute(&[item], "b", None, 1);
        assert_eq!(out.done, 1);
        let m = std::fs::read_to_string(f.home.join("MEMORY.md")).unwrap();
        assert!(m.contains("- 大事") && !m.contains("古い学び") && m.contains("## 学んだこと"), "{m}");
        // Already empty: nothing more to do.
        assert!(build_plan(&i).items.iter().all(|i| i.kind != Kind::Learned));
    }

    #[test]
    fn selection_parses() {
        assert_eq!(parse_selection("all", 3).unwrap(), vec![0, 1, 2]);
        assert_eq!(parse_selection("1,3", 3).unwrap(), vec![0, 2]);
        assert_eq!(parse_selection("2-3, 1", 3).unwrap(), vec![0, 1, 2]);
        assert!(parse_selection("", 3).unwrap().is_empty() && parse_selection("n", 3).unwrap().is_empty());
        assert!(parse_selection("4", 3).is_err() && parse_selection("0", 3).is_err() && parse_selection("x", 3).is_err() && parse_selection("3-1", 3).is_err());
    }

    #[test]
    fn execute_moves_to_the_trash_or_deletes_and_counts() {
        let f = fx("exec");
        let plan = build_plan(&input(&f, &[]));
        let trash = tmp("exec-trash");
        let refs: Vec<&Item> = plan.items.iter().collect();
        let out = execute(&refs, "b", Some(&trash), 42);
        assert_eq!((out.done, out.failed.len()), (plan.items.len(), 0), "{out:?}");
        assert_eq!(out.bytes, plan.items.iter().map(|i| i.bytes).sum::<u64>());
        let batch = trash.join("mt-bot-cleanup b 42");
        assert_eq!(out.trashed_to.as_deref(), Some(batch.as_path()));
        assert!(batch.join("session").is_dir() && batch.join("workdir").is_dir() && batch.join("memory").is_dir());
        assert!(!f.work.join("scratch.txt").exists());
        // What was protected or new is still there.
        assert!(f.work.join("repo/a.rs").exists() && f.work.join("fresh.txt").exists() && f.home.join("memory/journal/new.md").exists());
        assert!(f.home.join("ROLE.md").exists() && f.home.join("MEMORY.md").exists());
        // Without a trash: gone for good.
        let f2 = fx("exec2");
        let plan2 = build_plan(&input(&f2, &[]));
        let out2 = execute(&plan2.items.iter().collect::<Vec<_>>(), "b", None, 1);
        assert!(out2.trashed_to.is_none() && out2.failed.is_empty());
        assert!(!f2.work.join("scratch.txt").exists());
    }

    #[test]
    fn nothing_changes_until_execute_is_called() {
        let f = fx("dry");
        let before = (std::fs::read_dir(&f.work).unwrap().count(), std::fs::read_dir(f.home.join("memory")).unwrap().count());
        let plan = build_plan(&input(&f, &[]));
        let _ = render(&plan, SystemTime::now(), None);
        assert_eq!(before, (std::fs::read_dir(&f.work).unwrap().count(), std::fs::read_dir(f.home.join("memory")).unwrap().count()));
        assert!(!plan.items.is_empty());
    }

    #[test]
    fn live_sessions_come_from_alive_pids_only() {
        let d = tmp("live");
        std::fs::create_dir_all(d.join("sessions")).unwrap();
        let me = std::process::id();
        std::fs::write(d.join("sessions/a.json"), format!("{{\"pid\":{me},\"sessionId\":\"alive-1\"}}")).unwrap();
        std::fs::write(d.join("sessions/b.json"), "{\"pid\":2147483000,\"sessionId\":\"dead-1\"}").unwrap();
        std::fs::write(d.join("sessions/c.json"), "not json").unwrap();
        assert_eq!(live_session_ids(&d), vec!["alive-1".to_string()]);
    }

    #[test]
    fn bytes_are_readable() {
        assert_eq!(human_bytes(500), "500 B");
        assert_eq!(human_bytes(2048), "2.0 KB");
        assert_eq!(human_bytes(3 * 1024 * 1024), "3.0 MB");
    }
}

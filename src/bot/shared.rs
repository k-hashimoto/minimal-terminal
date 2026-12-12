//! The system unit's shared places (#136 chapters 3 and 15, #145): `locks/`, `tasks/` and `conversations/` under the
//! root. A bot reaches them only through `grants` on those places (`read`, `create`, `append`, `write`, `lock`); the
//! app keeps no process of its own for them: everything below is plain file operations that are atomic on their own.
//!
//! * **locks** (`locks/<resource>.<gen>.lock`): the lock is the file of the highest generation. Taking it is the
//!   exclusive publish (`link`) of generation `g + 1` after the current one has expired or been released, so of any
//!   number of bots racing for a free or expired lock exactly one wins, with no cleanup process and no window where
//!   a stale reader can remove a fresh lock. Releasing keeps the file with an expiry of 0 (generations only grow).
//! * **tasks** (`tasks/<state>/<id>.md`): a state change is one `rename` into another state's directory, so of two
//!   bots claiming the same task exactly one `rename` finds the file.
//! * **conversations** (`conversations/<name>.md`): append-only; each entry is one `O_APPEND` write.

use std::io::Write as _;
use std::path::{Path, PathBuf};

use crate::bot::delivery::{iso8601, new_id};
use crate::bot::unit::{self, Verb};

pub const LOCKS: &str = "locks";
pub const TASKS: &str = "tasks";
pub const CONVERSATIONS: &str = "conversations";
pub const STATES: [&str; 3] = ["todo", "doing", "done"];
/// How long a lock lasts when no TTL is asked for.
pub const DEFAULT_TTL_SECS: u64 = 300;

pub const SYSTEM_YAML: &str = "version: 1\nname: system\nfs:\n  shared: [locks, tasks, conversations]\n";

/// Make the system unit (`system/bot.yaml`) and its places exist. Never overwrites an existing manifest.
/// Returns whether the manifest was written.
pub fn ensure_system(root: &Path) -> Result<bool, String> {
    let io = |p: &Path, e: std::io::Error| format!("{}: {e}", p.display());
    let manifest = root.join("system/bot.yaml");
    let wrote = !manifest.exists();
    if wrote {
        std::fs::create_dir_all(root.join("system")).map_err(|e| io(&root.join("system"), e))?;
        std::fs::write(&manifest, SYSTEM_YAML).map_err(|e| io(&manifest, e))?;
    }
    for s in STATES {
        let d = root.join(TASKS).join(s);
        std::fs::create_dir_all(&d).map_err(|e| io(&d, e))?;
    }
    for d in [LOCKS, CONVERSATIONS] {
        std::fs::create_dir_all(root.join(d)).map_err(|e| io(&root.join(d), e))?;
    }
    Ok(wrote)
}

fn valid_resource(s: &str) -> bool {
    !s.is_empty() && s.len() <= 64 && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
}

fn io_err(p: &Path, e: std::io::Error) -> String {
    format!("{}: {e}", p.display())
}

/// Write `text` to a temp file next to `dest` and return its path.
fn temp_next_to(dest: &Path, text: &str) -> Result<PathBuf, String> {
    let dir = dest.parent().ok_or("no parent directory")?;
    let tmp = dir.join(format!(".tmp-{}", new_id(crate::bot::delivery::now_ms())));
    std::fs::write(&tmp, text).map_err(|e| io_err(&tmp, e))?;
    Ok(tmp)
}

// ------------------------------------------------------------------- authorization

/// Whether `who` may use `verb` on the shared place `place` (`locks`, `tasks`, `conversations`): the owner always may;
/// a bot needs a grant whose path covers the place. `write` includes `create` and `append`.
pub fn authorize(root: &Path, user_home: Option<&Path>, who: &str, place: &str, verb: Verb) -> Result<(), String> {
    if who == unit::OWNER {
        return Ok(());
    }
    let report = unit::check(root, user_home);
    let Some(u) = report.effective.units.get(who) else {
        return Err(format!("`{who}` is not a bot unit"));
    };
    let target = root.join(place);
    let ok = u.grants.iter().any(|g| {
        let p = Path::new(&g.path);
        let abs = unit::glob_prefix(&if p.is_absolute() { p.to_path_buf() } else { root.join(p) });
        target.starts_with(abs)
            && g.verbs.iter().any(|v| *v == verb || (*v == Verb::Write && matches!(verb, Verb::Create | Verb::Append)))
    });
    if ok {
        Ok(())
    } else {
        let verb = format!("{verb:?}").to_lowercase();
        Err(format!("`{who}` has no `{verb}` grant on `{place}`: ask the owner (`bot send --from {who} owner ...`), do not edit the manifests yourself"))
    }
}

// ------------------------------------------------------------------------- locks

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LockInfo {
    pub resource: String,
    pub generation: u64,
    pub owner: String,
    pub token: String,
    /// Unix ms; 0 once released.
    pub expires_ms: u128,
}

impl LockInfo {
    pub fn live(&self, now_ms: u128) -> bool {
        self.expires_ms > now_ms
    }
    fn text(&self) -> String {
        format!(
            "owner: {}\ntoken: {}\nexpires-at-ms: {}\nexpires-at: {}\n",
            self.owner,
            self.token,
            self.expires_ms,
            if self.expires_ms == 0 { "released".to_string() } else { iso8601(self.expires_ms) }
        )
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Acquire {
    Got(LockInfo),
    /// Someone else holds it, unexpired.
    Held(LockInfo),
}

fn lock_path(root: &Path, resource: &str, generation: u64) -> PathBuf {
    root.join(LOCKS).join(format!("{resource}.{generation}.lock"))
}

fn generations(root: &Path, resource: &str) -> Vec<u64> {
    let prefix = format!("{resource}.");
    let mut v: Vec<u64> = std::fs::read_dir(root.join(LOCKS))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            name.strip_prefix(&prefix)?.strip_suffix(".lock")?.parse().ok()
        })
        .collect();
    v.sort_unstable();
    v
}

fn read_lock(root: &Path, resource: &str, generation: u64) -> Option<LockInfo> {
    let text = std::fs::read_to_string(lock_path(root, resource, generation)).ok()?;
    let get = |k: &str| text.lines().find_map(|l| l.strip_prefix(k)?.strip_prefix(": ")).map(str::to_string);
    Some(LockInfo { resource: resource.to_string(), generation, owner: get("owner")?, token: get("token")?, expires_ms: get("expires-at-ms")?.parse().ok()? })
}

/// The current state of `resource`'s lock: the highest generation, if there is one.
pub fn lock_status(root: &Path, resource: &str) -> Result<Option<LockInfo>, String> {
    if !valid_resource(resource) {
        return Err(format!("`{resource}`: use letters, digits, `-` and `_` (max 64)"));
    }
    let Some(&g) = generations(root, resource).last() else { return Ok(None) };
    // A file that exists but cannot be read yet or is garbled counts as held: never take a lock we cannot understand.
    Ok(Some(read_lock(root, resource, g).unwrap_or(LockInfo { resource: resource.into(), generation: g, owner: "?".into(), token: String::new(), expires_ms: u128::MAX })))
}

/// Take the lock if it is free, released or expired. Exactly one of any number of concurrent callers gets it.
pub fn lock_acquire(root: &Path, resource: &str, owner: &str, ttl_ms: u128, now_ms: u128) -> Result<Acquire, String> {
    if !valid_resource(resource) {
        return Err(format!("`{resource}`: use letters, digits, `-` and `_` (max 64)"));
    }
    std::fs::create_dir_all(root.join(LOCKS)).map_err(|e| io_err(&root.join(LOCKS), e))?;
    for _ in 0..16 {
        let cur = lock_status(root, resource)?;
        if let Some(c) = &cur {
            if c.live(now_ms) {
                return Ok(Acquire::Held(c.clone()));
            }
        }
        let generation = cur.map_or(1, |c| c.generation + 1);
        let info = LockInfo { resource: resource.into(), generation, owner: owner.into(), token: new_id(now_ms), expires_ms: now_ms + ttl_ms };
        let dest = lock_path(root, resource, generation);
        let tmp = temp_next_to(&dest, &info.text())?;
        // `link` fails if `dest` exists: the exclusive publish of a complete file.
        let linked = std::fs::hard_link(&tmp, &dest);
        let _ = std::fs::remove_file(&tmp);
        match linked {
            Ok(()) => {
                for g in generations(root, resource).into_iter().filter(|g| *g < generation) {
                    let _ = std::fs::remove_file(lock_path(root, resource, g));
                }
                return Ok(Acquire::Got(info));
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(io_err(&dest, e)),
        }
    }
    Err(format!("could not settle the lock `{resource}` (too many concurrent attempts)"))
}

fn held_by(root: &Path, resource: &str, token: &str) -> Result<LockInfo, String> {
    match lock_status(root, resource)? {
        Some(c) if c.token == token => Ok(c),
        Some(c) => Err(format!("the lock `{resource}` is not yours any more (now {} / generation {})", c.owner, c.generation)),
        None => Err(format!("there is no lock `{resource}`")),
    }
}

fn rewrite(root: &Path, info: &LockInfo) -> Result<(), String> {
    let dest = lock_path(root, &info.resource, info.generation);
    let tmp = temp_next_to(&dest, &info.text())?;
    std::fs::rename(&tmp, &dest).map_err(|e| io_err(&dest, e))
}

/// Give the lock back (only the holder, by token). The file stays with an expiry of 0 so generations only grow.
pub fn lock_release(root: &Path, resource: &str, token: &str) -> Result<(), String> {
    let mut cur = held_by(root, resource, token)?;
    cur.expires_ms = 0;
    rewrite(root, &cur)
}

/// Push the expiry out (only the holder, by token, and only if no one took over since).
pub fn lock_renew(root: &Path, resource: &str, token: &str, ttl_ms: u128, now_ms: u128) -> Result<LockInfo, String> {
    let mut cur = held_by(root, resource, token)?;
    cur.expires_ms = now_ms + ttl_ms;
    rewrite(root, &cur)?;
    // Someone may have taken over between the check and the write: then this renewal does not count.
    held_by(root, resource, token)
}

// ------------------------------------------------------------------------- tasks

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Task {
    pub id: String,
    pub state: String,
    pub title: String,
    pub assignee: String,
    pub path: PathBuf,
}

fn task_path(root: &Path, state: &str, id: &str) -> PathBuf {
    root.join(TASKS).join(state).join(format!("{id}.md"))
}

fn valid_task_id(s: &str) -> bool {
    !s.is_empty() && s.len() <= 128 && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
}

fn frontmatter(text: &str, key: &str) -> String {
    let mut lines = text.lines();
    if lines.next() != Some("---") {
        return String::new();
    }
    for l in lines {
        if l == "---" {
            break;
        }
        if let Some(v) = l.strip_prefix(key).and_then(|r| r.strip_prefix(':')) {
            return v.trim().to_string();
        }
    }
    String::new()
}

fn set_assignee(text: &str, assignee: &str) -> String {
    let mut out = String::new();
    let mut in_front = false;
    for (i, l) in text.lines().enumerate() {
        if i == 0 && l == "---" {
            in_front = true;
        } else if in_front && l == "---" {
            in_front = false;
        } else if in_front && l.starts_with("assignee:") {
            out.push_str(&format!("assignee: {assignee}\n"));
            continue;
        }
        out.push_str(l);
        out.push('\n');
    }
    out
}

fn load_task(path: &Path, state: &str) -> Option<Task> {
    let text = std::fs::read_to_string(path).ok()?;
    let id = path.file_stem()?.to_string_lossy().into_owned();
    Some(Task { id, state: state.into(), title: frontmatter(&text, "title"), assignee: frontmatter(&text, "assignee"), path: path.to_path_buf() })
}

/// A new task in `todo`. The title is one line.
pub fn task_add(root: &Path, by: &str, title: &str, body: &str, now_ms: u128) -> Result<String, String> {
    let title = title.trim();
    if title.is_empty() || title.contains('\n') {
        return Err("a task needs a one-line title".into());
    }
    ensure_system(root)?;
    let id = new_id(now_ms);
    let text = format!("---\nid: {id}\ntitle: {title}\ncreated-by: {by}\ncreated-at: {}\nassignee:\n---\n{}\n", iso8601(now_ms), body.trim_end());
    let dest = task_path(root, "todo", &id);
    let tmp = temp_next_to(&dest, &text)?;
    std::fs::rename(&tmp, &dest).map_err(|e| io_err(&dest, e))?;
    Ok(id)
}

pub fn task_list(root: &Path, state: Option<&str>) -> Vec<Task> {
    let mut v = Vec::new();
    for s in STATES.iter().filter(|s| state.is_none_or(|w| w == **s)) {
        let Ok(rd) = std::fs::read_dir(root.join(TASKS).join(s)) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().is_some_and(|x| x == "md") && !e.file_name().to_string_lossy().starts_with('.') {
                v.extend(load_task(&p, s));
            }
        }
    }
    v.sort_by(|a, b| a.id.cmp(&b.id));
    v
}

pub fn task_find(root: &Path, id: &str) -> Option<Task> {
    if !valid_task_id(id) {
        return None;
    }
    STATES.iter().find_map(|s| load_task(&task_path(root, s, id), s))
}

/// Move a task to another state in one `rename`. Moving into `doing` makes `by` the assignee; a task someone else is
/// working on is theirs (or the owner's) to move.
pub fn task_move(root: &Path, id: &str, to: &str, by: &str) -> Result<Task, String> {
    if !STATES.contains(&to) {
        return Err(format!("`{to}` is not a task state ({})", STATES.join(", ")));
    }
    let t = task_find(root, id).ok_or_else(|| format!("no task `{id}`"))?;
    if t.state == to {
        return Err(format!("task `{id}` is already {to}"));
    }
    if !t.assignee.is_empty() && t.assignee != by && by != unit::OWNER {
        return Err(format!("task `{id}` is {} by {}", t.state, t.assignee));
    }
    let dest = task_path(root, to, id);
    // If another bot moved it first, the source no longer exists and this fails: exactly one mover wins.
    std::fs::rename(&t.path, &dest).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            format!("task `{id}` was moved by someone else just now")
        } else {
            io_err(&dest, e)
        }
    })?;
    let assignee = if to == "doing" { by.to_string() } else { t.assignee.clone() };
    if assignee != t.assignee {
        let text = std::fs::read_to_string(&dest).map_err(|e| io_err(&dest, e))?;
        let tmp = temp_next_to(&dest, &set_assignee(&text, &assignee))?;
        std::fs::rename(&tmp, &dest).map_err(|e| io_err(&dest, e))?;
    }
    Ok(Task { state: to.into(), assignee, path: dest, ..t })
}

// ------------------------------------------------------------------ conversations

fn conversation_path(root: &Path, name: &str) -> Result<PathBuf, String> {
    if !valid_resource(name) {
        return Err(format!("`{name}`: use letters, digits, `-` and `_` (max 64)"));
    }
    Ok(root.join(CONVERSATIONS).join(format!("{name}.md")))
}

/// Add one entry at the end. It is a single `O_APPEND` write, so entries of concurrent writers do not interleave.
pub fn conversation_append(root: &Path, name: &str, by: &str, text: &str, now_ms: u128) -> Result<(), String> {
    let path = conversation_path(root, name)?;
    std::fs::create_dir_all(root.join(CONVERSATIONS)).map_err(|e| io_err(&root.join(CONVERSATIONS), e))?;
    let entry = format!("\n## {} {by}\n\n{}\n", iso8601(now_ms), text.trim_end());
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(&path).map_err(|e| io_err(&path, e))?;
    f.write_all(entry.as_bytes()).map_err(|e| io_err(&path, e))
}

/// The conversation, or its last `tail` entries.
pub fn conversation_read(root: &Path, name: &str, tail: Option<usize>) -> Result<String, String> {
    let path = conversation_path(root, name)?;
    let text = std::fs::read_to_string(&path).map_err(|e| io_err(&path, e))?;
    let Some(n) = tail else { return Ok(text) };
    let starts: Vec<usize> = text.match_indices("\n## ").map(|(i, _)| i).collect();
    let from = starts.len().saturating_sub(n);
    Ok(starts.get(from).map_or(String::new(), |i| text[*i..].to_string()))
}

// ------------------------------------------------------------------------ tests

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Barrier};

    struct Fx(PathBuf);

    impl Fx {
        fn new() -> Fx {
            static N: AtomicUsize = AtomicUsize::new(0);
            let root = std::env::temp_dir().join(format!("mt-shared-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
            let _ = std::fs::remove_dir_all(&root);
            std::fs::create_dir_all(&root).unwrap();
            Fx(root)
        }
        fn bot(&self, name: &str, grants: &str) {
            let p = self.0.join(format!("bots/{name}/bot.yaml"));
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, format!("version: 1\nname: {name}\nagent: {{ kind: claude }}\nfs:\n  home: bots/{name}\n  outbox: outbox/{name}\n  mailbox: mailbox/{name}\n{grants}\n")).unwrap();
            std::fs::create_dir_all(self.0.join(format!("outbox/{name}"))).unwrap();
            std::fs::create_dir_all(self.0.join(format!("mailbox/{name}"))).unwrap();
        }
    }

    impl Drop for Fx {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// Run `f(i)` on `n` threads released at the same moment.
    fn race<T: Send + 'static>(n: usize, f: impl Fn(usize) -> T + Send + Sync + 'static) -> Vec<T> {
        let (gate, f) = (Arc::new(Barrier::new(n)), Arc::new(f));
        let hs: Vec<_> = (0..n)
            .map(|i| {
                let (gate, f) = (gate.clone(), f.clone());
                std::thread::spawn(move || {
                    gate.wait();
                    f(i)
                })
            })
            .collect();
        hs.into_iter().map(|h| h.join().unwrap()).collect()
    }

    #[test]
    fn ensure_system_makes_the_unit_and_places_and_keeps_an_existing_manifest() {
        let fx = Fx::new();
        assert!(ensure_system(&fx.0).unwrap());
        assert!(!ensure_system(&fx.0).unwrap());
        for d in ["locks", "conversations", "tasks/todo", "tasks/doing", "tasks/done"] {
            assert!(fx.0.join(d).is_dir(), "{d}");
        }
        fx.bot("a", "");
        let r = unit::check(&fx.0, Some(Path::new("/h")));
        assert!(!r.diags.iter().any(|d| d.code == "system-missing"));
        assert_eq!(r.errors(), 0, "{:?}", r.diags.iter().map(|d| d.to_string()).collect::<Vec<_>>());
        std::fs::write(fx.0.join("system/bot.yaml"), "version: 1\nname: system\nfs:\n  shared: [locks]\n").unwrap();
        assert!(!ensure_system(&fx.0).unwrap());
        assert!(std::fs::read_to_string(fx.0.join("system/bot.yaml")).unwrap().contains("[locks]"));
    }

    #[test]
    fn grants_decide_who_may_use_a_shared_place() {
        let fx = Fx::new();
        ensure_system(&fx.0).unwrap();
        fx.bot("a", "grants:\n  - { path: locks, verbs: [lock] }\n  - { path: tasks, verbs: [write, read] }\n  - { path: conversations, verbs: [append, read] }");
        fx.bot("b", "");
        let can = |who: &str, place: &str, v: Verb| authorize(&fx.0, Some(Path::new("/h")), who, place, v);
        assert!(can("a", "locks", Verb::Lock).is_ok());
        assert!(can("a", "tasks", Verb::Create).is_ok(), "write includes create");
        assert!(can("a", "conversations", Verb::Append).is_ok());
        assert!(can("a", "conversations", Verb::Write).is_err(), "append is not write");
        assert!(can("a", "locks", Verb::Read).unwrap_err().contains("ask the owner"));
        assert!(can("b", "locks", Verb::Lock).is_err());
        assert!(can("owner", "locks", Verb::Lock).is_ok());
        assert!(can("ghost", "locks", Verb::Lock).unwrap_err().contains("not a bot unit"));
    }

    #[test]
    fn a_free_lock_goes_to_exactly_one_of_many_racers_every_time() {
        for round in 0..30 {
            let fx = Fx::new();
            let root = Arc::new(fx.0.clone());
            let got = race(8, {
                let root = root.clone();
                move |i| lock_acquire(&root, "deploy", &format!("bot{i}"), 60_000, 1_000).unwrap()
            });
            let winners: Vec<_> = got.iter().filter(|g| matches!(g, Acquire::Got(_))).collect();
            assert_eq!(winners.len(), 1, "round {round}: {got:?}");
            let Acquire::Got(w) = winners[0] else { unreachable!() };
            for g in &got {
                if let Acquire::Held(h) = g {
                    assert_eq!((&h.owner, h.generation), (&w.owner, 1), "the losers see the winner");
                }
            }
        }
    }

    #[test]
    fn an_expired_lock_is_taken_over_by_exactly_one_even_when_many_race_for_it() {
        for round in 0..30 {
            let fx = Fx::new();
            let Acquire::Got(old) = lock_acquire(&fx.0, "deploy", "crashed", 1_000, 1_000).unwrap() else { panic!() };
            assert_eq!(old.expires_ms, 2_000);
            let root = Arc::new(fx.0.clone());
            // Everyone saw it expire (now = 5_000).
            let got = race(8, {
                let root = root.clone();
                move |i| lock_acquire(&root, "deploy", &format!("bot{i}"), 60_000, 5_000).unwrap()
            });
            let winners: Vec<&LockInfo> = got.iter().filter_map(|g| if let Acquire::Got(i) = g { Some(i) } else { None }).collect();
            assert_eq!(winners.len(), 1, "round {round}: {got:?}");
            assert_eq!(winners[0].generation, 2);
            // The old generation is gone, the new one is what everyone reads.
            assert_eq!(generations(&fx.0, "deploy"), vec![2]);
            assert_eq!(lock_status(&fx.0, "deploy").unwrap().unwrap().owner, winners[0].owner);
        }
    }

    #[test]
    fn held_released_renewed_and_not_yours() {
        let fx = Fx::new();
        let Acquire::Got(a) = lock_acquire(&fx.0, "r", "a", 10_000, 0).unwrap() else { panic!() };
        // Held until the expiry, by name.
        assert!(matches!(lock_acquire(&fx.0, "r", "b", 10_000, 9_999).unwrap(), Acquire::Held(h) if h.owner == "a"));
        // Only the holder (token) renews or releases.
        assert!(lock_release(&fx.0, "r", "wrong").unwrap_err().contains("not yours"));
        assert_eq!(lock_renew(&fx.0, "r", &a.token, 10_000, 9_000).unwrap().expires_ms, 19_000);
        assert!(matches!(lock_acquire(&fx.0, "r", "b", 10_000, 15_000).unwrap(), Acquire::Held(_)));
        lock_release(&fx.0, "r", &a.token).unwrap();
        assert!(!lock_status(&fx.0, "r").unwrap().unwrap().live(15_000));
        let Acquire::Got(b) = lock_acquire(&fx.0, "r", "b", 10_000, 15_000).unwrap() else { panic!("released locks are free") };
        assert_eq!(b.generation, 2);
        // a's old token is not valid any more: a cannot renew or release over b.
        assert!(lock_renew(&fx.0, "r", &a.token, 1, 16_000).unwrap_err().contains("not yours"));
        assert!(lock_release(&fx.0, "r", &a.token).is_err());
        assert!(lock_status(&fx.0, "r").unwrap().unwrap().live(16_000));
        // An independent resource.
        assert!(matches!(lock_acquire(&fx.0, "other", "a", 1, 0).unwrap(), Acquire::Got(_)));
        assert_eq!(lock_status(&fx.0, "none").unwrap(), None);
        assert!(lock_acquire(&fx.0, "../x", "a", 1, 0).is_err());
        assert!(lock_acquire(&fx.0, "a.b", "a", 1, 0).is_err(), "a dot would blur generation parsing");
        // A garbled file counts as held.
        std::fs::write(lock_path(&fx.0, "bad", 1), "").unwrap();
        assert!(matches!(lock_acquire(&fx.0, "bad", "a", 1, u64::MAX as u128).unwrap(), Acquire::Held(_)));
    }

    #[test]
    fn tasks_move_between_states_and_exactly_one_claimant_wins() {
        let fx = Fx::new();
        let id = task_add(&fx.0, "owner", "fix the build", "see CI\n", 1_000).unwrap();
        let t = task_find(&fx.0, &id).unwrap();
        assert_eq!((t.state.as_str(), t.title.as_str(), t.assignee.as_str()), ("todo", "fix the build", ""));
        assert!(task_add(&fx.0, "owner", "two\nlines", "", 1).is_err());
        assert!(task_add(&fx.0, "owner", "  ", "", 1).is_err());
        // Many bots claim the same task at once.
        for round in 0..20 {
            let id = task_add(&fx.0, "owner", &format!("t{round}"), "", 2_000 + round).unwrap();
            let root = Arc::new(fx.0.clone());
            let res = race(8, {
                let (root, id) = (root.clone(), id.clone());
                move |i| task_move(&root, &id, "doing", &format!("bot{i}"))
            });
            assert_eq!(res.iter().filter(|r| r.is_ok()).count(), 1, "round {round}: {res:?}");
            let won = res.iter().find_map(|r| r.as_ref().ok()).unwrap();
            let now = task_find(&fx.0, &id).unwrap();
            assert_eq!((now.state.as_str(), now.assignee.as_str()), ("doing", won.assignee.as_str()));
            assert!(!task_path(&fx.0, "todo", &id).exists());
        }
        // Someone else's task is theirs to move; the owner may.
        let id = task_add(&fx.0, "owner", "x", "", 9_000).unwrap();
        task_move(&fx.0, &id, "doing", "a").unwrap();
        assert!(task_move(&fx.0, &id, "done", "b").unwrap_err().contains("by a"));
        let t = task_move(&fx.0, &id, "done", "a").unwrap();
        assert_eq!((t.state.as_str(), t.assignee.as_str()), ("done", "a"));
        assert_eq!(task_move(&fx.0, &id, "done", "a").unwrap_err(), format!("task `{id}` is already done"));
        assert!(task_move(&fx.0, &id, "nope", "a").is_err());
        assert!(task_move(&fx.0, "ghost", "done", "a").unwrap_err().contains("no task"));
        assert!(task_find(&fx.0, "../x").is_none());
        // The body survives the rewrite and lists are per state, oldest first.
        assert!(std::fs::read_to_string(task_path(&fx.0, "done", &id)).unwrap().contains("assignee: a\n---\n"));
        assert_eq!(task_list(&fx.0, Some("done")).len(), 1);
        assert_eq!(task_list(&fx.0, None).len(), 1 + 20 + 1);
        assert!(task_list(&fx.0, Some("todo")).iter().all(|t| t.state == "todo"));
        // The owner takes over a task from anyone.
        let id2 = task_add(&fx.0, "owner", "y", "", 9_001).unwrap();
        task_move(&fx.0, &id2, "doing", "a").unwrap();
        assert!(task_move(&fx.0, &id2, "todo", "owner").is_ok());
    }

    #[test]
    fn conversations_only_grow_and_concurrent_entries_do_not_interleave() {
        let fx = Fx::new();
        conversation_append(&fx.0, "design", "a", "first", 0).unwrap();
        let root = Arc::new(fx.0.clone());
        race(8, {
            let root = root.clone();
            move |i| {
                for k in 0..10 {
                    conversation_append(&root, "design", &format!("bot{i}"), &format!("line {k} {}", "x".repeat(2000)), 1_000).unwrap();
                }
            }
        });
        let text = conversation_read(&fx.0, "design", None).unwrap();
        assert!(text.starts_with("\n## 1970-01-01T00:00:00Z a\n\nfirst\n"));
        assert_eq!(text.matches("\n## ").count(), 81);
        // Every entry is whole: a heading, a blank line, one line of 2000 x.
        for entry in text.split("\n## ").skip(2) {
            let body: Vec<&str> = entry.lines().collect();
            assert_eq!(body.len(), 3, "{entry:?}");
            assert!(body[2].starts_with("line ") && body[2].ends_with(&"x".repeat(2000)));
        }
        let tail = conversation_read(&fx.0, "design", Some(2)).unwrap();
        assert_eq!(tail.matches("\n## ").count(), 2);
        assert!(conversation_read(&fx.0, "../x", None).is_err());
        assert!(conversation_read(&fx.0, "missing", None).is_err());
    }
}

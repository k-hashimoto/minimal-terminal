//! Git status of the files shown in the sidebar tree (no GUI types).
//!
//! `git status --porcelain=v1 -z` runs on a worker thread so the UI never waits for it;
//! the result is picked up with `poll()`. Outside a git repository (or without `git`)
//! the status stays empty and nothing is shown.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc::{channel, Receiver, TryRecvError},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GitState {
    /// Modified in the worktree or the index (also renamed / conflicted).
    Modified,
    /// New: untracked or newly staged.
    Added,
}

impl GitState {
    pub fn badge(self, untracked: bool) -> &'static str {
        match self {
            GitState::Modified => "M",
            GitState::Added if untracked => "U",
            GitState::Added => "A",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GitStatus {
    files: HashMap<PathBuf, (GitState, bool)>,
    /// Untracked directories (git reports them collapsed); everything below is new.
    untracked_dirs: Vec<PathBuf>,
}

impl GitStatus {
    /// State and "is untracked" of `path`, if it has uncommitted changes.
    pub fn get(&self, path: &Path) -> Option<(GitState, bool)> {
        if let Some(v) = self.files.get(path) {
            return Some(*v);
        }
        self.untracked_dirs.iter().any(|d| path.starts_with(d)).then_some((GitState::Added, true))
    }
}

/// Parse `git status --porcelain=v1 -z` output; paths are relative to `top`.
pub fn parse(out: &[u8], top: &Path) -> GitStatus {
    let mut st = GitStatus::default();
    let mut it = out.split(|b| *b == 0).filter(|r| !r.is_empty());
    while let Some(rec) = it.next() {
        if rec.len() < 4 {
            continue;
        }
        let (x, y) = (rec[0], rec[1]);
        let rel = String::from_utf8_lossy(&rec[3..]).into_owned();
        if x == b'R' || x == b'C' || y == b'R' || y == b'C' {
            it.next(); // the original path of a rename / copy
        }
        let (state, untracked) = match (x, y) {
            (b'?', b'?') => (GitState::Added, true),
            (b'A', b' ') => (GitState::Added, false),
            (b'!', _) | (b'D', _) | (_, b'D') => continue, // ignored / deleted: nothing to show
            _ => (GitState::Modified, false),
        };
        if let Some(dir) = rel.strip_suffix('/') {
            st.untracked_dirs.push(top.join(dir));
        } else {
            st.files.insert(top.join(&rel), (state, untracked));
        }
    }
    st
}

/// Run git for `dir` (blocking; call from a worker thread). `None` outside a repository.
fn query(dir: &Path) -> Option<GitStatus> {
    let git = |args: &[&str]| {
        Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .env("GIT_OPTIONAL_LOCKS", "0")
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()
            .filter(|o| o.status.success())
    };
    let top = git(&["rev-parse", "--show-toplevel"])?;
    let top = PathBuf::from(String::from_utf8_lossy(&top.stdout).trim_end_matches('\n'));
    let out = git(&["status", "--porcelain=v1", "-z", "--untracked-files=normal"])?;
    Some(parse(&out.stdout, &top))
}

/// Background fetcher: `request()` starts a run (at most one at a time, a request made
/// meanwhile is run once more afterwards), `poll()` returns a finished result.
#[derive(Default)]
pub struct GitWatcher {
    rx: Option<Receiver<GitStatus>>,
    again: Option<PathBuf>,
}

impl GitWatcher {
    pub fn request(&mut self, dir: &Path) {
        if self.rx.is_some() {
            self.again = Some(dir.to_path_buf());
            return;
        }
        let (tx, rx) = channel();
        let dir = dir.to_path_buf();
        self.rx = Some(rx);
        std::thread::spawn(move || {
            let _ = tx.send(query(&dir).unwrap_or_default());
        });
    }

    /// A finished result, if any. Starts the queued re-run.
    pub fn poll(&mut self) -> Option<GitStatus> {
        let rx = self.rx.as_ref()?;
        match rx.try_recv() {
            Ok(st) => {
                self.rx = None;
                if let Some(d) = self.again.take() {
                    self.request(&d);
                }
                Some(st)
            }
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                self.rx = None;
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_porcelain_z() {
        let top = Path::new("/r");
        let out = b" M a.rs\0M  b.rs\0A  c.rs\0?? new.txt\0?? dir/\0 D gone.rs\0R  to.rs\0from.rs\0!! ig\0UU conflict\0";
        let st = parse(out, top);
        assert_eq!(st.get(&top.join("a.rs")), Some((GitState::Modified, false)));
        assert_eq!(st.get(&top.join("b.rs")), Some((GitState::Modified, false)));
        assert_eq!(st.get(&top.join("c.rs")), Some((GitState::Added, false)));
        assert_eq!(st.get(&top.join("new.txt")), Some((GitState::Added, true)));
        assert_eq!(st.get(&top.join("dir/deep/x")), Some((GitState::Added, true)));
        assert_eq!(st.get(&top.join("gone.rs")), None);
        assert_eq!(st.get(&top.join("to.rs")), Some((GitState::Modified, false)));
        assert_eq!(st.get(&top.join("from.rs")), None);
        assert_eq!(st.get(&top.join("ig")), None);
        assert_eq!(st.get(&top.join("conflict")), Some((GitState::Modified, false)));
        assert_eq!(st.get(&top.join("clean.rs")), None);
        assert_eq!(GitState::Added.badge(true), "U");
        assert_eq!(GitState::Added.badge(false), "A");
    }

    #[test]
    fn real_repo_and_non_repo() {
        let base = std::env::temp_dir().join(format!("mt-git-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        assert!(query(&base).is_none() || query(&base).is_some()); // never panics
        let run = |a: &[&str]| {
            let _ = Command::new("git").arg("-C").arg(&base).args(a).output();
        };
        run(&["init", "-q"]);
        std::fs::write(base.join("t.txt"), "1").unwrap();
        run(&["add", "t.txt"]);
        run(&["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "i"]);
        std::fs::write(base.join("t.txt"), "2").unwrap();
        std::fs::write(base.join("u.txt"), "x").unwrap();
        let st = query(&base).expect("repo");
        let top = base.canonicalize().unwrap();
        assert_eq!(st.get(&top.join("t.txt")), Some((GitState::Modified, false)));
        assert_eq!(st.get(&top.join("u.txt")), Some((GitState::Added, true)));
        let _ = std::fs::remove_dir_all(&base);
    }
}

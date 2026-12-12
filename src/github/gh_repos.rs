//! The set of GitHub repositories the Issue screens work on, and which one is selected (no GUI types).
//!
//! Candidates come from two places: the `github.repos` setting, and the `origin` remote of the directories the
//! app has open (pane cwds, bot workdirs). `RepoSelection` merges them without duplicates and keeps one selected
//! repository; the selection is saved in the session and rounded to the first candidate when it is gone.

// Nothing calls this yet: the Issue screens (#206, #207) are its users.
#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::Arc;

use crate::github::gh_issues::RepoId;

/// The GitHub repository a remote URL points at: `https://github.com/o/r(.git)`, `git@github.com:o/r.git`,
/// `ssh://git@github.com/o/r`. Other hosts give `None`.
pub fn parse_remote_url(url: &str) -> Option<RepoId> {
    let u = url.trim().trim_end_matches('/');
    let path = if let Some(rest) = u.strip_prefix("git@github.com:") {
        rest
    } else {
        let after_scheme = u.split_once("://").map(|(_, r)| r)?;
        let after_user = after_scheme.rsplit_once('@').map(|(_, r)| r).unwrap_or(after_scheme);
        let (host, path) = after_user.split_once('/')?;
        // an optional `:port` is tolerated; the host itself must be github.com
        if !host.split(':').next()?.eq_ignore_ascii_case("github.com") {
            return None;
        }
        path
    };
    RepoId::parse(path.strip_suffix(".git").unwrap_or(path))
}

/// Candidates in order: the configured ones, then the discovered ones; a repository already listed
/// (compared case-insensitively) is skipped.
pub fn merge_candidates(configured: &[RepoId], discovered: &[RepoId]) -> Vec<RepoId> {
    let mut out: Vec<RepoId> = Vec::new();
    for r in configured.iter().chain(discovered) {
        if !out.iter().any(|o| o.key() == r.key()) {
            out.push(r.clone());
        }
    }
    out
}

/// Candidate repositories and the selected one. `selected` is one of the candidates, or `None` exactly
/// when there are none. `saved` is a selection restored from the session that no candidate matched yet
/// (the origin lookup may finish after the settings): it wins as soon as it appears, until the user selects.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RepoSelection {
    candidates: Vec<RepoId>,
    selected: Option<RepoId>,
    saved: Option<RepoId>,
}

impl RepoSelection {
    /// A selection restored from the session file; a malformed value counts as none.
    pub fn restored(saved: Option<&str>) -> RepoSelection {
        RepoSelection { saved: saved.and_then(RepoId::parse), ..Default::default() }
    }

    pub fn candidates(&self) -> &[RepoId] {
        &self.candidates
    }

    pub fn selected(&self) -> Option<&RepoId> {
        self.selected.as_ref()
    }

    /// What goes into the session file: the selection, or the restored value still waiting for its candidate.
    pub fn selected_string(&self) -> Option<String> {
        self.selected.as_ref().or(self.saved.as_ref()).map(|r| r.to_string())
    }

    /// Replace the candidates. The selection becomes the restored value if it is among them, else stays
    /// when still among them, else the first candidate (a gone or out-of-range selection rounds to the first).
    pub fn set_candidates(&mut self, candidates: Vec<RepoId>) {
        let find = |r: &RepoId| candidates.iter().find(|c| c.key() == r.key()).cloned();
        self.selected = self
            .saved
            .as_ref()
            .and_then(find)
            .or_else(|| self.selected.as_ref().and_then(find))
            .or_else(|| candidates.first().cloned());
        self.candidates = candidates;
    }

    /// Select `repo` (must be a candidate). False, and nothing changes, otherwise.
    pub fn select(&mut self, repo: &RepoId) -> bool {
        match self.candidates.iter().find(|c| c.key() == repo.key()) {
            Some(c) => {
                self.selected = Some(c.clone());
                self.saved = None;
                true
            }
            None => false,
        }
    }
}

/// `origin` of the git repository at `dir` as a GitHub repository (blocking; call from a worker thread).
pub fn origin_repo(dir: &Path) -> Option<RepoId> {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["remote", "get-url", "origin"])
        .env("GIT_OPTIONAL_LOCKS", "0")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()
        .filter(|o| o.status.success())?;
    parse_remote_url(&String::from_utf8_lossy(&out.stdout))
}

/// Looks the directories up in the order given; the same directory is not asked twice.
pub type OriginFn = Arc<dyn Fn(&Path) -> Option<RepoId> + Send + Sync>;

/// Background lookup of the GitHub repositories behind a set of directories (same shape as `GitWatcher`:
/// at most one run at a time, a request made meanwhile is run once more afterwards).
pub struct OriginScan {
    origin: OriginFn,
    rx: Option<Receiver<Vec<RepoId>>>,
    again: Option<Vec<PathBuf>>,
}

impl OriginScan {
    pub fn new(origin: OriginFn) -> OriginScan {
        OriginScan { origin, rx: None, again: None }
    }

    pub fn with_git() -> OriginScan {
        OriginScan::new(Arc::new(|d| origin_repo(d)))
    }

    pub fn request(&mut self, dirs: &[PathBuf]) {
        if self.rx.is_some() {
            self.again = Some(dirs.to_vec());
            return;
        }
        let (tx, rx) = channel();
        let (origin, dirs) = (self.origin.clone(), dirs.to_vec());
        self.rx = Some(rx);
        std::thread::spawn(move || {
            let mut seen: Vec<&PathBuf> = Vec::new();
            let mut found = Vec::new();
            for d in &dirs {
                if seen.contains(&d) {
                    continue;
                }
                seen.push(d);
                if let Some(r) = origin(d) {
                    found.push(r);
                }
            }
            let _ = tx.send(merge_candidates(&[], &found));
        });
    }

    /// A finished result, if any. Starts the queued re-run.
    pub fn poll(&mut self) -> Option<Vec<RepoId>> {
        let rx = self.rx.as_ref()?;
        match rx.try_recv() {
            Ok(v) => {
                self.rx = None;
                if let Some(d) = self.again.take() {
                    self.request(&d);
                }
                Some(v)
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

    fn r(s: &str) -> RepoId {
        RepoId::parse(s).unwrap()
    }

    #[test]
    fn remote_urls_of_github() {
        for u in [
            "https://github.com/octo/hello.git",
            "https://github.com/octo/hello",
            "https://github.com/octo/hello/",
            "https://user:tok@github.com/octo/hello.git",
            "git@github.com:octo/hello.git",
            "ssh://git@github.com/octo/hello.git",
            "ssh://git@github.com:22/octo/hello",
            "https://GitHub.com/octo/hello.git\n",
        ] {
            assert_eq!(parse_remote_url(u), Some(r("octo/hello")), "{u}");
        }
        for u in ["", "https://gitlab.com/o/r.git", "git@gitlab.com:o/r.git", "/local/path/repo", "https://github.com/onlyowner", "https://github.com/a/b/c", "https://evilgithub.com/o/r"] {
            assert_eq!(parse_remote_url(u), None, "{u}");
        }
    }

    #[test]
    fn merge_keeps_order_and_drops_duplicates() {
        let m = merge_candidates(&[r("a/one"), r("b/two"), r("A/ONE")], &[r("b/Two"), r("c/three"), r("c/three")]);
        assert_eq!(m, vec![r("a/one"), r("b/two"), r("c/three")]);
        assert!(merge_candidates(&[], &[]).is_empty());
    }

    #[test]
    fn selection_restores_and_rounds_to_the_first() {
        let mut s = RepoSelection::restored(Some("b/two"));
        assert_eq!(s.selected(), None);
        assert_eq!(s.selected_string().as_deref(), Some("b/two"), "kept for the next save while unresolved");
        s.set_candidates(vec![r("a/one"), r("b/two")]);
        assert_eq!(s.selected_string().as_deref(), Some("b/two"));
        // a saved selection that is gone / invalid / absent rounds to the first candidate
        for want in [Some("z/gone"), Some("not a repo"), None] {
            let mut s = RepoSelection::restored(want);
            s.set_candidates(vec![r("a/one"), r("b/two")]);
            assert_eq!(s.selected_string().as_deref(), Some("a/one"), "{want:?}");
        }
        // case differences still match
        let mut s = RepoSelection::restored(Some("b/two"));
        s.set_candidates(vec![r("a/one"), r("B/Two")]);
        assert_eq!(s.selected_string().as_deref(), Some("B/Two"));
    }

    #[test]
    fn restored_selection_wins_when_its_candidate_arrives_late() {
        let mut s = RepoSelection::restored(Some("o/discovered"));
        s.set_candidates(vec![r("a/configured")]); // the origin lookup has not finished
        assert_eq!(s.selected_string().as_deref(), Some("a/configured"));
        s.set_candidates(vec![r("a/configured"), r("o/discovered")]);
        assert_eq!(s.selected_string().as_deref(), Some("o/discovered"));
        // after the user chooses, the restored value no longer overrides
        assert!(s.select(&r("a/configured")));
        s.set_candidates(vec![r("a/configured"), r("o/discovered")]);
        assert_eq!(s.selected_string().as_deref(), Some("a/configured"));
    }

    #[test]
    fn selection_survives_a_changed_candidate_list() {
        let mut s = RepoSelection::default();
        s.set_candidates(vec![r("a/one"), r("b/two")]);
        assert_eq!(s.selected_string().as_deref(), Some("a/one"));
        assert!(s.select(&r("b/two")));
        assert!(!s.select(&r("x/none")));
        assert_eq!(s.selected_string().as_deref(), Some("b/two"));
        // still there: kept
        s.set_candidates(vec![r("c/new"), r("b/two")]);
        assert_eq!(s.selected_string().as_deref(), Some("b/two"));
        // gone: first candidate
        s.set_candidates(vec![r("c/new"), r("d/four")]);
        assert_eq!(s.selected_string().as_deref(), Some("c/new"));
        // nothing left: nothing selected
        s.set_candidates(vec![]);
        assert_eq!(s.selected(), None);
        assert!(s.candidates().is_empty());
    }

    #[test]
    fn origin_scan_runs_in_the_background_and_skips_repeats() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let calls = Arc::new(AtomicUsize::new(0));
        let c = calls.clone();
        let origin: OriginFn = Arc::new(move |d| {
            c.fetch_add(1, Ordering::SeqCst);
            match d.to_str()? {
                "/w/a" | "/w/a2" => Some(r("o/a")),
                "/w/b" => Some(r("o/b")),
                _ => None,
            }
        });
        let mut scan = OriginScan::new(origin);
        scan.request(&["/w/a".into(), "/w/a".into(), "/w/none".into(), "/w/a2".into(), "/w/b".into()]);
        let mut got = None;
        for _ in 0..200 {
            got = scan.poll();
            if got.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(got, Some(vec![r("o/a"), r("o/b")]));
        assert_eq!(calls.load(Ordering::SeqCst), 4, "the repeated directory was asked once");
    }

    #[test]
    fn origin_repo_reads_a_real_git_remote() {
        let base = std::env::temp_dir().join(format!("mt-gh-origin-{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos())));
        std::fs::create_dir_all(&base).unwrap();
        assert_eq!(origin_repo(&base), None, "not a repository");
        let git = |a: &[&str]| {
            let _ = Command::new("git").arg("-C").arg(&base).args(a).output();
        };
        git(&["init", "-q"]);
        assert_eq!(origin_repo(&base), None, "no origin");
        git(&["remote", "add", "origin", "git@github.com:octo/hello.git"]);
        assert_eq!(origin_repo(&base), Some(r("octo/hello")));
        let _ = std::fs::remove_dir_all(&base);
    }
}

//! State of the Issue list screen (no GUI types): which repository, which state filter, the title filter,
//! what was loaded (or why not), the cursor, and the issue chosen for the detail screen (#207).
//!
//! `workspace.rs` only draws this and forwards keys / clicks. Loading goes through `GhClient`, so a
//! slow `gh` never blocks the UI; `poll()` picks up the result. A result that belongs to an older request
//! (another repository or filter was chosen meanwhile) is dropped.

use crate::github::gh_issues::{GhClient, GhError, IssueSummary, Request, Response, StateFilter, DEFAULT_LIMIT};
use crate::github::gh_repos::RepoSelection;

/// What the list area shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Load {
    /// No repository to list yet.
    NoRepo,
    Loading,
    Loaded,
    Failed(GhError),
}

/// How a failure is told to the user: a short heading and what to do about it.
pub fn describe_error(e: &GhError) -> (&'static str, &'static str) {
    match e {
        GhError::NotInstalled => ("gh が見つかりません", "GitHub CLI をインストールしてください (https://cli.github.com)"),
        GhError::NotAuthenticated(_) => ("gh にログインしていません", "ターミナルで `gh auth login` を実行してください"),
        GhError::PermissionDenied(_) => ("このリポジトリを読む権限がありません", "リポジトリ名と、gh のログイン先アカウントを確認してください"),
        GhError::Network(_) => ("GitHub に接続できません", "ネットワークを確認して再読み込みしてください"),
        GhError::Timeout => ("gh が時間内に終わりませんでした", "再読み込みしてください"),
        GhError::Parse(_) => ("gh の出力を読めませんでした", "gh を更新して再読み込みしてください"),
        GhError::Invalid(_) | GhError::Failed(_) => ("取得に失敗しました", ""),
    }
}

/// `2026-01-02T03:04:05Z` -> `2026-01-02 03:04` (UTC as GitHub gives it). Anything else is shown as is.
pub fn short_time(rfc3339: &str) -> String {
    match (rfc3339.get(..10), rfc3339.get(11..16)) {
        (Some(d), Some(t)) if rfc3339.as_bytes().get(10) == Some(&b'T') => format!("{d} {t}"),
        _ => rfc3339.to_string(),
    }
}

pub struct IssuesState {
    pub repos: RepoSelection,
    pub filter: StateFilter,
    /// Title filter typed on the screen.
    pub query: String,
    /// Everything `gh` returned for the repository / state filter.
    pub list: Vec<IssueSummary>,
    pub load: Load,
    /// Cursor: index into `visible()`.
    pub cursor: usize,
    /// Issue chosen with Enter / click; the detail screen (#207) opens it.
    pub opened: Option<u64>,
    /// The repository drop-down is open.
    pub menu_open: bool,
    /// Repositories added on the screen (saved with the session), in the order they were added.
    pub added: Vec<crate::github::gh_issues::RepoId>,
    /// `Some` while the "add a repository" input is open: what has been typed.
    pub adding: Option<String>,
    /// Why the last add was refused.
    pub add_error: Option<String>,
    /// The `github.repos` setting and the `origin`s found behind open directories (the other two sources).
    configured: Vec<crate::github::gh_issues::RepoId>,
    discovered: Vec<crate::github::gh_issues::RepoId>,
    client: GhClient,
    /// Id of the request whose answer is wanted.
    inflight: Option<u64>,
}

impl IssuesState {
    pub fn new(client: GhClient) -> IssuesState {
        IssuesState {
            repos: RepoSelection::default(),
            filter: StateFilter::Open,
            query: String::new(),
            list: Vec::new(),
            load: Load::NoRepo,
            cursor: 0,
            opened: None,
            menu_open: false,
            added: Vec::new(),
            adding: None,
            add_error: None,
            configured: Vec::new(),
            discovered: Vec::new(),
            client,
            inflight: None,
        }
    }

    /// The list after the title filter: case-insensitive substring of the title; `#12` or `12` also matches the
    /// number, and the labels are searched too.
    pub fn visible(&self) -> Vec<&IssueSummary> {
        let q = self.query.trim().to_lowercase();
        let num = q.trim_start_matches('#');
        self.list
            .iter()
            .filter(|i| {
                q.is_empty()
                    || i.title.to_lowercase().contains(&q)
                    || (!num.is_empty() && i.number.to_string().contains(num))
                    || i.labels.iter().any(|l| l.name.to_lowercase().contains(&q))
            })
            .collect()
    }

    /// Start (or restart) loading the selected repository. Whatever was loaded stays until the answer arrives.
    pub fn reload(&mut self) {
        match self.repos.selected().cloned() {
            None => {
                self.inflight = None;
                self.list.clear();
                self.load = Load::NoRepo;
            }
            Some(repo) => {
                self.inflight = Some(self.client.submit(Request::List { repo, state: self.filter, limit: DEFAULT_LIMIT }));
                self.load = Load::Loading;
            }
        }
        self.clamp_cursor();
    }

    /// Candidates in order: the setting, what was added here, then what was discovered (no duplicates).
    fn recompute(&mut self) -> bool {
        let mut mine = self.configured.clone();
        mine.extend(self.added.iter().cloned());
        self.set_candidates(crate::github::gh_repos::merge_candidates(&mine, &self.discovered))
    }

    pub fn set_configured(&mut self, repos: Vec<crate::github::gh_issues::RepoId>) -> bool {
        self.configured = repos;
        self.recompute()
    }

    pub fn set_discovered(&mut self, repos: Vec<crate::github::gh_issues::RepoId>) -> bool {
        self.discovered = repos;
        self.recompute()
    }

    /// Repositories restored from the session file.
    pub fn restore_added(&mut self, repos: Vec<crate::github::gh_issues::RepoId>) {
        self.added = crate::github::gh_repos::merge_candidates(&repos, &[]);
        self.recompute();
    }

    /// Open the input for a new repository.
    pub fn start_add(&mut self) {
        self.adding = Some(String::new());
        self.add_error = None;
    }

    pub fn cancel_add(&mut self) {
        self.adding = None;
        self.add_error = None;
    }

    /// Typed text for the add input (control characters dropped).
    pub fn push_add(&mut self, text: &str) {
        if let Some(a) = self.adding.as_mut() {
            a.extend(text.chars().filter(|c| !c.is_control()));
            self.add_error = None;
        }
    }

    pub fn pop_add(&mut self) {
        if let Some(a) = self.adding.as_mut() {
            a.pop();
            self.add_error = None;
        }
    }

    /// What was typed -> a repository: `owner/name`, or a GitHub URL (`https://github.com/o/r`, `git@github.com:o/r.git`).
    pub fn parse_typed(text: &str) -> Option<crate::github::gh_issues::RepoId> {
        let t = text.trim();
        crate::github::gh_issues::RepoId::parse(t).or_else(|| crate::github::gh_repos::parse_remote_url(t)).or_else(|| {
            // `github.com/o/r` without a scheme
            t.strip_prefix("github.com/").and_then(|r| crate::github::gh_issues::RepoId::parse(r.trim_end_matches('/').trim_end_matches(".git")))
        })
    }

    /// Add the typed repository and select it. On refusal the input stays open with the reason in `add_error`.
    pub fn commit_add(&mut self) -> Result<crate::github::gh_issues::RepoId, String> {
        let typed = self.adding.clone().unwrap_or_default();
        let Some(repo) = Self::parse_typed(&typed) else {
            let e = if typed.trim().is_empty() { "リポジトリ名を入力してください (owner/name)" } else { "owner/name か GitHub の URL で入力してください" };
            self.add_error = Some(e.to_string());
            return Err(e.to_string());
        };
        // A repository that is already a candidate is only selected (under its own spelling).
        let repo = match self.repos.candidates().iter().find(|c| c.key() == repo.key()) {
            Some(c) => c.clone(),
            None => {
                self.added.push(repo.clone());
                self.recompute();
                repo
            }
        };
        self.adding = None;
        self.add_error = None;
        self.menu_open = false;
        self.select_repo(&repo);
        Ok(repo)
    }

    /// Forget a repository that was added here. (Ones from the setting or an `origin` cannot be removed here.)
    /// The selection moves to the first candidate when it was the removed one.
    pub fn remove_added(&mut self, repo: &crate::github::gh_issues::RepoId) -> bool {
        let before = self.added.len();
        self.added.retain(|a| a.key() != repo.key());
        if self.added.len() == before {
            return false;
        }
        self.recompute();
        true
    }

    /// Whether `repo` can be removed from the drop-down: added here and not also given by the setting / an `origin`.
    pub fn is_removable(&self, repo: &crate::github::gh_issues::RepoId) -> bool {
        self.added.iter().any(|a| a.key() == repo.key())
            && !self.configured.iter().chain(&self.discovered).any(|c| c.key() == repo.key())
    }

    /// New candidates (settings + discovered `origin`s). Reloads when the selected repository changed.
    /// Returns whether anything visible changed.
    fn set_candidates(&mut self, candidates: Vec<crate::github::gh_issues::RepoId>) -> bool {
        let (before_sel, before_cands) = (self.repos.selected().cloned(), self.repos.candidates().to_vec());
        self.repos.set_candidates(candidates);
        let changed = before_sel != self.repos.selected().cloned();
        if changed {
            self.reload();
        }
        changed || before_cands != self.repos.candidates()
    }

    /// Choose a repository from the drop-down and reload it.
    pub fn select_repo(&mut self, repo: &crate::github::gh_issues::RepoId) {
        self.menu_open = false;
        if self.repos.selected().is_some_and(|s| s.key() == repo.key()) {
            return;
        }
        if self.repos.select(repo) {
            self.cursor = 0;
            self.opened = None;
            self.reload();
        }
    }

    pub fn set_filter(&mut self, f: StateFilter) {
        if self.filter != f {
            self.filter = f;
            self.cursor = 0;
            self.reload();
        }
    }

    pub fn set_query(&mut self, q: String) {
        self.query = q;
        self.cursor = 0;
    }

    pub fn push_query(&mut self, text: &str) {
        let mut q = std::mem::take(&mut self.query);
        q.extend(text.chars().filter(|c| !c.is_control()));
        self.set_query(q);
    }

    pub fn pop_query(&mut self) {
        let mut q = std::mem::take(&mut self.query);
        q.pop();
        self.set_query(q);
    }

    fn clamp_cursor(&mut self) {
        let n = self.visible().len();
        self.cursor = if n == 0 { 0 } else { self.cursor.min(n - 1) };
    }

    /// Move the cursor by `delta` rows (stops at both ends).
    pub fn move_cursor(&mut self, delta: isize) {
        let n = self.visible().len();
        self.cursor = if n == 0 { 0 } else { (self.cursor as isize + delta).clamp(0, n as isize - 1) as usize };
    }

    /// Choose the issue under the cursor (Enter).
    pub fn open_cursor(&mut self) -> Option<u64> {
        let n = self.visible().get(self.cursor).map(|i| i.number)?;
        self.opened = Some(n);
        Some(n)
    }

    /// Choose the issue in row `ix` of `visible()` (click).
    pub fn open_row(&mut self, ix: usize) -> Option<u64> {
        let n = self.visible().get(ix).map(|i| i.number)?;
        self.cursor = ix;
        self.opened = Some(n);
        Some(n)
    }

    /// Take finished loads. True when the screen must be redrawn.
    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        for f in self.client.poll() {
            if Some(f.id) != self.inflight {
                continue; // an answer for a repository / filter that is no longer shown
            }
            self.inflight = None;
            changed = true;
            match f.result {
                Ok(Response::List(v)) => {
                    self.list = v;
                    self.load = Load::Loaded;
                }
                Ok(_) => self.load = Load::Failed(GhError::Parse("unexpected answer".into())),
                Err(e) => {
                    self.list.clear();
                    self.load = Load::Failed(e);
                }
            }
            self.clamp_cursor();
        }
        changed
    }

    pub fn is_busy(&self) -> bool {
        self.inflight.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::github::gh_issues::{Exec, Invocation, IssueState, RepoId};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    fn r(s: &str) -> RepoId {
        RepoId::parse(s).unwrap()
    }

    fn json(items: &[(u64, &str, &str)]) -> String {
        let v: Vec<String> = items
            .iter()
            .map(|(n, t, s)| format!(r#"{{"number":{n},"title":"{t}","state":"{s}","labels":[{{"name":"bug"}}],"assignees":[],"updatedAt":"2026-01-02T03:04:05Z"}}"#))
            .collect();
        format!("[{}]", v.join(","))
    }

    /// An Exec answering by repository (the `-R` argument) and state filter, recording the calls.
    fn exec(calls: Arc<Mutex<Vec<Invocation>>>) -> Exec {
        Arc::new(move |i| {
            calls.lock().unwrap().push(i.clone());
            let repo = i.args.iter().position(|a| a == "-R").map(|p| i.args[p + 1].clone()).unwrap();
            let state = i.args.iter().position(|a| a == "--state").map(|p| i.args[p + 1].clone()).unwrap();
            match (repo.as_str(), state.as_str()) {
                ("o/a", "open") => Ok(json(&[(3, "Fix crash", "OPEN"), (2, "Add Docs", "OPEN")])),
                ("o/a", "all") => Ok(json(&[(3, "Fix crash", "OPEN"), (1, "Old", "CLOSED")])),
                ("o/b", _) => Ok(json(&[(9, "Other repo", "OPEN")])),
                ("o/denied", _) => Err(GhError::PermissionDenied("HTTP 404".into())),
                _ => Ok("[]".into()),
            }
        })
    }

    fn wait(s: &mut IssuesState) {
        for _ in 0..300 {
            if s.poll() && !s.is_busy() {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("no answer");
    }

    fn state() -> (IssuesState, Arc<Mutex<Vec<Invocation>>>) {
        let calls = Arc::new(Mutex::new(Vec::new()));
        (IssuesState::new(GhClient::new(exec(calls.clone()))), calls)
    }

    #[test]
    fn no_candidates_is_its_own_state() {
        let (mut s, calls) = state();
        assert!(!s.set_candidates(vec![]));
        assert_eq!(s.load, Load::NoRepo);
        s.reload();
        assert_eq!(s.load, Load::NoRepo);
        assert!(calls.lock().unwrap().is_empty());
    }

    #[test]
    fn candidates_load_the_first_repository() {
        let (mut s, calls) = state();
        assert!(s.set_candidates(vec![r("o/a"), r("o/b")]));
        assert_eq!(s.load, Load::Loading);
        wait(&mut s);
        assert_eq!(s.load, Load::Loaded);
        assert_eq!(s.list.len(), 2);
        assert!(calls.lock().unwrap()[0].args.join(" ").contains("-R o/a --state open"));
        // the same candidates again change nothing and do not reload
        assert!(!s.set_candidates(vec![r("o/a"), r("o/b")]));
        assert_eq!(calls.lock().unwrap().len(), 1);
    }

    #[test]
    fn switching_repository_reloads_and_resets_the_cursor() {
        let (mut s, _) = state();
        s.set_candidates(vec![r("o/a"), r("o/b")]);
        wait(&mut s);
        s.move_cursor(1);
        assert_eq!(s.cursor, 1);
        s.menu_open = true;
        s.select_repo(&r("o/b"));
        assert!(!s.menu_open);
        assert_eq!((s.cursor, &s.load), (0, &Load::Loading));
        wait(&mut s);
        assert_eq!(s.list.iter().map(|i| i.number).collect::<Vec<_>>(), vec![9]);
        assert_eq!(s.repos.selected_string().as_deref(), Some("o/b"));
        // a repository that is not a candidate is refused
        s.select_repo(&r("x/none"));
        assert_eq!(s.repos.selected_string().as_deref(), Some("o/b"));
    }

    #[test]
    fn a_stale_answer_is_dropped() {
        let (mut s, _) = state();
        s.set_candidates(vec![r("o/a"), r("o/b")]);
        s.select_repo(&r("o/b")); // the answer for o/a is still on its way
        wait(&mut s);
        for _ in 0..20 {
            s.poll();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(s.list.iter().map(|i| i.number).collect::<Vec<_>>(), vec![9]);
    }

    #[test]
    fn state_filter_reloads_with_that_state() {
        let (mut s, calls) = state();
        s.set_candidates(vec![r("o/a")]);
        wait(&mut s);
        s.set_filter(StateFilter::All);
        wait(&mut s);
        assert_eq!(s.list.len(), 2);
        assert_eq!(s.list[1].state, IssueState::Closed);
        assert!(calls.lock().unwrap()[1].args.join(" ").contains("--state all"));
        s.set_filter(StateFilter::All); // unchanged: no call
        assert_eq!(calls.lock().unwrap().len(), 2);
    }

    #[test]
    fn errors_are_kept_apart_and_clear_the_list() {
        let (mut s, _) = state();
        s.set_candidates(vec![r("o/a"), r("o/denied")]);
        wait(&mut s);
        assert_eq!(s.list.len(), 2);
        s.select_repo(&r("o/denied"));
        wait(&mut s);
        assert_eq!(s.load, Load::Failed(GhError::PermissionDenied("HTTP 404".into())));
        assert!(s.list.is_empty());
        for e in [
            GhError::NotInstalled,
            GhError::NotAuthenticated("x".into()),
            GhError::PermissionDenied("x".into()),
            GhError::Network("x".into()),
            GhError::Timeout,
        ] {
            assert!(!describe_error(&e).0.is_empty() && !describe_error(&e).1.is_empty());
        }
        let heads: std::collections::HashSet<_> = [GhError::NotInstalled, GhError::NotAuthenticated(String::new()), GhError::PermissionDenied(String::new()), GhError::Network(String::new())]
            .iter()
            .map(|e| describe_error(e).0)
            .collect();
        assert_eq!(heads.len(), 4, "each kind reads differently");
    }

    #[test]
    fn title_filter_cursor_and_open() {
        let (mut s, _) = state();
        s.set_candidates(vec![r("o/a")]);
        wait(&mut s);
        assert_eq!(s.visible().len(), 2);
        s.push_query("DOCS");
        assert_eq!(s.visible().iter().map(|i| i.number).collect::<Vec<_>>(), vec![2]);
        s.set_query("#3".into());
        assert_eq!(s.visible().iter().map(|i| i.number).collect::<Vec<_>>(), vec![3]);
        s.set_query("bug".into()); // label
        assert_eq!(s.visible().len(), 2);
        s.set_query("zzz".into());
        assert!(s.visible().is_empty());
        assert_eq!(s.open_cursor(), None);
        s.set_query(String::new());
        s.move_cursor(5);
        assert_eq!(s.cursor, 1, "stops at the last row");
        s.move_cursor(-5);
        assert_eq!(s.cursor, 0);
        assert_eq!(s.open_cursor(), Some(3));
        assert_eq!(s.open_row(1), Some(2));
        assert_eq!((s.cursor, s.opened), (1, Some(2)));
        assert_eq!(s.open_row(9), None);
        s.push_query("ab\n");
        s.pop_query();
        assert_eq!(s.query, "a");
    }

    #[test]
    fn typed_repositories_are_parsed() {
        for t in ["o/a", " o/a ", "https://github.com/o/a", "https://github.com/o/a.git", "git@github.com:o/a.git", "github.com/o/a/", "github.com/o/a.git"] {
            assert_eq!(IssuesState::parse_typed(t), Some(r("o/a")), "{t}");
        }
        for t in ["", "  ", "o", "o/", "a/b/c", "https://gitlab.com/o/a", "o a/b", "-o/a"] {
            assert_eq!(IssuesState::parse_typed(t), None, "{t}");
        }
    }

    #[test]
    fn adding_a_repository_selects_and_loads_it() {
        let (mut s, calls) = state();
        s.set_configured(vec![r("o/a")]);
        wait(&mut s);
        s.start_add();
        s.push_add("https://github.com/o/b\n");
        assert_eq!(s.adding.as_deref(), Some("https://github.com/o/b"));
        assert_eq!(s.commit_add(), Ok(r("o/b")));
        assert!(s.adding.is_none() && !s.menu_open);
        assert_eq!(s.repos.candidates(), &[r("o/a"), r("o/b")]);
        assert_eq!(s.repos.selected_string().as_deref(), Some("o/b"));
        assert_eq!(s.load, Load::Loading);
        wait(&mut s);
        assert_eq!(s.list.iter().map(|i| i.number).collect::<Vec<_>>(), vec![9]);
        assert!(calls.lock().unwrap().last().unwrap().args.join(" ").contains("-R o/b"));
        assert_eq!(s.added, vec![r("o/b")]);
    }

    #[test]
    fn a_bad_or_known_repository_is_handled_in_the_input() {
        let (mut s, calls) = state();
        s.set_configured(vec![r("o/a")]);
        wait(&mut s);
        s.start_add();
        assert!(s.commit_add().is_err(), "empty");
        assert!(s.add_error.is_some() && s.adding.is_some(), "the input stays open with the reason");
        s.push_add("not a repo");
        assert!(s.add_error.is_none(), "typing clears the reason");
        assert!(s.commit_add().is_err());
        s.pop_add();
        // an already known repository is only selected, not added twice
        s.adding = Some("O/A".into());
        assert_eq!(s.commit_add(), Ok(r("o/a")));
        assert!(s.added.is_empty());
        assert_eq!(calls.lock().unwrap().len(), 1, "no reload: the selection did not change");
        s.start_add();
        s.cancel_add();
        assert!(s.adding.is_none() && s.add_error.is_none());
    }

    #[test]
    fn removing_an_added_repository() {
        let (mut s, _) = state();
        s.set_configured(vec![r("o/a")]);
        s.set_discovered(vec![r("o/b")]);
        s.restore_added(vec![r("o/c"), r("o/b"), r("o/c")]);
        assert_eq!(s.added, vec![r("o/c"), r("o/b")]);
        assert_eq!(s.repos.candidates(), &[r("o/a"), r("o/c"), r("o/b")]);
        assert!(s.is_removable(&r("o/c")));
        assert!(!s.is_removable(&r("o/a")), "from the setting");
        assert!(!s.is_removable(&r("o/b")), "also found as an origin");
        s.select_repo(&r("o/c"));
        assert!(s.remove_added(&r("o/c")));
        assert_eq!(s.repos.candidates(), &[r("o/a"), r("o/b")]);
        assert_eq!(s.repos.selected_string().as_deref(), Some("o/a"), "the selection rounds to the first");
        assert!(!s.remove_added(&r("o/a")), "not an added one");
        // removing the last candidate leaves nothing selected
        let (mut s, _) = state();
        s.restore_added(vec![r("o/c")]);
        assert!(s.remove_added(&r("o/c")));
        assert_eq!((s.repos.selected(), &s.load), (None, &Load::NoRepo));
    }

    #[test]
    fn times_are_shortened() {
        assert_eq!(short_time("2026-01-02T03:04:05Z"), "2026-01-02 03:04");
        assert_eq!(short_time(""), "");
        assert_eq!(short_time("yesterday"), "yesterday");
    }
}

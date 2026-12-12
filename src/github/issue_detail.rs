//! State of the Issue detail / edit screen (no GUI types).
//!
//! The screen is bound to the `owner/name` and number it was opened with (`target`): switching the repository on
//! the list afterwards never redirects a save. Saving is a small pipeline driven by `poll()`:
//! re-read the issue (is `updatedAt` still what was loaded? if not: ask), `gh issue edit` for title / body / labels,
//! `close` / `reopen` for the state, then read the issue again. Any failure stops the pipeline with the draft intact.
//! The body text lives in the editor pane; it is passed in when saving and when asking whether there are changes.

use std::collections::VecDeque;

use crate::github::gh_issues::{EditOpts, GhClient, GhError, IssueDetail, IssueState, RepoId, Request, Response};

/// What an issue screen is bound to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub repo: RepoId,
    pub number: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum View {
    Loading,
    Loaded,
    Failed(GhError),
}

/// Which input of the edit form takes typed text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Title,
    /// The label to add.
    Label,
    /// The body is an editor pane with its own focus.
    Body,
}

/// The edit form (the body is not here, see the module doc).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Draft {
    pub title: String,
    /// Labels to add (names, as typed).
    pub add: Vec<String>,
    /// Labels of the issue marked for removal.
    pub remove: Vec<String>,
    pub state: IssueState,
    /// Text of the "add label" input.
    pub label_input: String,
    pub field: Field,
}

impl Draft {
    pub fn new(d: &IssueDetail) -> Draft {
        Draft { title: d.title.clone(), add: Vec::new(), remove: Vec::new(), state: d.state, label_input: String::new(), field: Field::Title }
    }

    /// Labels as they will be after saving.
    #[cfg(test)]
    pub fn labels_after(&self, d: &IssueDetail) -> Vec<String> {
        let mut v: Vec<String> = d.labels.iter().map(|l| l.name.clone()).filter(|n| !self.remove.contains(n)).collect();
        v.extend(self.add.iter().cloned());
        v
    }

    /// Move the typed label into `add` (nothing for an empty text, a label the issue has, or one already added).
    /// Commas separate several. Returns whether anything was added.
    pub fn commit_label(&mut self, d: &IssueDetail) -> bool {
        let mut any = false;
        for name in std::mem::take(&mut self.label_input).split(',').map(str::trim).filter(|n| !n.is_empty()) {
            if let Some(existing) = d.labels.iter().find(|l| l.name.eq_ignore_ascii_case(name)) {
                // Typing a label the issue has but that is marked for removal brings it back.
                let n = existing.name.clone();
                self.remove.retain(|r| *r != n);
            } else if !self.add.iter().any(|a| a.eq_ignore_ascii_case(name)) {
                self.add.push(name.to_string());
                any = true;
            }
        }
        any
    }

    /// Mark / unmark an existing label for removal.
    pub fn toggle_remove(&mut self, name: &str) {
        if let Some(p) = self.remove.iter().position(|r| r == name) {
            self.remove.remove(p);
        } else {
            self.remove.push(name.to_string());
        }
    }

    pub fn unadd(&mut self, name: &str) {
        self.add.retain(|a| a != name);
    }
}

/// The requests that bring the issue from `base` to the edited form, in order. Empty = nothing changed.
pub fn plan(target: &Target, base: &IssueDetail, draft: &Draft, body: &str) -> Vec<Request> {
    let mut out = Vec::new();
    let title = draft.title.trim();
    let opts = EditOpts {
        title: (title != base.title).then(|| title.to_string()),
        // `gh` keeps a final newline the editor may have added or dropped: compare without trailing whitespace.
        body: (body.trim_end() != base.body.trim_end()).then(|| body.to_string()),
        add_labels: draft.add.clone(),
        remove_labels: draft.remove.clone(),
    };
    if opts.title.is_some() || opts.body.is_some() || !opts.add_labels.is_empty() || !opts.remove_labels.is_empty() {
        out.push(Request::Edit { repo: target.repo.clone(), number: target.number, opts });
    }
    if draft.state != base.state {
        let (repo, number) = (target.repo.clone(), target.number);
        out.push(if draft.state == IssueState::Closed { Request::Close { repo, number } } else { Request::Reopen { repo, number } });
    }
    out
}

/// Where the save pipeline is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Save {
    Idle,
    /// Reading the issue again to see whether someone changed it.
    Checking,
    /// It changed on GitHub since it was loaded: waiting for the answer to "overwrite?". Holds the current version.
    Conflict(Box<IssueDetail>),
    /// Running the planned requests.
    Writing,
    /// Reading the saved issue.
    Refreshing,
    Failed(GhError),
}

pub struct DetailState {
    pub target: Target,
    pub view: View,
    /// The issue as last read.
    pub issue: Option<IssueDetail>,
    /// `Some` while editing.
    pub draft: Option<Draft>,
    pub save: Save,
    /// "Discard the changes?" is being asked (leaving with unsaved changes).
    pub leave_ask: bool,
    /// What "discard" leads to: back to the list (true) or just out of the edit form (false).
    pub leave_to_list: bool,
    client: GhClient,
    /// Id of the read whose answer is wanted.
    loading: Option<u64>,
    /// Id of the call the save pipeline waits for.
    step: Option<u64>,
    queue: VecDeque<Request>,
    /// Body text taken when saving started (the editor keeps running meanwhile).
    body: String,
}

impl DetailState {
    /// Open `target`; the first read starts at once.
    pub fn open(target: Target, client: GhClient) -> DetailState {
        let mut s = DetailState {
            target,
            view: View::Loading,
            issue: None,
            draft: None,
            save: Save::Idle,
            leave_ask: false,
            leave_to_list: false,
            client,
            loading: None,
            step: None,
            queue: VecDeque::new(),
            body: String::new(),
        };
        s.reload();
        s
    }

    fn view_request(&self) -> Request {
        Request::View { repo: self.target.repo.clone(), number: self.target.number }
    }

    /// Read the issue (again). Does nothing while a save is running.
    pub fn reload(&mut self) {
        if self.saving() {
            return;
        }
        self.loading = Some(self.client.submit(self.view_request()));
        self.view = View::Loading;
    }

    pub fn saving(&self) -> bool {
        matches!(self.save, Save::Checking | Save::Writing | Save::Refreshing)
    }

    /// Start editing the loaded issue.
    pub fn begin_edit(&mut self) -> bool {
        match (&self.issue, &self.draft) {
            (Some(d), None) if self.view == View::Loaded => {
                self.draft = Some(Draft::new(d));
                self.save = Save::Idle;
                true
            }
            _ => false,
        }
    }

    /// Whether leaving would lose something: the form differs from the issue.
    pub fn is_dirty(&self, body: &str) -> bool {
        match (&self.issue, &self.draft) {
            (Some(i), Some(d)) => !plan(&self.target, i, d, body).is_empty(),
            _ => false,
        }
    }

    pub fn discard_edit(&mut self) {
        if !self.saving() {
            self.draft = None;
            self.save = Save::Idle;
            self.leave_ask = false;
        }
    }

    /// Save with the body text as it is now. Returns false (and says why in `save`) when nothing was started.
    pub fn start_save(&mut self, body: &str) -> bool {
        let (Some(issue), Some(draft)) = (&self.issue, &self.draft) else { return false };
        if self.saving() || matches!(self.save, Save::Conflict(_)) {
            return false;
        }
        if draft.title.trim().is_empty() {
            self.save = Save::Failed(GhError::Invalid("題が空です".into()));
            return false;
        }
        if plan(&self.target, issue, draft, body).is_empty() {
            self.save = Save::Failed(GhError::Invalid("変更がありません".into()));
            return false;
        }
        self.body = body.to_string();
        self.step = Some(self.client.submit(self.view_request()));
        self.save = Save::Checking;
        true
    }

    /// The answer to the conflict question: `true` overwrites, `false` keeps editing.
    pub fn resolve_conflict(&mut self, overwrite: bool) {
        let Save::Conflict(remote) = std::mem::replace(&mut self.save, Save::Idle) else { return };
        if overwrite {
            self.begin_writing(&remote);
        }
    }

    /// Plan against what is on GitHub now (the user chose to overwrite) and run it.
    fn begin_writing(&mut self, current: &IssueDetail) {
        let Some(draft) = &self.draft else { return };
        self.queue = plan(&self.target, current, draft, &self.body).into();
        self.save = Save::Writing;
        self.next_step();
    }

    fn next_step(&mut self) {
        match self.queue.pop_front() {
            Some(r) => self.step = Some(self.client.submit(r)),
            None => {
                self.step = Some(self.client.submit(self.view_request()));
                self.save = Save::Refreshing;
            }
        }
    }

    /// Take finished calls. True when the screen must be redrawn.
    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        for f in self.client.poll() {
            changed = true;
            if Some(f.id) == self.loading {
                self.loading = None;
                match f.result {
                    Ok(Response::Detail(d)) => {
                        self.issue = Some(d);
                        self.view = View::Loaded;
                    }
                    Ok(_) => self.view = View::Failed(GhError::Parse("unexpected answer".into())),
                    Err(e) => self.view = View::Failed(e),
                }
            } else if Some(f.id) == self.step {
                self.step = None;
                self.on_step(f.result);
            } else {
                changed = false; // stale
            }
        }
        changed
    }

    fn on_step(&mut self, result: Result<Response, GhError>) {
        let fail = |s: &mut DetailState, e: GhError| {
            s.queue.clear();
            s.save = Save::Failed(e);
        };
        match (self.save.clone(), result) {
            (_, Err(e)) => fail(self, e),
            (Save::Checking, Ok(Response::Detail(remote))) => {
                let loaded = self.issue.as_ref().map(|i| i.updated_at.clone());
                if loaded.as_deref() != Some(remote.updated_at.as_str()) {
                    self.save = Save::Conflict(Box::new(remote));
                } else {
                    self.begin_writing(&remote);
                }
            }
            (Save::Writing, Ok(_)) => self.next_step(),
            (Save::Refreshing, Ok(Response::Detail(d))) => {
                self.issue = Some(d);
                self.view = View::Loaded;
                self.draft = None;
                self.save = Save::Idle;
                self.leave_ask = false;
            }
            (_, Ok(_)) => fail(self, GhError::Parse("unexpected answer".into())),
        }
    }

    #[cfg(test)]
    pub fn is_busy(&self) -> bool {
        self.loading.is_some() || self.step.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::github::gh_issues::{Exec, Invocation, Label};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    fn target() -> Target {
        Target { repo: RepoId::parse("o/a").unwrap(), number: 7 }
    }

    fn detail(title: &str, body: &str, state: IssueState, labels: &[&str], updated: &str) -> IssueDetail {
        IssueDetail {
            number: 7,
            title: title.into(),
            body: body.into(),
            state,
            labels: labels.iter().map(|n| Label { name: n.to_string(), color: None }).collect(),
            assignees: vec![],
            comments: vec![],
            url: "https://github.com/o/a/issues/7".into(),
            updated_at: updated.into(),
        }
    }

    fn json(d: &IssueDetail) -> String {
        let labels: Vec<String> = d.labels.iter().map(|l| format!(r#"{{"name":"{}"}}"#, l.name)).collect();
        let st = if d.state == IssueState::Open { "OPEN" } else { "CLOSED" };
        format!(
            r#"{{"number":7,"title":"{}","body":"{}","state":"{st}","labels":[{}],"assignees":[],"comments":[],"url":"{}","updatedAt":"{}"}}"#,
            d.title,
            d.body,
            labels.join(","),
            d.url,
            d.updated_at
        )
    }

    /// A fake GitHub holding one issue; edits change it and bump `updatedAt`. `fail_edit` makes edit calls fail.
    struct Fake {
        issue: Mutex<IssueDetail>,
        calls: Mutex<Vec<Invocation>>,
        fail_edit: Mutex<Option<GhError>>,
        /// Someone else changes the issue just before the next read after the first one.
        others: Mutex<Option<String>>,
    }

    fn fake(issue: IssueDetail) -> (Arc<Fake>, Exec) {
        let f = Arc::new(Fake { issue: Mutex::new(issue), calls: Mutex::new(vec![]), fail_edit: Mutex::new(None), others: Mutex::new(None) });
        let g = f.clone();
        let exec: Exec = Arc::new(move |i| {
            g.calls.lock().unwrap().push(i.clone());
            let a = i.args.join(" ");
            let mut cur = g.issue.lock().unwrap();
            if a.starts_with("issue view") {
                if let Some(u) = g.others.lock().unwrap().take() {
                    cur.updated_at = u;
                }
                return Ok(json(&cur));
            }
            if let Some(e) = g.fail_edit.lock().unwrap().clone() {
                return Err(e);
            }
            if a.starts_with("issue edit") {
                for arg in &i.args {
                    if let Some(t) = arg.strip_prefix("--title=") {
                        cur.title = t.into();
                    }
                    if let Some(l) = arg.strip_prefix("--add-label=") {
                        cur.labels.push(Label { name: l.into(), color: None });
                    }
                    if let Some(l) = arg.strip_prefix("--remove-label=") {
                        cur.labels.retain(|x| x.name != l);
                    }
                }
                if let Some(b) = &i.stdin {
                    cur.body = b.clone();
                }
            } else if a.starts_with("issue close") {
                cur.state = IssueState::Closed;
            } else if a.starts_with("issue reopen") {
                cur.state = IssueState::Open;
            }
            cur.updated_at = format!("{}+", cur.updated_at);
            Ok(String::new())
        });
        (f, exec)
    }

    fn run(s: &mut DetailState) {
        for _ in 0..400 {
            s.poll();
            if !s.is_busy() {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("did not settle");
    }

    fn opened(issue: IssueDetail) -> (Arc<Fake>, DetailState) {
        let (f, exec) = fake(issue);
        let mut s = DetailState::open(target(), GhClient::new(exec));
        run(&mut s);
        (f, s)
    }

    #[test]
    fn opening_reads_the_bound_issue() {
        let (f, s) = opened(detail("T", "B", IssueState::Open, &["bug"], "t1"));
        assert_eq!(s.view, View::Loaded);
        assert_eq!(s.issue.as_ref().unwrap().title, "T");
        assert_eq!(f.calls.lock().unwrap()[0].args.join(" "), "issue view 7 -R o/a --json number,title,body,state,labels,assignees,comments,url,updatedAt");
    }

    #[test]
    fn a_failed_read_is_kept_as_such() {
        let exec: Exec = Arc::new(|_| Err(GhError::PermissionDenied("HTTP 404".into())));
        let mut s = DetailState::open(target(), GhClient::new(exec));
        run(&mut s);
        assert_eq!(s.view, View::Failed(GhError::PermissionDenied("HTTP 404".into())));
        assert!(!s.begin_edit());
    }

    #[test]
    fn plan_lists_only_what_changed() {
        let base = detail("T", "B\n", IssueState::Open, &["bug", "ui"], "t1");
        let mut d = Draft::new(&base);
        assert!(plan(&target(), &base, &d, "B").is_empty(), "trailing newline is not a change");
        d.title = " New ".into();
        d.state = IssueState::Closed;
        d.add.push("p1".into());
        d.remove.push("ui".into());
        let p = plan(&target(), &base, &d, "B2");
        assert_eq!(p.len(), 2);
        match &p[0] {
            Request::Edit { opts, .. } => {
                assert_eq!(opts.title.as_deref(), Some("New"));
                assert_eq!(opts.body.as_deref(), Some("B2"));
                assert_eq!((opts.add_labels.clone(), opts.remove_labels.clone()), (vec!["p1".to_string()], vec!["ui".to_string()]));
            }
            other => panic!("{other:?}"),
        }
        assert!(matches!(&p[1], Request::Close { number: 7, .. }));
        d.state = IssueState::Open;
        d.title = "T".into();
        assert!(matches!(&plan(&target(), &base, &d, "B")[0], Request::Edit { opts, .. } if opts.title.is_none() && opts.body.is_none()));
        let closed = detail("T", "B", IssueState::Closed, &[], "t1");
        let mut d = Draft::new(&closed);
        d.state = IssueState::Open;
        assert!(matches!(&plan(&target(), &closed, &d, "B")[0], Request::Reopen { .. }));
    }

    #[test]
    fn labels_are_added_removed_and_deduplicated() {
        let base = detail("T", "B", IssueState::Open, &["bug", "ui"], "t1");
        let mut d = Draft::new(&base);
        d.label_input = "p1, p1 ,, P1".into();
        assert!(d.commit_label(&base));
        assert_eq!(d.add, vec!["p1".to_string()]);
        d.toggle_remove("ui");
        assert_eq!(d.labels_after(&base), vec!["bug".to_string(), "p1".to_string()]);
        d.label_input = "UI".into(); // typing an existing label un-marks it
        assert!(!d.commit_label(&base));
        assert!(d.remove.is_empty());
        d.unadd("p1");
        assert!(d.add.is_empty());
        d.toggle_remove("bug");
        d.toggle_remove("bug");
        assert!(d.remove.is_empty());
    }

    #[test]
    fn saving_writes_then_rereads_and_leaves_edit_mode() {
        let (f, mut s) = opened(detail("T", "B", IssueState::Open, &["bug"], "t1"));
        assert!(s.begin_edit());
        let d = s.draft.as_mut().unwrap();
        d.title = "New".into();
        d.state = IssueState::Closed;
        d.add.push("p1".into());
        assert!(s.is_dirty("B"));
        assert!(s.start_save("B2"));
        assert_eq!(s.save, Save::Checking);
        run(&mut s);
        assert_eq!(s.save, Save::Idle);
        assert!(s.draft.is_none());
        let i = s.issue.as_ref().unwrap();
        assert_eq!((i.title.as_str(), i.body.as_str(), i.state), ("New", "B2", IssueState::Closed));
        assert!(i.labels.iter().any(|l| l.name == "p1"));
        let calls: Vec<String> = f.calls.lock().unwrap().iter().map(|c| c.args[..2].join(" ")).collect();
        assert_eq!(calls, ["issue view", "issue view", "issue edit", "issue close", "issue view"]);
        // every call went to the repository the screen was opened with
        assert!(f.calls.lock().unwrap().iter().all(|c| c.args.join(" ").contains("-R o/a")));
        assert!(!s.is_dirty("B2"));
    }

    #[test]
    fn a_failed_save_keeps_the_input() {
        let (f, mut s) = opened(detail("T", "B", IssueState::Open, &[], "t1"));
        s.begin_edit();
        s.draft.as_mut().unwrap().title = "Mine".into();
        *f.fail_edit.lock().unwrap() = Some(GhError::PermissionDenied("HTTP 403".into()));
        assert!(s.start_save("My body"));
        run(&mut s);
        assert_eq!(s.save, Save::Failed(GhError::PermissionDenied("HTTP 403".into())));
        assert_eq!(s.draft.as_ref().unwrap().title, "Mine", "the form is still there");
        assert_eq!(s.issue.as_ref().unwrap().title, "T", "nothing was applied locally");
        assert!(s.is_dirty("My body"));
        // fixing the cause and saving again works
        *f.fail_edit.lock().unwrap() = None;
        assert!(s.start_save("My body"));
        run(&mut s);
        assert_eq!(s.issue.as_ref().unwrap().title, "Mine");
    }

    #[test]
    fn someone_elses_change_asks_before_overwriting() {
        let (f, mut s) = opened(detail("T", "B", IssueState::Open, &[], "t1"));
        s.begin_edit();
        s.draft.as_mut().unwrap().title = "Mine".into();
        *f.others.lock().unwrap() = Some("t2".into());
        assert!(s.start_save("B"));
        run(&mut s);
        assert!(matches!(&s.save, Save::Conflict(r) if r.updated_at == "t2"));
        assert!(!f.calls.lock().unwrap().iter().any(|c| c.args[1] == "edit"), "nothing was written yet");
        // keeping the draft: cancel
        s.resolve_conflict(false);
        assert_eq!(s.save, Save::Idle);
        assert_eq!(s.draft.as_ref().unwrap().title, "Mine");
        // overwrite
        *f.others.lock().unwrap() = Some("t3".into());
        assert!(s.start_save("B"));
        run(&mut s);
        assert!(matches!(s.save, Save::Conflict(_)));
        s.resolve_conflict(true);
        run(&mut s);
        assert_eq!(s.save, Save::Idle);
        assert_eq!(s.issue.as_ref().unwrap().title, "Mine");
    }

    #[test]
    fn nothing_to_save_and_empty_title_are_refused_without_calls() {
        let (f, mut s) = opened(detail("T", "B", IssueState::Open, &[], "t1"));
        assert!(!s.start_save("B"), "not editing");
        s.begin_edit();
        assert!(!s.start_save("B"));
        assert_eq!(s.save, Save::Failed(GhError::Invalid("変更がありません".into())));
        s.draft.as_mut().unwrap().title = "  ".into();
        assert!(!s.start_save("B"));
        assert_eq!(s.save, Save::Failed(GhError::Invalid("題が空です".into())));
        assert_eq!(f.calls.lock().unwrap().len(), 1, "only the first read");
        s.discard_edit();
        assert!(s.draft.is_none());
    }

    #[test]
    fn a_stale_read_after_reopening_is_ignored() {
        let (_, mut s) = opened(detail("T", "B", IssueState::Open, &[], "t1"));
        s.reload();
        s.reload(); // the first answer belongs to an older request
        run(&mut s);
        assert_eq!(s.view, View::Loaded);
    }
}

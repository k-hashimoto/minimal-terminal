//! The bot-creation form of the right panel (#172): its state, and the plan made from it before anything is
//! created. Pure logic (the panel itself is drawn by `workspace.rs`), unit-tested here.

use std::path::{Path, PathBuf};

use crate::bot::bot::Agent;
use crate::bot::botedit::{self, Catalog, Choice};
use crate::pane::prompt::{self, LineInput};

/// A field of the form.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NbField {
    Name,
    /// "チームとして作る": a lead bot and a worker bot plus a team file.
    Team,
    Agent,
    Model,
    /// The i-th profile of the list (#173).
    Profile(usize),
    /// The i-th link target of the list (#173).
    Link(usize),
    /// The path of the i-th `grants` row (#174).
    GrantPath(usize),
    /// The v-th verb check box (`botedit::EDIT_VERBS`) of the i-th `grants` row (#174).
    GrantVerb(usize, usize),
    UseExisting,
    Workdir,
    CloneOn,
    Url,
    Branch,
    Dest,
    Shallow,
}

impl NbField {
    /// A number for element ids: one per field (the lists have a block of their own each).
    pub fn id(self) -> usize {
        match self {
            NbField::Name => 0,
            NbField::Team => 1,
            NbField::Agent => 2,
            NbField::Model => 3,
            NbField::UseExisting => 4,
            NbField::Workdir => 5,
            NbField::CloneOn => 6,
            NbField::Url => 7,
            NbField::Branch => 8,
            NbField::Dest => 9,
            NbField::Shallow => 10,
            NbField::Profile(i) => 1000 + i,
            NbField::Link(i) => 2000 + i,
            NbField::GrantPath(i) => 3000 + i * 10,
            NbField::GrantVerb(i, v) => 3001 + i * 10 + v,
        }
    }
}

/// The providers of the drop-down, in order (the first is the default).
pub const AGENTS: [Agent; 2] = [Agent::Claude, Agent::Agy];

/// The models of a provider's drop-down as `(value, label)`: the first is the default and is what a form nobody touched
/// creates, i.e. no `model` in `bot.yaml` and the agent's own default (the same as before the drop-down).
/// The claude names are the aliases `claude --model` takes (`claude --help`: `fable` / `opus` / `sonnet`, plus `haiku`):
/// a fixed list, as no command lists them. agy has none: `agent.model` is claude-only (docs/bot-spec.md), agy is
/// started without `--model`. A model outside the list: edit `agent.model` in `bot.yaml` (the edit panel's text field).
pub fn model_options(agent: Agent) -> &'static [(&'static str, &'static str)] {
    match agent {
        Agent::Claude => &[("", "既定(claude の既定)"), ("fable", "fable"), ("opus", "opus"), ("sonnet", "sonnet"), ("haiku", "haiku")],
        Agent::Agy => &[("", "既定(agy の既定)")],
    }
}

/// Where the clone of the form stands. The bot already exists in `Running` and `Failed`.
pub enum ClonePhase {
    Edit,
    Running { progress: String, cancel: std::sync::Arc<std::sync::atomic::AtomicBool> },
    /// git's error as is; "再試行" or "clone なしで続行".
    Failed { error: String, home: PathBuf, opts: crate::bot::repo_clone::CloneOpts },
}

pub struct NewBotForm {
    pub name: LineInput,
    /// Create `<name>-lead` + `<name>-w1` and `teams/<name>.yaml` (off by default: one standalone bot).
    pub team: bool,
    pub agent: Agent,
    /// One of `model_options(agent)`'s values; empty: the agent's default model (nothing passed).
    pub model: String,
    /// The drop-down (`Agent` / `Model`) whose option list is open.
    pub open: Option<NbField>,
    /// The profile files, on = given to the new bot(s). Starts as `profiles::DEFAULT_PROFILES`.
    pub profiles: Vec<Choice>,
    /// `owner` and the existing bots, on = the new bot(s) may message them.
    pub links: Vec<Choice>,
    /// Off: a dedicated workdir is created.
    pub use_existing: bool,
    pub workdir: LineInput,
    /// "リポジトリを clone する" (off by default: nothing about cloning runs).
    pub clone_on: bool,
    pub url: LineInput,
    pub branch: LineInput,
    /// Empty: `<workdir>/<repo name>`; relative: under the workdir.
    pub dest: LineInput,
    pub shallow: bool,
    pub focus: NbField,
    pub phase: ClonePhase,
    pub error: Option<String>,
}

impl Default for NewBotForm {
    fn default() -> Self {
        Self {
            name: LineInput::new(),
            team: false,
            agent: Agent::Claude,
            model: String::new(),
            open: None,
            profiles: Vec::new(),
            links: Vec::new(),
            use_existing: false,
            workdir: LineInput::new(),
            clone_on: false,
            url: LineInput::new(),
            branch: LineInput::new(),
            dest: LineInput::new(),
            shallow: false,
            focus: NbField::Name,
            phase: ClonePhase::Edit,
            error: None,
        }
    }
}

impl NewBotForm {
    /// An empty form offering the profile files and bots of `catalog`; the default profiles are on.
    pub fn with_catalog(catalog: &Catalog) -> Self {
        let defaults: Vec<String> = crate::bot::profiles::DEFAULT_PROFILES.iter().map(|p| p.to_string()).collect();
        Self {
            profiles: botedit::choices(&catalog.profile_names(), &defaults.iter().filter(|d| catalog.info(d).is_some()).cloned().collect::<Vec<_>>()),
            links: botedit::choices(&catalog.link_targets, &[]),
            ..Default::default()
        }
    }

    /// The fields shown, in order. A team has no agent, model, workdir or clone: it is two bots with claude, one new
    /// workdir and the same profiles and links on both.
    pub fn fields(&self) -> Vec<NbField> {
        let mut v = vec![NbField::Name, NbField::Team];
        if !self.team {
            v.extend([NbField::Agent, NbField::Model]);
        }
        v.extend((0..self.profiles.len()).map(NbField::Profile));
        v.extend((0..self.links.len()).map(NbField::Link));
        if self.team {
            return v;
        }
        v.push(NbField::UseExisting);
        if self.use_existing {
            v.push(NbField::Workdir);
        }
        v.push(NbField::CloneOn);
        if self.clone_on {
            v.extend([NbField::Url, NbField::Branch, NbField::Dest, NbField::Shallow]);
        }
        v
    }

    pub fn step_focus(&mut self, back: bool) {
        self.open = None;
        let f = self.fields();
        let i = f.iter().position(|x| *x == self.focus).unwrap_or(0);
        self.focus = f[if back { (i + f.len() - 1) % f.len() } else { (i + 1) % f.len() }];
    }

    /// Space / click on a check box or the agent switch (no-op on a text field).
    pub fn toggle(&mut self, field: NbField) {
        match field {
            NbField::Team => self.team = !self.team,
            NbField::Profile(i) => {
                if let Some(c) = self.profiles.get_mut(i) {
                    c.on = !c.on;
                }
            }
            NbField::Link(i) => {
                if let Some(c) = self.links.get_mut(i) {
                    c.on = !c.on;
                }
            }
            NbField::Agent => {
                let i = AGENTS.iter().position(|a| *a == self.agent).unwrap_or(0);
                self.set_agent(AGENTS[(i + 1) % AGENTS.len()]);
            }
            NbField::Model => {
                let opts = model_options(self.agent);
                let i = opts.iter().position(|(v, _)| *v == self.model).unwrap_or(0);
                self.model = opts[(i + 1) % opts.len()].0.to_string();
            }
            NbField::UseExisting => self.use_existing = !self.use_existing,
            NbField::CloneOn => self.clone_on = !self.clone_on,
            NbField::Shallow => self.shallow = !self.shallow,
            _ => {}
        }
        if !self.fields().contains(&self.focus) {
            self.focus = field;
            if !self.fields().contains(&self.focus) {
                self.focus = NbField::Name;
            }
        }
    }

    /// Choose a provider: the model list switches with it, back to the new provider's default.
    pub fn set_agent(&mut self, agent: Agent) {
        if self.agent != agent {
            self.agent = agent;
            self.model = String::new();
        }
    }

    /// Choose the i-th option of a drop-down and close its list.
    pub fn select(&mut self, field: NbField, i: usize) {
        match field {
            NbField::Agent => {
                if let Some(a) = AGENTS.get(i) {
                    self.set_agent(*a);
                }
            }
            NbField::Model => {
                if let Some((v, _)) = model_options(self.agent).get(i) {
                    self.model = v.to_string();
                }
            }
            _ => {}
        }
        self.open = None;
    }

    /// Open / close the option list of a drop-down (a click on its row).
    pub fn toggle_open(&mut self, field: NbField) {
        self.focus = field;
        self.open = if self.open == Some(field) { None } else { Some(field) };
    }

    pub fn busy(&self) -> bool {
        !matches!(self.phase, ClonePhase::Edit)
    }

    /// The text field that gets the typing (`None` on a check box and while a clone runs).
    pub fn active_input(&mut self) -> Option<&mut LineInput> {
        if self.busy() {
            return None;
        }
        match self.focus {
            NbField::Name => Some(&mut self.name),
            NbField::Workdir => Some(&mut self.workdir),
            NbField::Url => Some(&mut self.url),
            NbField::Branch => Some(&mut self.branch),
            NbField::Dest => Some(&mut self.dest),
            _ => None,
        }
    }
}

/// What the form asks to clone, checked (#161).
#[derive(Clone, Debug)]
pub struct ClonePlan {
    pub url: String,
    pub branch: Option<String>,
    pub shallow: bool,
    /// An existing empty directory to use as the workdir; `None`: a new one.
    pub existing: Option<PathBuf>,
    /// Typed clone destination (relative: under the workdir); `None`: `<workdir>/<repo name>`.
    pub dest: Option<PathBuf>,
    pub repo_name: String,
}

impl ClonePlan {
    pub fn clone_opts(&self, workdir: &Path) -> crate::bot::repo_clone::CloneOpts {
        let dest = match &self.dest {
            Some(d) if d.is_absolute() => d.clone(),
            Some(d) => workdir.join(d),
            None => workdir.join(&self.repo_name),
        };
        crate::bot::repo_clone::CloneOpts { url: self.url.clone(), branch: self.branch.clone(), shallow: self.shallow, dest }
    }
}

/// What "作成" does, decided from the form before anything is created.
#[derive(Clone, Debug)]
pub enum NewBotPlan {
    /// Same as `team create <name>`.
    Team { name: String, profiles: Vec<String>, links: Vec<String> },
    /// Same as `bot create` (+ `--repo` with a `clone`). The bot is made first, the clone runs after it.
    Bot { name: String, opts: crate::bot::bot::NewOpts, existing: Option<PathBuf>, clone: Option<ClonePlan> },
}

/// Validate the clone part of the form before anything is created: URL, a workdir that is empty when it is an
/// existing directory, and a destination that does not exist or is empty (never overwritten).
pub fn plan_new_bot_clone(name: &str, f: &NewBotForm) -> Result<ClonePlan, String> {
    if name.trim().is_empty() {
        return Err("Enter a bot name".into());
    }
    let url = f.url.text().trim().to_string();
    if url.is_empty() {
        return Err("リポジトリの URL を入力してください".into());
    }
    let repo_name = crate::bot::repo_clone::repo_name(&url).ok_or_else(|| format!("URL からリポジトリ名を取れません: {url}"))?;
    let existing = if f.use_existing {
        let w = existing_workdir(f)?;
        if !crate::bot::repo_clone::is_empty_or_missing(&w) {
            return Err(format!("{} は空でないため clone できません(clone をオフにするか、空のディレクトリを指定してください)", w.display()));
        }
        Some(w)
    } else {
        None
    };
    let dest = prompt::resolve_input_path(&f.dest.text(), Path::new(""));
    let branch = Some(f.branch.text().trim().to_string()).filter(|b| !b.is_empty());
    let plan = ClonePlan { url, branch, shallow: f.shallow, existing, dest, repo_name };
    // A destination that is already known must be free now (a relative one under a new workdir always is).
    let known = match (&plan.existing, &plan.dest) {
        (Some(w), _) => Some(plan.clone_opts(w).dest),
        (None, Some(d)) if d.is_absolute() => Some(d.clone()),
        _ => None,
    };
    if let Some(d) = known {
        crate::bot::repo_clone::check_dest(&d)?;
    }
    Ok(plan)
}

/// The typed existing workdir: a directory that exists.
fn existing_workdir(f: &NewBotForm) -> Result<PathBuf, String> {
    let w = prompt::resolve_input_path(&f.workdir.text(), &prompt::default_base()).ok_or("既存ディレクトリのパスを入力してください")?;
    if !w.is_dir() {
        return Err(format!("{} はディレクトリではありません", w.display()));
    }
    Ok(w)
}

/// The creation plan of the whole form. Only what is shown counts: a team ignores the standalone-only fields.
pub fn plan_new_bot(f: &NewBotForm) -> Result<NewBotPlan, String> {
    let name = f.name.text().trim().to_string();
    if f.team {
        if name.is_empty() {
            return Err("Enter a team name".into());
        }
        return Ok(NewBotPlan::Team { name, profiles: botedit::picked(&f.profiles), links: botedit::picked(&f.links) });
    }
    if name.is_empty() {
        return Err("Enter a bot name".into());
    }
    let opts = crate::bot::bot::NewOpts {
        agent: f.agent,
        model: Some(f.model.clone()).filter(|m| !m.is_empty()),
        profiles: Some(botedit::picked(&f.profiles)),
        links: botedit::picked(&f.links),
    };
    if f.clone_on {
        let c = plan_new_bot_clone(&name, f)?;
        return Ok(NewBotPlan::Bot { name, opts, existing: c.existing.clone(), clone: Some(c) });
    }
    let existing = if f.use_existing { Some(existing_workdir(f)?) } else { None };
    Ok(NewBotPlan::Bot { name, opts, existing, clone: None })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn form(url: &str) -> NewBotForm {
        let mut f = NewBotForm { clone_on: true, ..Default::default() };
        f.name.set("b");
        f.url.set(url);
        f
    }

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("mt-botpanel-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn the_default_form_is_one_standalone_claude_bot_without_a_clone() {
        let f = NewBotForm::default();
        assert!(!f.team && !f.clone_on && !f.use_existing && !f.busy());
        assert_eq!(f.fields(), vec![NbField::Name, NbField::Team, NbField::Agent, NbField::Model, NbField::UseExisting, NbField::CloneOn]);
        let mut f = f;
        f.name.set(" solo ");
        match plan_new_bot(&f).unwrap() {
            NewBotPlan::Bot { name, opts, existing, clone } => {
                assert_eq!((name.as_str(), opts.agent, opts.model, existing, clone.is_none()), ("solo", Agent::Claude, None, None, true));
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_name_is_required() {
        let mut f = NewBotForm::default();
        assert_eq!(plan_new_bot(&f).unwrap_err(), "Enter a bot name");
        f.team = true;
        assert_eq!(plan_new_bot(&f).unwrap_err(), "Enter a team name");
        f.name.set("  ");
        assert!(plan_new_bot(&f).is_err());
    }

    #[test]
    fn a_team_shows_only_the_name_and_ignores_the_standalone_fields() {
        let mut f = form("not a valid url but ignored");
        f.team = true;
        f.agent = Agent::Agy;
        f.use_existing = true;
        assert_eq!(f.fields(), vec![NbField::Name, NbField::Team]);
        assert!(matches!(plan_new_bot(&f).unwrap(), NewBotPlan::Team { name, .. } if name == "b"));
    }

    #[test]
    fn model_goes_into_the_plan_and_the_provider_switch_resets_it() {
        let mut f = NewBotForm::default();
        f.name.set("a");
        f.select(NbField::Model, 3);
        assert_eq!(f.model, "sonnet");
        match plan_new_bot(&f).unwrap() {
            NewBotPlan::Bot { opts, .. } => assert_eq!((opts.agent, opts.model.as_deref()), (Agent::Claude, Some("sonnet"))),
            other => panic!("{other:?}"),
        }
        f.select(NbField::Agent, 1);
        assert_eq!((f.agent, f.model.as_str()), (Agent::Agy, ""));
        match plan_new_bot(&f).unwrap() {
            NewBotPlan::Bot { opts, .. } => assert_eq!((opts.agent, opts.model), (Agent::Agy, None)),
            other => panic!("{other:?}"),
        }
        f.toggle(NbField::Agent);
        assert_eq!(f.agent, Agent::Claude);
    }

    #[test]
    fn the_first_option_is_the_default_so_an_untouched_form_is_as_before() {
        for a in AGENTS {
            assert_eq!(model_options(a)[0].0, "");
        }
        assert!(model_options(Agent::Claude).len() > 1);
        let mut f = NewBotForm::default();
        f.name.set("a");
        match plan_new_bot(&f).unwrap() {
            NewBotPlan::Bot { opts, .. } => assert_eq!((opts.agent, opts.model), (Agent::Claude, None)),
            other => panic!("{other:?}"),
        }
        // Space on the model cycles through the list and wraps to the default.
        for _ in 0..model_options(Agent::Claude).len() {
            f.toggle(NbField::Model);
        }
        assert_eq!(f.model, "");
    }

    #[test]
    fn opening_a_list_is_closed_by_choosing_or_moving() {
        let mut f = NewBotForm::default();
        f.toggle_open(NbField::Agent);
        assert_eq!(f.open, Some(NbField::Agent));
        f.toggle_open(NbField::Agent);
        assert_eq!(f.open, None);
        f.toggle_open(NbField::Model);
        f.step_focus(false);
        assert_eq!(f.open, None);
        f.toggle_open(NbField::Model);
        f.select(NbField::Model, 1);
        assert_eq!((f.open, f.model.as_str()), (None, "fable"));
    }

    #[test]
    fn toggling_shows_fields_and_focus_walks_them() {
        let mut f = NewBotForm::default();
        f.toggle(NbField::CloneOn);
        f.toggle(NbField::UseExisting);
        assert_eq!(f.fields().last(), Some(&NbField::Shallow));
        assert!(f.fields().contains(&NbField::Workdir));
        f.focus = NbField::Shallow;
        f.step_focus(false);
        assert_eq!(f.focus, NbField::Name);
        f.step_focus(true);
        assert_eq!(f.focus, NbField::Shallow);
        // Switching to a team while a hidden field is focused moves the focus onto a shown one.
        f.focus = NbField::Url;
        f.toggle(NbField::Team);
        assert!(f.fields().contains(&f.focus));
    }

    #[test]
    fn an_existing_workdir_without_a_clone_must_be_a_directory_but_may_be_non_empty() {
        let t = tmp("existing");
        std::fs::write(t.join("f"), "x").unwrap();
        let mut f = NewBotForm::default();
        f.name.set("b");
        f.use_existing = true;
        assert!(plan_new_bot(&f).is_err()); // no path typed
        f.workdir.set(&t.join("f").to_string_lossy());
        assert!(plan_new_bot(&f).unwrap_err().contains("ディレクトリではありません"));
        f.workdir.set(&t.to_string_lossy());
        match plan_new_bot(&f).unwrap() {
            NewBotPlan::Bot { existing, clone, .. } => assert_eq!((existing.as_deref(), clone.is_none()), (Some(t.as_path()), true)),
            other => panic!("{other:?}"),
        }
        let _ = std::fs::remove_dir_all(&t);
    }

    #[test]
    fn the_clone_plan_needs_a_url_and_defaults_the_destination_under_the_workdir() {
        assert!(plan_new_bot_clone("b", &form("")).is_err());
        assert!(plan_new_bot_clone("", &form("https://h/o/r.git")).is_err());
        let mut f = form("https://h/o/r.git");
        f.branch.set(" dev ");
        f.shallow = true;
        let plan = plan_new_bot_clone("b", &f).unwrap();
        let o = plan.clone_opts(Path::new("/w"));
        assert_eq!((o.dest, o.branch, o.shallow), (PathBuf::from("/w/r"), Some("dev".into()), true));
        f.dest.set("sub/x");
        assert_eq!(plan_new_bot_clone("b", &f).unwrap().clone_opts(Path::new("/w")).dest, PathBuf::from("/w/sub/x"));
        assert!(matches!(plan_new_bot(&f).unwrap(), NewBotPlan::Bot { clone: Some(_), .. }));
    }

    #[test]
    fn a_non_empty_existing_workdir_or_destination_is_refused_for_a_clone() {
        let t = tmp("refuse");
        let full = t.join("full");
        std::fs::create_dir_all(&full).unwrap();
        std::fs::write(full.join("f"), "x").unwrap();
        let mut f = form("https://h/o/r.git");
        f.use_existing = true;
        f.workdir.set(&full.to_string_lossy());
        assert!(plan_new_bot_clone("b", &f).unwrap_err().contains("空でない"));
        assert!(plan_new_bot(&f).is_err());
        // An empty existing directory is fine; a non-empty destination inside it is not.
        let empty = t.join("empty");
        std::fs::create_dir_all(empty.join("r")).unwrap();
        f.workdir.set(&empty.to_string_lossy());
        assert!(plan_new_bot_clone("b", &f).is_err());
        std::fs::remove_dir(empty.join("r")).unwrap();
        let plan = plan_new_bot_clone("b", &f).unwrap();
        assert_eq!(plan.existing.as_deref(), Some(empty.as_path()));
        let _ = std::fs::remove_dir_all(&t);
    }

    fn catalog() -> Catalog {
        let info = |n: &str| botedit::ProfileInfo { name: n.into(), readable: true, allows: vec![], denies: vec![] };
        Catalog {
            profiles: ["base", "gh-read", "git-read", "git-write"].map(info).to_vec(),
            link_targets: vec!["owner".into(), "x".into(), "y".into()],
        }
    }

    #[test]
    fn the_form_offers_the_profiles_and_links_with_only_the_read_profiles_on() {
        let f = NewBotForm::with_catalog(&catalog());
        assert_eq!(botedit::picked(&f.profiles), vec!["base", "gh-read", "git-read"], "no write profile by default");
        assert!(botedit::picked(&f.links).is_empty());
        assert!(f.fields().contains(&NbField::Profile(3)) && f.fields().contains(&NbField::Link(2)));
    }

    #[test]
    fn chosen_profiles_and_links_go_into_the_plan_of_a_bot_and_of_a_team() {
        let mut f = NewBotForm::with_catalog(&catalog());
        f.name.set("p");
        f.toggle(NbField::Profile(3)); // git-write
        f.toggle(NbField::Profile(0)); // base off
        f.toggle(NbField::Link(0)); // owner
        f.toggle(NbField::Link(2)); // y
        match plan_new_bot(&f).unwrap() {
            NewBotPlan::Bot { opts, .. } => {
                assert_eq!(opts.profiles, Some(vec!["gh-read".to_string(), "git-read".into(), "git-write".into()]));
                assert_eq!(opts.links, vec!["owner", "y"]);
            }
            other => panic!("{other:?}"),
        }
        f.toggle(NbField::Team);
        assert!(f.fields().contains(&NbField::Profile(0)) && f.fields().contains(&NbField::Link(1)), "a team gets them too");
        assert!(!f.fields().contains(&NbField::Agent));
        match plan_new_bot(&f).unwrap() {
            NewBotPlan::Team { name, profiles, links } => {
                assert_eq!((name.as_str(), profiles, links), ("p", vec!["gh-read".to_string(), "git-read".into(), "git-write".into()], vec!["owner".to_string(), "y".into()]));
            }
            other => panic!("{other:?}"),
        }
    }
}

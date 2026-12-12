//! What the right panel's edit mode (#173) and creation form share about profiles and links, and the pure
//! step from the form to a [`Manifest`]. The panel itself is drawn by `workspace.rs`; the check before saving is
//! `unit::check` (through `unit_ops::save_manifest`), not reimplemented here.

use std::path::Path;

use crate::bot::bot::Agent;
use crate::bot::botpanel::{model_options, NbField, AGENTS};
use crate::pane::prompt::LineInput;
use crate::bot::unit::{self, AgentSpec, EffGrant, Grant, Manifest, Profile, ProfileGrant, Verb};

/// One check box of a list (profiles, links).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    pub name: String,
    pub on: bool,
}

/// The names to offer, each on when it is in `selected`. A selected name that is not offered (a profile whose file
/// is gone, a bot that was deleted) is listed too, at the end, so that saving never drops it silently.
pub fn choices(offered: &[String], selected: &[String]) -> Vec<Choice> {
    let mut v: Vec<Choice> = offered.iter().map(|n| Choice { name: n.clone(), on: selected.contains(n) }).collect();
    for n in selected {
        if !v.iter().any(|c| &c.name == n) {
            v.push(Choice { name: n.clone(), on: true });
        }
    }
    v
}

/// The names that are on, in list order.
pub fn picked(list: &[Choice]) -> Vec<String> {
    list.iter().filter(|c| c.on).map(|c| c.name.clone()).collect()
}

/// A profile as shown (read only): its file's allows and denies as one line each.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProfileInfo {
    pub name: String,
    /// `false`: a bot names it but `system/profiles/<name>.yaml` is missing or unreadable.
    pub readable: bool,
    pub allows: Vec<String>,
    pub denies: Vec<String>,
}

/// What the panel offers: the profile files and the bots a bot can be linked to.
#[derive(Clone, Debug, Default)]
pub struct Catalog {
    pub profiles: Vec<ProfileInfo>,
    /// `owner` first, then the bots.
    pub link_targets: Vec<String>,
}

impl Catalog {
    pub fn profile_names(&self) -> Vec<String> {
        self.profiles.iter().map(|p| p.name.clone()).collect()
    }

    pub fn info(&self, name: &str) -> Option<&ProfileInfo> {
        self.profiles.iter().find(|p| p.name == name)
    }
}

/// One line per argument pattern of a command rule (`git push*`); a rule without patterns is the bare command.
fn rule_lines(exec: &str, args: &[String]) -> Vec<String> {
    if args.is_empty() { vec![exec.to_string()] } else { args.iter().map(|a| format!("{exec} {a}")).collect() }
}

/// The allows and denies of a profile, one line each (`git status*`, `~/x [read]`).
pub fn describe_profile(p: &Profile) -> (Vec<String>, Vec<String>) {
    let allows = p
        .grants
        .iter()
        .flat_map(|g| match g {
            ProfileGrant::Exec(r) => rule_lines(&r.exec, &r.args),
            ProfileGrant::Path(g) => {
                let verbs: Vec<String> = g.verbs.iter().map(|v| format!("{v:?}").to_lowercase()).collect();
                vec![format!("{} [{}]", g.path, verbs.join(","))]
            }
        })
        .collect();
    let denies = p.deny.iter().flat_map(|r| rule_lines(&r.exec, &r.args)).collect();
    (allows, denies)
}

/// `system/profiles/*.yaml` and the bots of the unit root `root`, for the lists.
pub fn load_catalog(root: &Path) -> Catalog {
    let mut profiles = Vec::new();
    for e in std::fs::read_dir(root.join("system/profiles")).into_iter().flatten().flatten() {
        let path = e.path();
        if path.extension().is_none_or(|x| x != "yaml") {
            continue;
        }
        let Some(name) = path.file_stem().map(|s| s.to_string_lossy().into_owned()) else { continue };
        let parsed = std::fs::read_to_string(&path).ok().and_then(|t| serde_yaml_ng::from_str::<Profile>(&t).ok());
        let (allows, denies) = parsed.as_ref().map(describe_profile).unwrap_or_default();
        profiles.push(ProfileInfo { name, readable: parsed.is_some(), allows, denies });
    }
    profiles.sort_by(|a, b| a.name.cmp(&b.name));
    let mut link_targets = vec![unit::OWNER.to_string()];
    link_targets.extend(crate::bot::unit_ops::bot_names(root));
    Catalog { profiles, link_targets }
}

/// The warning shown next to a profile, always (not only when it is on).
pub fn profile_warning(name: &str) -> Option<&'static str> {
    match name {
        "git-write" | "gh-write" => Some("~/Library/Keychains の読み取りを許可します(git-write / git-push / gh-write は実質同じ強さ)"),
        "git-push" => Some("git push が通るのはこのプロファイルだけです。~/Library/Keychains の読み取りも許可します"),
        _ => None,
    }
}

/// Shown under the profile list.
pub const PROFILE_GENERAL_NOTE: &str = "強制 push・reset --hard・gh pr merge などは、どのプロファイルでも拒否されます";
/// Shown in the permission section of an `agy` bot.
pub const AGY_NOTE: &str = "サンドボックスとプロファイルは claude 用です。agy には掛かりません";

/// What the edit form decides.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditValues {
    pub agent_kind: String,
    /// Empty / `None`: the agent's default model.
    pub model: Option<String>,
    pub profiles: Vec<String>,
    pub links: Vec<String>,
    pub grants: Vec<Grant>,
}

impl EditValues {
    /// The same choices: the order of the profile and link check boxes is the list's, not the file's, so it does not count.
    pub fn same_as(&self, other: &EditValues) -> bool {
        let sorted = |v: &[String]| {
            let mut v = v.to_vec();
            v.sort();
            v
        };
        self.agent_kind == other.agent_kind
            && self.model == other.model
            && self.grants == other.grants
            && sorted(&self.profiles) == sorted(&other.profiles)
            && sorted(&self.links) == sorted(&other.links)
    }
}

/// The kinds of permission a `grants` row can have (`exec` is the profiles' business and is not offered).
pub const EDIT_VERBS: [Verb; 5] = [Verb::Read, Verb::Create, Verb::Append, Verb::Write, Verb::Lock];

pub fn verb_name(v: Verb) -> &'static str {
    match v {
        Verb::Read => "read",
        Verb::Create => "create",
        Verb::Append => "append",
        Verb::Write => "write",
        Verb::Lock => "lock",
        Verb::Exec => "exec",
    }
}

/// Whether these verbs let the bot write to the place: in the sandbox `create`, `append`, `write` and `lock` are all
/// "a place the bot may write to".
pub fn makes_writable(verbs: &[Verb]) -> bool {
    verbs.iter().any(|v| matches!(v, Verb::Create | Verb::Append | Verb::Write | Verb::Lock))
}

/// `selected` in the order `base` had them, then the new ones: saving a change does not reorder what stayed.
fn keep_order(base: &[String], selected: &[String]) -> Vec<String> {
    let mut v: Vec<String> = base.iter().filter(|b| selected.contains(b)).cloned().collect();
    v.extend(selected.iter().filter(|s| !base.contains(s)).cloned());
    v
}

/// The manifest the form stands for: `base` with the agent, model, profiles and links replaced. Everything else
/// (`name`, `fs` with `workdir` and `shared`, `grants`, `repo`, `version`) is kept as it was.
pub fn manifest_from_form(base: &Manifest, v: &EditValues) -> Manifest {
    let mut m = base.clone();
    m.agent = Some(AgentSpec { kind: v.agent_kind.clone(), model: v.model.clone().map(|x| x.trim().to_string()).filter(|x| !x.is_empty()) });
    m.profiles = keep_order(&base.profiles, &v.profiles);
    m.links = keep_order(&base.links, &v.links);
    m.grants = v.grants.clone();
    m
}

/// The values the form starts from.
pub fn values_of(m: &Manifest) -> EditValues {
    EditValues {
        agent_kind: m.agent.as_ref().map(|a| a.kind.clone()).unwrap_or_else(|| "claude".into()),
        model: m.agent.as_ref().and_then(|a| a.model.clone()),
        profiles: m.profiles.clone(),
        links: m.links.clone(),
        grants: m.grants.clone(),
    }
}

/// Read `bots/<name>/bot.yaml` of the unit root `root`. The error is what the panel shows for a broken file.
pub fn load_manifest(root: &Path, name: &str) -> Result<Manifest, String> {
    let path = root.join("bots").join(name).join("bot.yaml");
    let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    serde_yaml_ng::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))
}

/// One row of the `grants` editor: a path to type and the verbs that are on.
pub struct GrantRow {
    pub path: LineInput,
    pub verbs: Vec<Verb>,
}

impl GrantRow {
    fn from_grant(g: &Grant) -> GrantRow {
        let mut path = LineInput::new();
        path.set(&g.path);
        GrantRow { path, verbs: g.verbs.clone() }
    }

    fn to_grant(&self) -> Grant {
        Grant { path: self.path.text().trim().to_string(), verbs: self.verbs.clone() }
    }

    pub fn on(&self, v: Verb) -> bool {
        self.verbs.contains(&v)
    }

    /// The row lets the bot write to its place.
    pub fn writable(&self) -> bool {
        makes_writable(&self.verbs)
    }
}

/// What the check says about the form and what saving would change, shown before saving (#174).
#[derive(Clone, Debug, Default)]
pub struct Preview {
    /// The errors of each `grants` row (what `bot doctor` would say about it), in row order.
    pub row_errors: Vec<Vec<unit::Diag>>,
    /// Other errors the change would add (a profile that does not exist, ...).
    pub other_errors: Vec<unit::Diag>,
    /// The bot's effective permissions after saving, with where each comes from.
    pub effective: Vec<EffGrant>,
    /// `+` / `-` lines: what saving adds and removes for this bot.
    pub changes: Vec<String>,
    /// Credential stores that become readable (paths).
    pub credential_reads: Vec<String>,
}

impl Preview {
    /// Anything that stops a save.
    pub fn blocked(&self) -> bool {
        !self.other_errors.is_empty() || self.row_errors.iter().any(|e| !e.is_empty())
    }
}

/// The credential stores in `after` that `before` did not let the bot read (by path).
pub fn credential_reads_added(before: &[EffGrant], after: &[EffGrant], home: &Path) -> Vec<String> {
    let stores: Vec<std::path::PathBuf> = unit::CREDENTIAL_PATHS.iter().map(|c| home.join(c.trim_start_matches("~/"))).collect();
    let readable = |g: &EffGrant| g.verbs.contains(&Verb::Read) && stores.iter().any(|s| Path::new(&g.path).starts_with(s));
    let old: Vec<&str> = before.iter().filter(|g| readable(g)).map(|g| g.path.as_str()).collect();
    let mut out: Vec<String> = Vec::new();
    for g in after.iter().filter(|g| readable(g)) {
        if !old.contains(&g.path.as_str()) && !out.contains(&g.path) {
            out.push(g.path.clone());
        }
    }
    out
}

/// What the check says about `draft` as the manifest of bot `name`, and what saving it changes. The check is
/// `unit_ops::check_draft` (`unit::check_with`), the one the save uses too.
pub fn preview(root: &Path, home: Option<&Path>, name: &str, draft: &Manifest) -> Preview {
    let d = crate::bot::unit_ops::check_draft(root, home, name, draft);
    let mut row_errors: Vec<Vec<unit::Diag>> = vec![Vec::new(); draft.grants.len()];
    let mut other_errors = Vec::new();
    for e in d.new_errors {
        // Only this bot's own rows belong to a row; the diagnostics carry the unit and the row.
        match (e.unit.as_deref() == Some(name), e.row) {
            (true, Some(r)) if r < row_errors.len() => row_errors[r].push(e),
            _ => other_errors.push(e),
        }
    }
    // A row that is wrong already on disk is still wrong in the form: show those too.
    for e in d.after.diags.iter().filter(|e| e.level == unit::Level::Error && e.unit.as_deref() == Some(name)) {
        if let Some(r) = e.row.filter(|r| *r < row_errors.len()) {
            if !row_errors[r].iter().any(|x| x.code == e.code && x.message == e.message) {
                row_errors[r].push(e.clone());
            }
        }
    }
    let unit_of = |r: &unit::Report| r.effective.units.get(name).map(|u| u.grants.clone()).unwrap_or_default();
    let effective = unit_of(&d.after);
    let changes = crate::bot::profiles::diff_effective(Some(&d.before.effective.to_yaml()), &d.after.effective)
        .into_iter()
        .filter(|c| c.unit == name)
        .flat_map(|c| c.lines)
        .collect();
    let credential_reads = home.map(|h| credential_reads_added(&unit_of(&d.before), &effective, h)).unwrap_or_default();
    Preview { row_errors, other_errors, effective, changes, credential_reads }
}

/// What the panel does next once the owner has decided about unsaved changes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pending {
    /// The panel is being closed.
    Close,
    /// Another bot's ⚙ (edit mode of that bot).
    Edit(String),
    /// "+" (creation mode).
    Create,
}

/// The edit mode of the panel for one bot (#173).
pub struct EditForm {
    pub name: String,
    pub state: EditState,
    /// An unsaved-changes question is open.
    pub pending: Option<Pending>,
}

pub enum EditState {
    /// `bot.yaml` cannot be read or parsed: only the error and the link to the editor are shown.
    Broken { error: String },
    Form(Box<EditBody>),
}

pub struct EditBody {
    /// The manifest as read; saving replaces only what the form decides ([`manifest_from_form`]).
    pub base: Manifest,
    /// The values as loaded: what "unsaved" is measured against.
    pub clean: EditValues,
    pub agent: Agent,
    /// One of [`model_options`] (a model written in `bot.yaml` outside the list is offered too); empty: the agent's default.
    pub model: String,
    /// The drop-down (`Agent` / `Model`) whose option list is open.
    pub open: Option<NbField>,
    pub profiles: Vec<Choice>,
    pub links: Vec<Choice>,
    /// The `grants` rows (#174). A verb the form does not offer (`exec`) stays in the row's `verbs` untouched.
    pub grants: Vec<GrantRow>,
    /// What saving would check and change, from the form as it is now ([`EditBody::refresh_preview`]).
    pub preview: Option<Preview>,
    pub workdir: String,
    pub focus: NbField,
    pub error: Option<String>,
    /// Modification time of `bot.yaml` when it was read (to notice a change from outside).
    pub stamp: Option<std::time::SystemTime>,
    /// `bot.yaml` changed on disk while there are unsaved changes: the banner asks which to keep.
    pub external: bool,
}

fn stamp_of(root: &Path, name: &str) -> Option<std::time::SystemTime> {
    std::fs::metadata(root.join("bots").join(name).join("bot.yaml")).ok().and_then(|m| m.modified().ok())
}

impl EditBody {
    fn from_manifest(m: Manifest, catalog: &Catalog, stamp: Option<std::time::SystemTime>) -> EditBody {
        let clean = values_of(&m);
        let model = clean.model.clone().unwrap_or_default().trim().to_string();
        EditBody {
            agent: if clean.agent_kind == "agy" { Agent::Agy } else { Agent::Claude },
            model,
            open: None,
            profiles: choices(&catalog.profile_names(), &clean.profiles),
            links: choices(&catalog.link_targets, &clean.links),
            grants: clean.grants.iter().map(GrantRow::from_grant).collect(),
            preview: None,
            workdir: m.fs.workdir.clone().unwrap_or_default(),
            focus: NbField::Agent,
            error: None,
            stamp,
            external: false,
            clean,
            base: m,
        }
    }

    /// What the form says now.
    pub fn values(&self) -> EditValues {
        EditValues {
            agent_kind: self.agent.name().to_string(),
            model: Some(self.model.trim().to_string()).filter(|m| !m.is_empty()),
            profiles: picked(&self.profiles),
            links: picked(&self.links),
            grants: self.grants.iter().map(GrantRow::to_grant).collect(),
        }
    }

    pub fn is_dirty(&self) -> bool {
        !self.values().same_as(&self.clean)
    }

    /// The manifest to save.
    pub fn to_manifest(&self) -> Manifest {
        manifest_from_form(&self.base, &self.values())
    }

    pub fn fields(&self) -> Vec<NbField> {
        let mut v = vec![NbField::Agent, NbField::Model];
        v.extend((0..self.profiles.len()).map(NbField::Profile));
        v.extend((0..self.links.len()).map(NbField::Link));
        for i in 0..self.grants.len() {
            v.push(NbField::GrantPath(i));
            v.extend((0..EDIT_VERBS.len()).map(|k| NbField::GrantVerb(i, k)));
        }
        v
    }

    pub fn step_focus(&mut self, back: bool) {
        self.open = None;
        let f = self.fields();
        let i = f.iter().position(|x| *x == self.focus).unwrap_or(0);
        self.focus = f[if back { (i + f.len() - 1) % f.len() } else { (i + 1) % f.len() }];
    }

    /// "＋ 行を追加": an empty path with `read`, focused.
    pub fn add_grant(&mut self) {
        self.grants.push(GrantRow { path: LineInput::new(), verbs: vec![Verb::Read] });
        self.focus = NbField::GrantPath(self.grants.len() - 1);
    }

    pub fn remove_grant(&mut self, i: usize) {
        if i < self.grants.len() {
            self.grants.remove(i);
        }
        if !self.fields().contains(&self.focus) {
            self.focus = NbField::Agent;
        }
    }

    /// Check the form as it is now (the same check as the save and `bot doctor`) and what it would change.
    pub fn refresh_preview(&mut self, root: &Path, home: Option<&Path>, name: &str) {
        self.preview = Some(preview(root, home, name, &self.to_manifest()));
    }

    pub fn toggle(&mut self, field: NbField) {
        match field {
            NbField::GrantVerb(i, k) => {
                if let (Some(row), Some(v)) = (self.grants.get_mut(i), EDIT_VERBS.get(k)) {
                    match row.verbs.iter().position(|x| x == v) {
                        Some(p) => {
                            row.verbs.remove(p);
                        }
                        None => row.verbs.push(*v),
                    }
                }
            }
            NbField::Agent => {
                let i = AGENTS.iter().position(|a| *a == self.agent).unwrap_or(0);
                self.set_agent(AGENTS[(i + 1) % AGENTS.len()]);
            }
            NbField::Model => {
                let opts = self.model_choices();
                let i = opts.iter().position(|(v, _)| *v == self.model).unwrap_or(0);
                self.model = opts[(i + 1) % opts.len()].0.clone();
            }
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
            _ => {}
        }
    }

    /// The model drop-down's options `(value, label)`: the provider's list, plus the model the file names when it is not in it.
    pub fn model_choices(&self) -> Vec<(String, String)> {
        let mut v: Vec<(String, String)> = model_options(self.agent).iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
        if !self.model.is_empty() && !v.iter().any(|(x, _)| *x == self.model) {
            v.push((self.model.clone(), self.model.clone()));
        }
        v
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
                if let Some((v, _)) = self.model_choices().get(i) {
                    self.model = v.clone();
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

    pub fn active_input(&mut self) -> Option<&mut LineInput> {
        match self.focus {
            NbField::GrantPath(i) => self.grants.get_mut(i).map(|r| &mut r.path),
            _ => None,
        }
    }
}

impl EditForm {
    /// Read `bots/<name>/bot.yaml` of the unit root `root`; a file that cannot be read gives the broken state.
    pub fn load(root: &Path, name: &str, catalog: &Catalog) -> EditForm {
        let state = match load_manifest(root, name) {
            Ok(m) => EditState::Form(Box::new(EditBody::from_manifest(m, catalog, stamp_of(root, name)))),
            Err(error) => EditState::Broken { error },
        };
        EditForm { name: name.to_string(), state, pending: None }
    }

    pub fn is_dirty(&self) -> bool {
        matches!(&self.state, EditState::Form(b) if b.is_dirty())
    }

    /// The file changed on disk since it was read. Without unsaved changes it is read again (`true`); with them the
    /// banner is raised instead and the form keeps what was typed.
    pub fn follow_disk(&mut self, root: &Path, catalog: &Catalog) -> bool {
        match &mut self.state {
            EditState::Form(b) => {
                if stamp_of(root, &self.name) == b.stamp {
                    return false;
                }
                if b.is_dirty() {
                    let raised = !b.external;
                    b.external = true;
                    return raised;
                }
            }
            // A broken file is looked at again each time: it may have been fixed.
            EditState::Broken { .. } => {}
        }
        let fresh = EditForm::load(root, &self.name, catalog);
        let changed = match (&self.state, &fresh.state) {
            (EditState::Broken { error: a }, EditState::Broken { error: b }) => a != b,
            _ => true,
        };
        let pending = self.pending.take();
        *self = fresh;
        self.pending = pending;
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bot::unit::{Fs, Grant, Verb};

    fn base() -> Manifest {
        Manifest {
            version: 1,
            name: "a".into(),
            agent: Some(AgentSpec { kind: "claude".into(), model: Some("opus".into()) }),
            fs: Fs {
                home: Some("bots/a".into()),
                outbox: Some("outbox/a".into()),
                mailbox: Some("mailbox/a".into()),
                workdir: Some("/w/a".into()),
                shared: vec!["tasks".into()],
            },
            profiles: vec!["base".into(), "git-read".into()],
            grants: vec![Grant { path: "~/x".into(), verbs: vec![Verb::Read] }],
            links: vec!["b".into()],
            repo: Some("https://h/o/r.git".into()),
        }
    }

    fn vals(m: &Manifest) -> EditValues {
        values_of(m)
    }

    #[test]
    fn unchanged_values_give_the_same_manifest() {
        let m = base();
        assert_eq!(manifest_from_form(&m, &vals(&m)), m);
    }

    #[test]
    fn only_agent_model_profiles_and_links_change_and_the_rest_survives_a_round_trip() {
        let m = base();
        let mut v = vals(&m);
        v.agent_kind = "agy".into();
        v.model = Some("  fast ".into());
        v.profiles = vec!["gh-read".into(), "base".into()];
        v.links = vec!["b".into(), "owner".into()];
        let n = manifest_from_form(&m, &v);
        assert_eq!(n.agent, Some(AgentSpec { kind: "agy".into(), model: Some("fast".into()) }));
        assert_eq!(n.profiles, vec!["base", "gh-read"], "kept ones keep their place, new ones follow");
        assert_eq!(n.links, vec!["b", "owner"]);
        // Untouched: name, fs (workdir, shared), grants, repo, version.
        assert_eq!((&n.name, &n.fs, &n.grants, &n.repo, n.version), (&m.name, &m.fs, &m.grants, &m.repo, m.version));
        // The text written and read again is the same manifest.
        let back: Manifest = serde_yaml_ng::from_str(&crate::bot::unit_ops::manifest_yaml(&n)).unwrap();
        assert_eq!(back, n);
        assert_eq!(back.repo.as_deref(), Some("https://h/o/r.git"));
        assert_eq!(back.fs.shared, vec!["tasks"]);
    }

    #[test]
    fn an_empty_model_means_the_default_and_no_agent_section_becomes_claude() {
        let mut m = base();
        m.agent = None;
        let mut v = vals(&m);
        assert_eq!(v.agent_kind, "claude");
        v.model = Some("   ".into());
        assert_eq!(manifest_from_form(&m, &v).agent, Some(AgentSpec { kind: "claude".into(), model: None }));
    }

    #[test]
    fn choices_list_the_offered_names_and_keep_selected_unknown_ones() {
        let offered = vec!["base".to_string(), "git-read".to_string()];
        let c = choices(&offered, &["git-read".into(), "ghost".into()]);
        assert_eq!(
            c,
            vec![
                Choice { name: "base".into(), on: false },
                Choice { name: "git-read".into(), on: true },
                Choice { name: "ghost".into(), on: true },
            ]
        );
        assert_eq!(picked(&c), vec!["git-read", "ghost"]);
    }

    #[test]
    fn profile_descriptions_and_warnings() {
        let p = crate::bot::profiles::standard("git-push").unwrap();
        let (allows, denies) = describe_profile(&p);
        assert!(allows.iter().any(|l| l.starts_with("git push")), "{allows:?}");
        assert!(allows.iter().any(|l| l.contains("Keychains")), "{allows:?}");
        assert!(denies.iter().any(|l| l.starts_with("git reset --hard")), "{denies:?}");
        for n in ["git-write", "git-push", "gh-write"] {
            assert!(profile_warning(n).unwrap().contains("Keychains"), "{n}");
        }
        assert!(profile_warning("git-push").unwrap().contains("git push"));
        assert!(profile_warning("base").is_none());
    }

    fn tmp(tag: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("mt-botedit-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("bots/a")).unwrap();
        d
    }

    #[test]
    fn the_form_is_clean_until_something_changes() {
        let root = tmp("dirty");
        std::fs::write(root.join("bots/a/bot.yaml"), crate::bot::unit_ops::manifest_yaml(&base())).unwrap();
        let cat = Catalog { profiles: vec![], link_targets: vec!["owner".into(), "b".into()] };
        let mut f = EditForm::load(&root, "a", &cat);
        assert!(!f.is_dirty());
        let EditState::Form(b) = &mut f.state else { panic!("not loaded") };
        assert_eq!(picked(&b.profiles), vec!["base", "git-read"], "profiles not in the catalog are kept on");
        assert_eq!(picked(&b.links), vec!["b"]);
        b.toggle(NbField::Link(0));
        assert!(b.is_dirty());
        b.toggle(NbField::Link(0));
        assert!(!b.is_dirty());
        b.select(NbField::Model, 3);
        assert_eq!(b.values().model.as_deref(), Some("sonnet"));
        assert!(b.is_dirty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn model_and_provider_are_drop_downs_that_start_on_the_saved_values() {
        let root = tmp("select");
        std::fs::write(root.join("bots/a/bot.yaml"), crate::bot::unit_ops::manifest_yaml(&base())).unwrap();
        let f = EditForm::load(&root, "a", &Catalog::default());
        let EditState::Form(mut b) = f.state else { panic!() };
        assert_eq!((b.agent, b.model.as_str()), (Agent::Claude, "opus"));
        assert!(!b.is_dirty());
        b.toggle_open(NbField::Model);
        assert_eq!(b.open, Some(NbField::Model));
        b.select(NbField::Model, 0);
        assert_eq!((b.open, b.values().model), (None, None));
        assert!(b.is_dirty());
        b.select(NbField::Agent, 1);
        assert_eq!((b.agent, b.model.as_str()), (Agent::Agy, ""));
        // A model outside the list is kept and offered.
        b.agent = Agent::Claude;
        b.model = "custom-x".into();
        assert_eq!(b.model_choices().last().map(|c| c.0.as_str()), Some("custom-x"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_broken_file_gives_the_error_only_and_is_read_again_when_it_is_fixed() {
        let root = tmp("broken");
        std::fs::write(root.join("bots/a/bot.yaml"), "version: 1\nname: a\nbogus: 1\n").unwrap();
        let cat = Catalog::default();
        let mut f = EditForm::load(&root, "a", &cat);
        assert!(matches!(&f.state, EditState::Broken { error } if error.contains("bot.yaml")));
        std::fs::write(root.join("bots/a/bot.yaml"), crate::bot::unit_ops::manifest_yaml(&base())).unwrap();
        assert!(f.follow_disk(&root, &cat));
        assert!(matches!(f.state, EditState::Form(_)));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn an_outside_change_is_read_when_clean_and_only_flagged_when_there_are_unsaved_changes() {
        let root = tmp("follow");
        let path = root.join("bots/a/bot.yaml");
        std::fs::write(&path, crate::bot::unit_ops::manifest_yaml(&base())).unwrap();
        let cat = Catalog { profiles: vec![], link_targets: vec!["b".into(), "c".into()] };
        let mut f = EditForm::load(&root, "a", &cat);
        assert!(!f.follow_disk(&root, &cat), "nothing changed");
        let mut other = base();
        other.links = vec!["c".into()];
        std::thread::sleep(std::time::Duration::from_millis(1100));
        std::fs::write(&path, crate::bot::unit_ops::manifest_yaml(&other)).unwrap();
        assert!(f.follow_disk(&root, &cat));
        let EditState::Form(b) = &mut f.state else { panic!() };
        assert_eq!(picked(&b.links), vec!["c"], "read again");
        // Now with an unsaved change: the form keeps it and raises the banner.
        b.select(NbField::Model, 1);
        std::thread::sleep(std::time::Duration::from_millis(1100));
        std::fs::write(&path, crate::bot::unit_ops::manifest_yaml(&base())).unwrap();
        assert!(f.follow_disk(&root, &cat));
        let EditState::Form(b) = &f.state else { panic!() };
        assert!(b.external);
        assert_eq!(b.model, "fable");
        assert_eq!(picked(&b.links), vec!["c"]);
        assert!(!f.follow_disk(&root, &cat), "the banner is raised once");
        let _ = std::fs::remove_dir_all(&root);
    }

    // ---- the grants editor (#174) ----

    fn fixture(tag: &str) -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!("mt-grants-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        for n in ["a", "b"] {
            crate::bot::unit_ops::create(&root, Some(Path::new("/Users/me")), &crate::bot::unit_ops::CreateOpts { name: n.into(), ..Default::default() }).unwrap();
        }
        root
    }

    fn row(path: &str, verbs: &[Verb]) -> Grant {
        Grant { path: path.into(), verbs: verbs.to_vec() }
    }

    const HOME: &str = "/Users/me";

    #[test]
    fn grant_rows_round_trip_keep_exec_and_order_and_are_clean_until_edited() {
        let root = fixture("rows");
        let mut m = load_manifest(&root, "a").unwrap();
        m.grants = vec![row("locks/**", &[Verb::Lock, Verb::Read]), row("tasks/todo", &[Verb::Exec, Verb::Read])];
        std::fs::write(root.join("bots/a/bot.yaml"), crate::bot::unit_ops::manifest_yaml(&m)).unwrap();
        let mut f = EditForm::load(&root, "a", &load_catalog(&root));
        let EditState::Form(b) = &mut f.state else { panic!() };
        assert!(!b.is_dirty());
        assert_eq!(b.to_manifest(), m, "nothing edited: the manifest is the file's, profiles in the file's order too");
        assert_eq!(b.to_manifest().grants, m.grants, "order and the exec verb survive");
        b.toggle(NbField::GrantVerb(0, 3)); // write on
        assert!(b.is_dirty());
        assert_eq!(b.to_manifest().grants[0].verbs, vec![Verb::Lock, Verb::Read, Verb::Write]);
        assert!(b.grants[0].writable() && makes_writable(&[Verb::Append]) && !makes_writable(&[Verb::Read, Verb::Exec]));
        b.toggle(NbField::GrantVerb(0, 3));
        assert!(!b.is_dirty());
        b.add_grant();
        assert_eq!(b.focus, NbField::GrantPath(2));
        assert!(b.is_dirty() && b.fields().contains(&NbField::GrantVerb(2, 4)));
        b.active_input().unwrap().set("  locks/x  ");
        assert_eq!(b.to_manifest().grants[2], row("locks/x", &[Verb::Read]));
        b.remove_grant(2);
        b.remove_grant(0);
        assert_eq!(b.to_manifest().grants, vec![m.grants[1].clone()]);
        assert!(!b.fields().contains(&NbField::GrantPath(1)));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_six_grant_errors_show_at_their_rows_and_match_bot_doctor_exactly() {
        let root = fixture("six");
        let mut draft = load_manifest(&root, "a").unwrap();
        draft.grants = vec![
            row("../x", &[Verb::Read]),            // grant-path
            row("locks/**", &[]),                  // grant-verbs
            row("**", &[Verb::Read]),              // grant-too-broad
            row("/nowhere/x", &[Verb::Read]),      // grant-ownerless
            row("outbox/b", &[Verb::Write]),       // grant-channel
            row("bots/a", &[Verb::Write]),         // grant-own-place
            row("~/.ssh", &[Verb::Write]),         // grant-credential
            row("locks/**", &[Verb::Lock]),        // fine
        ];
        let want = ["grant-path", "grant-verbs", "grant-too-broad", "grant-ownerless", "grant-channel", "grant-own-place", "grant-credential"];
        let p = preview(&root, Some(Path::new(HOME)), "a", &draft);
        assert!(p.blocked());
        for (i, code) in want.iter().enumerate() {
            let codes: Vec<&str> = p.row_errors[i].iter().map(|d| d.code).collect();
            assert_eq!(codes, vec![*code], "row {i}");
        }
        assert!(p.row_errors[7].is_empty(), "the good row has no error: {:?}", p.row_errors[7]);
        assert!(p.other_errors.is_empty(), "{:?}", p.other_errors);
        // The form and `bot doctor` say the same: write the draft, run the check of the disk, compare (row, code).
        std::fs::write(root.join("bots/a/bot.yaml"), crate::bot::unit_ops::manifest_yaml(&draft)).unwrap();
        let doctor = unit::check(&root, Some(Path::new(HOME)));
        let mut from_doctor: Vec<(usize, &str, String)> =
            doctor.diags.iter().filter(|d| d.code.starts_with("grant-")).map(|d| (d.row.unwrap(), d.code, d.message.clone())).collect();
        let mut from_form: Vec<(usize, &str, String)> =
            p.row_errors.iter().enumerate().flat_map(|(i, v)| v.iter().map(move |d| (i, d.code, d.message.clone()))).collect();
        from_doctor.sort();
        from_form.sort();
        assert_eq!(from_form, from_doctor);
        assert_eq!(from_form.len(), want.len());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_save_with_a_bad_row_is_refused_with_the_form_s_messages_and_a_good_row_is_saved() {
        let root = fixture("save");
        let base = load_manifest(&root, "a").unwrap();
        let mut bad = base.clone();
        bad.grants = vec![row("nowhere/x", &[Verb::Read])];
        let p = preview(&root, Some(Path::new(HOME)), "a", &bad);
        let msg = p.row_errors[0][0].to_string();
        let e = crate::bot::unit_ops::save_manifest(&root, Some(Path::new(HOME)), "a", &bad).unwrap_err();
        assert!(e.contains(&msg), "{e} / {msg}");
        assert_eq!(load_manifest(&root, "a").unwrap(), base, "nothing was written");
        let mut good = base.clone();
        good.grants = vec![row("locks/**", &[Verb::Lock])];
        let p = preview(&root, Some(Path::new(HOME)), "a", &good);
        assert!(!p.blocked(), "{p:?}");
        assert!(p.effective.iter().any(|g| g.path.ends_with("locks/**") && g.verbs == vec![Verb::Lock] && g.source == "manifest"), "{:?}", p.effective);
        assert!(p.changes.iter().any(|l| l.starts_with("+ grants:") && l.contains("lock") && l.contains("(manifest)")), "{:?}", p.changes);
        crate::bot::unit_ops::save_manifest(&root, Some(Path::new(HOME)), "a", &good).unwrap();
        assert_eq!(load_manifest(&root, "a").unwrap().grants, good.grants);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn effective_permissions_come_with_their_source_and_a_new_credential_read_is_flagged() {
        let root = fixture("cred");
        let base = load_manifest(&root, "a").unwrap();
        let plain = preview(&root, Some(Path::new(HOME)), "a", &base);
        assert!(plain.changes.is_empty() && plain.credential_reads.is_empty(), "{plain:?}");
        let sources: Vec<&str> = plain.effective.iter().map(|g| g.source.as_str()).collect();
        assert!(sources.contains(&"fs.home") && sources.contains(&"fs.workdir"), "{sources:?}");
        let mut m = base.clone();
        m.profiles.push("git-write".into());
        let p = preview(&root, Some(Path::new(HOME)), "a", &m);
        assert_eq!(p.credential_reads, vec!["/Users/me/Library/Keychains"]);
        assert!(p.effective.iter().any(|g| g.source == "profile:git-write"));
        assert!(!p.blocked());
        // A read of ~/.ssh by a grant is flagged too.
        let mut m = base.clone();
        m.grants = vec![row("~/.ssh", &[Verb::Read])];
        assert_eq!(preview(&root, Some(Path::new(HOME)), "a", &m).credential_reads, vec!["/Users/me/.ssh"]);
        // Already readable before: no new warning.
        let eff = |p: &str| EffGrant { path: p.into(), verbs: vec![Verb::Read], source: "x".into() };
        assert!(credential_reads_added(&[eff("/Users/me/.ssh")], &[eff("/Users/me/.ssh")], Path::new(HOME)).is_empty());
        assert_eq!(credential_reads_added(&[], &[eff("/Users/me/.config/gh/**"), eff("/Users/me/work")], Path::new(HOME)), vec!["/Users/me/.config/gh/**"]);
        let _ = std::fs::remove_dir_all(&root);
    }
}

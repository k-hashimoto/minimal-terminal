//! What the right panel's edit mode (#173) and creation form share about profiles and links, and the pure
//! step from the form to a [`Manifest`]. The panel itself is drawn by `workspace.rs`; the check before saving is
//! `unit::check` (through `unit_ops::save_manifest`), not reimplemented here.

use std::path::Path;

use crate::bot::Agent;
use crate::botpanel::NbField;
use crate::prompt::LineInput;
use crate::unit::{self, AgentSpec, Manifest, Profile, ProfileGrant};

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
    link_targets.extend(crate::unit_ops::bot_names(root));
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
    m
}

/// The values the form starts from.
pub fn values_of(m: &Manifest) -> EditValues {
    EditValues {
        agent_kind: m.agent.as_ref().map(|a| a.kind.clone()).unwrap_or_else(|| "claude".into()),
        model: m.agent.as_ref().and_then(|a| a.model.clone()),
        profiles: m.profiles.clone(),
        links: m.links.clone(),
    }
}

/// Read `bots/<name>/bot.yaml` of the unit root `root`. The error is what the panel shows for a broken file.
pub fn load_manifest(root: &Path, name: &str) -> Result<Manifest, String> {
    let path = root.join("bots").join(name).join("bot.yaml");
    let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    serde_yaml_ng::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))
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
    pub model: LineInput,
    pub profiles: Vec<Choice>,
    pub links: Vec<Choice>,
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
        let mut model = LineInput::new();
        model.set(clean.model.as_deref().unwrap_or(""));
        EditBody {
            agent: if clean.agent_kind == "agy" { Agent::Agy } else { Agent::Claude },
            model,
            profiles: choices(&catalog.profile_names(), &clean.profiles),
            links: choices(&catalog.link_targets, &clean.links),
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
            model: Some(self.model.text().trim().to_string()).filter(|m| !m.is_empty()),
            profiles: picked(&self.profiles),
            links: picked(&self.links),
        }
    }

    pub fn is_dirty(&self) -> bool {
        self.values() != self.clean
    }

    /// The manifest to save.
    pub fn to_manifest(&self) -> Manifest {
        manifest_from_form(&self.base, &self.values())
    }

    pub fn fields(&self) -> Vec<NbField> {
        let mut v = vec![NbField::Agent, NbField::Model];
        v.extend((0..self.profiles.len()).map(NbField::Profile));
        v.extend((0..self.links.len()).map(NbField::Link));
        v
    }

    pub fn step_focus(&mut self, back: bool) {
        let f = self.fields();
        let i = f.iter().position(|x| *x == self.focus).unwrap_or(0);
        self.focus = f[if back { (i + f.len() - 1) % f.len() } else { (i + 1) % f.len() }];
    }

    pub fn toggle(&mut self, field: NbField) {
        match field {
            NbField::Agent => self.agent = if self.agent == Agent::Claude { Agent::Agy } else { Agent::Claude },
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

    pub fn active_input(&mut self) -> Option<&mut LineInput> {
        (self.focus == NbField::Model).then_some(&mut self.model)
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
    use crate::unit::{Fs, Grant, Verb};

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
        let back: Manifest = serde_yaml_ng::from_str(&crate::unit_ops::manifest_yaml(&n)).unwrap();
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
        let p = crate::profiles::standard("git-push").unwrap();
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
        std::fs::write(root.join("bots/a/bot.yaml"), crate::unit_ops::manifest_yaml(&base())).unwrap();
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
        b.model.set("sonnet");
        assert_eq!(b.values().model.as_deref(), Some("sonnet"));
        assert!(b.is_dirty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_broken_file_gives_the_error_only_and_is_read_again_when_it_is_fixed() {
        let root = tmp("broken");
        std::fs::write(root.join("bots/a/bot.yaml"), "version: 1\nname: a\nbogus: 1\n").unwrap();
        let cat = Catalog::default();
        let mut f = EditForm::load(&root, "a", &cat);
        assert!(matches!(&f.state, EditState::Broken { error } if error.contains("bot.yaml")));
        std::fs::write(root.join("bots/a/bot.yaml"), crate::unit_ops::manifest_yaml(&base())).unwrap();
        assert!(f.follow_disk(&root, &cat));
        assert!(matches!(f.state, EditState::Form(_)));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn an_outside_change_is_read_when_clean_and_only_flagged_when_there_are_unsaved_changes() {
        let root = tmp("follow");
        let path = root.join("bots/a/bot.yaml");
        std::fs::write(&path, crate::unit_ops::manifest_yaml(&base())).unwrap();
        let cat = Catalog { profiles: vec![], link_targets: vec!["b".into(), "c".into()] };
        let mut f = EditForm::load(&root, "a", &cat);
        assert!(!f.follow_disk(&root, &cat), "nothing changed");
        let mut other = base();
        other.links = vec!["c".into()];
        std::thread::sleep(std::time::Duration::from_millis(1100));
        std::fs::write(&path, crate::unit_ops::manifest_yaml(&other)).unwrap();
        assert!(f.follow_disk(&root, &cat));
        let EditState::Form(b) = &mut f.state else { panic!() };
        assert_eq!(picked(&b.links), vec!["c"], "read again");
        // Now with an unsaved change: the form keeps it and raises the banner.
        b.model.set("typed");
        std::thread::sleep(std::time::Duration::from_millis(1100));
        std::fs::write(&path, crate::unit_ops::manifest_yaml(&base())).unwrap();
        assert!(f.follow_disk(&root, &cat));
        let EditState::Form(b) = &f.state else { panic!() };
        assert!(b.external);
        assert_eq!(b.model.text(), "typed");
        assert_eq!(picked(&b.links), vec!["c"]);
        assert!(!f.follow_disk(&root, &cat), "the banner is raised once");
        let _ = std::fs::remove_dir_all(&root);
    }
}

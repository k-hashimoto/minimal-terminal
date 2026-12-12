//! Startup layout (`startup:` in config.yaml / theme files). See docs/startup-spec.md.
//!
//! Pure data + validation: the YAML `Value` is turned into a validated tree that
//! `workspace.rs` instantiates. Nothing here touches the GUI.

use std::path::PathBuf;

use serde_yaml_ng::{Mapping, Value};

use crate::settings::config::{check_keys, expand_path_vars, warn};

pub const MAX_GROUPS: usize = 20;
pub const MAX_TABS_PER_GROUP: usize = 20;
pub const MAX_PANES_PER_TAB: usize = 16;
pub const RATIO_MIN: f32 = 0.1;
pub const RATIO_MAX: f32 = 0.9;
pub const DEFAULT_RATIO: f32 = 0.5;
const NAME_MAX_CHARS: usize = 40;

#[derive(Clone, Debug, PartialEq)]
pub struct StartupConfig {
    pub groups: Vec<GroupSpec>,
    /// Index of the group selected at startup.
    pub active_group: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct GroupSpec {
    pub name: Option<String>,
    pub tabs: Vec<TabSpec>,
    /// Index of the tab selected at startup.
    pub active_tab: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TabSpec {
    /// Fixed tab title (not overwritten by the shell's OSC title). `None` = dynamic.
    pub title: Option<String>,
    pub layout: Layout,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SplitDir {
    /// Panes side by side (`split: right`).
    Right,
    /// Panes stacked (`split: down`).
    Down,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PaneSpec {
    pub cwd: Option<PathBuf>,
    pub command: Option<String>,
    /// Open this file in an editor pane instead of a terminal (`~` expanded; a
    /// relative path is resolved against `terminal.working_directory` when the
    /// pane is built). Exclusive with `command`.
    pub editor: Option<PathBuf>,
    pub focus: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Layout {
    Pane(PaneSpec),
    Split {
        dir: SplitDir,
        /// Fraction (0.1..=0.9) of the space given to the first child; the
        /// remaining children share the rest equally.
        ratio: f32,
        children: Vec<Layout>,
    },
}

impl Layout {
    #[cfg(test)]
    pub fn pane_count(&self) -> usize {
        match self {
            Layout::Pane(_) => 1,
            Layout::Split { children, .. } => children.iter().map(Layout::pane_count).sum(),
        }
    }

    /// Fractions of the available space for each child (sums to 1).
    pub fn fractions(ratio: f32, n: usize) -> Vec<f32> {
        if n <= 1 {
            return vec![1.0; n];
        }
        let rest = (1.0 - ratio) / (n - 1) as f32;
        let mut v = vec![rest; n];
        v[0] = ratio;
        v
    }

    /// Index (in leaf order) of the pane to focus: the first `focus: true`, else 0.
    pub fn focus_index(&self) -> usize {
        fn walk(l: &Layout, i: &mut usize) -> Option<usize> {
            match l {
                Layout::Pane(p) => {
                    let here = *i;
                    *i += 1;
                    p.focus.then_some(here)
                }
                Layout::Split { children, .. } => children.iter().find_map(|c| walk(c, i)),
            }
        }
        walk(self, &mut 0).unwrap_or(0)
    }
}

/// Plain single-pane tab (legacy behavior).
fn default_tab() -> TabSpec {
    TabSpec {
        title: None,
        layout: Layout::Pane(PaneSpec { cwd: None, command: None, editor: None, focus: false }),
    }
}

/// Parse the merged `startup` value. `None` => legacy (one group, one tab, one pane).
pub fn read_startup(v: Option<&Value>) -> Option<StartupConfig> {
    let m = match v? {
        Value::Null => return None,
        Value::Mapping(m) => m,
        _ => {
            warn("invalid `startup`: must be a mapping; using the default layout");
            return None;
        }
    };
    check_keys(m, "startup.", &["groups"]);
    let groups = match m.get("groups") {
        Some(Value::Sequence(s)) if !s.is_empty() => s,
        None | Some(Value::Null) => {
            warn("`startup.groups` is missing; using the default layout");
            return None;
        }
        _ => {
            warn("invalid `startup.groups`: must be a non-empty list; using the default layout");
            return None;
        }
    };
    if groups.len() > MAX_GROUPS {
        warn(format!("`startup.groups` has {} entries; only the first {MAX_GROUPS} are used", groups.len()));
    }
    let mut out = Vec::new();
    let mut actives = Vec::new();
    for (i, g) in groups.iter().take(MAX_GROUPS).enumerate() {
        let Value::Mapping(gm) = g else {
            warn(format!("invalid `startup.groups[{i}]`: must be a mapping (skipped)"));
            continue;
        };
        if let Some(spec) = read_group(gm, i) {
            if flag(gm, &format!("startup.groups[{i}]"), "active") {
                actives.push(out.len());
            }
            out.push(spec);
        }
    }
    if out.is_empty() {
        warn("`startup.groups` has no valid group; using the default layout");
        return None;
    }
    let active_group = first_active(&actives, "startup.groups");
    Some(StartupConfig { groups: out, active_group })
}

fn first_active(actives: &[usize], what: &str) -> usize {
    if actives.len() > 1 {
        warn(format!("multiple `active: true` in `{what}`; the first one wins"));
    }
    actives.first().copied().unwrap_or(0)
}

fn flag(m: &Mapping, path: &str, key: &str) -> bool {
    match m.get(key) {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => {
            warn(format!("invalid `{path}.{key}`: must be true/false; using false"));
            false
        }
    }
}

fn text(m: &Mapping, path: &str, key: &str) -> Option<String> {
    match m.get(key)? {
        Value::Null => None,
        Value::String(s) if !s.trim().is_empty() => Some(s.clone()),
        Value::String(_) => None,
        _ => {
            warn(format!("invalid `{path}.{key}`: must be a string; ignored"));
            None
        }
    }
}

fn name(m: &Mapping, path: &str, key: &str) -> Option<String> {
    text(m, path, key).map(|s| s.trim().chars().take(NAME_MAX_CHARS).collect())
}

fn read_group(m: &Mapping, i: usize) -> Option<GroupSpec> {
    let path = format!("startup.groups[{i}]");
    check_keys(m, &format!("{path}."), &["name", "active", "tabs"]);
    let name = name(m, &path, "name");
    let tabs_v = match m.get("tabs") {
        None | Some(Value::Null) => None,
        Some(Value::Sequence(s)) if !s.is_empty() => Some(s),
        Some(Value::Sequence(_)) => None,
        Some(_) => {
            warn(format!("invalid `{path}.tabs`: must be a list; using one default tab"));
            None
        }
    };
    let mut tabs = Vec::new();
    let mut actives = Vec::new();
    if let Some(s) = tabs_v {
        if s.len() > MAX_TABS_PER_GROUP {
            warn(format!("`{path}.tabs` has {} entries; only the first {MAX_TABS_PER_GROUP} are used", s.len()));
        }
        for (j, t) in s.iter().take(MAX_TABS_PER_GROUP).enumerate() {
            let Value::Mapping(tm) = t else {
                warn(format!("invalid `{path}.tabs[{j}]`: must be a mapping (skipped)"));
                continue;
            };
            let tpath = format!("{path}.tabs[{j}]");
            if flag(tm, &tpath, "active") {
                actives.push(tabs.len());
            }
            tabs.push(read_tab(tm, &tpath));
        }
    }
    if tabs.is_empty() {
        tabs.push(default_tab());
    }
    let active_tab = first_active(&actives, &format!("{path}.tabs"));
    Some(GroupSpec { name, tabs, active_tab })
}

fn read_tab(m: &Mapping, path: &str) -> TabSpec {
    check_keys(m, &format!("{path}."), &["title", "active", "cwd", "command", "editor", "layout"]);
    let title = name(m, path, "title");
    let tab_cwd = read_cwd(m, path);
    let mut budget = MAX_PANES_PER_TAB;
    let single = |cwd: Option<PathBuf>| {
        let (command, editor) = command_or_editor(m, path);
        Layout::Pane(PaneSpec { cwd, command, editor, focus: false })
    };
    let layout = match m.get("layout") {
        None | Some(Value::Null) => single(tab_cwd),
        Some(Value::Mapping(lm)) => {
            for k in ["command", "editor"] {
                if m.get(k).is_some_and(|v| !v.is_null()) {
                    warn(format!("`{path}.{k}` is ignored when `layout` is given (put `{k}` on a pane)"));
                }
            }
            read_layout(lm, &format!("{path}.layout"), &tab_cwd, &mut budget)
                .unwrap_or_else(|| Layout::Pane(PaneSpec { cwd: tab_cwd.clone(), command: None, editor: None, focus: false }))
        }
        Some(_) => {
            warn(format!("invalid `{path}.layout`: must be a mapping; using a single pane"));
            single(tab_cwd)
        }
    };
    TabSpec { title, layout }
}

/// `command` and `editor` of one pane. They are exclusive: with both, `editor`
/// wins and `command` is ignored (warning).
fn command_or_editor(m: &Mapping, path: &str) -> (Option<String>, Option<PathBuf>) {
    let command = text(m, path, "command");
    let editor = text(m, path, "editor").map(|s| expand_path_vars(s.trim()));
    if command.is_some() && editor.is_some() {
        warn(format!("`{path}` has both `command` and `editor`; `command` is ignored (editor wins)"));
        return (None, editor);
    }
    (command, editor)
}

fn read_cwd(m: &Mapping, path: &str) -> Option<PathBuf> {
    let s = text(m, path, "cwd")?;
    let p = expand_path_vars(&s);
    if p.is_absolute() && p.is_dir() {
        Some(p)
    } else {
        warn(format!(
            "invalid `{path}.cwd`: {} is not an existing absolute directory; using the default",
            p.display()
        ));
        None
    }
}

/// `budget` = panes still allowed in this tab; panes beyond it are dropped.
fn read_layout(m: &Mapping, path: &str, inherit_cwd: &Option<PathBuf>, budget: &mut usize) -> Option<Layout> {
    if !m.contains_key("split") && !m.contains_key("panes") {
        check_keys(m, &format!("{path}."), &["cwd", "command", "editor", "focus"]);
        if *budget == 0 {
            return None;
        }
        *budget -= 1;
        let (command, editor) = command_or_editor(m, path);
        return Some(Layout::Pane(PaneSpec {
            cwd: read_cwd(m, path).or_else(|| inherit_cwd.clone()),
            command,
            editor,
            focus: flag(m, path, "focus"),
        }));
    }
    check_keys(m, &format!("{path}."), &["split", "ratio", "panes"]);
    let dir = match m.get("split") {
        Some(Value::String(s)) if s == "right" => SplitDir::Right,
        Some(Value::String(s)) if s == "down" => SplitDir::Down,
        other => {
            warn(format!(
                "invalid `{path}.split`: {} (expected right|down); using `right`",
                other.map_or("missing".to_string(), |v| format!("{v:?}"))
            ));
            SplitDir::Right
        }
    };
    let ratio = match m.get("ratio") {
        None | Some(Value::Null) => DEFAULT_RATIO,
        Some(Value::Number(n)) => match n.as_f64().map(|f| f as f32).filter(|f| f.is_finite()) {
            Some(f) if (RATIO_MIN..=RATIO_MAX).contains(&f) => f,
            Some(f) => {
                let c = f.clamp(RATIO_MIN, RATIO_MAX);
                warn(format!("`{path}.ratio` {f} is outside {RATIO_MIN}..={RATIO_MAX}; clamped to {c}"));
                c
            }
            None => {
                warn(format!("invalid `{path}.ratio`; using {DEFAULT_RATIO}"));
                DEFAULT_RATIO
            }
        },
        Some(_) => {
            warn(format!("invalid `{path}.ratio`: must be a number; using {DEFAULT_RATIO}"));
            DEFAULT_RATIO
        }
    };
    let panes = match m.get("panes") {
        Some(Value::Sequence(s)) if !s.is_empty() => s,
        _ => {
            warn(format!("invalid `{path}.panes`: must be a non-empty list; using a single pane"));
            return None;
        }
    };
    let mut children = Vec::new();
    for (i, p) in panes.iter().enumerate() {
        let Value::Mapping(pm) = p else {
            warn(format!("invalid `{path}.panes[{i}]`: must be a mapping (skipped)"));
            continue;
        };
        if *budget == 0 {
            warn(format!("more than {MAX_PANES_PER_TAB} panes in one tab; extra panes are dropped"));
            break;
        }
        if let Some(c) = read_layout(pm, &format!("{path}.panes[{i}]"), inherit_cwd, budget) {
            children.push(c);
        }
    }
    match children.len() {
        0 => None,
        1 => children.pop(), // a split of one pane is just that pane
        _ => Some(Layout::Split { dir, ratio, children }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(y: &str) -> Option<StartupConfig> {
        let v: Value = serde_yaml_ng::from_str(y).unwrap();
        read_startup(v.get("startup"))
    }

    fn pane(cmd: Option<&str>) -> Layout {
        Layout::Pane(PaneSpec { cwd: None, command: cmd.map(Into::into), editor: None, focus: false })
    }

    #[test]
    fn absent_or_null_is_legacy() {
        assert_eq!(parse("a: 1"), None);
        assert_eq!(parse("startup:"), None);
    }

    #[test]
    fn invalid_groups_fall_back() {
        assert_eq!(parse("startup: {groups: []}"), None);
        assert_eq!(parse("startup: {groups: 3}"), None);
        assert_eq!(parse("startup: 5"), None);
        assert_eq!(parse("startup: {groups: [1, foo]}"), None);
        assert_eq!(parse("startup: {}"), None);
    }

    #[test]
    fn groups_tabs_order_and_active() {
        let s = parse(
            "startup:\n  groups:\n    - {name: Dev, tabs: [{title: editor, command: nvim}, {title: shell, active: true}]}\n    - {name: Ops, active: true}\n",
        )
        .unwrap();
        assert_eq!(s.groups.len(), 2);
        assert_eq!(s.groups[0].name.as_deref(), Some("Dev"));
        assert_eq!(s.groups[1].name.as_deref(), Some("Ops"));
        assert_eq!(s.active_group, 1);
        let t = &s.groups[0].tabs;
        assert_eq!(t[0].title.as_deref(), Some("editor"));
        assert_eq!(t[0].layout, pane(Some("nvim")));
        assert_eq!(t[1].title.as_deref(), Some("shell"));
        assert_eq!(s.groups[0].active_tab, 1);
        // group without tabs => one default tab
        assert_eq!(s.groups[1].tabs, vec![default_tab()]);
    }

    #[test]
    fn omitted_active_defaults_to_first() {
        let s = parse("startup: {groups: [{name: A}, {name: B}]}").unwrap();
        assert_eq!((s.active_group, s.groups[0].active_tab), (0, 0));
    }

    #[test]
    fn layout_tree_expands() {
        let s = parse(
            "startup:\n  groups:\n    - tabs:\n        - layout:\n            split: right\n            ratio: 0.3\n            panes:\n              - {command: a}\n              - split: down\n                panes: [{command: b}, {command: c, focus: true}]\n",
        )
        .unwrap();
        let Layout::Split { dir, ratio, children } = &s.groups[0].tabs[0].layout else { panic!() };
        assert_eq!((*dir, *ratio), (SplitDir::Right, 0.3));
        assert_eq!(children[0], pane(Some("a")));
        let Layout::Split { dir, ratio, children: inner } = &children[1] else { panic!() };
        assert_eq!((*dir, *ratio), (SplitDir::Down, DEFAULT_RATIO));
        assert_eq!(inner.len(), 2);
        assert_eq!(s.groups[0].tabs[0].layout.pane_count(), 3);
        assert_eq!(s.groups[0].tabs[0].layout.focus_index(), 2);
    }

    #[test]
    fn fractions() {
        assert_eq!(Layout::fractions(0.5, 2), vec![0.5, 0.5]);
        let f = Layout::fractions(0.4, 3);
        assert!((f[0] - 0.4).abs() < 1e-6 && (f[1] - 0.3).abs() < 1e-6 && (f[2] - 0.3).abs() < 1e-6);
    }

    #[test]
    fn invalid_split_and_ratio_use_defaults() {
        let s = parse("startup: {groups: [{tabs: [{layout: {split: diagonal, ratio: abc, panes: [{}, {}]}}]}]}").unwrap();
        let Layout::Split { dir, ratio, .. } = &s.groups[0].tabs[0].layout else { panic!() };
        assert_eq!((*dir, *ratio), (SplitDir::Right, DEFAULT_RATIO));
        let s = parse("startup: {groups: [{tabs: [{layout: {split: down, ratio: 5, panes: [{}, {}]}}]}]}").unwrap();
        let Layout::Split { ratio, .. } = &s.groups[0].tabs[0].layout else { panic!() };
        assert_eq!(*ratio, RATIO_MAX);
        let s = parse("startup: {groups: [{tabs: [{layout: {split: down, ratio: 0.01, panes: [{}, {}]}}]}]}").unwrap();
        let Layout::Split { ratio, .. } = &s.groups[0].tabs[0].layout else { panic!() };
        assert_eq!(*ratio, RATIO_MIN);
    }

    #[test]
    fn single_pane_split_collapses_and_bad_panes_fall_back() {
        let s = parse("startup: {groups: [{tabs: [{layout: {split: right, panes: [{command: x}]}}]}]}").unwrap();
        assert_eq!(s.groups[0].tabs[0].layout, pane(Some("x")));
        let s = parse("startup: {groups: [{tabs: [{layout: {split: right, panes: []}}]}]}").unwrap();
        assert_eq!(s.groups[0].tabs[0].layout, pane(None));
    }

    #[test]
    fn limits_truncate() {
        let groups: Vec<String> = (0..25).map(|i| format!("{{name: g{i}}}")).collect();
        let s = parse(&format!("startup: {{groups: [{}]}}", groups.join(","))).unwrap();
        assert_eq!(s.groups.len(), MAX_GROUPS);
        let tabs: Vec<&str> = (0..25).map(|_| "{}").collect();
        let s = parse(&format!("startup: {{groups: [{{tabs: [{}]}}]}}", tabs.join(","))).unwrap();
        assert_eq!(s.groups[0].tabs.len(), MAX_TABS_PER_GROUP);
        let panes: Vec<&str> = (0..30).map(|_| "{}").collect();
        let s = parse(&format!("startup: {{groups: [{{tabs: [{{layout: {{split: right, panes: [{}]}}}}]}}]}}", panes.join(","))).unwrap();
        assert_eq!(s.groups[0].tabs[0].layout.pane_count(), MAX_PANES_PER_TAB);
    }

    #[test]
    fn cwd_must_exist() {
        let s = parse("startup: {groups: [{tabs: [{cwd: /nonexistent/zzz, command: x}]}]}").unwrap();
        assert_eq!(s.groups[0].tabs[0].layout, pane(Some("x")));
        let s = parse("startup: {groups: [{tabs: [{cwd: /tmp}]}]}").unwrap();
        let Layout::Pane(p) = &s.groups[0].tabs[0].layout else { panic!() };
        assert!(p.cwd.is_some());
    }

    #[test]
    fn tab_cwd_is_inherited_by_layout_panes() {
        let s = parse("startup: {groups: [{tabs: [{cwd: /tmp, layout: {split: right, panes: [{}, {cwd: /}]}}]}]}").unwrap();
        let Layout::Split { children, .. } = &s.groups[0].tabs[0].layout else { panic!() };
        let cwd = |l: &Layout| match l { Layout::Pane(p) => p.cwd.clone(), _ => None };
        assert_eq!(cwd(&children[0]), Some(PathBuf::from("/tmp")));
        assert_eq!(cwd(&children[1]), Some(PathBuf::from("/")));
    }

    fn editor_pane(p: &str) -> Layout {
        Layout::Pane(PaneSpec { cwd: None, command: None, editor: Some(PathBuf::from(p)), focus: false })
    }

    #[test]
    fn tab_editor_is_a_single_editor_pane() {
        let s = parse("startup: {groups: [{tabs: [{editor: /etc/hosts}, {title: n, editor: notes.md}]}]}").unwrap();
        let t = &s.groups[0].tabs;
        assert_eq!(t[0].layout, editor_pane("/etc/hosts"));
        assert_eq!(t[0].title, None, "title unset => the editor's file name is shown dynamically");
        assert_eq!(t[1].layout, editor_pane("notes.md"), "relative paths stay relative until the pane is built");
        assert_eq!(t[1].title.as_deref(), Some("n"));
    }

    #[test]
    fn editor_expands_tilde() {
        let s = parse("startup: {groups: [{tabs: [{editor: ~/a.txt}]}]}").unwrap();
        let Layout::Pane(p) = &s.groups[0].tabs[0].layout else { panic!() };
        match crate::settings::config::home() {
            Some(h) => assert_eq!(p.editor, Some(h.join("a.txt"))),
            None => assert!(p.editor.is_some()),
        }
    }

    #[test]
    fn editor_in_layout_panes() {
        let s = parse(
            "startup:\n  groups:\n    - tabs:\n        - layout:\n            split: right\n            panes:\n              - {editor: /a/b.rs, focus: true}\n              - {command: ls}\n",
        )
        .unwrap();
        let Layout::Split { children, .. } = &s.groups[0].tabs[0].layout else { panic!() };
        assert_eq!(children[0], Layout::Pane(PaneSpec { cwd: None, command: None, editor: Some("/a/b.rs".into()), focus: true }));
        assert_eq!(children[1], pane(Some("ls")));
        assert_eq!(s.groups[0].tabs[0].layout.focus_index(), 0);
    }

    #[test]
    fn editor_wins_over_command() {
        let s = parse("startup: {groups: [{tabs: [{editor: /x, command: vim}]}]}").unwrap();
        assert_eq!(s.groups[0].tabs[0].layout, editor_pane("/x"));
        let s = parse("startup: {groups: [{tabs: [{layout: {split: down, panes: [{editor: /y, command: vim}, {}]}}]}]}").unwrap();
        let Layout::Split { children, .. } = &s.groups[0].tabs[0].layout else { panic!() };
        assert_eq!(children[0], editor_pane("/y"));
    }

    #[test]
    fn tab_editor_and_command_are_ignored_with_layout() {
        let s = parse("startup: {groups: [{tabs: [{editor: /x, command: c, layout: {split: right, panes: [{}, {}]}}]}]}").unwrap();
        assert_eq!(s.groups[0].tabs[0].layout.pane_count(), 2);
        let Layout::Split { children, .. } = &s.groups[0].tabs[0].layout else { panic!() };
        assert_eq!(children[0], pane(None));
    }

    #[test]
    fn invalid_editor_values_are_ignored() {
        let s = parse("startup: {groups: [{tabs: [{editor: 5, command: ls}, {editor: \"  \"}, {editor: [a]}]}]}").unwrap();
        let t = &s.groups[0].tabs;
        assert_eq!(t[0].layout, pane(Some("ls")));
        assert_eq!(t[1].layout, pane(None));
        assert_eq!(t[2].layout, pane(None));
    }

    #[test]
    fn unknown_keys_and_multiple_actives_are_not_fatal() {
        let s = parse("startup: {zzz: 1, groups: [{name: A, active: true, foo: 1}, {name: B, active: true}]}").unwrap();
        assert_eq!(s.active_group, 0);
        assert_eq!(s.groups.len(), 2);
    }
}

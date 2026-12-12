//! Configurable keyboard shortcuts (`keybindings:` in config.yaml / theme files).
//!
//! The action table below is the single list of rebindable actions: YAML name,
//! the key context it is bound in, and how to build the gpui action. The default
//! keys live in the embedded default config (themes/dark.yaml), so
//! `Config::default()` carries them like every other setting.
//!
//! Policy (same as the rest of the config): an invalid item (unknown key syntax,
//! reserved key, ...) is reported with a warning and that action keeps its
//! default; unknown action names are ignored with a warning. `null` / `[]` / `""`
//! disables an action. Every (re)bind clears the bindings made here first, so a
//! reload never leaves an old key behind.

use std::collections::{BTreeMap, HashSet};

use gpui_kit::{Action, App, KeyBinding, KeyBindingContextPredicate, KeyBindingMetaIndex, Menu, MenuItem};
use serde_yaml_ng::Value;

use crate::settings::config::{self, warn};
use crate::{editing::editor, pane::terminal, workspace as w};

/// Where a binding is active.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ctx {
    /// Everywhere (the window).
    Global,
    /// Only while a terminal pane has focus (`Terminal` key context).
    Terminal,
    /// Only while an editor pane has focus (`Editor` key context).
    Editor,
}

impl Ctx {
    fn predicate(self) -> Option<&'static str> {
        match self {
            Ctx::Global => None,
            Ctx::Terminal => Some("Terminal"),
            Ctx::Editor => Some("Editor"),
        }
    }

    /// Terminal and editor panes never have focus at the same time.
    fn overlaps(self, other: Ctx) -> bool {
        self == other || self == Ctx::Global || other == Ctx::Global
    }

    /// Stable English name (used in generated schema / `config actions`).
    pub fn name(self) -> &'static str {
        match self {
            Ctx::Global => "global",
            Ctx::Terminal => "terminal",
            Ctx::Editor => "editor",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Ctx::Global => "全体",
            Ctx::Terminal => "ターミナル",
            Ctx::Editor => "エディタ",
        }
    }
}

type Make = fn() -> Box<dyn Action>;

pub struct Def {
    pub name: &'static str,
    pub ctx: Ctx,
    /// Menu / cheat-sheet label.
    pub label: &'static str,
    make: Make,
}

macro_rules! defs {
    ($( $name:literal, $ctx:ident, $label:literal, $act:expr; )*) => {
        pub const ACTIONS: &[Def] = &[
            $( Def { name: $name, ctx: Ctx::$ctx, label: $label, make: || Box::new($act) }, )*
        ];
    };
}

defs! {
    "quit", Global, "Quit", w::Quit;
    "open_config", Global, "Settings…", w::OpenConfig;
    "reload_config", Global, "Reload Config", w::ReloadConfig;
    "install_claude_skill", Global, "Install Claude Code Skill…", w::InstallClaudeSkill;
    "manage_builtin_skills", Global, "Manage Built-in Skills…", w::ManageBuiltinSkills;
    "show_shortcuts", Global, "Keyboard Shortcuts", w::ShowShortcuts;
    "hide_app", Global, "Hide", w::HideApp;
    "minimize_window", Global, "Minimize", w::MinimizeWindow;
    "toggle_fullscreen", Global, "Toggle Full Screen", w::ToggleFullscreen;
    "new_tab", Global, "New Tab", w::NewTab;
    "close_pane", Global, "Close Pane / Tab", w::ClosePane;
    "next_tab", Global, "Next Tab", w::NextTab;
    "prev_tab", Global, "Previous Tab", w::PrevTab;
    "select_tab_1", Global, "Tab 1", w::SelectTab1;
    "select_tab_2", Global, "Tab 2", w::SelectTab2;
    "select_tab_3", Global, "Tab 3", w::SelectTab3;
    "select_tab_4", Global, "Tab 4", w::SelectTab4;
    "select_tab_5", Global, "Tab 5", w::SelectTab5;
    "select_tab_6", Global, "Tab 6", w::SelectTab6;
    "select_tab_7", Global, "Tab 7", w::SelectTab7;
    "select_tab_8", Global, "Tab 8", w::SelectTab8;
    "select_tab_9", Global, "Tab 9", w::SelectTab9;
    "split_right", Global, "Split Right", w::SplitRight;
    "split_down", Global, "Split Down", w::SplitDown;
    "next_pane", Global, "Next Pane", w::NextPane;
    "prev_pane", Global, "Previous Pane", w::PrevPane;
    "toggle_minimize_pane", Global, "Minimize / Restore Pane", w::ToggleMinimizePane;
    "toggle_maximize_pane", Global, "Maximize / Restore Pane", w::ToggleMaximizePane;
    "toggle_sidebar", Global, "Toggle Sidebar", w::ToggleSidebar;
    "toggle_file_tree", Global, "Toggle File Tree", w::ToggleFileTree;
    "reveal_in_tree", Global, "Reveal Active File in Tree", w::RevealInTree;
    "new_group", Global, "New Group", w::NewGroup;
    "next_group", Global, "Next Group", w::NextGroup;
    "prev_group", Global, "Previous Group", w::PrevGroup;
    "new_editor_tab", Global, "New Editor Tab", w::NewEditorTab;
    "split_editor_right", Global, "Split Editor Right", w::SplitEditorRight;
    "split_editor_down", Global, "Split Editor Down", w::SplitEditorDown;
    "split_editor_left", Global, "Split Editor Left", w::SplitEditorLeft;
    "split_editor_up", Global, "Split Editor Up", w::SplitEditorUp;
    "terminal_copy", Terminal, "Copy", terminal::CopySelection;
    "terminal_paste", Terminal, "Paste", terminal::PasteClipboard;
    "terminal_clear", Terminal, "Clear Terminal", terminal::ClearTerminal;
    "editor_copy", Editor, "Copy", editor::EditCopy;
    "editor_cut", Editor, "Cut", editor::EditCut;
    "editor_paste", Editor, "Paste", editor::EditPaste;
    "editor_select_all", Editor, "Select All", editor::EditSelectAll;
    "editor_undo", Editor, "Undo", editor::EditUndo;
    "editor_redo", Editor, "Redo", editor::EditRedo;
    "editor_save", Editor, "Save", editor::Save;
    "editor_save_as", Editor, "Save As…", editor::SaveAs;
    "editor_toggle_comment", Editor, "Toggle Comment", editor::ToggleComment;
    "editor_toggle_preview", Editor, "Toggle Markdown Preview", editor::TogglePreview;
    "editor_toggle_split", Editor, "Toggle Markdown Split Preview", editor::ToggleSplit;
    "editor_find", Editor, "Find…", editor::Find;
    "editor_find_replace", Editor, "Find and Replace…", editor::FindReplace;
    "editor_find_next", Editor, "Find Next", editor::FindNext;
    "editor_find_prev", Editor, "Find Previous", editor::FindPrev;
    "editor_toggle_case", Editor, "Match Case", editor::ToggleCase;
    "editor_toggle_regex", Editor, "Regular Expression", editor::ToggleRegex;
    "editor_toggle_word", Editor, "Whole Word", editor::ToggleWord;
    "editor_replace_all", Editor, "Replace All", editor::ReplaceAll;
}

pub fn def(name: &str) -> Option<&'static Def> {
    ACTIONS.iter().find(|d| d.name == name)
}

/// Effective keys per action name (canonical key strings; an empty list = disabled).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Keybindings {
    pub map: BTreeMap<&'static str, Vec<String>>,
}

impl Keybindings {
    pub fn keys(&self, name: &str) -> &[String] {
        self.map.get(name).map(Vec::as_slice).unwrap_or(&[])
    }
}

// --- key strings -------------------------------------------------------------

const NAMED_KEYS: &[&str] = &[
    "enter", "tab", "escape", "backspace", "delete", "space", "up", "down", "left", "right", "home", "end",
    "pageup", "pagedown", "insert",
];

#[derive(Debug, PartialEq, Eq)]
struct Parsed {
    ctrl: bool,
    alt: bool,
    shift: bool,
    cmd: bool,
    key: String,
}

impl Parsed {
    fn canon(&self) -> String {
        let mut s = String::new();
        for (on, m) in [(self.ctrl, "ctrl-"), (self.alt, "alt-"), (self.shift, "shift-"), (self.cmd, "cmd-")] {
            if on {
                s += m;
            }
        }
        s + &self.key
    }
}

fn is_fkey(k: &str) -> bool {
    k.strip_prefix('f').and_then(|n| n.parse::<u8>().ok()).is_some_and(|n| (1..=20).contains(&n))
}

/// Parse `cmd-shift-]` style text (modifiers `cmd`/`ctrl`/`alt`(`opt`,`option`)/`shift`, any
/// order and case; the key is one character or a name like `tab`, `left`, `f5`).
fn parse_key(src: &str) -> Result<Parsed, String> {
    let src = src.trim();
    if src.is_empty() {
        return Err("empty key".into());
    }
    if src.split_whitespace().count() > 1 {
        return Err("key sequences (chords) are not supported".into());
    }
    let (mut ctrl, mut alt, mut shift, mut cmd) = (false, false, false, false);
    // "cmd--" / "-" mean the minus key itself; any other trailing "-" is a typo.
    let (mods, key) = if src == "-" {
        ("", "-".to_string())
    } else if let Some(m) = src.strip_suffix("--") {
        (m, "-".to_string())
    } else if src.ends_with('-') {
        return Err("missing key after `-`".into());
    } else {
        match src.rfind('-') {
            Some(i) => (&src[..i], src[i + 1..].to_string()),
            None => ("", src.to_string()),
        }
    };
    for m in mods.split('-').filter(|m| !m.is_empty()) {
        match m.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => ctrl = true,
            "alt" | "opt" | "option" => alt = true,
            "shift" => shift = true,
            "cmd" | "command" | "super" => cmd = true,
            other => return Err(format!("unknown modifier `{other}`")),
        }
    }
    let mut key = key;
    if key.chars().count() == 1 {
        let c = key.chars().next().unwrap();
        if c.is_ascii_uppercase() {
            shift = true;
        }
        key.make_ascii_lowercase();
        if c.is_whitespace() || c.is_control() {
            return Err("invalid key".into());
        }
    } else {
        key.make_ascii_lowercase();
        if !NAMED_KEYS.contains(&key.as_str()) && !is_fkey(&key) {
            return Err(format!("unknown key `{key}`"));
        }
    }
    Ok(Parsed { ctrl, alt, shift, cmd, key })
}

/// Keys without Cmd would collide with what the shell receives (Ctrl+letter = control
/// characters, Opt+key = Meta/typed characters, bare keys = typing), so they are refused.
fn check_reserved(p: &Parsed) -> Result<(), String> {
    let ok = p.cmd
        || is_fkey(&p.key)
        || (p.ctrl && matches!(p.key.as_str(), "tab" | "pageup" | "pagedown"));
    if ok {
        Ok(())
    } else {
        Err("needs Cmd (keys without Cmd, e.g. Ctrl+letter / Opt+key / plain keys, are sent to the shell or typed); \
             only function keys and Ctrl+Tab/PageUp/PageDown are allowed without it"
            .into())
    }
}

/// Validate and canonicalize one key string for a binding in `ctx`.
pub fn normalize_key(src: &str) -> Result<String, String> {
    let p = parse_key(src)?;
    check_reserved(&p)?;
    Ok(p.canon())
}

/// `cmd-shift-]` -> `Cmd+Shift+]` (for docs and the shortcut list).
pub fn display_key(canon: &str) -> String {
    match parse_key(canon) {
        Ok(p) => {
            let mut s = String::new();
            for (on, m) in [(p.ctrl, "Ctrl+"), (p.alt, "Opt+"), (p.shift, "Shift+"), (p.cmd, "Cmd+")] {
                if on {
                    s += m;
                }
            }
            let key = match p.key.as_str() {
                "up" => "↑".into(),
                "down" => "↓".into(),
                "left" => "←".into(),
                "right" => "→".into(),
                k if k.chars().count() == 1 => k.to_uppercase(),
                k => {
                    let mut c = k.chars();
                    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
                }
            };
            s + &key
        }
        Err(_) => canon.to_string(),
    }
}

// --- reading the `keybindings:` section ---------------------------------------

/// Apply the `keybindings:` section onto `out` (which holds the defaults). Invalid
/// items warn and leave that action untouched. Returns the names the user set
/// (they win over default holders of the same key, see `resolve_conflicts`).
pub fn read(v: Option<&Value>, out: &mut Keybindings) -> HashSet<&'static str> {
    let mut explicit = HashSet::new();
    let Some(v) = v else { return explicit };
    let m = match v {
        Value::Null => return explicit,
        Value::Mapping(m) => m,
        _ => {
            warn("`keybindings` must be a mapping (action: key); using defaults for it");
            return explicit;
        }
    };
    for (k, v) in m {
        let Some(name) = k.as_str() else {
            warn("non-string key under `keybindings` (ignored)");
            continue;
        };
        let Some(d) = def(name) else {
            warn(format!("unknown action `keybindings.{name}` (ignored)"));
            continue;
        };
        let raw: Vec<&str> = match v {
            Value::Null => Vec::new(),
            Value::String(s) if s.trim().is_empty() => Vec::new(),
            Value::String(s) => vec![s.as_str()],
            Value::Sequence(items) => {
                let mut list = Vec::new();
                let mut bad = false;
                for it in items {
                    match it.as_str() {
                        Some(s) => list.push(s),
                        None => bad = true,
                    }
                }
                if bad {
                    warn(format!("invalid `keybindings.{name}`: list items must be strings; using default"));
                    continue;
                }
                list
            }
            _ => {
                warn(format!("invalid `keybindings.{name}`: must be a key string, a list of them, or null; using default"));
                continue;
            }
        };
        let mut keys: Vec<String> = Vec::new();
        let mut bad = false;
        for r in raw {
            match normalize_key(r) {
                Ok(k) => {
                    if !keys.contains(&k) {
                        keys.push(k);
                    }
                }
                Err(e) => {
                    warn(format!("invalid `keybindings.{name}`: `{r}`: {e}; using default"));
                    bad = true;
                    break;
                }
            }
        }
        if bad {
            continue;
        }
        out.map.insert(d.name, keys);
        explicit.insert(d.name);
    }
    explicit
}

/// Remove duplicate assignments (same key in overlapping contexts). Keys the user set
/// win over default ones; otherwise the earlier action in `ACTIONS` wins. Each dropped
/// key is reported once.
pub fn resolve_conflicts(kb: &mut Keybindings, explicit: &HashSet<&'static str>) {
    let mut claimed: Vec<(String, Ctx, &'static str)> = Vec::new();
    for pass_explicit in [true, false] {
        for d in ACTIONS.iter().filter(|d| explicit.contains(d.name) == pass_explicit) {
            let Some(keys) = kb.map.get(d.name).cloned() else { continue };
            let mut kept = Vec::new();
            for k in keys {
                match claimed.iter().find(|(ck, cc, _)| *ck == k && cc.overlaps(d.ctx)) {
                    Some((_, _, by)) => warn(format!(
                        "`keybindings.{}`: key `{k}` is already used by `{by}`; not bound for `{}`",
                        d.name, d.name
                    )),
                    None => {
                        claimed.push((k.clone(), d.ctx, d.name));
                        kept.push(k);
                    }
                }
            }
            kb.map.insert(d.name, kept);
        }
    }
}

/// Turn nulls in a `keybindings` mapping into empty lists so `merge_maps` (where a null
/// never erases a lower layer) lets a higher layer disable a key.
pub fn nulls_to_disabled(root: &mut serde_yaml_ng::Mapping) {
    if let Some(Value::Mapping(m)) = root.get_mut("keybindings") {
        for (_, v) in m.iter_mut() {
            if v.is_null() {
                *v = Value::Sequence(Vec::new());
            }
        }
    }
}

// --- binding to gpui -----------------------------------------------------------

/// Marks bindings made here so a rebind can drop exactly them (gpui-base / component
/// bindings from `gpui_kit::init` stay).
const META: KeyBindingMetaIndex = KeyBindingMetaIndex(0x4d54_4b42);

fn build(cx: &App, kb: &Keybindings) -> Vec<KeyBinding> {
    let mut out = Vec::new();
    for d in ACTIONS {
        let pred = d
            .ctx
            .predicate()
            .and_then(|p| KeyBindingContextPredicate::parse(p).ok())
            .map(std::rc::Rc::new);
        for k in kb.keys(d.name) {
            match KeyBinding::load(k, (d.make)(), pred.clone(), false, None, cx) {
                Ok(b) => out.push(b.with_meta(META)),
                Err(e) => warn(format!("`keybindings.{}`: cannot bind `{k}`: {e:?}", d.name)),
            }
        }
    }
    // Fixed bindings: gpui-base's `Root` binds tab/shift-tab to focus movement and cmd-c to
    // its own Copy, which would swallow the keys before the panes see them. The deeper
    // "Terminal"/"Editor" contexts win, so these stay bound to the panes (not configurable).
    let fixed: [(&str, Box<dyn Action>, &str); 5] = [
        ("tab", Box::new(w::PromptTab), "Prompt"),
        ("tab", Box::new(terminal::SendTab), "Terminal"),
        ("shift-tab", Box::new(terminal::SendBackTab), "Terminal"),
        ("tab", Box::new(editor::EditTab), "Editor"),
        ("shift-tab", Box::new(editor::EditBackTab), "Editor"),
    ];
    for (k, a, c) in fixed {
        let pred = KeyBindingContextPredicate::parse(c).ok().map(std::rc::Rc::new);
        if let Ok(b) = KeyBinding::load(k, a, pred, false, None, cx) {
            out.push(b.with_meta(META));
        }
    }
    out
}

/// (Re)install every binding from the current config and rebuild the menus (their
/// shortcut hints come from the keymap). Safe to call repeatedly.
pub fn apply(cx: &mut App) {
    let new = build(cx, &config::get().keybindings);
    let keep: Vec<KeyBinding> = cx
        .key_bindings()
        .borrow()
        .bindings()
        .filter(|b| b.meta() != Some(META))
        .cloned()
        .collect();
    cx.clear_key_bindings();
    cx.bind_keys(keep);
    cx.bind_keys(new);
    set_menus(cx);
}

fn item(name: &str) -> MenuItem {
    let d = def(name).expect("menu action in table");
    MenuItem::Action {
        name: d.label.into(),
        action: (d.make)(),
        os_action: None,
        checked: false,
        disabled: false,
    }
}

fn set_menus(cx: &mut App) {
    let menus = |name: &str, names: &[&str]| Menu {
        name: name.to_string().into(),
        disabled: false,
        items: names
            .iter()
            .map(|n| if *n == "-" { MenuItem::separator() } else { item(n) })
            .collect(),
    };
    cx.set_menus(vec![
        menus(
            "Terminal",
            &[
                "open_config", "reload_config", "install_claude_skill", "manage_builtin_skills", "show_shortcuts", "-", "new_tab", "close_pane", "split_right",
                "split_down", "next_tab", "prev_tab", "next_pane", "prev_pane", "toggle_minimize_pane", "toggle_maximize_pane", "terminal_copy", "terminal_paste",
                "terminal_clear", "-", "toggle_sidebar", "toggle_file_tree", "reveal_in_tree", "new_group",
                "next_group", "prev_group", "-", "hide_app", "minimize_window", "toggle_fullscreen", "quit",
            ],
        ),
        menus(
            "Editor",
            &[
                "new_editor_tab", "split_editor_right", "split_editor_down", "split_editor_left", "split_editor_up", "-", "editor_save", "editor_save_as",
                "-", "editor_toggle_comment", "editor_toggle_preview", "editor_toggle_split", "-", "editor_find", "editor_find_replace", "editor_find_next", "editor_find_prev",
            ],
        ),
    ]);
}

// --- cheat sheet ---------------------------------------------------------------

/// Markdown table of the effective shortcuts (opened by "Keyboard Shortcuts").
pub fn cheat_sheet(kb: &Keybindings) -> String {
    let mut s = String::from("# Keyboard Shortcuts\n\n");
    s += "現在有効なショートカット (config.yaml の `keybindings:` を反映)。変更方法は `keybindings.md` を参照。\n\n";
    for ctx in [Ctx::Global, Ctx::Terminal, Ctx::Editor] {
        s += &format!("## {}\n\n| 操作 | キー | アクション名 |\n|---|---|---|\n", ctx.label());
        for d in ACTIONS.iter().filter(|d| d.ctx == ctx) {
            let keys = kb.keys(d.name);
            let shown = if keys.is_empty() {
                "(無効)".to_string()
            } else {
                keys.iter().map(|k| format!("`{}`", display_key(k))).collect::<Vec<_>>().join(" / ")
            };
            s += &format!("| {} | {} | `{}` |\n", d.label, shown, d.name);
        }
        s.push('\n');
    }
    s += "固定のキー (変更不可): `Tab` / `Shift+Tab` (ターミナル・エディタ)、`Ctrl+文字` (シェルへ送信)。\n";
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn yaml(s: &str) -> Value {
        serde_yaml_ng::from_str(s).unwrap()
    }

    /// Root (gpui-base) binds `tab` in its own context; the BOTS prompt needs Tab to reach
    /// the workspace, so a fixed `tab` binding must exist for the deeper "Prompt" context.
    #[test]
    fn prompt_tab_has_fixed_binding() {
        let src = include_str!("keymap.rs");
        assert!(src.contains(r#"("tab", Box::new(w::PromptTab), "Prompt")"#));
    }

    #[test]
    fn parse_and_canon() {
        assert_eq!(normalize_key("Cmd-Shift-]").unwrap(), "shift-cmd-]");
        assert_eq!(normalize_key("shift-cmd-]").unwrap(), "shift-cmd-]");
        assert_eq!(normalize_key("opt-cmd-down").unwrap(), "alt-cmd-down");
        assert_eq!(normalize_key("cmd--").unwrap(), "cmd--");
        assert_eq!(normalize_key("cmd-,").unwrap(), "cmd-,");
        assert_eq!(normalize_key("cmd-K").unwrap(), "shift-cmd-k");
        assert_eq!(normalize_key("f5").unwrap(), "f5");
        assert_eq!(normalize_key("ctrl-tab").unwrap(), "ctrl-tab");
        assert_eq!(normalize_key("ctrl-shift-tab").unwrap(), "ctrl-shift-tab");
    }

    #[test]
    fn rejects_bad_keys() {
        for bad in ["", "cmd-", "cmd-foo", "hyper-a", "cmd-a cmd-b", "a", "tab", "ctrl-c", "alt-left", "alt-f", "shift-x"] {
            assert!(normalize_key(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn display() {
        assert_eq!(display_key("shift-cmd-]"), "Shift+Cmd+]");
        assert_eq!(display_key("alt-cmd-down"), "Opt+Cmd+↓");
        assert_eq!(display_key("ctrl-tab"), "Ctrl+Tab");
    }

    #[test]
    fn read_overrides_disables_and_falls_back() {
        let mut kb = Keybindings::default();
        kb.map.insert("new_tab", vec!["cmd-t".into()]);
        kb.map.insert("quit", vec!["cmd-q".into()]);
        kb.map.insert("close_pane", vec!["cmd-w".into()]);
        kb.map.insert("next_tab", vec!["cmd-]".into()]);
        let v = yaml("new_tab: [cmd-n, cmd-alt-t]\nquit: ~\nclose_pane: ctrl-c\nnope: cmd-x\nnext_tab: 5\n");
        let ex = read(Some(&v), &mut kb);
        assert_eq!(kb.keys("new_tab"), ["cmd-n", "alt-cmd-t"]);
        assert!(kb.keys("quit").is_empty()); // null => disabled
        assert_eq!(kb.keys("close_pane"), ["cmd-w"]); // invalid => default
        assert_eq!(kb.keys("next_tab"), ["cmd-]"]); // wrong type => default
        assert!(ex.contains("new_tab") && ex.contains("quit") && !ex.contains("close_pane"));
    }

    #[test]
    fn user_key_wins_over_default_holder() {
        let mut kb = Keybindings::default();
        kb.map.insert("new_tab", vec!["cmd-t".into()]);
        kb.map.insert("new_group", vec!["cmd-t".into()]); // user steals cmd-t
        let ex: HashSet<&'static str> = ["new_group"].into();
        resolve_conflicts(&mut kb, &ex);
        assert_eq!(kb.keys("new_group"), ["cmd-t"]);
        assert!(kb.keys("new_tab").is_empty());
    }

    #[test]
    fn terminal_and_editor_may_share_a_key() {
        let mut kb = Keybindings::default();
        kb.map.insert("terminal_copy", vec!["cmd-c".into()]);
        kb.map.insert("editor_copy", vec!["cmd-c".into()]);
        resolve_conflicts(&mut kb, &HashSet::new());
        assert_eq!(kb.keys("terminal_copy"), ["cmd-c"]);
        assert_eq!(kb.keys("editor_copy"), ["cmd-c"]);
        // but a global binding collides with both
        kb.map.insert("quit", vec!["cmd-c".into()]);
        resolve_conflicts(&mut kb, &HashSet::new());
        assert!(kb.keys("terminal_copy").is_empty() || kb.keys("quit").is_empty());
    }

    #[test]
    fn null_becomes_disabled_for_merge() {
        let mut m = serde_yaml_ng::Mapping::new();
        m.insert("keybindings".into(), yaml("quit: ~\nnew_tab: cmd-t\n"));
        nulls_to_disabled(&mut m);
        let kb = m.get("keybindings").unwrap();
        assert_eq!(kb.get("quit").unwrap(), &Value::Sequence(vec![]));
        assert_eq!(kb.get("new_tab").unwrap().as_str(), Some("cmd-t"));
    }

    #[test]
    fn names_unique_and_cheat_sheet_lists_all() {
        let mut seen = HashSet::new();
        for d in ACTIONS {
            assert!(seen.insert(d.name), "dup {}", d.name);
        }
        let s = cheat_sheet(&Keybindings::default());
        for d in ACTIONS {
            assert!(s.contains(d.name));
        }
    }
}

/// The shortcut table of docs/generated/keybindings.md (generated; see the `generated_files_are_current` test):
/// every action with its scope, menu label and default keys, from `ACTIONS` and the built-in defaults.
pub fn markdown_table() -> String {
    let defaults = crate::settings::config::Config::default();
    let mut out = String::from("| Action | Scope | Label | Default keys |\n|---|---|---|---|\n");
    for d in ACTIONS {
        let keys = defaults.keybindings.keys(d.name);
        let keys = if keys.is_empty() { "(none)".to_string() } else { keys.iter().map(|k| format!("`{k}`")).collect::<Vec<_>>().join(", ") };
        out += &format!("| `{}` | {} | {} | {} |\n", d.name, d.ctx.name(), d.label.replace('|', "\\|"), keys);
    }
    out
}

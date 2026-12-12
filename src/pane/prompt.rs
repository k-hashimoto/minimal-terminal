//! Single-line text input used by the mini prompts (open path / save-as path)
//! and the path resolution of their result. Pure logic, unit-tested.

use std::path::{Path, PathBuf};

/// Single-line input with a caret (char index). Control chars are dropped.
#[derive(Clone, Debug, Default)]
pub struct LineInput {
    chars: Vec<char>,
    caret: usize,
    /// The whole text is selected (Cmd+A): the next edit replaces it, a caret move drops the selection.
    all: bool,
}

impl LineInput {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn text(&self) -> String {
        self.chars.iter().collect()
    }

    pub fn before(&self) -> String {
        self.chars[..self.caret].iter().collect()
    }

    pub fn after(&self) -> String {
        self.chars[self.caret..].iter().collect()
    }

    /// Replace the whole text; the caret goes to the end.
    pub fn set(&mut self, s: &str) {
        self.chars = s.chars().filter(|c| !c.is_control()).collect();
        self.caret = self.chars.len();
        self.all = false;
    }

    /// Select the whole text (Cmd+A). Nothing to select when empty.
    pub fn select_all(&mut self) {
        self.all = !self.chars.is_empty();
        self.caret = self.chars.len();
    }

    pub fn all_selected(&self) -> bool {
        self.all
    }

    /// Drop a whole-text selection by deleting the text (what typing/Backspace/Delete do first).
    fn take_selection(&mut self) -> bool {
        if !self.all {
            return false;
        }
        self.all = false;
        self.chars.clear();
        self.caret = 0;
        true
    }

    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.chars.is_empty()
    }

    pub fn insert(&mut self, s: &str) {
        self.take_selection();
        for c in s.chars().filter(|c| !c.is_control()) {
            self.chars.insert(self.caret, c);
            self.caret += 1;
        }
    }

    pub fn backspace(&mut self) {
        if self.take_selection() {
            return;
        }
        if self.caret > 0 {
            self.caret -= 1;
            self.chars.remove(self.caret);
        }
    }

    pub fn delete(&mut self) {
        if self.take_selection() {
            return;
        }
        if self.caret < self.chars.len() {
            self.chars.remove(self.caret);
        }
    }

    pub fn left(&mut self) {
        if std::mem::take(&mut self.all) {
            self.caret = 0;
            return;
        }
        self.caret = self.caret.saturating_sub(1);
    }

    pub fn right(&mut self) {
        if std::mem::take(&mut self.all) {
            self.caret = self.chars.len();
            return;
        }
        self.caret = (self.caret + 1).min(self.chars.len());
    }

    pub fn home(&mut self) {
        self.all = false;
        self.caret = 0;
    }

    pub fn end(&mut self) {
        self.all = false;
        self.caret = self.chars.len();
    }

    #[cfg(test)]
    pub fn clear(&mut self) {
        self.chars.clear();
        self.caret = 0;
        self.all = false;
    }

    /// Delete everything before the caret (Cmd+Backspace).
    pub fn delete_to_start(&mut self) {
        if self.take_selection() {
            return;
        }
        self.chars.drain(..self.caret);
        self.caret = 0;
    }
}

/// Turn what the user typed into a path: `~` / `~/` expanded, surrounding quotes
/// and `\ ` escapes (as pasted from Finder / shells) removed, relative paths
/// resolved against `base`. Empty input => `None` (an untitled buffer / no path).
pub fn resolve_input_path(input: &str, base: &Path) -> Option<PathBuf> {
    let t = input.trim();
    let t = match (t.chars().next(), t.chars().last()) {
        (Some(a @ ('"' | '\'')), Some(b)) if a == b && t.len() >= 2 => t[1..t.len() - 1].to_string(),
        _ => t.replace("\\ ", " "),
    };
    if t.trim().is_empty() {
        return None;
    }
    let p = crate::settings::config::expand_tilde(&t);
    Some(if p.is_absolute() { p } else { base.join(p) })
}

/// What saving to a prompted path would do.
#[derive(Debug, PartialEq, Eq)]
pub enum SaveTarget {
    /// The file does not exist yet.
    New,
    /// A different, existing file: ask before overwriting.
    Overwrite,
    /// The path the buffer already has (an ordinary save).
    Same,
}

/// Validate a "save as" destination: its directory must exist and it must not be
/// a directory itself. `current` is the buffer's present path, if any.
pub fn check_save_target(path: &Path, current: Option<&Path>) -> Result<SaveTarget, String> {
    if path.is_dir() {
        return Err(format!("{} is a directory", path.display()));
    }
    match path.parent() {
        Some(d) if !d.as_os_str().is_empty() && !d.is_dir() => {
            return Err(format!("directory does not exist: {}", d.display()));
        }
        _ => {}
    }
    if current.is_some_and(|c| crate::pane::ipc_proto::canon_key(c) == crate::pane::ipc_proto::canon_key(path)) {
        return Ok(SaveTarget::Same);
    }
    Ok(if path.exists() { SaveTarget::Overwrite } else { SaveTarget::New })
}

/// Directory that relative prompt input is resolved against.
pub fn default_base() -> PathBuf {
    crate::settings::config::get()
        .terminal
        .working_directory
        .clone()
        .or_else(crate::settings::config::home)
        .unwrap_or_else(|| PathBuf::from("/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_input_editing() {
        let mut i = LineInput::new();
        i.insert("abc");
        i.left();
        i.insert("X\n日");
        assert_eq!(i.text(), "abX日c");
        assert_eq!((i.before().as_str(), i.after().as_str()), ("abX日", "c"));
        i.backspace();
        i.delete();
        assert_eq!(i.text(), "abX");
        i.home();
        i.backspace(); // no-op at start
        i.right();
        i.delete_to_start();
        assert_eq!(i.text(), "bX");
        i.end();
        i.right();
        i.insert("!");
        assert_eq!(i.text(), "bX!");
        i.clear();
        assert!(i.is_empty());
    }

    #[test]
    fn select_all_is_replaced_by_the_next_edit_and_dropped_by_a_move() {
        let mut i = LineInput::new();
        i.select_all(); // empty: nothing selected
        assert!(!i.all_selected());
        i.insert("abc");
        i.left();
        i.select_all();
        assert!(i.all_selected());
        i.insert("X");
        assert_eq!((i.text().as_str(), i.all_selected()), ("X", false));
        for edit in [LineInput::backspace, LineInput::delete, LineInput::delete_to_start] {
            i.set("hello");
            i.select_all();
            edit(&mut i);
            assert!(i.is_empty());
        }
        i.set("hello");
        i.select_all();
        i.left();
        assert_eq!((i.before().as_str(), i.all_selected()), ("", false));
        i.select_all();
        i.right();
        assert_eq!((i.after().as_str(), i.text().as_str(), i.all_selected()), ("", "hello", false));
        i.select_all();
        i.set("new");
        assert!(!i.all_selected());
    }

    #[test]
    fn resolve_paths() {
        let base = Path::new("/work");
        assert_eq!(resolve_input_path("", base), None);
        assert_eq!(resolve_input_path("   ", base), None);
        assert_eq!(resolve_input_path("a/b.txt", base), Some(PathBuf::from("/work/a/b.txt")));
        assert_eq!(resolve_input_path(" /etc/hosts ", base), Some(PathBuf::from("/etc/hosts")));
        assert_eq!(resolve_input_path("\"/my dir/x.txt\"", base), Some(PathBuf::from("/my dir/x.txt")));
        assert_eq!(resolve_input_path("/my\\ dir/x", base), Some(PathBuf::from("/my dir/x")));
        assert_eq!(resolve_input_path("日本語.txt", base), Some(PathBuf::from("/work/日本語.txt")));
        if let Some(h) = crate::settings::config::home() {
            assert_eq!(resolve_input_path("~/notes.md", base), Some(h.join("notes.md")));
            assert_eq!(resolve_input_path("~", base), Some(h));
        }
    }

    #[test]
    fn save_target_checks() {
        let d = std::env::temp_dir().join(format!("mt-prompt-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("a.txt");
        std::fs::write(&f, "x").unwrap();
        // new file in an existing directory
        assert_eq!(check_save_target(&d.join("new.txt"), None), Ok(SaveTarget::New));
        // existing file that is not the current one: overwrite needs confirmation
        assert_eq!(check_save_target(&f, None), Ok(SaveTarget::Overwrite));
        assert_eq!(check_save_target(&f, Some(&d.join("other.txt"))), Ok(SaveTarget::Overwrite));
        // the current path (also spelled differently) is an ordinary save
        assert_eq!(check_save_target(&f, Some(&f)), Ok(SaveTarget::Same));
        assert_eq!(check_save_target(&d.join("./a.txt"), Some(&f)), Ok(SaveTarget::Same));
        // missing parent directory / directory target are errors
        let e = check_save_target(&d.join("nope/x.txt"), None).unwrap_err();
        assert!(e.contains("directory does not exist") && e.contains("nope"), "{e}");
        assert!(check_save_target(&d, None).unwrap_err().contains("is a directory"));
        // tilde input resolves before the check
        if let Some(h) = crate::settings::config::home() {
            let p = resolve_input_path("~/mt-no-such-dir-xyz/f.txt", &d).unwrap();
            assert!(p.starts_with(&h));
            assert!(check_save_target(&p, None).is_err());
        }
        let _ = std::fs::remove_dir_all(&d);
    }
}

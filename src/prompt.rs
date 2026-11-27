//! Single-line text input used by the mini prompts (open path / save-as path)
//! and the path resolution of their result. Pure logic, unit-tested.

use std::path::{Path, PathBuf};

/// Single-line input with a caret (char index). Control chars are dropped.
#[derive(Clone, Debug, Default)]
pub struct LineInput {
    chars: Vec<char>,
    caret: usize,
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
    }

    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.chars.is_empty()
    }

    pub fn insert(&mut self, s: &str) {
        for c in s.chars().filter(|c| !c.is_control()) {
            self.chars.insert(self.caret, c);
            self.caret += 1;
        }
    }

    pub fn backspace(&mut self) {
        if self.caret > 0 {
            self.caret -= 1;
            self.chars.remove(self.caret);
        }
    }

    pub fn delete(&mut self) {
        if self.caret < self.chars.len() {
            self.chars.remove(self.caret);
        }
    }

    pub fn left(&mut self) {
        self.caret = self.caret.saturating_sub(1);
    }

    pub fn right(&mut self) {
        self.caret = (self.caret + 1).min(self.chars.len());
    }

    pub fn home(&mut self) {
        self.caret = 0;
    }

    pub fn end(&mut self) {
        self.caret = self.chars.len();
    }

    #[cfg(test)]
    pub fn clear(&mut self) {
        self.chars.clear();
        self.caret = 0;
    }

    /// Delete everything before the caret (Cmd+Backspace).
    pub fn delete_to_start(&mut self) {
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
    let p = crate::config::expand_tilde(&t);
    Some(if p.is_absolute() { p } else { base.join(p) })
}

/// Directory that relative prompt input is resolved against.
pub fn default_base() -> PathBuf {
    crate::config::get()
        .terminal
        .working_directory
        .clone()
        .or_else(crate::config::home)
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
    fn resolve_paths() {
        let base = Path::new("/work");
        assert_eq!(resolve_input_path("", base), None);
        assert_eq!(resolve_input_path("   ", base), None);
        assert_eq!(resolve_input_path("a/b.txt", base), Some(PathBuf::from("/work/a/b.txt")));
        assert_eq!(resolve_input_path(" /etc/hosts ", base), Some(PathBuf::from("/etc/hosts")));
        assert_eq!(resolve_input_path("\"/my dir/x.txt\"", base), Some(PathBuf::from("/my dir/x.txt")));
        assert_eq!(resolve_input_path("/my\\ dir/x", base), Some(PathBuf::from("/my dir/x")));
        assert_eq!(resolve_input_path("日本語.txt", base), Some(PathBuf::from("/work/日本語.txt")));
        if let Some(h) = crate::config::home() {
            assert_eq!(resolve_input_path("~/notes.md", base), Some(h.join("notes.md")));
            assert_eq!(resolve_input_path("~", base), Some(h));
        }
    }
}

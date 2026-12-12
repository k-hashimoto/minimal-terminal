//! File tree model of the sidebar (no GUI types, so it can be unit tested): lazily
//! loaded directory listings, the expanded set, selection and mtime based refresh.
//! See docs/filetree-spec.md.

use std::{
    collections::{BTreeSet, HashMap},
    path::{Path, PathBuf},
    time::SystemTime,
};

/// Most expanded directories kept in the session file.
pub const MAX_PERSISTED_EXPANDED: usize = 500;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Opts {
    pub show_hidden: bool,
    pub respect_gitignore: bool,
    /// Entries shown per directory; the rest is summarized by one "more" row.
    pub max_entries: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
}

#[derive(Clone, Debug)]
struct Listing {
    entries: Vec<Entry>,
    /// Entries beyond `max_entries`.
    more: usize,
    mtime: Option<SystemTime>,
    error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RowKind {
    Dir { expanded: bool },
    File,
    /// "…and N more" (path = the directory).
    More(usize),
    /// The directory could not be read (path = the directory).
    Error(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub path: PathBuf,
    pub name: String,
    pub depth: usize,
    pub kind: RowKind,
}

impl Row {
    pub fn selectable(&self) -> bool {
        matches!(self.kind, RowKind::Dir { .. } | RowKind::File)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Nav {
    Up,
    Down,
    Left,
    Right,
    First,
    Last,
}

/// Directory entries sorted for display: directories first, then by lowercase name.
fn sort_entries(v: &mut [Entry]) {
    v.sort_by(|a, b| {
        (!a.is_dir, a.name.to_lowercase(), &a.name).cmp(&(!b.is_dir, b.name.to_lowercase(), &b.name))
    });
}

/// Read one directory level.
fn list_dir(dir: &Path, opts: &Opts) -> Result<(Vec<Entry>, usize), String> {
    // A directory that cannot be read is an error, not an empty listing.
    std::fs::read_dir(dir).map_err(|e| e.to_string())?;
    let g = opts.respect_gitignore;
    let walk = ignore::WalkBuilder::new(dir)
        .max_depth(Some(1))
        .hidden(!opts.show_hidden)
        .parents(g)
        .ignore(g)
        .git_ignore(g)
        .git_global(g)
        .git_exclude(g)
        .require_git(false)
        .follow_links(false)
        .build();
    let mut out = Vec::new();
    for e in walk.flatten() {
        if e.depth() == 0 {
            continue;
        }
        let path = e.path().to_path_buf();
        let ft = e.file_type();
        let is_dir = match ft {
            Some(t) if t.is_dir() => true,
            Some(t) if t.is_symlink() => path.is_dir(),
            _ => false,
        };
        out.push(Entry { name: e.file_name().to_string_lossy().into_owned(), path, is_dir });
    }
    sort_entries(&mut out);
    let more = out.len().saturating_sub(opts.max_entries);
    out.truncate(opts.max_entries);
    Ok((out, more))
}

fn mtime(dir: &Path) -> Option<SystemTime> {
    std::fs::metadata(dir).and_then(|m| m.modified()).ok()
}

pub struct Tree {
    root: PathBuf,
    opts: Opts,
    expanded: BTreeSet<PathBuf>,
    cache: HashMap<PathBuf, Listing>,
    selected: Option<PathBuf>,
}

impl Tree {
    pub fn new(root: PathBuf, opts: Opts) -> Self {
        Tree { root, opts, expanded: BTreeSet::new(), cache: HashMap::new(), selected: None }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Change the root; the expanded set is kept (directories under the new root stay open).
    pub fn set_root(&mut self, root: PathBuf) {
        if root != self.root {
            self.root = root;
            self.cache.clear();
            self.selected = None;
        }
    }

    /// Re-decide the root when the tree is shown (`root_on_show`). Unlike `set_root` this
    /// drops expanded directories outside the new root (those under it stay open).
    /// Returns `true` when the root changed.
    pub fn retarget_root(&mut self, root: PathBuf) -> bool {
        if root == self.root {
            return false;
        }
        self.expanded.retain(|p| p.starts_with(&root));
        self.set_root(root);
        true
    }

    /// Apply new options; `true` when they changed (listings are dropped and reloaded).
    pub fn set_opts(&mut self, opts: Opts) -> bool {
        if opts == self.opts {
            return false;
        }
        self.opts = opts;
        self.cache.clear();
        true
    }

    #[cfg(test)]
    pub fn selected(&self) -> Option<&Path> {
        self.selected.as_deref()
    }

    pub fn select(&mut self, p: Option<PathBuf>) {
        self.selected = p;
    }

    #[cfg(test)]
    pub fn is_expanded(&self, p: &Path) -> bool {
        self.expanded.contains(p)
    }

    /// Expanded directories as saved in the session (absolute paths, capped).
    pub fn expanded_paths(&self) -> Vec<PathBuf> {
        self.expanded.iter().take(MAX_PERSISTED_EXPANDED).cloned().collect()
    }

    pub fn set_expanded(&mut self, paths: impl IntoIterator<Item = PathBuf>) {
        self.expanded = paths.into_iter().filter(|p| p.is_absolute()).take(MAX_PERSISTED_EXPANDED).collect();
    }

    pub fn expand(&mut self, p: &Path) {
        self.expanded.insert(p.to_path_buf());
    }

    pub fn collapse(&mut self, p: &Path) {
        self.expanded.remove(p);
    }

    pub fn toggle(&mut self, p: &Path) {
        if !self.expanded.remove(p) {
            self.expanded.insert(p.to_path_buf());
        }
    }

    /// The root and the expanded directories reachable from it, parents first.
    fn visible_dirs(&self) -> Vec<PathBuf> {
        let mut out = vec![self.root.clone()];
        let mut i = 0;
        while i < out.len() {
            if let Some(l) = self.cache.get(&out[i]) {
                for e in l.entries.iter().filter(|e| e.is_dir && self.expanded.contains(&e.path)) {
                    out.push(e.path.clone());
                }
            }
            i += 1;
        }
        out
    }

    fn load(&mut self, dir: &Path) {
        let l = match list_dir(dir, &self.opts) {
            Ok((entries, more)) => Listing { entries, more, mtime: mtime(dir), error: None },
            Err(e) => Listing { entries: Vec::new(), more: 0, mtime: mtime(dir), error: Some(e) },
        };
        self.cache.insert(dir.to_path_buf(), l);
    }

    /// Load every shown directory that is not loaded yet (lazy loading on expansion).
    pub fn sync(&mut self) {
        loop {
            let missing = self.visible_dirs().into_iter().find(|d| !self.cache.contains_key(d));
            match missing {
                Some(d) => self.load(&d),
                None => break,
            }
        }
    }

    /// Reload everything shown (manual refresh).
    pub fn refresh(&mut self) {
        self.cache.clear();
        self.sync();
    }

    /// Re-scan shown directories whose mtime changed; directories that vanished are
    /// closed. `true` when something changed. Expansion and selection are kept.
    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        for d in self.visible_dirs() {
            let Some(l) = self.cache.get(&d) else { continue };
            match std::fs::metadata(&d) {
                Ok(m) if m.is_dir() => {
                    if m.modified().ok() != l.mtime {
                        self.load(&d);
                        changed = true;
                    }
                }
                _ => {
                    // Gone: a nested one leaves the expanded set; the root shows an error.
                    if d != self.root && self.expanded.remove(&d) {
                        changed = true;
                    } else if d == self.root && l.error.is_none() {
                        self.load(&d);
                        changed = true;
                    }
                }
            }
        }
        if changed {
            self.sync();
        }
        changed
    }

    /// Visible rows, depth first.
    pub fn rows(&self) -> Vec<Row> {
        let mut out = Vec::new();
        self.walk(&self.root, 0, &mut out);
        out
    }

    fn walk(&self, dir: &Path, depth: usize, out: &mut Vec<Row>) {
        let Some(l) = self.cache.get(dir) else { return };
        if let Some(e) = &l.error {
            out.push(Row { path: dir.to_path_buf(), name: e.clone(), depth, kind: RowKind::Error(e.clone()) });
        }
        for e in &l.entries {
            let expanded = e.is_dir && self.expanded.contains(&e.path);
            out.push(Row {
                path: e.path.clone(),
                name: e.name.clone(),
                depth,
                kind: if e.is_dir { RowKind::Dir { expanded } } else { RowKind::File },
            });
            if expanded {
                self.walk(&e.path, depth + 1, out);
            }
        }
        if l.more > 0 {
            out.push(Row { path: dir.to_path_buf(), name: String::new(), depth, kind: RowKind::More(l.more) });
        }
    }

    /// Index of the selected row in `rows`.
    pub fn selected_index(&self, rows: &[Row]) -> Option<usize> {
        let s = self.selected.as_ref()?;
        rows.iter().position(|r| r.selectable() && &r.path == s)
    }

    /// Move the selection / expand / collapse. Returns the new selection's row index.
    pub fn navigate(&mut self, nav: Nav) -> Option<usize> {
        self.sync();
        let rows = self.rows();
        let sel = self.selected_index(&rows);
        let selectable: Vec<usize> = (0..rows.len()).filter(|&i| rows[i].selectable()).collect();
        let first = selectable.first().copied();
        let last = selectable.last().copied();
        let target = match (nav, sel) {
            (Nav::First, _) => first,
            (Nav::Last, _) => last,
            (Nav::Down, None) => first,
            (Nav::Up, None) => last,
            (Nav::Down, Some(i)) => selectable.iter().copied().find(|&j| j > i).or(Some(i)),
            (Nav::Up, Some(i)) => selectable.iter().copied().rev().find(|&j| j < i).or(Some(i)),
            (Nav::Right | Nav::Left, None) => first,
            (Nav::Right, Some(i)) => match rows[i].kind {
                RowKind::Dir { expanded: false } => {
                    self.expand(&rows[i].path.clone());
                    Some(i)
                }
                RowKind::Dir { expanded: true } => {
                    // First child, if the directory has one.
                    rows.get(i + 1).filter(|c| c.depth > rows[i].depth && c.selectable()).map(|_| i + 1).or(Some(i))
                }
                _ => Some(i),
            },
            (Nav::Left, Some(i)) => match rows[i].kind {
                RowKind::Dir { expanded: true } => {
                    self.collapse(&rows[i].path.clone());
                    Some(i)
                }
                _ => {
                    let d = rows[i].depth;
                    rows[..i].iter().rposition(|r| r.depth + 1 == d && matches!(r.kind, RowKind::Dir { .. })).or(Some(i))
                }
            },
        };
        let i = target?;
        self.selected = Some(rows[i].path.clone());
        self.sync();
        Some(i)
    }

    /// Enter on the selected row: a directory is toggled (`None`), a file is returned to be opened.
    pub fn activate_selected(&mut self) -> Option<PathBuf> {
        let rows = self.rows();
        let i = self.selected_index(&rows)?;
        match rows[i].kind {
            RowKind::Dir { .. } => {
                self.toggle(&rows[i].path.clone());
                self.sync();
                None
            }
            _ => Some(rows[i].path.clone()),
        }
    }

    /// Expand `dir` and its ancestors below the root and select it. `false` when it is not under the
    /// root (or is the root itself).
    pub fn reveal_dir(&mut self, dir: &Path) -> bool {
        let Ok(rel) = dir.strip_prefix(&self.root) else { return false };
        if rel.as_os_str().is_empty() {
            return false;
        }
        let mut d = self.root.clone();
        for c in rel.components() {
            d.push(c);
            self.expanded.insert(d.clone());
        }
        self.selected = Some(dir.to_path_buf());
        self.sync();
        true
    }

    /// Expand the ancestors of `file` below the root and select it. `false` when it is
    /// not under the root.
    pub fn reveal(&mut self, file: &Path) -> bool {
        let Ok(rel) = file.strip_prefix(&self.root) else { return false };
        if rel.as_os_str().is_empty() {
            return false;
        }
        let mut dir = self.root.clone();
        let comps: Vec<_> = rel.components().collect();
        for c in &comps[..comps.len() - 1] {
            dir.push(c);
            self.expanded.insert(dir.clone());
        }
        self.selected = Some(file.to_path_buf());
        self.sync();
        true
    }
}

/// The root of the `auto` mode (and of a fixed path that is not a directory):
/// the first existing directory of fixed path, pane cwd, `terminal.working_directory`, HOME.
pub fn resolve_root(
    fixed: Option<&Path>,
    pane_cwd: Option<&Path>,
    work_dir: Option<&Path>,
    home: Option<&Path>,
    is_dir: &dyn Fn(&Path) -> bool,
) -> PathBuf {
    [fixed, pane_cwd, work_dir, home]
        .into_iter()
        .flatten()
        .find(|p| p.is_absolute() && is_dir(p))
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("/"))
}

/// The root to use each time the tree is shown. With `filetree.root: auto` (`fixed_cfg`
/// is `None`) it is decided again, like `resolve_root`, from the pane's directory as it is
/// now; a fixed path never changes on show (`current` stays; `⌖` and a settings reload
/// are the ways back to it).
pub fn root_on_show(
    current: &Path,
    fixed_cfg: Option<&Path>,
    pane_cwd: Option<&Path>,
    work_dir: Option<&Path>,
    home: Option<&Path>,
    is_dir: &dyn Fn(&Path) -> bool,
) -> PathBuf {
    if fixed_cfg.is_some() {
        return current.to_path_buf();
    }
    resolve_root(None, pane_cwd, work_dir, home, is_dir)
}

/// A bot's workdir (while a bot group is active) wins over whatever `filetree.root` /
/// the pane cwd decided; without one the decided root stands. The workdir is not checked
/// for existence here: a missing one is shown as such by the tree.
pub fn with_bot_root(bot_workdir: Option<&Path>, decided: PathBuf) -> PathBuf {
    bot_workdir.map(Path::to_path_buf).unwrap_or(decided)
}

/// `/Users/me/src` -> `~/src` for display.
pub fn tilde(p: &Path, home: Option<&Path>) -> String {
    if let Some(h) = home {
        if let Ok(rest) = p.strip_prefix(h) {
            return if rest.as_os_str().is_empty() { "~".into() } else { format!("~/{}", rest.display()) };
        }
    }
    p.display().to_string()
}

/// A short glyph (no emoji) for the kind of file, by extension.
pub fn file_glyph(name: &str) -> &'static str {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "rs" | "py" | "js" | "mjs" | "ts" | "tsx" | "jsx" | "go" | "c" | "h" | "cpp" | "hpp" | "cc" | "java" | "rb" | "sh" | "bash"
        | "zsh" | "html" | "css" | "swift" | "kt" | "lua" | "php" | "sql" => "‹›",
        "md" | "markdown" | "txt" | "rst" | "adoc" => "≡",
        "yaml" | "yml" | "toml" | "json" | "ini" | "conf" | "cfg" | "lock" | "env" | "plist" => "⚙",
        "png" | "jpg" | "jpeg" | "gif" | "svg" | "webp" | "ico" | "bmp" | "icns" => "▣",
        "zip" | "tar" | "gz" | "tgz" | "xz" | "bz2" | "7z" | "dmg" | "pkg" | "bin" | "exe" | "o" | "a" | "dylib" | "so" | "wasm" => "▤",
        _ => "·",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("mt-filetree-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d.canonicalize().unwrap()
    }

    fn opts() -> Opts {
        Opts { show_hidden: false, respect_gitignore: true, max_entries: 5000 }
    }

    fn touch(p: &Path) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, "x").unwrap();
    }

    fn names(t: &Tree) -> Vec<String> {
        t.rows().iter().map(|r| format!("{}{}", "  ".repeat(r.depth), r.name)).collect()
    }

    #[test]
    fn bot_root_wins_even_when_missing() {
        let decided = PathBuf::from("/home/me");
        assert_eq!(with_bot_root(None, decided.clone()), decided);
        assert_eq!(with_bot_root(Some(Path::new("/bots/w")), decided.clone()), Path::new("/bots/w"));
        assert_eq!(with_bot_root(Some(Path::new("/nonexistent/w")), decided), Path::new("/nonexistent/w"));
    }

    #[test]
    fn sorts_dirs_first_then_case_insensitive() {
        let d = tmp("sort");
        for f in ["b.txt", "A.txt", "Zeta/x", "alpha/x", "_u"] {
            touch(&d.join(f));
        }
        let mut t = Tree::new(d.clone(), opts());
        t.sync();
        assert_eq!(names(&t), ["alpha", "Zeta", "_u", "A.txt", "b.txt"]);
        // equal lowercase names (possible on case-sensitive file systems) keep a stable order
        let e = |n: &str| Entry { name: n.into(), path: PathBuf::from(n), is_dir: false };
        let mut v = vec![e("a.txt"), e("B"), e("A.txt")];
        sort_entries(&mut v);
        assert_eq!(v.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(), ["A.txt", "a.txt", "B"]);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn hidden_files_follow_the_option() {
        let d = tmp("hidden");
        touch(&d.join(".secret"));
        touch(&d.join("shown"));
        let mut t = Tree::new(d.clone(), opts());
        t.sync();
        assert_eq!(names(&t), ["shown"]);
        assert!(t.set_opts(Opts { show_hidden: true, ..opts() }));
        assert!(!t.set_opts(Opts { show_hidden: true, ..opts() }));
        t.sync();
        assert_eq!(names(&t), [".secret", "shown"]);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn gitignore_is_respected_without_a_git_repo_and_can_be_turned_off() {
        let d = tmp("ignore");
        fs::write(d.join(".gitignore"), "target/\n*.log\n").unwrap();
        touch(&d.join("target/x"));
        touch(&d.join("a.log"));
        touch(&d.join("keep.rs"));
        let h = Opts { show_hidden: true, ..opts() };
        let mut t = Tree::new(d.clone(), h.clone());
        t.sync();
        assert_eq!(names(&t), [".gitignore", "keep.rs"]);
        t.set_opts(Opts { respect_gitignore: false, ..h });
        t.sync();
        assert_eq!(names(&t), ["target", ".gitignore", "a.log", "keep.rs"]);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn max_entries_truncates_after_sorting_and_reports_the_rest() {
        let d = tmp("max");
        for i in 0..7 {
            touch(&d.join(format!("f{i}")));
        }
        touch(&d.join("dir/x"));
        let mut t = Tree::new(d.clone(), Opts { max_entries: 3, ..opts() });
        t.sync();
        let rows = t.rows();
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[0].name, "dir"); // directories survive the cut first
        assert_eq!(rows[3].kind, RowKind::More(5));
        assert!(!rows[3].selectable());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn children_load_lazily_and_expansion_survives_refresh() {
        let d = tmp("lazy");
        touch(&d.join("a/b/c.txt"));
        touch(&d.join("a/z.txt"));
        let mut t = Tree::new(d.clone(), opts());
        t.sync();
        assert_eq!(names(&t), ["a"]);
        assert!(!t.cache.contains_key(&d.join("a")));
        t.toggle(&d.join("a"));
        t.sync();
        assert_eq!(names(&t), ["a", "  b", "  z.txt"]);
        t.toggle(&d.join("a/b"));
        t.sync();
        assert_eq!(names(&t), ["a", "  b", "    c.txt", "  z.txt"]);
        // collapsing keeps the loaded child state in the expanded set
        t.collapse(&d.join("a"));
        assert_eq!(names(&t), ["a"]);
        t.expand(&d.join("a"));
        t.refresh();
        assert_eq!(names(&t), ["a", "  b", "    c.txt", "  z.txt"]);
        assert_eq!(t.expanded_paths(), vec![d.join("a"), d.join("a/b")]);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn poll_rescans_changed_dirs_and_keeps_state() {
        let d = tmp("poll");
        touch(&d.join("a/one"));
        let mut t = Tree::new(d.clone(), opts());
        t.expand(&d.join("a"));
        t.sync();
        t.select(Some(d.join("a/one")));
        assert!(!t.poll());
        // make the mtime differ deterministically instead of sleeping
        touch(&d.join("a/two"));
        t.cache.get_mut(&d.join("a")).unwrap().mtime = Some(SystemTime::UNIX_EPOCH);
        assert!(t.poll());
        assert_eq!(names(&t), ["a", "  one", "  two"]);
        assert_eq!(t.selected(), Some(d.join("a/one").as_path()));
        assert!(t.is_expanded(&d.join("a")));
        // a vanished directory leaves the expanded set
        fs::remove_dir_all(d.join("a")).unwrap();
        t.cache.get_mut(&d).unwrap().mtime = Some(SystemTime::UNIX_EPOCH);
        assert!(t.poll());
        assert_eq!(names(&t), Vec::<String>::new());
        assert!(!t.is_expanded(&d.join("a")));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn unreadable_or_missing_root_shows_an_error_row() {
        let d = tmp("err");
        let mut t = Tree::new(d.join("nope"), opts());
        t.sync();
        let rows = t.rows();
        assert_eq!(rows.len(), 1);
        assert!(matches!(rows[0].kind, RowKind::Error(_)));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn navigation_selection_expand_collapse_and_activate() {
        let d = tmp("nav");
        touch(&d.join("a/x"));
        touch(&d.join("b"));
        let mut t = Tree::new(d.clone(), opts());
        t.sync();
        assert_eq!(t.navigate(Nav::Down), Some(0)); // nothing selected -> first
        assert_eq!(t.selected(), Some(d.join("a").as_path()));
        assert_eq!(t.navigate(Nav::Right), Some(0)); // expands a
        assert!(t.is_expanded(&d.join("a")));
        assert_eq!(t.navigate(Nav::Right), Some(1)); // into the first child
        assert_eq!(t.selected(), Some(d.join("a/x").as_path()));
        assert_eq!(t.navigate(Nav::Down), Some(2));
        assert_eq!(t.navigate(Nav::Down), Some(2)); // stays at the end
        assert_eq!(t.navigate(Nav::Up), Some(1));
        assert_eq!(t.navigate(Nav::Left), Some(0)); // file -> parent
        assert_eq!(t.navigate(Nav::Left), Some(0)); // collapses a
        assert!(!t.is_expanded(&d.join("a")));
        assert_eq!(t.navigate(Nav::Last), Some(1));
        assert_eq!(t.activate_selected(), Some(d.join("b"))); // file: to open
        assert_eq!(t.navigate(Nav::First), Some(0));
        assert_eq!(t.activate_selected(), None); // directory: toggled
        assert!(t.is_expanded(&d.join("a")));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn reveal_expands_ancestors_and_rejects_files_outside_the_root() {
        let d = tmp("reveal");
        touch(&d.join("a/b/c.txt"));
        let mut t = Tree::new(d.clone(), opts());
        t.sync();
        assert!(t.reveal(&d.join("a/b/c.txt")));
        assert_eq!(names(&t), ["a", "  b", "    c.txt"]);
        let rows = t.rows();
        assert_eq!(t.selected_index(&rows), Some(2));
        assert!(!t.reveal(Path::new("/definitely/elsewhere/f")));
        assert!(!t.reveal(&d));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn reveal_dir_expands_the_directory_itself() {
        let d = tmp("revealdir");
        touch(&d.join("bots/x/ROLE.md"));
        let mut t = Tree::new(d.clone(), opts());
        t.sync();
        assert!(t.reveal_dir(&d.join("bots/x")));
        assert_eq!(names(&t), ["bots", "  x", "    ROLE.md"]);
        assert!(!t.reveal_dir(Path::new("/definitely/elsewhere")));
        assert!(!t.reveal_dir(&d));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn expanded_set_is_restored_filtered_and_capped() {
        let mut t = Tree::new(PathBuf::from("/r"), opts());
        t.set_expanded(vec![PathBuf::from("/r/a"), PathBuf::from("relative/x")]);
        assert_eq!(t.expanded_paths(), vec![PathBuf::from("/r/a")]);
        t.set_expanded((0..MAX_PERSISTED_EXPANDED + 50).map(|i| PathBuf::from(format!("/r/{i}"))));
        assert_eq!(t.expanded_paths().len(), MAX_PERSISTED_EXPANDED);
    }

    #[test]
    fn root_resolution_order() {
        let ok = |p: &Path| p.starts_with("/exists");
        let (a, b, c) = (Path::new("/exists/pane"), Path::new("/exists/work"), Path::new("/exists/home"));
        let fixed = Path::new("/exists/fixed");
        assert_eq!(resolve_root(None, Some(a), Some(b), Some(c), &ok), a);
        assert_eq!(resolve_root(Some(fixed), Some(a), Some(b), Some(c), &ok), fixed);
        // fixed path that is not a directory -> auto order
        assert_eq!(resolve_root(Some(Path::new("/gone")), Some(a), None, None, &ok), a);
        assert_eq!(resolve_root(None, Some(Path::new("/gone")), Some(b), Some(c), &ok), b);
        assert_eq!(resolve_root(None, None, Some(Path::new("/gone")), Some(c), &ok), c);
        assert_eq!(resolve_root(None, None, None, None, &ok), PathBuf::from("/"));
        // relative paths are never a root
        assert_eq!(resolve_root(None, Some(Path::new("rel")), None, Some(c), &|_| true), c);
    }

    #[test]
    fn root_is_recomputed_on_show_only_for_auto() {
        let ok = |p: &Path| p.starts_with("/exists");
        let (a, b, c) = (Path::new("/exists/pane"), Path::new("/exists/work"), Path::new("/exists/home"));
        let cur = Path::new("/exists/old");
        // auto: follows the pane's directory as it is now, every time
        assert_eq!(root_on_show(cur, None, Some(a), Some(b), Some(c), &ok), a);
        assert_eq!(root_on_show(a, None, Some(Path::new("/exists/other")), Some(b), Some(c), &ok), Path::new("/exists/other"));
        // cwd unavailable (or gone): the old fallback chain
        assert_eq!(root_on_show(cur, None, None, Some(b), Some(c), &ok), b);
        assert_eq!(root_on_show(cur, None, Some(Path::new("/gone")), None, Some(c), &ok), c);
        assert_eq!(root_on_show(cur, None, None, None, None, &ok), PathBuf::from("/"));
        // a fixed path is never recomputed on show
        let fixed = Path::new("/exists/fixed");
        assert_eq!(root_on_show(fixed, Some(fixed), Some(a), Some(b), Some(c), &ok), fixed);
        assert_eq!(root_on_show(cur, Some(fixed), Some(a), Some(b), Some(c), &ok), cur);
    }

    #[test]
    fn retarget_root_keeps_only_expanded_dirs_under_the_new_root() {
        let mut t = Tree::new(PathBuf::from("/r"), opts());
        t.set_expanded(vec![PathBuf::from("/r/a"), PathBuf::from("/r/a/b"), PathBuf::from("/r/c")]);
        // same root: nothing changes
        assert!(!t.retarget_root(PathBuf::from("/r")));
        assert_eq!(t.expanded_paths().len(), 3);
        // into a subdirectory: what is below stays, the rest goes
        assert!(t.retarget_root(PathBuf::from("/r/a")));
        assert_eq!(t.root(), Path::new("/r/a"));
        assert_eq!(t.expanded_paths(), vec![PathBuf::from("/r/a"), PathBuf::from("/r/a/b")]);
        // a sibling-looking prefix is not "under" (component-wise)
        let mut t = Tree::new(PathBuf::from("/r"), opts());
        t.set_expanded(vec![PathBuf::from("/r/ab"), PathBuf::from("/r/a/x")]);
        assert!(t.retarget_root(PathBuf::from("/r/a")));
        assert_eq!(t.expanded_paths(), vec![PathBuf::from("/r/a/x")]);
        // elsewhere entirely: everything is dropped
        assert!(t.retarget_root(PathBuf::from("/other")));
        assert!(t.expanded_paths().is_empty());
        // plain set_root (the ⌖ button, startup) keeps the set as before
        let mut t = Tree::new(PathBuf::from("/r"), opts());
        t.set_expanded(vec![PathBuf::from("/r/a")]);
        t.set_root(PathBuf::from("/other"));
        assert_eq!(t.expanded_paths().len(), 1);
    }

    #[test]
    fn display_helpers() {
        let h = Path::new("/Users/me");
        assert_eq!(tilde(Path::new("/Users/me"), Some(h)), "~");
        assert_eq!(tilde(Path::new("/Users/me/src/x"), Some(h)), "~/src/x");
        assert_eq!(tilde(Path::new("/opt/x"), Some(h)), "/opt/x");
        assert_eq!(file_glyph("main.RS"), "‹›");
        assert_eq!(file_glyph("README.md"), "≡");
        assert_eq!(file_glyph("Cargo.toml"), "⚙");
        assert_eq!(file_glyph("Makefile"), "·");
    }
}

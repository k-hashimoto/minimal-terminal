//! Detecting external changes to the file an editor pane has open.
//!
//! A `DiskRecord` is what the pane last read from / wrote to the disk (mtime,
//! size and a content hash). `check` compares it with the disk now: our own
//! saves update the record, so they never count as changes; a touched file
//! with identical content does not either. Pure file logic (no gpui), unit-tested.

use std::{
    collections::hash_map::DefaultHasher,
    hash::{Hash, Hasher},
    path::Path,
    time::SystemTime,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stamp {
    pub mtime: Option<SystemTime>,
    pub len: u64,
}

/// What the editor knows about the file on disk. `stamp == None`: it did not exist.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiskRecord {
    stamp: Option<Stamp>,
    hash: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Unchanged,
    /// Content differs from what we last read / wrote (also: the file appeared).
    Modified,
    /// The file is gone (deleted or moved away).
    Deleted,
}

/// What the pane does about a change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Nothing,
    /// Clean buffer: load the new content.
    Reload,
    /// Show the warning bar.
    Warn(Change),
}

/// Unsaved edits make a modification a conflict; a deleted file is always warned about.
pub fn decide(change: Change, dirty: bool) -> Action {
    match (change, dirty) {
        (Change::Unchanged, _) => Action::Nothing,
        (Change::Modified, false) => Action::Reload,
        (c, _) => Action::Warn(c),
    }
}

fn hash_bytes(b: &[u8]) -> u64 {
    let mut h = DefaultHasher::new();
    b.hash(&mut h);
    h.finish()
}

/// `Ok(None)` = not found; `Err` = cannot tell (permissions, ...).
fn stat(path: &Path) -> std::io::Result<Option<Stamp>> {
    match std::fs::metadata(path) {
        Ok(m) => Ok(Some(Stamp { mtime: m.modified().ok(), len: m.len() })),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

impl DiskRecord {
    /// The file does not exist (a new buffer for a missing path).
    pub fn absent() -> Self {
        Self { stamp: None, hash: None }
    }

    /// Record after reading or writing `bytes` as the whole content of `path`.
    pub fn after_io(path: &Path, bytes: &[u8]) -> Self {
        Self { stamp: stat(path).ok().flatten(), hash: Some(hash_bytes(bytes)) }
    }

    /// Record of the file as it is now.
    pub fn current(path: &Path) -> Self {
        match std::fs::read(path) {
            Ok(b) => Self::after_io(path, &b),
            Err(_) => Self::absent(),
        }
    }

    /// Compare with the disk now. Returns the change and the record describing the
    /// disk now (the caller adopts it once it has dealt with the change). When the
    /// state cannot be determined, nothing is reported.
    pub fn check(&self, path: &Path) -> (Change, DiskRecord) {
        let now = match stat(path) {
            Ok(s) => s,
            Err(_) => return (Change::Unchanged, self.clone()),
        };
        match (&self.stamp, now) {
            (None, None) => (Change::Unchanged, self.clone()),
            (Some(_), None) => (Change::Deleted, Self::absent()),
            (old, Some(n)) => {
                if old.as_ref() == Some(&n) {
                    return (Change::Unchanged, self.clone());
                }
                // mtime/size differ: only a different content counts.
                let Ok(bytes) = std::fs::read(path) else { return (Change::Unchanged, self.clone()) };
                let h = hash_bytes(&bytes);
                let rec = Self { stamp: Some(n), hash: Some(h) };
                if self.stamp.is_some() && self.hash == Some(h) {
                    (Change::Unchanged, rec)
                } else {
                    (Change::Modified, rec)
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn tmpdir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("mt-diskwatch-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn own_write_recorded_afterwards_is_not_a_change() {
        let d = tmpdir("own");
        let f = d.join("a.txt");
        std::fs::write(&f, "hello").unwrap();
        let rec = DiskRecord::current(&f);
        assert_eq!(rec.check(&f).0, Change::Unchanged);
        // we save: write, then record what we wrote
        std::fs::write(&f, "hello world").unwrap();
        let rec = DiskRecord::after_io(&f, b"hello world");
        assert_eq!(rec.check(&f).0, Change::Unchanged);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn external_edit_is_modified_and_returns_the_new_record() {
        let d = tmpdir("ext");
        let f = d.join("a.txt");
        std::fs::write(&f, "one").unwrap();
        let rec = DiskRecord::current(&f);
        std::fs::write(&f, "one two").unwrap();
        let (c, now) = rec.check(&f);
        assert_eq!(c, Change::Modified);
        assert_eq!(now.check(&f).0, Change::Unchanged);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn touch_with_same_content_is_ignored() {
        let d = tmpdir("touch");
        let f = d.join("a.txt");
        std::fs::write(&f, "same").unwrap();
        let rec = DiskRecord::current(&f);
        // rewrite identical bytes with a different mtime
        let later = SystemTime::now() + std::time::Duration::from_secs(5);
        std::fs::write(&f, "same").unwrap();
        std::fs::File::options().write(true).open(&f).unwrap().set_modified(later).unwrap();
        let (c, now) = rec.check(&f);
        assert_eq!(c, Change::Unchanged);
        assert_ne!(now, rec, "the record adopts the new mtime");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn deleted_moved_and_recreated() {
        let d = tmpdir("del");
        let f = d.join("a.txt");
        std::fs::write(&f, "x").unwrap();
        let rec = DiskRecord::current(&f);
        std::fs::rename(&f, d.join("b.txt")).unwrap();
        let (c, gone) = rec.check(&f);
        assert_eq!(c, Change::Deleted);
        assert_eq!(gone.check(&f).0, Change::Unchanged, "reported once");
        // saving recreates it: nothing to report afterwards
        std::fs::write(&f, "y").unwrap();
        let after = DiskRecord::after_io(&f, b"y");
        assert_eq!(after.check(&f).0, Change::Unchanged);
        // somebody else creates the file while we think it is gone
        assert_eq!(gone.check(&f).0, Change::Modified);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn missing_file_stays_unchanged_until_it_appears() {
        let d = tmpdir("missing");
        let f = d.join("new.txt");
        let rec = DiskRecord::absent();
        assert_eq!(rec.check(&f).0, Change::Unchanged);
        std::fs::write(&f, "hi").unwrap();
        assert_eq!(rec.check(&f).0, Change::Modified);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn decisions() {
        assert_eq!(decide(Change::Unchanged, true), Action::Nothing);
        assert_eq!(decide(Change::Modified, false), Action::Reload);
        assert_eq!(decide(Change::Modified, true), Action::Warn(Change::Modified));
        assert_eq!(decide(Change::Deleted, false), Action::Warn(Change::Deleted));
        assert_eq!(decide(Change::Deleted, true), Action::Warn(Change::Deleted));
    }
}

//! Size check before a file is opened in an editor (`editor.large_file_warn_bytes`).
//! Pure logic (no gpui), unit-tested. The size comes from `metadata().len()`, so
//! nothing is read before the user agreed.

use std::path::{Path, PathBuf};

const MB: f64 = 1_048_576.0;

/// Is `len` over the threshold? `threshold == 0` turns the warning off; a file exactly
/// as large as the threshold does not warn.
pub fn exceeds(len: u64, threshold: usize) -> bool {
    threshold != 0 && len > threshold as u64
}

/// Size of the regular file at `path` when it is over `threshold` (`None`: not a file /
/// missing / unreadable metadata / not over / warning off).
pub fn warn_size(path: &Path, threshold: usize) -> Option<u64> {
    if threshold == 0 {
        return None;
    }
    let m = std::fs::metadata(path).ok().filter(|m| m.is_file())?;
    exceeds(m.len(), threshold).then_some(m.len())
}

/// `25.0 MB` (one decimal, MiB).
pub fn format_mb(len: u64) -> String {
    format!("{:.1} MB", len as f64 / MB)
}

/// The dialog text.
pub fn confirm_message(len: u64) -> String {
    format!("このファイルは {} です。開きますか? Enter=開く / Esc=キャンセル", format_mb(len))
}

/// Startup / session restore never stop at a dialog: `Some(size)` = leave this file
/// closed (a terminal opens in its place).
pub fn skip_at_startup(path: &Path, threshold: usize) -> Option<u64> {
    warn_size(path, threshold)
}

/// The status-bar message listing files skipped at startup (`None` when there are none).
pub fn skipped_notice(skipped: &[PathBuf]) -> Option<String> {
    let first = skipped.first()?;
    Some(if skipped.len() == 1 {
        format!("大きいため開きませんでした: {}", first.display())
    } else {
        format!("大きいため開きませんでした: {} (他 {} 件)", first.display(), skipped.len() - 1)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn threshold_boundary_and_off() {
        assert!(!exceeds(100, 100), "equal does not warn");
        assert!(exceeds(101, 100));
        assert!(!exceeds(99, 100));
        assert!(!exceeds(u64::MAX, 0), "0 turns it off");
        assert!(exceeds(20 * 1024 * 1024 + 1, 20_971_520));
        assert!(!exceeds(20 * 1024 * 1024, 20_971_520));
    }

    #[test]
    fn warn_size_uses_file_metadata_only() {
        let d = std::env::temp_dir().join(format!("mt-large-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("f.txt");
        std::fs::write(&f, vec![b'x'; 101]).unwrap();
        assert_eq!(warn_size(&f, 100), Some(101));
        assert_eq!(warn_size(&f, 101), None);
        assert_eq!(warn_size(&f, 0), None);
        assert_eq!(warn_size(&d, 1), None, "a directory is not a large file");
        assert_eq!(warn_size(&d.join("missing"), 1), None, "a new (missing) file never warns");
        assert_eq!(skip_at_startup(&f, 100), Some(101));
        assert_eq!(skip_at_startup(&f, 0), None);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn messages() {
        assert_eq!(format_mb(26_214_400), "25.0 MB");
        assert_eq!(format_mb(21_000_000), "20.0 MB");
        assert_eq!(confirm_message(26_214_400), "このファイルは 25.0 MB です。開きますか? Enter=開く / Esc=キャンセル");
        assert_eq!(skipped_notice(&[]), None);
        let a = PathBuf::from("/x/a.log");
        assert_eq!(skipped_notice(&[a.clone()]).unwrap(), "大きいため開きませんでした: /x/a.log");
        assert_eq!(skipped_notice(&[a, PathBuf::from("/y")]).unwrap(), "大きいため開きませんでした: /x/a.log (他 1 件)");
    }
}

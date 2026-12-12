//! User documentation embedded in the binary and written to
//! `~/.config/minimal-terminal/docs/` at startup (see docs/user/).
//!
//! The files are generated artifacts: rewritten only when their content differs
//! from the embedded text. Other files in the directory are never touched.

use std::path::{Path, PathBuf};

const NOTICE: &str = "> このファイルは minimal-terminal の起動時に自動生成されます。編集しても次回起動時に上書きされます。\n\n";

/// (file name, embedded body)
const DOCS: &[(&str, &str)] = &[
    ("README.md", include_str!("../../docs/user/README.md")),
    ("config-reference.md", include_str!("../../docs/user/config-reference.md")),
    ("theme.md", include_str!("../../docs/user/theme.md")),
    ("startup.md", include_str!("../../docs/user/startup.md")),
    ("keybindings.md", include_str!("../../docs/user/keybindings.md")),
    ("editor.md", include_str!("../../docs/user/editor.md")),
    ("claude-skill.md", include_str!("../../docs/user/claude-skill.md")),
    ("builtin-skills.md", include_str!("../../docs/user/builtin-skills.md")),
    ("filetree.md", include_str!("../../docs/user/filetree.md")),
    ("bots.md", include_str!("../../docs/user/bots.md")),
    ("claude-usage.md", include_str!("../../docs/user/claude-usage.md")),
];

fn render(body: &str) -> String {
    format!("{NOTICE}{body}")
}

/// Always the default directory (independent of `--config` / `MINIMAL_TERMINAL_CONFIG`).
fn default_docs_dir() -> Option<PathBuf> {
    crate::settings::config::home().map(|h| h.join(".config/minimal-terminal/docs"))
}

/// Write the docs on a background thread; never blocks window creation.
pub fn spawn_write() {
    let Some(dir) = default_docs_dir() else { return };
    let _ = std::thread::Builder::new()
        .name("write-docs".into())
        .spawn(move || write_all(&dir));
}

/// Write every embedded doc into `dir`. Failures only produce a warning.
fn write_all(dir: &Path) {
    if let Err(e) = std::fs::create_dir_all(dir) {
        eprintln!("minimal-terminal: docs: cannot create {}: {e}; continuing", dir.display());
        return;
    }
    for (name, body) in DOCS {
        let path = dir.join(name);
        let content = render(body);
        if std::fs::read_to_string(&path).is_ok_and(|cur| cur == content) {
            continue;
        }
        if let Err(e) = std::fs::write(&path, content) {
            eprintln!("minimal-terminal: docs: cannot write {}: {e}", path.display());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmpdir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("mt-docs-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn embedded_docs_are_non_empty() {
        assert_eq!(DOCS.len(), 11);
        for (name, body) in DOCS {
            assert!(body.trim().len() > 100, "{name} is empty/too short");
            assert!(name.ends_with(".md"));
        }
    }

    #[test]
    fn written_files_start_with_visible_notice() {
        let d = tmpdir("notice");
        write_all(&d);
        for (name, body) in DOCS {
            let t = std::fs::read_to_string(d.join(name)).unwrap();
            assert!(t.starts_with("> このファイルは minimal-terminal の起動時に自動生成されます"));
            assert!(t.ends_with(body));
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn identical_content_is_not_rewritten() {
        let d = tmpdir("same");
        write_all(&d);
        let p = d.join("README.md");
        let old = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000);
        std::fs::File::options().write(true).open(&p).unwrap().set_modified(old).unwrap();
        write_all(&d);
        assert_eq!(std::fs::metadata(&p).unwrap().modified().unwrap(), old);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn differing_content_is_overwritten_and_other_files_survive() {
        let d = tmpdir("diff");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("theme.md"), "edited by user").unwrap();
        std::fs::write(d.join("my-notes.txt"), "keep me").unwrap();
        write_all(&d);
        assert_eq!(std::fs::read_to_string(d.join("theme.md")).unwrap(), render(DOCS[2].1));
        assert_eq!(std::fs::read_to_string(d.join("my-notes.txt")).unwrap(), "keep me");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn unwritable_dir_only_warns() {
        // a regular file in place of the directory => create_dir_all fails, no panic
        let d = tmpdir("blocked");
        std::fs::write(&d, "x").unwrap();
        write_all(&d.join("docs"));
        let _ = std::fs::remove_file(&d);
    }
}

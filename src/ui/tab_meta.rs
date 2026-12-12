//! One-line summary of a group row (`ui.show_tab_meta`): git branch and foreground command.
//!
//! No GUI types and no child processes: the branch is read from `.git/HEAD` and the command is picked
//! from the process list the once-a-second poller already has (`agent_icons::Probe`).

use std::path::{Path, PathBuf};

use crate::ui::agent_icons::ProcInfo;

/// What a group row shows next to its name.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TabMeta {
    pub branch: Option<String>,
    pub command: Option<String>,
}

impl TabMeta {
    /// `⎇ main · npm`, or None when there is nothing to show.
    pub fn line(&self) -> Option<String> {
        let parts: Vec<String> = self.branch.iter().map(|b| format!("⎇ {b}")).chain(self.command.clone()).collect();
        (!parts.is_empty()).then(|| parts.join(" · "))
    }
}

/// Branch name of the repository containing `dir` (a short commit id when HEAD is detached). Walks up to
/// the first `.git`; a `.git` file (worktree / submodule) is followed to its git dir.
pub fn git_branch(dir: &Path) -> Option<String> {
    let mut cur = Some(dir);
    while let Some(d) = cur {
        let dot = d.join(".git");
        if dot.is_dir() {
            return parse_head(&std::fs::read_to_string(dot.join("HEAD")).ok()?);
        }
        if dot.is_file() {
            let text = std::fs::read_to_string(&dot).ok()?;
            let gitdir = PathBuf::from(text.trim().strip_prefix("gitdir:")?.trim());
            let gitdir = if gitdir.is_absolute() { gitdir } else { d.join(gitdir) };
            return parse_head(&std::fs::read_to_string(gitdir.join("HEAD")).ok()?);
        }
        cur = d.parent();
    }
    None
}

fn parse_head(head: &str) -> Option<String> {
    let head = head.trim();
    match head.strip_prefix("ref:") {
        Some(r) => {
            let r = r.trim();
            Some(r.strip_prefix("refs/heads/").unwrap_or(r).to_string())
        }
        None => (head.len() >= 7 && head.chars().all(|c| c.is_ascii_hexdigit())).then(|| head[..7].to_string()),
    }
}

const SHELLS: &[&str] = &["sh", "bash", "zsh", "fish", "dash", "ksh", "tcsh", "csh", "nu", "xonsh", "login"];

/// Name of the foreground command: the first process of the foreground group, unless it is the shell
/// itself (an idle prompt shows nothing).
pub fn foreground_command(procs: &[ProcInfo]) -> Option<String> {
    let p = procs.first()?;
    let name = p
        .argv
        .first()
        .map(|a| a.rsplit('/').next().unwrap_or(a).trim_start_matches('-').to_string())
        .filter(|n| !n.is_empty())
        .or_else(|| p.exe.rsplit('/').next().map(str::to_string).filter(|n| !n.is_empty()))?;
    (!SHELLS.contains(&name.as_str())).then_some(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(argv0: &str) -> ProcInfo {
        ProcInfo { pid: 1, exe: format!("/usr/bin/{argv0}"), argv: vec![argv0.into()] }
    }

    #[test]
    fn head_forms() {
        assert_eq!(parse_head("ref: refs/heads/feature/x\n").as_deref(), Some("feature/x"));
        assert_eq!(parse_head("0123456789abcdef0123456789abcdef01234567\n").as_deref(), Some("0123456"));
        assert_eq!(parse_head("garbage"), None);
    }

    #[test]
    fn branch_is_found_from_a_subdirectory_and_through_a_gitdir_file() {
        let root = std::env::temp_dir().join(format!("mt-tabmeta-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("repo/.git")).unwrap();
        std::fs::create_dir_all(root.join("repo/src/deep")).unwrap();
        std::fs::write(root.join("repo/.git/HEAD"), "ref: refs/heads/main\n").unwrap();
        assert_eq!(git_branch(&root.join("repo/src/deep")).as_deref(), Some("main"));
        // A worktree: `.git` is a file pointing at the real git dir.
        std::fs::create_dir_all(root.join("wt")).unwrap();
        std::fs::create_dir_all(root.join("gd")).unwrap();
        std::fs::write(root.join("gd/HEAD"), "ref: refs/heads/topic\n").unwrap();
        std::fs::write(root.join("wt/.git"), format!("gitdir: {}\n", root.join("gd").display())).unwrap();
        assert_eq!(git_branch(&root.join("wt")).as_deref(), Some("topic"));
        assert_eq!(git_branch(&root.join("nothing-here-xyz")), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn command_hides_the_shell() {
        assert_eq!(foreground_command(&[p("-zsh")]), None);
        assert_eq!(foreground_command(&[p("npm"), p("node")]).as_deref(), Some("npm"));
        assert_eq!(foreground_command(&[]), None);
    }

    #[test]
    fn line_joins_the_parts() {
        let m = TabMeta { branch: Some("main".into()), command: Some("npm".into()) };
        assert_eq!(m.line().as_deref(), Some("⎇ main · npm"));
        assert_eq!(TabMeta::default().line(), None);
    }
}

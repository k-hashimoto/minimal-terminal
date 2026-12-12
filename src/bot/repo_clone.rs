//! `git clone` of one repository into a new bot's workdir (#161), shared by the GUI new-bot dialog and
//! `bot create --repo`. The app runs git itself because the bot sandbox refuses writes to `.git/config` and
//! `.git/hooks/*`. Authentication is whatever the environment already has (ssh-agent, credential helper);
//! nothing is stored and git never prompts on a terminal (`GIT_TERMINAL_PROMPT=0`).

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::Duration;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CloneOpts {
    pub url: String,
    /// `None`: the repository's default branch.
    pub branch: Option<String>,
    /// `--depth 1`.
    pub shallow: bool,
    pub dest: PathBuf,
}

#[derive(Debug, PartialEq, Eq)]
pub enum CloneError {
    /// The user cancelled; the partial destination was removed.
    Cancelled,
    /// Rejected before git ran, or git failed (its message as is).
    Failed(String),
}

impl std::fmt::Display for CloneError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CloneError::Cancelled => write!(f, "cancelled"),
            CloneError::Failed(e) => write!(f, "{e}"),
        }
    }
}

/// The repository name of a clone URL: the last path segment without `.git`
/// (`https://h/o/r.git`, `git@h:o/r`, `/path/r/`). `None` when there is none.
pub fn repo_name(url: &str) -> Option<String> {
    let u = url.trim().trim_end_matches('/');
    let last = u.rsplit(['/', ':']).next()?;
    let name = last.strip_suffix(".git").unwrap_or(last);
    (!name.is_empty() && name != "." && name != "..").then(|| name.to_string())
}

/// The default clone destination: `<workdir>/<repo name>`.
pub fn default_dest(workdir: &Path, url: &str) -> Option<PathBuf> {
    repo_name(url).map(|n| workdir.join(n))
}

/// Whether `dir` is missing or an empty directory (a workdir that may receive a clone).
pub fn is_empty_or_missing(dir: &Path) -> bool {
    match std::fs::read_dir(dir) {
        Ok(mut it) => it.next().is_none(),
        Err(_) => !dir.exists(),
    }
}

/// An existing destination that is not an empty directory is refused (never overwritten).
pub fn check_dest(dest: &Path) -> Result<(), String> {
    if dest.as_os_str().is_empty() {
        return Err("clone destination is empty".into());
    }
    if dest.exists() && !(dest.is_dir() && is_empty_or_missing(dest)) {
        return Err(format!("{} already exists and is not empty; choose another clone destination", dest.display()));
    }
    Ok(())
}

fn check_opts(o: &CloneOpts) -> Result<(), String> {
    let url = o.url.trim();
    if url.is_empty() {
        return Err("repository URL is empty".into());
    }
    if url.starts_with('-') || url.starts_with("ext::") {
        return Err(format!("not a repository URL: {url}"));
    }
    if let Some(b) = &o.branch {
        if b.starts_with('-') || b.trim().is_empty() {
            return Err(format!("not a branch name: {b}"));
        }
    }
    check_dest(&o.dest)
}

/// Remove what a clone left at `dest`: the directory itself when it did not exist before, else only its contents.
fn cleanup(dest: &Path, existed: bool) {
    if !existed {
        let _ = std::fs::remove_dir_all(dest);
    } else if let Ok(rd) = std::fs::read_dir(dest) {
        for e in rd.flatten() {
            let p = e.path();
            let _ = if p.is_dir() { std::fs::remove_dir_all(&p) } else { std::fs::remove_file(&p) };
        }
    }
}

/// Run `git clone`. `cancel` is polled; setting it kills git and removes the partial destination
/// (`Err(Cancelled)`). `progress` gets git's progress lines (`Receiving objects: 40% ...`).
/// A failed clone also leaves nothing at `dest`; the error is git's own message.
pub fn run(o: &CloneOpts, cancel: &AtomicBool, mut progress: impl FnMut(&str)) -> Result<(), CloneError> {
    check_opts(o).map_err(CloneError::Failed)?;
    let existed = o.dest.exists();
    let mut cmd = Command::new("git");
    cmd.arg("clone").arg("--progress");
    if o.shallow {
        cmd.args(["--depth", "1"]);
    }
    if let Some(b) = &o.branch {
        cmd.args(["--branch", b.trim()]);
    }
    cmd.arg("--").arg(o.url.trim()).arg(&o.dest);
    cmd.env("GIT_TERMINAL_PROMPT", "0").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| CloneError::Failed(format!("cannot run git: {e}")))?;
    let mut stderr = child.stderr.take();
    let (tx, rx) = mpsc::channel::<String>();
    let reader = std::thread::spawn(move || {
        let mut line = Vec::new();
        let mut buf = [0u8; 4096];
        let Some(s) = stderr.as_mut() else { return };
        loop {
            match s.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    for &b in &buf[..n] {
                        // git redraws progress with `\r`.
                        if b == b'\n' || b == b'\r' {
                            if !line.is_empty() {
                                let _ = tx.send(String::from_utf8_lossy(&line).into_owned());
                                line.clear();
                            }
                        } else {
                            line.push(b);
                        }
                    }
                }
            }
        }
        if !line.is_empty() {
            let _ = tx.send(String::from_utf8_lossy(&line).into_owned());
        }
    });
    let mut errors: Vec<String> = Vec::new();
    let mut take = |line: String, progress: &mut dyn FnMut(&str)| {
        let progress_line = line.contains('%') || line.starts_with("Cloning into");
        if !progress_line {
            errors.push(line.clone());
        }
        progress(&line);
    };
    let status = loop {
        if cancel.load(Ordering::SeqCst) {
            let _ = child.kill();
            let _ = child.wait();
            let _ = reader.join();
            cleanup(&o.dest, existed);
            return Err(CloneError::Cancelled);
        }
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(l) => take(l, &mut progress),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                // git closed stderr: it is exiting.
                break child.wait().map_err(|e| CloneError::Failed(e.to_string()))?;
            }
        }
    };
    let _ = reader.join();
    while let Ok(l) = rx.try_recv() {
        take(l, &mut progress);
    }
    if cancel.load(Ordering::SeqCst) {
        cleanup(&o.dest, existed);
        return Err(CloneError::Cancelled);
    }
    if status.success() {
        Ok(())
    } else {
        cleanup(&o.dest, existed);
        let msg = if errors.is_empty() { format!("git clone failed ({status})") } else { errors.join("\n") };
        Err(CloneError::Failed(msg))
    }
}

/// Clone, then record `repo: <url>` in the bot's bot.yaml (only after a successful clone).
/// The bot already exists and stays whatever happens here.
pub fn clone_into_bot(home: &Path, o: &CloneOpts, cancel: &AtomicBool, progress: impl FnMut(&str)) -> Result<(), CloneError> {
    run(o, cancel, progress)?;
    crate::bot::unit_ops::set_repo(home, o.url.trim()).map_err(CloneError::Failed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git(dir: &Path, args: &[&str]) {
        let st = Command::new("git")
            .current_dir(dir)
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false"])
            .args(args)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap();
        assert!(st.success(), "git {args:?}");
    }

    /// A local repository with one commit on branch `main` and one on `dev`.
    fn source(tmp: &Path) -> PathBuf {
        let s = tmp.join("src-repo");
        std::fs::create_dir_all(&s).unwrap();
        git(&s, &["init", "-q", "-b", "main"]);
        std::fs::write(s.join("a.txt"), "a").unwrap();
        git(&s, &["add", "."]);
        git(&s, &["commit", "-q", "-m", "one"]);
        git(&s, &["branch", "dev"]);
        s
    }

    fn tmpdir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("mt-repo-clone-{name}-{}", crate::bot::bot::random_suffix()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn repo_names_come_from_the_last_segment() {
        assert_eq!(repo_name("https://github.com/o/r.git").as_deref(), Some("r"));
        assert_eq!(repo_name("git@github.com:o/r").as_deref(), Some("r"));
        assert_eq!(repo_name("git@github.com:r.git").as_deref(), Some("r"));
        assert_eq!(repo_name("/p/q/r/").as_deref(), Some("r"));
        assert_eq!(repo_name("  "), None);
        assert_eq!(repo_name(".."), None);
        assert_eq!(default_dest(Path::new("/w"), "https://h/o/r.git"), Some(PathBuf::from("/w/r")));
    }

    #[test]
    fn a_non_empty_destination_is_refused_and_left_alone() {
        let t = tmpdir("nonempty");
        let src = source(&t);
        let dest = t.join("dest");
        std::fs::create_dir_all(&dest).unwrap();
        std::fs::write(dest.join("keep.txt"), "mine").unwrap();
        let o = CloneOpts { url: src.to_string_lossy().into(), dest: dest.clone(), ..Default::default() };
        let e = run(&o, &AtomicBool::new(false), |_| {}).unwrap_err();
        assert!(matches!(&e, CloneError::Failed(m) if m.contains("not empty")), "{e:?}");
        assert_eq!(std::fs::read_to_string(dest.join("keep.txt")).unwrap(), "mine");
        // An empty existing directory is fine.
        assert!(check_dest(&t.join("nothing")).is_ok());
        let empty = t.join("empty");
        std::fs::create_dir_all(&empty).unwrap();
        assert!(check_dest(&empty).is_ok());
        let _ = std::fs::remove_dir_all(&t);
    }

    #[test]
    fn clones_a_local_repository_with_branch_and_depth() {
        let t = tmpdir("ok");
        let src = source(&t);
        let dest = t.join("w/r");
        let o = CloneOpts { url: format!("file://{}", src.display()), branch: Some("dev".into()), shallow: true, dest: dest.clone() };
        let mut lines = 0;
        run(&o, &AtomicBool::new(false), |_| lines += 1).unwrap();
        assert!(dest.join("a.txt").is_file() && dest.join(".git").exists());
        assert!(lines > 0);
        let _ = std::fs::remove_dir_all(&t);
    }

    #[test]
    fn a_failed_clone_reports_gits_message_and_leaves_nothing() {
        let t = tmpdir("fail");
        let dest = t.join("d");
        let o = CloneOpts { url: t.join("no-such-repo").to_string_lossy().into(), dest: dest.clone(), ..Default::default() };
        let e = run(&o, &AtomicBool::new(false), |_| {}).unwrap_err();
        assert!(matches!(&e, CloneError::Failed(m) if !m.is_empty()), "{e:?}");
        assert!(!dest.exists());
        // An existing empty destination stays (as an empty directory).
        std::fs::create_dir_all(&dest).unwrap();
        run(&o, &AtomicBool::new(false), |_| {}).unwrap_err();
        assert!(dest.is_dir() && is_empty_or_missing(&dest));
        let _ = std::fs::remove_dir_all(&t);
    }

    #[test]
    fn cancelling_removes_the_partial_destination() {
        let t = tmpdir("cancel");
        let src = source(&t);
        let dest = t.join("d");
        let o = CloneOpts { url: format!("file://{}", src.display()), dest: dest.clone(), ..Default::default() };
        // Cancelled before git is polled: whatever it started is removed.
        let e = run(&o, &AtomicBool::new(true), |_| {}).unwrap_err();
        assert_eq!(e, CloneError::Cancelled);
        assert!(!dest.exists());
        let _ = std::fs::remove_dir_all(&t);
    }

    #[test]
    fn odd_urls_and_branches_are_rejected_before_git_runs() {
        let t = tmpdir("odd");
        let mk = |url: &str, branch: Option<&str>| CloneOpts { url: url.into(), branch: branch.map(Into::into), dest: t.join("d"), ..Default::default() };
        for o in [mk("", None), mk("--upload-pack=x", None), mk("ext::sh -c x", None), mk("https://h/o/r", Some("--x"))] {
            assert!(matches!(run(&o, &AtomicBool::new(false), |_| {}), Err(CloneError::Failed(_))), "{o:?}");
        }
        assert!(!t.join("d").exists());
        let _ = std::fs::remove_dir_all(&t);
    }

    /// The bots dir of a fresh unit root.
    fn bots_root(t: &Path) -> PathBuf {
        let r = t.join("unit/bots");
        std::fs::create_dir_all(&r).unwrap();
        r
    }

    #[test]
    fn without_a_clone_the_bot_is_made_as_before_and_has_no_repo() {
        let t = tmpdir("plain");
        let root = bots_root(&t);
        let base = t.join("workdirs");
        let home = crate::bot::bot::create_standalone(&root, "plain", None, &base, &crate::bot::bot::NewOpts::default()).unwrap().0;
        let yaml = std::fs::read_to_string(home.join("bot.yaml")).unwrap();
        assert!(!yaml.contains("\nrepo:"), "{yaml}");
        let wd = std::fs::read_dir(&base).unwrap().next().unwrap().unwrap().path();
        assert!(wd.is_dir() && is_empty_or_missing(&wd));
        let _ = std::fs::remove_dir_all(&t);
    }

    #[test]
    fn a_successful_clone_records_repo_and_passes_doctor_and_copy_does_not_carry_it() {
        let t = tmpdir("record");
        let src = source(&t);
        let root = bots_root(&t);
        let (home, wd) = crate::bot::bot::create_standalone(&root, "withrepo", None, &t.join("workdirs"), &crate::bot::bot::NewOpts::default()).unwrap();
        let url = format!("file://{}", src.display());
        let o = CloneOpts { url: url.clone(), shallow: true, dest: default_dest(&wd, &url).unwrap(), ..Default::default() };
        clone_into_bot(&home, &o, &AtomicBool::new(false), |_| {}).unwrap();
        assert!(wd.join("src-repo/a.txt").is_file());
        let yaml = std::fs::read_to_string(home.join("bot.yaml")).unwrap();
        assert!(yaml.contains(&format!("repo: {url}")), "{yaml}");
        let r = crate::bot::unit::check(root.parent().unwrap(), Some(Path::new("/Users/me")));
        assert!(!r.has_errors(), "{:?}", r.diags.iter().map(|d| d.to_string()).collect::<Vec<_>>());
        // (an existing workdir is given so the real workdirs root is never touched)
        let cw = t.join("copy-workdir");
        std::fs::create_dir_all(&cw).unwrap();
        let copied = crate::bot::bot::copy_bot(&root, "withrepo", "copy1", &crate::bot::bot::CopyOpts { workdir: Some(cw), ..Default::default() }).unwrap();
        assert!(!std::fs::read_to_string(copied.home.join("bot.yaml")).unwrap().contains("\nrepo:"));
        let _ = std::fs::remove_dir_all(&t);
    }

    #[test]
    fn a_failed_clone_leaves_the_bot_without_repo_and_a_retry_can_succeed() {
        let t = tmpdir("stays");
        let src = source(&t);
        let root = bots_root(&t);
        let (home, wd) = crate::bot::bot::create_standalone(&root, "stays", None, &t.join("workdirs"), &crate::bot::bot::NewOpts::default()).unwrap();
        let bad = CloneOpts { url: t.join("missing").to_string_lossy().into(), dest: wd.join("missing"), ..Default::default() };
        assert!(clone_into_bot(&home, &bad, &AtomicBool::new(false), |_| {}).is_err());
        assert!(home.join("bot.yaml").is_file() && wd.is_dir());
        assert!(!std::fs::read_to_string(home.join("bot.yaml")).unwrap().contains("\nrepo:"));
        assert!(!wd.join("missing").exists());
        let good = CloneOpts { url: format!("file://{}", src.display()), dest: wd.join("src-repo"), ..Default::default() };
        clone_into_bot(&home, &good, &AtomicBool::new(false), |_| {}).unwrap();
        assert!(std::fs::read_to_string(home.join("bot.yaml")).unwrap().contains("repo: file://"));
        let _ = std::fs::remove_dir_all(&t);
    }
}

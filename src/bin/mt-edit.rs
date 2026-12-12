//! `mt-edit [+LINE] <path>...` / `mt-edit --wait <path>`: open files in the
//! built-in editor of the minimal-terminal pane this shell runs in.
//!
//! Talks to the app over the Unix socket named by `MINIMAL_TERMINAL_IPC`
//! (protocol: `src/pane/ipc_proto.rs`). Exit codes: 0 ok, 1 cannot reach the app /
//! request rejected, 2 usage error, 3 connection lost while waiting.

#[path = "../pane/ipc_proto.rs"]
#[allow(dead_code)]
mod ipc_proto;

use std::{path::PathBuf, process::ExitCode};

use ipc_proto::{resolve_path, send_request, ClientError, FileSpec, Request, ENV_IPC, ENV_PANE, MAX_FILES};

const USAGE: &str = "usage: mt-edit [--wait] [--here | --split DIR] [+LINE] <path> [[+LINE] <path>...]\n\
\n\
  Opens files in the built-in editor of minimal-terminal (next to this pane).\n\
  +LINE      put the cursor on that line of the following path\n\
  -w, --wait do not exit until the editor pane is closed (for $EDITOR / git commit)\n\
  --split DIR open in a new editor split to the right|down|left|up of this pane (once; beats\n\
             editor.open_split and never reuses an open editor; same file open = just focus)\n\
  --here     open in this pane itself (no new pane). The shell keeps running behind the editor and\n\
             comes back when the editor is closed; not combinable with --split. Same file open = just focus\n\
  -h, --help show this help\n";

#[derive(Debug, PartialEq, Eq)]
enum Cmd {
    Help,
    Version,
    Open { wait: bool, here: bool, split: Option<String>, files: Vec<(String, Option<u32>)> },
}

fn parse_args<I: IntoIterator<Item = String>>(args: I) -> Result<Cmd, String> {
    let mut wait = false;
    let mut split: Option<String> = None;
    let mut want_split = false;
    let mut here = false;
    let mut files: Vec<(String, Option<u32>)> = Vec::new();
    let mut line: Option<u32> = None;
    let mut rest_are_paths = false;
    for a in args {
        if want_split {
            if !ipc_proto::SPLIT_DIRS.contains(&a.as_str()) {
                return Err(format!("invalid --split `{a}` (right|down|left|up)"));
            }
            split = Some(a);
            want_split = false;
            continue;
        }
        if !rest_are_paths {
            match a.as_str() {
                "--split" => {
                    want_split = true;
                    continue;
                }
                s if s.starts_with("--split=") => {
                    let d = &s["--split=".len()..];
                    if !ipc_proto::SPLIT_DIRS.contains(&d) {
                        return Err(format!("invalid --split `{d}` (right|down|left|up)"));
                    }
                    split = Some(d.to_string());
                    continue;
                }
                "--" => {
                    rest_are_paths = true;
                    continue;
                }
                "-h" | "--help" => return Ok(Cmd::Help),
                "-V" | "--version" => return Ok(Cmd::Version),
                "--here" => {
                    here = true;
                    continue;
                }
                "-w" | "--wait" => {
                    wait = true;
                    continue;
                }
                s if s.starts_with('+') && s.len() > 1 && s[1..].bytes().all(|b| b.is_ascii_digit()) => {
                    let n: u32 = s[1..].parse().map_err(|_| format!("invalid line number `{s}`"))?;
                    if n == 0 || n > ipc_proto::MAX_LINE {
                        return Err(format!("invalid line number `{s}` (1..={})", ipc_proto::MAX_LINE));
                    }
                    line = Some(n);
                    continue;
                }
                s if s.starts_with('-') && s.len() > 1 => return Err(format!("unknown option `{s}`")),
                _ => {}
            }
        }
        if a.is_empty() {
            return Err("empty path".into());
        }
        files.push((a, line.take()));
    }
    if want_split {
        return Err("`--split` needs right|down|left|up".into());
    }
    if here && split.is_some() {
        return Err("`--here` and `--split` cannot be combined".into());
    }
    if line.is_some() {
        return Err("`+LINE` must be followed by a path".into());
    }
    if files.is_empty() {
        return Err("no file given".into());
    }
    if files.len() > MAX_FILES {
        return Err(format!("too many files (max {MAX_FILES})"));
    }
    Ok(Cmd::Open { wait, here, split, files })
}

fn build_request(files: &[(String, Option<u32>)], cwd: &std::path::Path, pane: Option<u64>, wait: bool, here: bool, split: Option<String>) -> Request {
    let specs = files
        .iter()
        .map(|(p, l)| FileSpec { path: resolve_path(cwd, p).to_string_lossy().into_owned(), line: *l })
        .collect();
    let mut r = Request::open(specs, pane, wait);
    r.split = split;
    r.here = here;
    r
}

fn main() -> ExitCode {
    let (wait, here, split, files) = match parse_args(std::env::args().skip(1)) {
        Ok(Cmd::Help) => {
            print!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        Ok(Cmd::Version) => {
            println!("mt-edit {}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        Ok(Cmd::Open { wait, here, split, files }) => (wait, here, split, files),
        Err(e) => {
            eprintln!("mt-edit: {e}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let Some(sock) = std::env::var_os(ENV_IPC).filter(|s| !s.is_empty()).map(PathBuf::from) else {
        eprintln!("mt-edit: {ENV_IPC} is not set. Run mt-edit inside a minimal-terminal pane (the app sets it for its shells).");
        return ExitCode::from(1);
    };
    let cwd = match std::env::current_dir() {
        Ok(d) => d,
        Err(e) => {
            eprintln!("mt-edit: cannot determine the current directory: {e}");
            return ExitCode::from(1);
        }
    };
    let pane = std::env::var(ENV_PANE).ok().and_then(|s| s.trim().parse::<u64>().ok());
    let req = build_request(&files, &cwd, pane, wait, here, split);
    match send_request(&sock, &req) {
        Ok(()) => ExitCode::SUCCESS,
        Err(ClientError::Connect(e)) => {
            eprintln!("mt-edit: {e}\nmt-edit: is minimal-terminal still running? (this shell may be from a previous instance)");
            ExitCode::from(1)
        }
        Err(ClientError::Rejected(e)) => {
            eprintln!("mt-edit: {e}");
            ExitCode::from(1)
        }
        Err(ClientError::Lost(e)) => {
            eprintln!("mt-edit: {e}");
            ExitCode::from(3)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(a: &[&str]) -> Result<Cmd, String> {
        parse_args(a.iter().map(|s| s.to_string()))
    }
    fn open(wait: bool, f: &[(&str, Option<u32>)]) -> Result<Cmd, String> {
        Ok(Cmd::Open { wait, here: false, split: None, files: f.iter().map(|(a, b)| (a.to_string(), *b)).collect() })
    }

    #[test]
    fn plain_and_line_and_wait() {
        assert_eq!(p(&["a.rs"]), open(false, &[("a.rs", None)]));
        assert_eq!(p(&["+12", "a.rs", "b.rs"]), open(false, &[("a.rs", Some(12)), ("b.rs", None)]));
        assert_eq!(p(&["a", "+3", "b"]), open(false, &[("a", None), ("b", Some(3))]));
        assert_eq!(p(&["--wait", "x"]), open(true, &[("x", None)]));
        assert_eq!(p(&["+7", "-w", "x"]), open(true, &[("x", Some(7))]));
        assert_eq!(p(&["x", "--wait"]), open(true, &[("x", None)]));
    }

    #[test]
    fn split_option() {
        let with = |d: &str| Ok(Cmd::Open { wait: false, here: false, split: Some(d.into()), files: vec![("a".into(), None)] });
        assert_eq!(p(&["--split", "up", "a"]), with("up"));
        assert_eq!(p(&["a", "--split=left"]), with("left"));
        assert!(p(&["--split", "a"]).is_err());
        assert!(p(&["--split=sideways", "a"]).is_err());
        assert!(p(&["a", "--split"]).is_err());
    }

    #[test]
    fn here_option() {
        let here = |wait: bool, line: Option<u32>| Ok(Cmd::Open { wait, here: true, split: None, files: vec![("a".into(), line)] });
        assert_eq!(p(&["--here", "a"]), here(false, None));
        assert_eq!(p(&["a", "--here"]), here(false, None));
        assert_eq!(p(&["--here", "--wait", "+9", "a"]), here(true, Some(9)));
        assert!(p(&["--here", "--split", "right", "a"]).is_err());
        assert!(p(&["--split=down", "--here", "a"]).is_err());
        let r = build_request(&[("a".into(), None)], std::path::Path::new("/w"), Some(3), false, true, None);
        assert!(r.here && ipc_proto::parse_request(r.to_line().as_bytes()).unwrap().here);
    }

    #[test]
    fn double_dash_and_odd_names() {
        assert_eq!(p(&["--", "-weird", "+5"]), open(false, &[("-weird", None), ("+5", None)]));
        assert_eq!(p(&["--wait", "--", "--wait"]), open(true, &[("--wait", None)]));
        assert_eq!(p(&["+x"]), open(false, &[("+x", None)]), "`+x` is not a line number: a file name");
        assert_eq!(p(&["-"]), open(false, &[("-", None)]));
        assert_eq!(p(&["日本語 の.txt"]), open(false, &[("日本語 の.txt", None)]));
    }

    #[test]
    fn help_and_errors() {
        assert_eq!(p(&["--help"]), Ok(Cmd::Help));
        assert_eq!(p(&["a", "-h"]), Ok(Cmd::Help));
        assert_eq!(p(&["--version"]), Ok(Cmd::Version));
        assert!(p(&[]).is_err());
        assert!(p(&["--wait"]).is_err());
        assert!(p(&["+3"]).is_err());
        assert!(p(&["a", "+3"]).is_err());
        assert!(p(&["+0", "a"]).is_err());
        assert!(p(&["+99999999999", "a"]).is_err());
        assert!(p(&["--bogus", "a"]).is_err());
        assert!(p(&[""]).is_err());
        let many: Vec<String> = (0..=MAX_FILES).map(|i| format!("f{i}")).collect();
        assert!(parse_args(many).is_err());
    }

    #[test]
    fn request_has_absolute_cleaned_paths() {
        let files = vec![("a/../b.txt".to_string(), Some(4)), ("/abs/c".to_string(), None)];
        let r = build_request(&files, std::path::Path::new("/w"), Some(3), true, false, Some("left".into()));
        assert_eq!(r.split.as_deref(), Some("left"));
        assert_eq!(r.files[0], FileSpec { path: "/w/b.txt".into(), line: Some(4) });
        assert_eq!(r.files[1].path, "/abs/c");
        assert_eq!((r.pane, r.wait), (Some(3), true));
        assert!(ipc_proto::parse_request(r.to_line().as_bytes()).is_ok());
    }
}

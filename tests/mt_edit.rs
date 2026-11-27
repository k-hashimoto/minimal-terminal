//! End-to-end: the real `mt-edit` binary against the app's real IPC server code
//! (`src/ipc.rs`), with a thread standing in for the GUI. Needs no window.

#[allow(dead_code)]
#[path = "../src/ipc_proto.rs"]
mod ipc_proto;
#[allow(dead_code)]
#[path = "../src/ipc.rs"]
mod ipc;

use std::{
    path::PathBuf,
    process::{Command, Output, Stdio},
    time::{Duration, Instant},
};

use ipc_proto::Reply;

const BIN: &str = env!("CARGO_BIN_EXE_mt-edit");

fn tmpdir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("mt-e2e-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn mt_edit(sock: Option<&std::path::Path>, cwd: &std::path::Path, args: &[&str]) -> Command {
    let mut c = Command::new(BIN);
    c.args(args).current_dir(cwd).env_remove("MINIMAL_TERMINAL_IPC").env_remove("MINIMAL_TERMINAL_PANE");
    if let Some(s) = sock {
        c.env("MINIMAL_TERMINAL_IPC", s).env("MINIMAL_TERMINAL_PANE", "12");
    }
    c.stdout(Stdio::piped()).stderr(Stdio::piped());
    c
}

fn stderr(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

#[test]
fn open_without_wait_sends_absolute_path_line_and_pane() {
    let d = tmpdir("open");
    let sock = d.join("ipc-1.sock");
    let rx = ipc::serve(&sock).unwrap();
    let gui = std::thread::spawn(move || {
        let inc = rx.recv_blocking().unwrap();
        inc.reply.send_blocking(Reply::ack()).unwrap();
        inc.req
    });
    let out = mt_edit(Some(&sock), &d, &["+5", "sub/../rel.txt", "other.txt"]).output().unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let req = gui.join().unwrap();
    assert_eq!(req.pane, Some(12));
    assert!(!req.wait);
    let want = std::fs::canonicalize(&d).unwrap_or(d.clone());
    let got: Vec<_> = req.files.iter().map(|f| (PathBuf::from(&f.path), f.line)).collect();
    assert!(got[0].0 == d.join("rel.txt") || got[0].0 == want.join("rel.txt"), "{got:?}");
    assert_eq!(got[0].1, Some(5));
    assert!(got[1].0.ends_with("other.txt") && got[1].1.is_none());
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn wait_blocks_until_closed_then_exits_zero() {
    let d = tmpdir("wait");
    let sock = d.join("ipc-2.sock");
    let rx = ipc::serve(&sock).unwrap();
    let (go_tx, go_rx) = std::sync::mpsc::channel::<()>();
    let gui = std::thread::spawn(move || {
        let inc = rx.recv_blocking().unwrap();
        assert!(inc.req.wait);
        inc.reply.send_blocking(Reply::ack()).unwrap();
        go_rx.recv().unwrap(); // "the user closes the editor pane"
        inc.reply.send_blocking(Reply::closed()).unwrap();
    });
    let mut child = mt_edit(Some(&sock), &d, &["--wait", "COMMIT_EDITMSG"]).spawn().unwrap();
    std::thread::sleep(Duration::from_millis(400));
    assert!(child.try_wait().unwrap().is_none(), "must still be waiting");
    go_tx.send(()).unwrap();
    let t = Instant::now();
    let st = loop {
        if let Some(s) = child.try_wait().unwrap() {
            break s;
        }
        assert!(t.elapsed() < Duration::from_secs(10), "did not exit after close");
        std::thread::sleep(Duration::from_millis(20));
    };
    assert_eq!(st.code(), Some(0));
    gui.join().unwrap();
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn wait_exits_nonzero_when_the_app_goes_away() {
    let d = tmpdir("lost");
    let sock = d.join("ipc-3.sock");
    let rx = ipc::serve(&sock).unwrap();
    let gui = std::thread::spawn(move || {
        let inc = rx.recv_blocking().unwrap();
        inc.reply.send_blocking(Reply::ack()).unwrap();
        // dropped without `closed`: the app quit
    });
    let out = mt_edit(Some(&sock), &d, &["--wait", "x.txt"]).output().unwrap();
    gui.join().unwrap();
    assert_eq!(out.status.code(), Some(3), "{}", stderr(&out));
    assert!(!stderr(&out).is_empty());
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn rejected_request_prints_the_reason_and_exits_one() {
    let d = tmpdir("rej");
    let sock = d.join("ipc-4.sock");
    let rx = ipc::serve(&sock).unwrap();
    let gui = std::thread::spawn(move || {
        let inc = rx.recv_blocking().unwrap();
        inc.reply.send_blocking(Reply::err("/x is a directory")).unwrap();
    });
    let out = mt_edit(Some(&sock), &d, &["x"]).output().unwrap();
    gui.join().unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(stderr(&out).contains("is a directory"));
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn missing_socket_or_env_exit_one_with_a_clear_message() {
    let d = tmpdir("none");
    let out = mt_edit(Some(&d.join("nope.sock")), &d, &["x"]).output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(stderr(&out).contains("cannot connect"), "{}", stderr(&out));
    let out = mt_edit(None, &d, &["x"]).output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(stderr(&out).contains("MINIMAL_TERMINAL_IPC"), "{}", stderr(&out));
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn usage_errors_exit_two_and_help_exits_zero() {
    let d = tmpdir("usage");
    assert_eq!(mt_edit(None, &d, &[]).output().unwrap().status.code(), Some(2));
    assert_eq!(mt_edit(None, &d, &["--nope", "x"]).output().unwrap().status.code(), Some(2));
    let out = mt_edit(None, &d, &["--help"]).output().unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&out.stdout).contains("usage: mt-edit"));
    std::fs::remove_dir_all(&d).unwrap();
}

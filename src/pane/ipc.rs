//! App side of `mt-edit`: a Unix domain socket server plus the environment given
//! to terminal-pane shells. GUI-free (std + smol + serde) so it can be tested
//! headlessly. The wire format is in `ipc_proto.rs`; see docs/editor-spec.md.
//!
//! Security: the socket lives in a directory that is `0700`, and the socket
//! itself is `0600`, so only the same user can connect. Each request is one JSON
//! line, size-limited and type-checked (`ipc_proto::parse_request`); paths need
//! not exist. Connections are served on short-lived threads (bounded count) and
//! never touch the GUI directly: validated requests go through a channel.

use std::{
    collections::HashMap,
    io::{BufRead, Read, Write},
    os::unix::{
        fs::{FileTypeExt, PermissionsExt},
        net::{UnixListener, UnixStream},
    },
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Mutex, OnceLock,
    },
    time::Duration,
};

use super::ipc_proto::{parse_request, Reply, Request, ENV_IPC, ENV_PANE, MAX_REQUEST_BYTES};

/// Value of `EDITOR` / `VISUAL` when `editor.set_editor_env` is on.
pub const EDITOR_COMMAND: &str = "mt-edit --wait";
/// `sun_path` is ~104 bytes on macOS; stay below it.
const MAX_SOCKET_PATH: usize = 100;
const MAX_CONNECTIONS: usize = 32;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);

/// A validated request plus the channel the GUI answers on. Dropping `reply`
/// ends the conversation (the client sees the connection close).
pub struct Incoming {
    pub req: Request,
    pub reply: smol::channel::Sender<Reply>,
}

static SOCKET: OnceLock<PathBuf> = OnceLock::new();
static RECEIVER: Mutex<Option<smol::channel::Receiver<Incoming>>> = Mutex::new(None);

/// Socket path for process `pid`: `$XDG_RUNTIME_DIR/minimal-terminal/ipc-<pid>.sock`,
/// else `~/.config/minimal-terminal/run/ipc-<pid>.sock`. `None` if there is no
/// usable base or the path would be too long for a Unix socket.
pub fn socket_path(pid: u32, xdg_runtime: Option<&Path>, home: Option<&Path>) -> Option<PathBuf> {
    let dir = match xdg_runtime.filter(|p| p.is_absolute()) {
        Some(x) => x.join("minimal-terminal"),
        None => home?.join(".config/minimal-terminal/run"),
    };
    let p = dir.join(format!("ipc-{pid}.sock"));
    (p.as_os_str().len() <= MAX_SOCKET_PATH).then_some(p)
}

/// Create `dir` (if needed) as a real directory readable only by the owner.
fn prepare_dir(dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let m = std::fs::symlink_metadata(dir)?;
    if !m.is_dir() {
        return Err(std::io::Error::other(format!("{} is not a directory", dir.display())));
    }
    // Fails when we do not own it.
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    Ok(())
}

/// Remove `ipc-*.sock` files in `dir` that nobody listens on (left by a crash).
fn remove_stale(dir: &Path) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let name = e.file_name();
        let name = name.to_string_lossy();
        let is_sock = e.file_type().is_ok_and(|t| t.is_socket());
        if is_sock && name.starts_with("ipc-") && name.ends_with(".sock") {
            if let Err(err) = UnixStream::connect(e.path()) {
                if err.kind() == std::io::ErrorKind::ConnectionRefused {
                    let _ = std::fs::remove_file(e.path());
                }
            }
        }
    }
}

/// Bind `path` (0600, parent 0700) and start accepting. Validated requests arrive
/// on the returned channel.
pub fn serve(path: &Path) -> std::io::Result<smol::channel::Receiver<Incoming>> {
    let dir = path.parent().ok_or_else(|| std::io::Error::other("socket path has no parent"))?;
    prepare_dir(dir)?;
    remove_stale(dir);
    if std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_socket()) {
        let _ = std::fs::remove_file(path);
    }
    let listener = UnixListener::bind(path)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    let (tx, rx) = smol::channel::unbounded();
    std::thread::Builder::new().name("ipc-accept".into()).spawn(move || {
        static ACTIVE: AtomicUsize = AtomicUsize::new(0);
        for conn in listener.incoming() {
            let Ok(stream) = conn else { continue };
            if ACTIVE.fetch_add(1, Ordering::SeqCst) >= MAX_CONNECTIONS {
                ACTIVE.fetch_sub(1, Ordering::SeqCst);
                let _ = (&stream).write_all(Reply::err("too many connections").to_line().as_bytes());
                continue;
            }
            let tx = tx.clone();
            let spawned = std::thread::Builder::new().name("ipc-conn".into()).spawn(move || {
                handle_connection(stream, tx);
                ACTIVE.fetch_sub(1, Ordering::SeqCst);
            });
            if spawned.is_err() {
                ACTIVE.fetch_sub(1, Ordering::SeqCst);
            }
        }
    })?;
    Ok(rx)
}

fn handle_connection(stream: UnixStream, main: smol::channel::Sender<Incoming>) {
    let _ = stream.set_read_timeout(Some(REQUEST_TIMEOUT));
    let _ = stream.set_write_timeout(Some(REQUEST_TIMEOUT));
    let mut out = &stream;
    let mut line = Vec::new();
    let read = std::io::BufReader::new(&stream)
        .take(MAX_REQUEST_BYTES as u64 + 1)
        .read_until(b'\n', &mut line);
    let req = match read {
        Ok(0) => return,
        Ok(_) => parse_request(&line),
        Err(e) => Err(format!("cannot read the request: {e}")),
    };
    let req = match req {
        Ok(r) => r,
        Err(e) => {
            let _ = out.write_all(Reply::err(e).to_line().as_bytes());
            return;
        }
    };
    let (tx, rx) = smol::channel::unbounded();
    if main.send_blocking(Incoming { req, reply: tx }).is_err() {
        let _ = out.write_all(Reply::err("the app is shutting down").to_line().as_bytes());
        return;
    }
    // The GUI side may take arbitrarily long to send `closed`.
    let _ = stream.set_write_timeout(None);
    while let Ok(msg) = rx.recv_blocking() {
        if out.write_all(msg.to_line().as_bytes()).is_err() {
            return;
        }
        if msg.event.is_some() || msg.ok == Some(false) {
            return;
        }
    }
}

/// Start the server at the default location (called once from `main`). Failure
/// only disables `mt-edit`; the terminal works as before.
pub fn start() {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let xdg = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from);
    let Some(path) = socket_path(std::process::id(), xdg.as_deref(), home.as_deref()) else {
        eprintln!("minimal-terminal: ipc: no usable socket path; `mt-edit` is disabled");
        return;
    };
    match serve(&path) {
        Ok(rx) => {
            let _ = SOCKET.set(path);
            *RECEIVER.lock().unwrap() = Some(rx);
        }
        Err(e) => eprintln!("minimal-terminal: ipc: cannot listen on {}: {e}; `mt-edit` is disabled", path.display()),
    }
}

pub fn socket() -> Option<&'static Path> {
    SOCKET.get().map(PathBuf::as_path)
}

/// The request channel (taken once by the workspace).
pub fn take_receiver() -> Option<smol::channel::Receiver<Incoming>> {
    RECEIVER.lock().unwrap().take()
}

/// Remove the socket file (on quit).
pub fn cleanup() {
    if let Some(p) = SOCKET.get() {
        let _ = std::fs::remove_file(p);
    }
}

pub struct ShellEnv<'a> {
    pub ipc: Option<&'a Path>,
    /// Id of the pane the shell runs in (`MINIMAL_TERMINAL_PANE`).
    pub pane: u64,
    /// Directory of the app executable (holds `mt-edit`); put first in `PATH`.
    pub exe_dir: Option<&'a Path>,
    /// `PATH` of this process, the base when `terminal.env` has none.
    pub process_path: Option<&'a str>,
    /// `editor.set_editor_env`.
    pub set_editor: bool,
}

/// `terminal.env` plus what `mt-edit` needs. An `EDITOR` / `VISUAL` written in
/// `terminal.env` always wins over `set_editor_env`; `MINIMAL_TERMINAL_*` are ours.
pub fn shell_env(user: &HashMap<String, String>, c: &ShellEnv) -> HashMap<String, String> {
    let mut env = user.clone();
    if let Some(s) = c.ipc {
        env.insert(ENV_IPC.into(), s.to_string_lossy().into_owned());
    }
    env.insert(ENV_PANE.into(), c.pane.to_string());
    if let Some(dir) = c.exe_dir.map(|d| d.to_string_lossy().into_owned()).filter(|d| !d.is_empty() && !d.contains(':')) {
        let base = user.get("PATH").map(String::as_str).or(c.process_path).unwrap_or("");
        // With no PATH to extend, leave it to the shell's defaults.
        if !base.is_empty() && base.split(':').next() != Some(dir.as_str()) {
            env.insert("PATH".into(), format!("{dir}:{base}"));
        }
    }
    if c.set_editor {
        env.entry("EDITOR".into()).or_insert_with(|| EDITOR_COMMAND.into());
        env.entry("VISUAL".into()).or_insert_with(|| EDITOR_COMMAND.into());
    }
    env
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::ipc_proto::{send_request, ClientError, FileSpec};

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("mt-ipc-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    fn open_req(path: &str, line: Option<u32>, wait: bool) -> Request {
        Request::open(vec![FileSpec { path: path.into(), line }], Some(5), wait)
    }

    #[test]
    fn socket_paths() {
        let h = Path::new("/Users/me");
        assert_eq!(
            socket_path(42, None, Some(h)),
            Some(PathBuf::from("/Users/me/.config/minimal-terminal/run/ipc-42.sock"))
        );
        assert_eq!(
            socket_path(42, Some(Path::new("/run/user/501")), Some(h)),
            Some(PathBuf::from("/run/user/501/minimal-terminal/ipc-42.sock"))
        );
        // relative XDG_RUNTIME_DIR is ignored; no home and no xdg => none
        assert_eq!(socket_path(1, Some(Path::new("rel")), Some(h)), socket_path(1, None, Some(h)));
        assert_eq!(socket_path(1, None, None), None);
        // too long for sun_path
        assert_eq!(socket_path(1, None, Some(Path::new(&format!("/{}", "x".repeat(120))))), None);
        // different pids never collide
        assert_ne!(socket_path(1, None, Some(h)), socket_path(2, None, Some(h)));
    }

    #[test]
    fn env_basics() {
        let user: HashMap<String, String> = [("FOO".to_string(), "bar".to_string())].into();
        let e = shell_env(
            &user,
            &ShellEnv {
                ipc: Some(Path::new("/s/ipc-1.sock")),
                pane: 9,
                exe_dir: Some(Path::new("/App/Contents/MacOS")),
                process_path: Some("/usr/bin:/bin"),
                set_editor: false,
            },
        );
        assert_eq!(e["FOO"], "bar");
        assert_eq!(e[ENV_IPC], "/s/ipc-1.sock");
        assert_eq!(e[ENV_PANE], "9");
        assert_eq!(e["PATH"], "/App/Contents/MacOS:/usr/bin:/bin");
        assert!(!e.contains_key("EDITOR") && !e.contains_key("VISUAL"));
    }

    #[test]
    fn env_editor_and_path_rules() {
        let c = |set_editor| ShellEnv { ipc: None, pane: 1, exe_dir: Some(Path::new("/x")), process_path: Some("/bin"), set_editor };
        let e = shell_env(&HashMap::new(), &c(true));
        assert_eq!((e["EDITOR"].as_str(), e["VISUAL"].as_str()), (EDITOR_COMMAND, EDITOR_COMMAND));
        assert!(!e.contains_key(ENV_IPC));
        // explicit terminal.env EDITOR/VISUAL win, the other is still filled in
        let user: HashMap<String, String> = [("EDITOR".to_string(), "vim".to_string())].into();
        let e = shell_env(&user, &c(true));
        assert_eq!((e["EDITOR"].as_str(), e["VISUAL"].as_str()), ("vim", EDITOR_COMMAND));
        // explicit values are kept even when set_editor_env is off
        assert_eq!(shell_env(&user, &c(false))["EDITOR"], "vim");
        // a PATH in terminal.env is the base; no duplicate prefix
        let user: HashMap<String, String> = [("PATH".to_string(), "/x:/opt".to_string())].into();
        assert_eq!(shell_env(&user, &c(false))["PATH"], "/x:/opt");
        let user: HashMap<String, String> = [("PATH".to_string(), "/opt".to_string())].into();
        assert_eq!(shell_env(&user, &c(false))["PATH"], "/x:/opt");
        // no PATH anywhere / a dir containing ':' => PATH untouched
        let none = ShellEnv { ipc: None, pane: 1, exe_dir: Some(Path::new("/x")), process_path: None, set_editor: false };
        assert!(!shell_env(&HashMap::new(), &none).contains_key("PATH"));
        let colon = ShellEnv { ipc: None, pane: 1, exe_dir: Some(Path::new("/a:b")), process_path: Some("/bin"), set_editor: false };
        assert!(!shell_env(&HashMap::new(), &colon).contains_key("PATH"));
        // our own variables override terminal.env
        let user: HashMap<String, String> = [(ENV_PANE.to_string(), "evil".to_string())].into();
        assert_eq!(shell_env(&user, &c(false))[ENV_PANE], "1");
    }

    #[test]
    fn server_permissions_and_roundtrip() {
        let dir = tmp("rt");
        let sock = dir.join("run/ipc-1.sock");
        let rx = serve(&sock).unwrap();
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(sock.parent().unwrap()), 0o700);
        assert_eq!(mode(&sock), 0o600);

        // GUI stand-in: ack every request; `wait` ones get `closed` afterwards.
        let gui = std::thread::spawn(move || {
            let mut seen = Vec::new();
            while let Ok(inc) = rx.recv_blocking() {
                seen.push(inc.req.clone());
                inc.reply.send_blocking(Reply::ack()).unwrap();
                if inc.req.wait {
                    std::thread::sleep(Duration::from_millis(100));
                    inc.reply.send_blocking(Reply::closed()).unwrap();
                }
                if seen.len() == 2 {
                    break;
                }
            }
            seen
        });
        send_request(&sock, &open_req("/tmp/a.txt", Some(7), false)).unwrap();
        let t = std::time::Instant::now();
        send_request(&sock, &open_req("/tmp/b.txt", None, true)).unwrap();
        assert!(t.elapsed() >= Duration::from_millis(100), "wait returns only after `closed`");
        let seen = gui.join().unwrap();
        assert_eq!(seen[0].files[0].line, Some(7));
        assert_eq!(seen[0].pane, Some(5));
        assert!(seen[1].wait);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn invalid_and_oversized_requests_are_rejected() {
        let dir = tmp("bad");
        let sock = dir.join("ipc-2.sock");
        let rx = serve(&sock).unwrap();
        let ask = |bytes: &[u8]| {
            let mut s = UnixStream::connect(&sock).unwrap();
            s.write_all(bytes).unwrap();
            let mut line = String::new();
            std::io::BufReader::new(s).read_line(&mut line).unwrap();
            line
        };
        assert!(ask(b"garbage\n").contains("\"ok\":false"));
        assert!(ask(b"{\"v\":1,\"op\":\"open\",\"files\":[{\"path\":\"rel\"}]}\n").contains("absolute"));
        let big = format!("{{\"v\":1,\"op\":\"open\",\"files\":[{{\"path\":\"/{}\"}}]}}\n", "a".repeat(MAX_REQUEST_BYTES));
        assert!(ask(big.as_bytes()).contains("\"ok\":false"));
        assert!(rx.try_recv().is_err(), "nothing invalid reaches the GUI");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn gui_gone_and_errors_map_to_client_errors() {
        let dir = tmp("err");
        let sock = dir.join("ipc-3.sock");
        let rx = serve(&sock).unwrap();
        let gui = std::thread::spawn(move || {
            // 1st: reject, 2nd: ack then vanish (drop the sender without `closed`)
            let a = rx.recv_blocking().unwrap();
            a.reply.send_blocking(Reply::err("is a directory")).unwrap();
            let b = rx.recv_blocking().unwrap();
            b.reply.send_blocking(Reply::ack()).unwrap();
        });
        assert_eq!(
            send_request(&sock, &open_req("/tmp", None, false)),
            Err(ClientError::Rejected("is a directory".into()))
        );
        assert!(matches!(send_request(&sock, &open_req("/tmp/x", None, true)), Err(ClientError::Lost(_))));
        gui.join().unwrap();
        // no server at all
        assert!(matches!(send_request(&dir.join("missing.sock"), &open_req("/x", None, false)), Err(ClientError::Connect(_))));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn stale_sockets_are_cleaned_up() {
        let dir = tmp("stale");
        let a = dir.join("ipc-10.sock");
        let rx = serve(&a).unwrap();
        drop(rx);
        // Simulate a crash: the listener thread is still alive in this process, so
        // fake a dead socket with a bound-then-dropped listener.
        let dead = dir.join("ipc-11.sock");
        drop(UnixListener::bind(&dead).unwrap());
        assert!(dead.exists());
        let _rx2 = serve(&dir.join("ipc-12.sock")).unwrap();
        assert!(!dead.exists(), "dead socket removed");
        assert!(a.exists(), "live socket kept");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

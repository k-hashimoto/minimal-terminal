//! `minimal-terminal bot create|run|list`: command line of the experimental bot feature
//! (docs/bot-spec.md). Panes are opened through the running app's IPC socket (as `mt-edit`).

use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

use crate::bot;
use crate::ipc_proto::{send_request, FileSpec, Request, ENV_IPC, ENV_PANE};

const USAGE: &str = "\
usage: minimal-terminal bot <command>

commands:
  create [NAME] [--workdir DIR]   make a bot (asks for what is not given), then open its SOUL.md in an editor pane
  run <name> [--continue | --resume ID]
                                  open a pane in the bot's workdir and start `claude` with the bot's context
                                  (--resume ID: pick up one of the sessions shown by `sessions`)
  sessions <name>                 the bot's past Claude sessions (id, age, summary), newest first
  delete <name> [--yes]           move the bot home to the Trash (asks first); the workdir is never touched
  context --home DIR              print SOUL.md and MEMORY.md of a bot home (used by the SessionStart hook of `run`)
  list                            bots with their workdir and the first line of SOUL.md

`create` / `run` open panes, so run them inside a minimal-terminal pane. Bots live in
~/.minimal-terminal/bots/<name>/ (override the root with $MINIMAL_TERMINAL_BOTS_DIR).
";

pub fn run(args: &[String]) -> i32 {
    let Some(root) = bot::default_root() else {
        eprintln!("minimal-terminal bot: $HOME is not set");
        return 2;
    };
    let rest = &args[args.len().min(1)..];
    let result = match args.first().map(String::as_str) {
        Some("create") => create_cmd(&root, rest),
        Some("run") => run_cmd(&root, rest),
        Some("list") => list_cmd(&root),
        Some("sessions") => sessions_cmd(&root, rest),
        Some("delete") => delete_cmd(&root, rest),
        Some("context") => return context_cmd(rest),
        Some("help" | "--help" | "-h") => {
            print!("{USAGE}");
            Ok(())
        }
        None => {
            eprint!("{USAGE}");
            return 2;
        }
        Some(o) => Err(format!("unknown command `{o}`\n\n{USAGE}")),
    };
    match result {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("minimal-terminal bot: {e}");
            1
        }
    }
}

fn ask(label: &str) -> Result<String, String> {
    print!("{label}: ");
    let _ = std::io::stdout().flush();
    let mut s = String::new();
    match std::io::stdin().lock().read_line(&mut s) {
        Ok(0) => Err("no input".into()),
        Ok(_) => Ok(s.trim().to_string()),
        Err(e) => Err(e.to_string()),
    }
}

/// The running app's socket and the pane this command runs in.
fn app() -> Result<(PathBuf, Option<u64>), String> {
    let sock = std::env::var_os(ENV_IPC)
        .map(PathBuf::from)
        .ok_or("not inside a minimal-terminal pane ($MINIMAL_TERMINAL_IPC is not set)")?;
    let pane = std::env::var(ENV_PANE).ok().and_then(|p| p.parse().ok());
    Ok((sock, pane))
}

fn send(req: &Request) -> Result<(), String> {
    let (sock, _) = app()?;
    send_request(&sock, req).map_err(|e| format!("{e:?}"))
}

fn create_cmd(root: &Path, args: &[String]) -> Result<(), String> {
    let (mut name, mut workdir) = (None, None);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--workdir" => workdir = Some(it.next().ok_or("--workdir needs a value")?.clone()),
            s if s.starts_with('-') => return Err(format!("unknown option `{s}`")),
            s if name.is_none() => name = Some(s.to_string()),
            s => return Err(format!("unexpected argument `{s}`")),
        }
    }
    // Check the app is reachable before writing anything.
    let (_, pane) = app()?;
    let name = match name {
        Some(n) => n,
        None => ask("bot name")?,
    };
    bot::validate_name(&name)?;
    if root.join(&name).exists() {
        return Err(format!("bot `{name}` already exists"));
    }
    let workdir = match workdir {
        Some(w) => w,
        None => ask("workdir (~ ok)")?,
    };
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    let workdir = bot::resolve_workdir(&workdir, home.as_deref(), &cwd)?;
    let dir = bot::create(root, &name, &workdir)?;
    println!("created {}", dir.display());
    let soul = dir.join("SOUL.md");
    send(&Request::open(vec![FileSpec { path: soul.to_string_lossy().into_owned(), line: None }], pane, false))
        .map_err(|e| format!("created, but cannot open the editor: {e}\nwrite the role in {}", soul.display()))?;
    println!("write the bot's role in SOUL.md, then: minimal-terminal bot run {name}");
    Ok(())
}

fn run_cmd(root: &Path, args: &[String]) -> Result<(), String> {
    const USAGE: &str = "usage: bot run <name> [--continue | --resume ID]";
    let (mut name, mut resume_last, mut resume_id) = (None, false, None);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--continue" => resume_last = true,
            "--resume" => resume_id = Some(it.next().ok_or("--resume needs a session id")?.clone()),
            s if s.starts_with('-') => return Err(format!("unknown option `{s}`")),
            s if name.is_none() => name = Some(s.to_string()),
            s => return Err(format!("unexpected argument `{s}`")),
        }
    }
    let name = name.ok_or(USAGE)?;
    if resume_last && resume_id.is_some() {
        return Err("--continue and --resume cannot be combined".into());
    }
    if let Some(id) = &resume_id {
        if !crate::bot_sessions::valid_id(id) {
            return Err(format!("invalid session id `{id}`"));
        }
    }
    let cfg = bot::load(root, &name)?;
    let workdir = PathBuf::from(&cfg.workdir);
    if !workdir.is_dir() {
        return Err(format!("workdir does not exist: {} (edit {})", workdir.display(), root.join(&name).join("bot.yaml").display()));
    }
    let home = root.join(&name);
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let resume = match (&resume_id, resume_last) {
        (Some(id), _) => bot::Resume::Id(id),
        (None, true) => bot::Resume::Last,
        _ => bot::Resume::New,
    };
    let session = bot::pick_session_name(&cfg, resume, &[]);
    let command = bot::run_command(&cfg, &home, &exe, resume, &session);
    let (_, pane) = app()?;
    send(&Request::term(cfg.workdir.clone(), command, pane))
}

fn sessions_cmd(root: &Path, args: &[String]) -> Result<(), String> {
    let [name] = args else { return Err("usage: bot sessions <name>".into()) };
    let cfg = bot::load(root, name)?;
    let projects = crate::bot_sessions::projects_dir().ok_or("$HOME is not set")?;
    let list = crate::bot_sessions::list(&projects, Path::new(&cfg.workdir), name, crate::bot_sessions::LIST_MAX);
    if list.is_empty() {
        println!("no sessions yet for bot `{name}` (start one: minimal-terminal bot run {name})");
    }
    let now = std::time::SystemTime::now();
    for s in list {
        println!("{}\t{}\t{}\t{}", s.id, s.name, crate::bot_sessions::ago(s.modified, now), s.summary);
    }
    Ok(())
}

fn delete_cmd(root: &Path, args: &[String]) -> Result<(), String> {
    let yes = args.iter().any(|a| a == "--yes" || a == "-y");
    let mut names = args.iter().filter(|a| *a != "--yes" && *a != "-y");
    let name = names.next().ok_or("usage: bot delete <name> [--yes]")?;
    if let Some(extra) = names.next() {
        return Err(format!("unexpected argument `{extra}`"));
    }
    bot::validate_name(name)?;
    let home = root.join(name);
    if !home.is_dir() {
        return Err(format!("no such bot `{name}`"));
    }
    if !yes {
        let trash = bot::trash_dir().is_some();
        let answer = ask(&format!(
            "delete bot `{name}` ({}){}? The workdir is not touched. [y/N]",
            home.display(),
            if trash { ", moved to the Trash" } else { " permanently" }
        ))?;
        if !matches!(answer.to_ascii_lowercase().as_str(), "y" | "yes") {
            println!("cancelled");
            return Ok(());
        }
    }
    match bot::delete(root, name, bot::trash_dir().as_deref())? {
        bot::Deleted::Trashed(p) => println!("moved {} to {}", home.display(), p.display()),
        bot::Deleted::Removed => println!("deleted {}", home.display()),
    }
    Ok(())
}

/// SessionStart hook target. Never fails loudly: a hook error must not break the session start.
fn context_cmd(args: &[String]) -> i32 {
    match args {
        [flag, home] if flag == "--home" => {
            print!("{}", bot::context(Path::new(home)));
            0
        }
        _ => {
            eprintln!("usage: minimal-terminal bot context --home DIR");
            2
        }
    }
}

fn list_cmd(root: &Path) -> Result<(), String> {
    let bots = bot::list(root);
    if bots.is_empty() {
        println!("no bots in {} (create one: minimal-terminal bot create)", root.display());
    }
    for (cfg, soul) in bots {
        println!("{}\t{}\t{}", cfg.name, cfg.workdir, soul);
    }
    Ok(())
}

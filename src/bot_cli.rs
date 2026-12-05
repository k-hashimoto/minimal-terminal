//! `minimal-terminal bot create|run|list`: command line of the experimental bot feature
//! (docs/bot-spec.md). Panes are opened through the running app's IPC socket (as `mt-edit`).

use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

use crate::bot;
use crate::unit;
use crate::ipc_proto::{send_request, send_request_reply, FileSpec, Request, ENV_IPC, ENV_PANE};

const USAGE: &str = "\
usage: minimal-terminal bot <command>

commands:
  create [NAME] [--workdir DIR] [--agent claude|agy]   make a bot (asks for what is not given), then open its ROLE.md in an editor pane
  run <name> [--continue | --resume ID]
                                  open a pane in the bot's workdir and start `claude` with the bot's context
                                  (--resume ID: pick up one of the sessions shown by `sessions`)
  sessions <name>                 the bot's past Claude sessions (id, age, summary), newest first
  copy <name> <new-name> [--workdir DIR] [--with-peers] [--no-owner-notes] [--yes]
                                  copy a bot under a new name: bot.yaml and ROLE.md (marked as a copy); AGENTS.md and MEMORY.md
                                  are made anew; inbox, .run and the journal are not carried over. A new workdir is made unless
                                  --workdir names an existing directory (sharing one asks first; --yes skips). --with-peers
                                  copies peers.yaml and adds the original as a peer; --no-owner-notes leaves out its 持ち主の指示
  cleanup <name> [--dry-run] [--older-than 30d] [--clear-learned] [--permanent] [--yes]
                                  list what piled up for a bot (its old sessions, leftovers in its workdir, memory/journal and
                                  memory/*.md older than the age, default 30d), pick what to remove and confirm: it goes to the
                                  Trash (--permanent: deleted). --dry-run only lists. Kept always: running sessions, git
                                  repositories, MEMORY.md's 持ち主の指示 (--clear-learned also offers to empty 学んだこと)
  delete <name> [--yes]           move the bot home to the Trash (asks first); the workdir is never touched
  context --home DIR [--session N] [--part P]   print AGENTS.md, ROLE.md, MEMORY.md and the recent journal of a bot home (SessionStart hooks of `run`, one per --part)
  state --home DIR --session NAME working|waiting|idle
                                  record what a session is doing (used by the activity hooks of `run`; the sidebar reads it)
  send [--from NAME] <to> <message...>
                                  send a message to a peer bot listed in NAME's peers.yaml (`-` as message = read stdin).
                                  Without --from the sender is the calling pane (`pane-<id>`), which may address any bot,
                                  and the bot's reply is typed back into that pane;
                                  needs `claude` on PATH. Delivered as an @-mention into the peer's open session
  peers add FROM TO [--alias A]... [--description D] [--session S]
                                  register TO as a destination of FROM in FROM's peers.yaml (created if absent; an
                                  existing TO is updated: aliases merged); needs `claude` on PATH
  peers remove FROM TO            drop a destination from FROM's peers.yaml
  peers <name>                    the destinations in the bot's peers.yaml and whether each has an open session
  migrate                         move workdirs under /tmp/minimal-terminal/bots/ to ~/.minimal-terminal/workdirs/
                                  ($MINIMAL_TERMINAL_WORKDIRS_DIR) and update bot.yaml; your own workdirs are untouched
  list                            bots with their workdir and the first line of ROLE.md
  doctor [--root DIR] [--write]   check the bot units under the root (default ~/.minimal-terminal, $MINIMAL_TERMINAL_ROOT):
                                  manifests (bots/<name>/bot.yaml, system/bot.yaml), profiles, grants, links, orphaned
                                  outbox/mailbox. Exit 1 if there are errors. --write: with no errors, regenerate
                                  <root>/.run/effective-grants.yaml

`create` / `run` open panes, so run them inside a minimal-terminal pane. Bots live in
~/.minimal-terminal/bots/<name>/ (override the root with $MINIMAL_TERMINAL_BOTS_DIR).
";

pub fn run(args: &[String]) -> i32 {
    // `doctor` has its own root (the bot units), not the bots directory of the older layout.
    if args.first().map(String::as_str) == Some("doctor") {
        return doctor_cmd(&args[1..]);
    }
    // Hook target: needs no bots root ($HOME), only the paths it is given.
    if args.first().map(String::as_str) == Some("state") {
        return state_cmd(&args[1..]);
    }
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
        Some("copy") => copy_cmd(&root, rest),
        Some("cleanup") => cleanup_cmd(&root, rest),
        Some("migrate") => migrate_cmd(&root),
        Some("send") => send_cmd(&root, rest),
        Some("peers") => peers_cmd(&root, rest),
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

/// `bot doctor [--root DIR] [--write]`: check the bot units; exit 0 (warnings allowed), 1 (errors), 2 (usage).
fn doctor_cmd(args: &[String]) -> i32 {
    let (mut root, mut write) = (None, false);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--root" => match it.next() {
                Some(v) => root = Some(PathBuf::from(v)),
                None => {
                    eprintln!("minimal-terminal bot doctor: --root needs a directory");
                    return 2;
                }
            },
            "--write" => write = true,
            o => {
                eprintln!("minimal-terminal bot doctor: unknown argument `{o}`");
                return 2;
            }
        }
    }
    let Some(root) = root.or_else(unit::default_root) else {
        eprintln!("minimal-terminal bot doctor: $HOME is not set");
        return 2;
    };
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let (report, wrote) = if write {
        match unit::regenerate(&root, home.as_deref()) {
            Ok(x) => x,
            Err(e) => {
                eprintln!("minimal-terminal bot doctor: {e}");
                return 1;
            }
        }
    } else {
        (unit::check(&root, home.as_deref()), false)
    };
    for d in &report.diags {
        eprintln!("{d}");
    }
    let bots = report.effective.units.values().filter(|u| u.kind == "bot").count();
    println!("{}: {bots} bot(s), {} error(s), {} warning(s)", root.display(), report.errors(), report.warnings());
    if wrote {
        println!("wrote {}", unit::effective_path(&root).display());
    } else if write {
        println!("not written: fix the errors first (the previous effective-grants.yaml is kept)");
    }
    i32::from(report.has_errors())
}

pub(crate) fn ask(label: &str) -> Result<String, String> {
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
    let (mut name, mut workdir, mut agent) = (None, None, bot::Agent::Claude);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--workdir" => workdir = Some(it.next().ok_or("--workdir needs a value")?.clone()),
            "--agent" => {
                agent = match it.next().ok_or("--agent needs a value")?.as_str() {
                    "claude" => bot::Agent::Claude,
                    "agy" => bot::Agent::Agy,
                    o => return Err(format!("unknown agent `{o}` (claude | agy)")),
                }
            }
            s if s.starts_with('-') => return Err(format!("unknown option `{s}`")),
            s if name.is_none() => name = Some(s.to_string()),
            s => return Err(format!("unexpected argument `{s}`")),
        }
    }
    let workdir_flag = workdir.is_some();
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
        None => ask("workdir (~ ok, empty = new one under ~/.minimal-terminal/workdirs/)")?,
    };
    let workdir = if workdir.trim().is_empty() && !workdir_flag {
        bot::alloc_workdir(&bot::default_workdirs_root())?
    } else {
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
        bot::resolve_workdir(&workdir, home.as_deref(), &cwd)?
    };
    let dir = bot::create_agent(root, &name, &workdir, agent)?;
    println!("created {}", dir.display());
    let role = dir.join("ROLE.md");
    send(&Request::open(vec![FileSpec { path: role.to_string_lossy().into_owned(), line: None }], pane, false))
        .map_err(|e| format!("created, but cannot open the editor: {e}\nwrite the role in {}", role.display()))?;
    println!("write the bot's role in ROLE.md, then: minimal-terminal bot run {name}");
    Ok(())
}

fn copy_cmd(root: &Path, args: &[String]) -> Result<(), String> {
    const USAGE: &str = "usage: bot copy <name> <new-name> [--workdir DIR] [--with-peers] [--no-owner-notes] [--yes]";
    let (mut names, mut workdir, mut opts, mut yes) = (Vec::new(), None, bot::CopyOpts::default(), false);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--workdir" => workdir = Some(it.next().ok_or("--workdir needs a value")?.clone()),
            "--with-peers" => opts.with_peers = true,
            "--no-owner-notes" => opts.no_owner_notes = true,
            "--yes" | "-y" => yes = true,
            s if s.starts_with('-') => return Err(format!("unknown option `{s}`")),
            s => names.push(s.to_string()),
        }
    }
    let [src, new_name] = names.as_slice() else { return Err(USAGE.into()) };
    if let Some(w) = workdir {
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
        let w = bot::resolve_workdir(&w, home.as_deref(), &cwd)?;
        let sharing = bot::bots_sharing_workdir(root, &w);
        if !sharing.is_empty() && !yes {
            let answer = ask(&format!(
                "workdir {} is also used by {}: they would share it (files, git). Continue? [y/N]",
                w.display(),
                sharing.join(", ")
            ))?;
            if !matches!(answer.to_ascii_lowercase().as_str(), "y" | "yes") {
                println!("cancelled");
                return Ok(());
            }
        }
        opts.workdir = Some(w);
    }
    let done = bot::copy_bot(root, src, new_name, &opts)?;
    println!("copied {src} -> {}", done.home.display());
    println!("workdir: {}{}", done.workdir.display(), if done.new_workdir { " (new)" } else { "" });
    for w in &done.warnings {
        eprintln!("warning: still mentions `{src}` (not rewritten) at {w}");
    }
    println!("edit its ROLE.md, then: minimal-terminal bot run {new_name}");
    println!("{}", copy_peers_hint(new_name));
    Ok(())
}

fn cleanup_cmd(root: &Path, args: &[String]) -> Result<(), String> {
    use crate::bot_cleanup as cl;
    const USAGE: &str = "usage: bot cleanup <name> [--dry-run] [--older-than 30d] [--clear-learned] [--permanent] [--yes]";
    let (mut name, mut older, mut dry, mut yes, mut permanent, mut learned) = (None, cl::DEFAULT_AGE, false, false, false, false);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--dry-run" | "-n" => dry = true,
            "--yes" | "-y" => yes = true,
            "--permanent" => permanent = true,
            "--clear-learned" => learned = true,
            "--older-than" => older = cl::parse_age(it.next().ok_or("--older-than needs a value (e.g. 30d)")?)?,
            s if s.starts_with('-') => return Err(format!("unknown option `{s}`")),
            s if name.is_none() => name = Some(s.to_string()),
            s => return Err(format!("unexpected argument `{s}`")),
        }
    }
    let name = name.ok_or(USAGE)?;
    let cfg = bot::load(root, &name)?;
    let projects = crate::bot_sessions::projects_dir().ok_or("$HOME is not set")?;
    let claude_dir = projects.parent().map(Path::to_path_buf).unwrap_or_default();
    let (home, workdir) = (root.join(&name), PathBuf::from(&cfg.workdir));
    let live = cl::live_session_ids(&claude_dir);
    let now = std::time::SystemTime::now();
    let plan = cl::build_plan(&cl::PlanInput { bot: &name, home: &home, workdir: &workdir, projects: &projects, live_ids: &live, now, older_than: older, clear_learned: learned });
    let user_home = std::env::var_os("HOME").map(PathBuf::from);
    print!("{}", cl::render(&plan, now, user_home.as_deref()));
    if plan.items.is_empty() {
        println!("nothing to clean up for bot `{name}`");
        return Ok(());
    }
    let total: u64 = plan.items.iter().map(|i| i.bytes).sum();
    println!("{} items, {}", plan.items.len(), cl::human_bytes(total));
    if dry {
        println!("(dry run: nothing was changed)");
        return Ok(());
    }
    let picked: Vec<usize> = if yes {
        (0..plan.items.len()).collect()
    } else {
        cl::parse_selection(&ask("remove which? (all / numbers like 1,3-5 / none)")?, plan.items.len())?
    };
    if picked.is_empty() {
        println!("cancelled");
        return Ok(());
    }
    let items: Vec<&cl::Item> = picked.iter().map(|&i| &plan.items[i]).collect();
    let trash = if permanent { None } else { bot::trash_dir() };
    if !yes {
        let sum: u64 = items.iter().map(|i| i.bytes).sum();
        let how = if trash.is_some() { "moved to the Trash" } else { "deleted for good (no Trash available or --permanent)" };
        let answer = ask(&format!("{} items ({}) will be {how}. Continue? [y/N]", items.len(), cl::human_bytes(sum)))?;
        if !matches!(answer.to_ascii_lowercase().as_str(), "y" | "yes") {
            println!("cancelled");
            return Ok(());
        }
    }
    let out = cl::execute(&items, &name, trash.as_deref(), bot::unix_secs());
    match &out.trashed_to {
        Some(t) => println!("moved {} items ({}) to {}", out.done, cl::human_bytes(out.bytes), t.display()),
        None => println!("deleted {} items ({})", out.done, cl::human_bytes(out.bytes)),
    }
    if out.failed.is_empty() { Ok(()) } else { Err(format!("could not remove:\n{}", out.failed.join("\n"))) }
}

/// Shown after `bot copy`: nobody else knows the copy until it is registered as their peer.
fn copy_peers_hint(new_name: &str) -> String {
    format!("to let another bot send to it: minimal-terminal bot peers add <bot> {new_name} --alias <name>")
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
    bot::ensure_workdir(&workdir).map_err(|e| format!("{e} (edit {})", root.join(&name).join("bot.yaml").display()))?;
    let home = root.join(&name);
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let resume = match (&resume_id, resume_last) {
        (Some(id), _) => bot::Resume::Id(id),
        (None, true) => bot::Resume::Last,
        _ => bot::Resume::New,
    };
    for w in bot::agent_preflight(&cfg)? {
        eprintln!("warning: {w}");
    }
    let session = bot::pick_session_name(&cfg, &home, resume, &[]);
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

fn migrate_cmd(root: &Path) -> Result<(), String> {
    let new = bot::default_workdirs_root();
    let (done, errs) = bot::migrate_workdirs(root, Path::new(bot::LEGACY_WORKDIR_BASE), &new);
    for m in &done {
        let how = if m.moved { "moved" } else { "created (old dir was gone)" };
        println!("{}: {how} {} -> {}", m.bot, m.from.display(), m.to.display());
    }
    if done.is_empty() && errs.is_empty() {
        println!("nothing to migrate");
    }
    if errs.is_empty() { Ok(()) } else { Err(errs.join("\n")) }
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
        [flag, home, pf, part] if flag == "--home" && pf == "--part" => {
            print!("{}", bot::context_for(Path::new(home), part, None));
            0
        }
        [flag, home, sf, session, pf, part] if flag == "--home" && sf == "--session" && pf == "--part" => {
            print!("{}", bot::context_for(Path::new(home), part, Some(session)));
            0
        }
        _ => {
            eprintln!("usage: minimal-terminal bot context --home DIR [--session NAME] [--part PART]");
            2
        }
    }
}

/// Activity hook target: `bot state --home DIR --session NAME working|waiting|done|idle`. Never fails loudly and always
/// exits 0: a hook error must not disturb claude.
fn state_cmd(args: &[String]) -> i32 {
    if let [h, home, s, session, state] = args {
        if h == "--home" && s == "--session" {
            if let Err(e) = bot::write_state(Path::new(home), session, state, bot::unix_secs()) {
                eprintln!("minimal-terminal bot state: {e}");
            }
            return 0;
        }
    }
    eprintln!("usage: minimal-terminal bot state --home DIR --session NAME working|waiting|done|idle");
    0
}

fn list_cmd(root: &Path) -> Result<(), String> {
    let bots = bot::list(root);
    if bots.is_empty() {
        println!("no bots in {} (create one: minimal-terminal bot create)", root.display());
    }
    for (cfg, role) in bots {
        // The agent is appended only for non-claude bots, so existing output (and anything parsing it) is unchanged.
        match cfg.agent {
            bot::Agent::Claude => println!("{}\t{}\t{}", cfg.name, cfg.workdir, role),
            a => println!("{}\t{}\t{}\t[{}]", cfg.name, cfg.workdir, role, a.name()),
        }
    }
    Ok(())
}

fn peers_cmd(root: &Path, args: &[String]) -> Result<(), String> {
    match args.first().map(String::as_str) {
        Some("add") => return peers_add(root, &args[1..]),
        Some("remove") => return peers_remove(root, &args[1..]),
        _ => {}
    }
    let [name] = args else { return Err("usage: bot peers <name>".into()) };
    bot::load(root, name)?;
    if !bot::messaging_available() {
        println!("messaging is disabled: neither `claude` (Claude Code) nor `agy` (Antigravity CLI) is on PATH");
    }
    let peers = bot::load_peers(&root.join(name))?;
    if peers.is_empty() {
        println!("bot `{name}` has no peers (register one: bot peers add {name} <to>; see docs/bot-spec.md)");
    }
    for p in peers {
        let exists = if root.join(&p.bot).join("bot.yaml").is_file() { "" } else { "  [no such bot]" };
        println!("{}\t{}\t{}{exists}", p.bot, p.session.as_deref().unwrap_or("(latest open session)"), p.alias.join(","));
    }
    Ok(())
}

fn send_cmd(root: &Path, args: &[String]) -> Result<(), String> {
    const USAGE: &str = "usage: bot send [--from NAME] <to> <message...>  (without --from: the pane this runs in, `pane-<id>`)";
    // Without --from the sender is the calling pane (`pane-<$MINIMAL_TERMINAL_PANE>`): a plain Claude Code pane, not a bot.
    let (from, rest) = if args.first().map(String::as_str) == Some("--from") {
        (args.get(1).ok_or(USAGE)?.clone(), &args[2..])
    } else {
        let pane = app()?.1.ok_or("not inside a minimal-terminal pane ($MINIMAL_TERMINAL_PANE is not set): pass --from <bot>")?;
        (format!("pane-{pane}"), args)
    };
    let to = rest.first().ok_or(USAGE)?;
    let rest = &rest[1..];
    if rest.is_empty() {
        return Err(USAGE.into());
    }
    let body = if rest == ["-"] {
        let mut s = String::new();
        std::io::Read::read_to_string(&mut std::io::stdin().lock(), &mut s).map_err(|e| e.to_string())?;
        s
    } else {
        rest.join(" ")
    };
    if !bot::messaging_available() {
        return Err("bot messaging is disabled: neither `claude` (Claude Code) nor `agy` (Antigravity CLI) is installed / on PATH".into());
    }
    if let Some(n) = bot::pane_id(&from) {
        // A pane may only name itself (no impersonating another pane).
        if app()?.1 != Some(n) {
            return Err(format!("`{from}` is not the pane this runs in"));
        }
    } else if bot::pane_id(to).is_some() {
        return reply_to_pane(root, &from, to, &body);
    }
    let pane_sender = bot::pane_id(&from).is_some();
    // A pane sender has no peers.yaml: any existing bot can be addressed by its exact name.
    let peer = if pane_sender {
        let cfg = bot::load(root, to).map_err(|e| format!("{e} (bots: `bot list`)"))?;
        bot::Peer { bot: cfg.name, session: None, alias: Vec::new(), description: None }
    } else {
        bot::load(root, &from)?;
        let peers = bot::load_peers(&root.join(&from))?;
        let peer = bot::find_peer(&peers, to).ok_or_else(|| bot::unknown_peer_message(&from, to, &peers))?.clone();
        bot::load(root, &peer.bot).map_err(|e| format!("peer: {e}"))?;
        peer
    };
    app()?; // the app must be reachable before anything is written
    let unix_ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
    let from_session = if pane_sender { None } else { bot::sender_session(&from, std::env::var(bot::ENV_BOT_SESSION).ok()) };
    let pending = bot::write_message_from(root, &from, from_session.as_deref(), &peer.bot, &body, unix_ms).map_err(|e| bot::explain_write_denied(e, root, &peer.bot))?;
    let delivered = bot::mark_delivered(&pending)?;
    let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("minimal-terminal"));
    let line = bot::mention_line_from(&delivered, &from, from_session.as_deref(), &peer.bot, &exe);
    let sent = app().and_then(|(sock, _)| send_request_reply(&sock, &Request::send(peer.bot.clone(), peer.session.clone(), line)).map_err(|e| format!("{e:?}")));
    match sent {
        Ok(reply) => {
            if !pane_sender {
                // Let the receiver reply: register the sender as its peer (no-op if already there).
                match bot::ensure_reply_peer(root, &peer.bot, &from) {
                    Ok(true) => println!("registered `{from}` as a peer of `{}` so it can reply", peer.bot),
                    Ok(false) => {}
                    Err(e) => println!("warning: could not register `{from}` as a peer of `{}` ({e}); it must run `bot peers add {} {from}` to reply", peer.bot, peer.bot),
                }
            }
            let target = reply.session.map(|s| format!(" session {s}")).unwrap_or_default();
            println!("sent to {}{target} ({})", peer.bot, delivered.display());
            if pane_sender {
                println!("the reply, if any, is typed into this pane as an @-mention line");
            }
            Ok(())
        }
        Err(e) => {
            // Not delivered: keep it pending; the receiver reads it at its next session start (SessionStart hook).
            let _ = std::fs::rename(&delivered, &pending);
            println!("not delivered ({e}); queued in {} -- {} sees it when its next session starts", pending.display(), peer.bot);
            Ok(())
        }
    }
}

/// Bot `from` answers pane `pane` (`pane-<id>`): the reply goes to the pane's inbox and its `@file` line is typed into
/// the pane. Only a pane that has written to `from` can be answered (bot-initiated sends to panes are out of scope).
/// A pane that is gone is not an error: the reply stays in `pending`.
fn reply_to_pane(root: &Path, from: &str, pane: &str, body: &str) -> Result<(), String> {
    let n = bot::pane_id(pane).ok_or("bad pane id")?;
    bot::load(root, from)?;
    if !bot::pane_has_written_to(root, from, pane) {
        return Err(format!("`{pane}` has not sent anything to `{from}`: a bot can only reply to a pane that asked it"));
    }
    app()?;
    let unix_ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
    let pending = bot::write_message_in(&bot::pane_pending_dir(root, pane), from, pane, body, unix_ms)?;
    let delivered = bot::mark_delivered(&pending)?;
    let line = bot::reply_line(&delivered, from);
    let sent = app().and_then(|(sock, _)| send_request_reply(&sock, &Request::send_pane(n, line)).map_err(|e| format!("{e:?}")));
    match sent {
        Ok(_) => println!("sent to {pane} ({})", delivered.display()),
        Err(e) => {
            let _ = std::fs::rename(&delivered, &pending);
            println!("not delivered ({e}); queued in {} (the pane is probably closed)", pending.display());
        }
    }
    Ok(())
}

fn require_claude() -> Result<(), String> {
    if bot::messaging_available() {
        Ok(())
    } else {
        Err("bot messaging is disabled: `claude` (Claude Code) is not installed / not on PATH".into())
    }
}

fn peers_add(root: &Path, args: &[String]) -> Result<(), String> {
    const USAGE: &str = "usage: bot peers add <from> <to> [--alias A]... [--description D] [--session S]";
    let (mut pos, mut alias, mut description, mut session) = (Vec::new(), Vec::new(), None, None);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--alias" => alias.push(it.next().ok_or("--alias needs a value")?.clone()),
            "--description" => description = Some(it.next().ok_or("--description needs a value")?.clone()),
            "--session" => session = Some(it.next().ok_or("--session needs a value")?.clone()),
            s if s.starts_with('-') => return Err(format!("unknown option `{s}`")),
            s => pos.push(s.to_string()),
        }
    }
    let [from, to] = pos.as_slice() else { return Err(USAGE.into()) };
    require_claude()?;
    let peer = bot::Peer { bot: to.clone(), session, alias, description };
    let verb = match bot::add_peer(root, from, peer)? {
        bot::PeerChange::Added => "added",
        bot::PeerChange::Updated => "updated",
    };
    println!("{verb} peer `{to}` of `{from}` ({}/{from}/peers.yaml); `bot send --from {from} {to} ...` works now", root.display());
    Ok(())
}

fn peers_remove(root: &Path, args: &[String]) -> Result<(), String> {
    let [from, to] = args else { return Err("usage: bot peers remove <from> <to>".into()) };
    require_claude()?;
    if bot::remove_peer(root, from, to)? {
        println!("removed peer `{to}` of `{from}`");
    } else {
        println!("`{to}` was not a peer of `{from}`");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copy_hint_names_the_copy_and_the_peers_command() {
        let h = copy_peers_hint("mt-dev2");
        assert!(h.contains("bot peers add <bot> mt-dev2 --alias"), "{h}");
    }
}

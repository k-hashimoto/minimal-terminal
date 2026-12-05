//! `minimal-terminal bot create|run|list`: command line of the experimental bot feature
//! (docs/bot-spec.md). Panes are opened through the running app's IPC socket (as `mt-edit`).

use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

use crate::bot;
use crate::delivery;
use crate::profiles;
use crate::shared;
use crate::unit;
use crate::unit_ops;
use crate::unit_settings;
use crate::ipc_proto::{send_request, FileSpec, Request, ENV_IPC, ENV_PANE};

const USAGE: &str = "\
usage: minimal-terminal bot <command>

commands:
  create [NAME] [--workdir DIR] [--agent claude|agy] [--model M] [--profile P]... [--no-profiles] [--link BOT]... [--root DIR] [--no-open]
                                  make a bot unit: home, outbox, mailbox and manifest together (asks for what is not given;
                                  an empty workdir = a new one under the root's workdirs/). --link also adds the new bot to
                                  the other side's links; profiles default to base, git-read and gh-read (--profile replaces them,
                                  --no-profiles gives none; missing standard profile files are written). Then opens ROLE.md and
                                  bot.yaml in the running app. Owner only
  run <name> [--continue | --resume ID]
                                  open a pane in the bot's workdir and start `claude` with the bot's context
                                  (--resume ID: pick up one of the sessions shown by `sessions`)
  sessions <name>                 the bot's past Claude sessions (id, age, summary), newest first
  copy <name> <new-name> [--workdir DIR] [--no-owner-notes] [--yes]
                                  copy a bot under a new name: bot.yaml and ROLE.md (marked as a copy); AGENTS.md and MEMORY.md
                                  are made anew; inbox, .run and the journal are not carried over. A new workdir is made unless
                                  --workdir names an existing directory (sharing one asks first; --yes skips). The copy keeps
                                  the profiles and grants but has no links; --no-owner-notes leaves out its 持ち主の指示
  cleanup <name> [--dry-run] [--older-than 30d] [--clear-learned] [--permanent] [--yes]
                                  list what piled up for a bot (its old sessions, leftovers in its workdir, memory/journal and
                                  memory/*.md older than the age, default 30d), pick what to remove and confirm: it goes to the
                                  Trash (--permanent: deleted). --dry-run only lists. Kept always: running sessions, git
                                  repositories, MEMORY.md's 持ち主の指示 (--clear-learned also offers to empty 学んだこと)
  rename <old> <new> [--root DIR] move home, outbox and mailbox and fix the name, paths and other manifests' links/grants
                                  in one step (undone if bot doctor would get worse). Owner only
  delete <name> [--yes] [--fix-refs] [--root DIR]
                                  move home, outbox and mailbox to the Trash together (asks first; the workdir is never
                                  touched). Warns first if other manifests still name the bot; --fix-refs removes those. Owner only
  context --home DIR [--session N] [--part P]   print AGENTS.md, ROLE.md, MEMORY.md and the recent journal of a bot home (SessionStart hooks of `run`, one per --part)
  state --home DIR --session NAME working|waiting|idle
                                  record what a session is doing (used by the activity hooks of `run`; the sidebar reads it)
  send [--from NAME] [--reply-to ADDR] [--no-wait] <to> <message...>
                                  put the message in outbox/<NAME>/ (`-` as message = read stdin); the app checks the
                                  sender's links, delivers it to the receiver's mailbox and writes the result, which this
                                  waits for a few seconds. Exit 1 if rejected. Without --from the sender is the terminal
                                  pane this runs in (it may address any bot, and the bot's reply is typed back into the
                                  pane). A bot answers a pane with `send --from BOT pane-<n> ...`, only if that pane wrote
                                  to it first. `owner` is the human owner (needs `owner` in the bot's links)
  inbox [--all] [--root DIR]      the owner's messages from bots (answers to this pane and notes to the owner) not yet
                                  seen, moved to delivered/. --all: every one, answers to earlier panes included
  profiles [init] [--root DIR]    list the standard profiles (base, git-read, git-write, gh-read, gh-write) and whether their files
                                  exist; init writes the missing ones (never overwrites)
  system init [--root DIR]        make the system unit (system/bot.yaml with the shared places locks, tasks, conversations); never overwrites
  lock acquire|renew|release|status RESOURCE [--as BOT] [--ttl SECS] [--token T] [--root DIR]
                                  advisory locks in locks/ (needs a `lock` grant on `locks`). acquire prints the token (exit 1 if
                                  held: who and until when); an expired lock is taken over by exactly one caller
  task add TITLE [BODY...] | list [--state S] | move ID todo|doing|done  [--as BOT] [--root DIR]
                                  tasks in tasks/<state>/<id>.md; moving into doing assigns it to --as; exactly one of several
                                  concurrent claims wins (needs `create` / `write` / `read` grants on `tasks`)
  conversation append NAME TEXT... | show NAME [--tail N]  [--as BOT] [--root DIR]
                                  an append-only file in conversations/ (needs `append` / `read` grants on `conversations`)
  settings --bot NAME [--session S] [--root DIR]
                                  print the claude --settings JSON generated for NAME from the manifests (sandbox, permission
                                  rules, hooks); refuses if the manifests have errors that concern NAME
  guard-send                      PreToolUse hook: reads the tool call from stdin, exit 2 if it chains `bot send` with other commands
  unread --bot NAME [--root DIR]  print the messages waiting for NAME and move them to delivered/ (SessionStart hook)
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
    // `send` / `unread` / `doctor` work on the bot units' root, not the bots directory of the older layout.
    match args.first().map(String::as_str) {
        Some("send") => return send_cmd(&args[1..]),
        Some("unread") => return unread_cmd(&args[1..]),
        Some("inbox") => return inbox_cmd(&args[1..]),
        Some("profiles") => return profiles_cmd(&args[1..]),
        Some("system") => return shared_cmd("system", &args[1..]),
        Some("lock") => return shared_cmd("lock", &args[1..]),
        Some("task") => return shared_cmd("task", &args[1..]),
        Some("conversation") => return shared_cmd("conversation", &args[1..]),
        Some("settings") => return settings_cmd(&args[1..]),
        Some("create") => return finish("create", create_cmd(&args[1..])),
        Some("rename") => return finish("rename", rename_cmd(&args[1..])),
        Some("delete") => return finish("delete", delete_cmd(&args[1..])),
        Some("guard-send") => return guard_send_cmd(),
        _ => {}
    }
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
        Some("run") => run_cmd(&root, rest),
        Some("list") => list_cmd(&root),
        Some("sessions") => sessions_cmd(&root, rest),
        Some("copy") => copy_cmd(&root, rest),
        Some("cleanup") => cleanup_cmd(&root, rest),
        Some("migrate") => migrate_cmd(&root),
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
    let (report, wrote, old_text) = if write {
        match unit::regenerate_reporting(&root, home.as_deref()) {
            Ok(x) => x,
            Err(e) => {
                eprintln!("minimal-terminal bot doctor: {e}");
                return 1;
            }
        }
    } else {
        (unit::check(&root, home.as_deref()), false, None)
    };
    for d in &report.diags {
        eprintln!("{d}");
    }
    let bots = report.effective.units.values().filter(|u| u.kind == "bot").count();
    println!("{}: {bots} bot(s), {} error(s), {} warning(s)", root.display(), report.errors(), report.warnings());
    if wrote {
        println!("wrote {}", unit::effective_path(&root).display());
        print_changes(&profiles::diff_effective(old_text.as_deref(), &report.effective));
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

fn copy_cmd(root: &Path, args: &[String]) -> Result<(), String> {
    const USAGE: &str = "usage: bot copy <name> <new-name> [--workdir DIR] [--no-owner-notes] [--yes]";
    let (mut names, mut workdir, mut opts, mut yes) = (Vec::new(), None, bot::CopyOpts::default(), false);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--workdir" => workdir = Some(it.next().ok_or("--workdir needs a value")?.clone()),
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
    let command = bot::run_command(&cfg, &home, &exe, resume, &session)?;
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

/// `bot send [--from NAME] [--reply-to ADDR] [--root DIR] [--no-wait] <to> <message...|->`: put the message in
/// `outbox/<from>/` and wait a few seconds for the app's result (`.results/<id>.json`). No IPC: the app finds the file
/// (#139). Exit 0 delivered or queued (the app has not answered yet), 1 rejected or not sent, 2 usage.
fn send_cmd(args: &[String]) -> i32 {
    const USAGE: &str = "usage: bot send [--from NAME] [--reply-to ADDR] [--root DIR] [--no-wait] <to> <message...>  (`-` as message = read stdin; without --from: the pane this runs in; to a pane: `pane-<n>`)";
    let (mut from, mut reply_to, mut root, mut wait) = (None, None, None, true);
    let mut pos: Vec<String> = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--from" | "--reply-to" | "--root" => {
                let Some(v) = it.next() else {
                    eprintln!("minimal-terminal bot send: {a} needs a value\n{USAGE}");
                    return 2;
                };
                match a.as_str() {
                    "--from" => from = Some(v.clone()),
                    "--reply-to" => reply_to = Some(v.clone()),
                    _ => root = Some(PathBuf::from(v)),
                }
            }
            "--no-wait" => wait = false,
            // Everything after the destination is the message, dashes included.
            _ if pos.is_empty() && a.starts_with("--") => {
                eprintln!("minimal-terminal bot send: unknown option `{a}`\n{USAGE}");
                return 2;
            }
            _ => {
                pos.push(a.clone());
                pos.extend(it.by_ref().cloned());
            }
        }
    }
    // Without --from the sender is the terminal pane this runs in (`pane-<n>`): the owner at work.
    let pane = std::env::var(ENV_PANE).ok().and_then(|p| p.parse::<u64>().ok());
    // Inside a bot session `MINIMAL_TERMINAL_BOT` names the bot (a shorthand, not a proof); otherwise the pane.
    let from = from.or_else(|| std::env::var(bot::ENV_BOT).ok().filter(|b| !b.is_empty())).or_else(|| pane.map(|n| format!("pane-{n}")));
    let (Some(from), Some((to, rest))) = (from, pos.split_first()) else {
        eprintln!("minimal-terminal bot send: --from (a bot) and a destination are required\n{USAGE}");
        return 2;
    };
    // A pane names only itself.
    if delivery::pane_number(&from).is_some_and(|n| pane != Some(n)) {
        eprintln!("minimal-terminal bot send: `{from}` is not the pane this runs in");
        return 1;
    }
    if rest.is_empty() {
        eprintln!("minimal-terminal bot send: the message is empty\n{USAGE}");
        return 2;
    }
    let body = if rest == ["-"] {
        let mut s = String::new();
        if let Err(e) = std::io::Read::read_to_string(&mut std::io::stdin().lock(), &mut s) {
            eprintln!("minimal-terminal bot send: {e}");
            return 1;
        }
        s
    } else {
        rest.join(" ")
    };
    let Some(root) = root.or_else(unit::default_root) else {
        eprintln!("minimal-terminal bot send: $HOME is not set");
        return 2;
    };
    let id = match delivery::send(&root, &from, to, reply_to.as_deref(), &body, delivery::now_ms()) {
        Ok(id) => id,
        Err(e) => {
            eprintln!("minimal-terminal bot send: {e}");
            return 1;
        }
    };
    if !wait {
        println!("sent {id} (not waiting for the result: outbox/{from}/.results/{id}.json)");
        return 0;
    }
    match delivery::wait_result(&root, &from, &id, delivery::WAIT_RESULT) {
        Some(o) if o.status == delivery::Status::Delivered => {
            println!("delivered to {} ({id})", o.to.as_deref().unwrap_or(to));
            0
        }
        Some(o) => {
            eprintln!("minimal-terminal bot send: rejected: {}", o.reason.as_deref().unwrap_or("no reason given"));
            eprintln!("If a permission is missing, ask the owner (`bot send --from {from} owner ...`); do not edit the manifests yourself.");
            1
        }
        None => {
            println!("queued {id}: the app has not processed it yet (it is delivered when the app runs; result: outbox/{from}/.results/{id}.json)");
            0
        }
    }
}

/// Exit code of an owner operation: 0 on success, 1 with the message on failure.
fn finish(what: &str, r: Result<(), String>) -> i32 {
    match r {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("minimal-terminal bot {what}: {e}");
            1
        }
    }
}

/// Unit operations are the owner's: refused inside a bot session (also denied by the session settings, #140).
fn owner_only() -> Result<(), String> {
    if std::env::var_os(bot::ENV_BOT_SESSION).is_some() {
        return Err("only the owner can do this (not from a bot session)".into());
    }
    Ok(())
}

/// The unit root: `--root DIR`, else `$MINIMAL_TERMINAL_ROOT`, else `~/.minimal-terminal`.
fn unit_root(flag: Option<PathBuf>) -> Result<PathBuf, String> {
    flag.or_else(unit::default_root).ok_or_else(|| "$HOME is not set".to_string())
}

fn user_home() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

fn confirm(question: &str) -> Result<bool, String> {
    Ok(matches!(ask(&format!("{question} [y/N]"))?.to_ascii_lowercase().as_str(), "y" | "yes"))
}

/// `bot create [NAME] [--workdir DIR] [--agent claude|agy] [--model M] [--profile P]... [--link B]... [--root DIR] [--no-open]`
/// (#141): home, outbox, mailbox and manifest together; then ROLE.md and bot.yaml are opened in the running app.
fn create_cmd(args: &[String]) -> Result<(), String> {
    use std::io::IsTerminal;
    owner_only()?;
    let (mut name, mut workdir, mut root, mut open) = (None, None, None, true);
    let mut opts = unit_ops::CreateOpts::default();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--workdir" => workdir = Some(it.next().ok_or("--workdir needs a value")?.clone()),
            "--agent" => opts.agent_kind = it.next().ok_or("--agent needs a value")?.clone(),
            "--model" => opts.model = Some(it.next().ok_or("--model needs a value")?.clone()),
            "--profile" => opts.profiles.get_or_insert_with(Vec::new).push(it.next().ok_or("--profile needs a value")?.clone()),
            "--no-profiles" => opts.profiles = Some(Vec::new()),
            "--link" => opts.links.push(it.next().ok_or("--link needs a value")?.clone()),
            "--root" => root = Some(PathBuf::from(it.next().ok_or("--root needs a value")?)),
            "--no-open" => open = false,
            s if s.starts_with('-') => return Err(format!("unknown option `{s}`")),
            s if name.is_none() => name = Some(s.to_string()),
            s => return Err(format!("unexpected argument `{s}`")),
        }
    }
    let root = unit_root(root)?;
    let interactive = std::io::stdin().is_terminal();
    opts.name = match name {
        Some(n) => n,
        None => ask("bot name")?,
    };
    // An empty answer (or no question when not on a terminal) means a new empty workdir under the root.
    let workdir = match workdir {
        Some(w) => w,
        None if interactive => ask("workdir (~ ok, empty = a new one under the root's workdirs/)")?,
        None => String::new(),
    };
    if !workdir.trim().is_empty() {
        let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
        opts.workdir = Some(bot::resolve_workdir(&workdir, user_home().as_deref(), &cwd)?);
    }
    let c = unit_ops::create(&root, user_home().as_deref(), &opts)?;
    println!("created {}", c.home.display());
    println!("workdir {}{}", c.workdir.display(), if c.new_workdir { " (new)" } else { "" });
    for w in &c.warnings {
        eprintln!("{w}");
    }
    if !c.regenerated {
        eprintln!("note: .run/effective-grants.yaml was not regenerated (bot doctor reports errors above)");
    }
    let files = [c.home.join("ROLE.md"), c.home.join("bot.yaml")];
    let opened = open
        && app().is_ok_and(|(_, pane)| {
            let specs = files.iter().map(|f| FileSpec { path: f.to_string_lossy().into_owned(), line: None }).collect();
            send(&Request::open(specs, pane, false)).is_ok()
        });
    if !opened {
        println!("write the bot's role in {}", files[0].display());
    }
    println!("then: minimal-terminal bot run {}", opts.name);
    Ok(())
}

/// `bot rename OLD NEW [--root DIR]`: name, paths and the other manifests' `links` / `grants` together.
fn rename_cmd(args: &[String]) -> Result<(), String> {
    const USAGE: &str = "usage: bot rename <old> <new> [--root DIR]";
    owner_only()?;
    let (mut names, mut root) = (Vec::new(), None);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--root" => root = Some(PathBuf::from(it.next().ok_or("--root needs a value")?)),
            s if s.starts_with('-') => return Err(format!("unknown option `{s}`")),
            s => names.push(s.to_string()),
        }
    }
    let [old, new] = names.as_slice() else { return Err(USAGE.into()) };
    let r = unit_ops::rename(&unit_root(root)?, user_home().as_deref(), old, new)?;
    println!("renamed `{old}` to `{new}`");
    for n in &r.notes {
        println!("note: {n}");
    }
    if !r.regenerated {
        eprintln!("note: .run/effective-grants.yaml was not regenerated (run bot doctor)");
    }
    Ok(())
}

/// `bot delete NAME [--yes] [--fix-refs] [--root DIR]`: home, outbox and mailbox together (the workdir is never
/// touched). It first lists what in the other manifests still names the bot.
fn delete_cmd(args: &[String]) -> Result<(), String> {
    const USAGE: &str = "usage: bot delete <name> [--yes] [--fix-refs] [--root DIR]";
    owner_only()?;
    let (mut names, mut root, mut yes, mut fix) = (Vec::new(), None, false, false);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--yes" | "-y" => yes = true,
            "--fix-refs" => fix = true,
            "--root" => root = Some(PathBuf::from(it.next().ok_or("--root needs a value")?)),
            s if s.starts_with('-') => return Err(format!("unknown option `{s}`")),
            s => names.push(s.to_string()),
        }
    }
    let [name] = names.as_slice() else { return Err(USAGE.into()) };
    let root = unit_root(root)?;
    let refs = unit_ops::references(&root, name);
    if !refs.is_empty() {
        eprintln!("warning: other manifests still name `{name}`:");
        for r in &refs {
            eprintln!("  {}: {}", r.unit, r.what);
        }
        eprintln!("{}", if fix { "--fix-refs removes them." } else { "They stay and bot doctor will report them (--fix-refs removes them)." });
    }
    if !yes {
        let trash = bot::trash_dir();
        let q = format!("delete bot `{name}` (home, outbox, mailbox){}? The workdir is not touched.", if trash.is_some() { ", moved to the Trash" } else { " permanently" });
        if !confirm(&q)? {
            println!("cancelled");
            return Ok(());
        }
    }
    let r = unit_ops::delete(&root, user_home().as_deref(), name, bot::trash_dir().as_deref(), fix)?;
    match r.deleted {
        unit_ops::Deleted::Trashed(p) => println!("moved `{name}` to {}", p.display()),
        unit_ops::Deleted::Removed => println!("deleted `{name}`"),
    }
    if !r.regenerated {
        eprintln!("note: .run/effective-grants.yaml was not regenerated (run bot doctor)");
    }
    Ok(())
}

/// What a new effective list changes, per bot, and which running sessions must be restarted for it (#143).
fn print_changes(changes: &[profiles::Change]) {
    if changes.is_empty() {
        return;
    }
    println!("changes since the last list:");
    for c in changes {
        println!("  {}{}", c.unit, if c.needs_restart { "  (running sessions keep the old sandbox and rules: restart to apply)" } else { "" });
        for l in &c.lines {
            println!("    {l}");
        }
    }
    let restart: Vec<&str> = changes.iter().filter(|c| c.needs_restart).map(|c| c.unit.as_str()).collect();
    if !restart.is_empty() {
        println!("restart: {}", restart.join(", "));
    }
}

/// `bot profiles [init] [--root DIR]`: list the standard profiles and whether their files exist; `init` writes the
/// missing ones (never overwrites).
fn profiles_cmd(args: &[String]) -> i32 {
    const USAGE: &str = "usage: bot profiles [init] [--root DIR]";
    let (mut init, mut root) = (false, None);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "init" => init = true,
            "--root" => match it.next() {
                Some(v) => root = Some(PathBuf::from(v)),
                None => {
                    eprintln!("{USAGE}");
                    return 2;
                }
            },
            _ => {
                eprintln!("{USAGE}");
                return 2;
            }
        }
    }
    let Some(root) = root.or_else(unit::default_root) else {
        eprintln!("minimal-terminal bot profiles: $HOME is not set");
        return 2;
    };
    if init {
        match profiles::install_missing(&root) {
            Ok(done) if done.is_empty() => println!("all standard profiles exist"),
            Ok(done) => println!("wrote {} in {}", done.join(", "), root.join("system/profiles").display()),
            Err(e) => {
                eprintln!("minimal-terminal bot profiles: {e}");
                return 1;
            }
        }
        return 0;
    }
    for n in profiles::STANDARD {
        let state = if profiles::profile_path(&root, n).exists() { "present" } else { "missing (bot profiles init)" };
        let default = if profiles::DEFAULT_PROFILES.contains(&n) { " [default for new bots]" } else { "" };
        println!("{n}\t{state}{default}");
    }
    0
}

/// `bot system init | lock | task | conversation ...`: the system unit's shared places (#145). `--as BOT` names the bot
/// acting (checked against its grants); without it the caller is the owner, which a bot session may not be.
fn shared_cmd(group: &str, args: &[String]) -> i32 {
    match shared_run(group, args) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("minimal-terminal bot {group}: {e}");
            2
        }
    }
}

fn shared_run(group: &str, args: &[String]) -> Result<i32, String> {
    use crate::unit::Verb;
    let (mut pos, mut root, mut who, mut ttl, mut token, mut state, mut tail) = (Vec::new(), None, None, shared::DEFAULT_TTL_SECS, None, None, None);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut val = |what: &str| it.next().cloned().ok_or(format!("{what} needs a value"));
        match a.as_str() {
            "--root" => root = Some(PathBuf::from(val("--root")?)),
            "--as" => who = Some(val("--as")?),
            "--ttl" => ttl = val("--ttl")?.parse().map_err(|_| "--ttl: seconds as a number".to_string())?,
            "--token" => token = Some(val("--token")?),
            "--state" => state = Some(val("--state")?),
            "--tail" => tail = Some(val("--tail")?.parse::<usize>().map_err(|_| "--tail: a number".to_string())?),
            s if s.starts_with("--") => return Err(format!("unknown option `{s}`")),
            _ => pos.push(a.clone()),
        }
    }
    let root = unit_root(root)?;
    let who = match who {
        Some(w) => w,
        None if std::env::var_os(bot::ENV_BOT_SESSION).is_some() => return Err("--as BOT is needed inside a bot session".into()),
        None => unit::OWNER.to_string(),
    };
    let home = user_home();
    let need = |place: &str, verb: Verb| shared::authorize(&root, home.as_deref(), &who, place, verb);
    let now = delivery::now_ms();
    let sub = pos.first().map(String::as_str).unwrap_or("");
    let arg = |i: usize, what: &str| pos.get(i).cloned().ok_or(format!("{what} is missing"));
    match (group, sub) {
        ("system", "init") => {
            let wrote = shared::ensure_system(&root)?;
            println!("{}", if wrote { "wrote system/bot.yaml and made the shared places" } else { "system/bot.yaml exists; shared places checked" });
        }
        ("lock", "acquire") => {
            need(shared::LOCKS, Verb::Lock)?;
            match shared::lock_acquire(&root, &arg(1, "RESOURCE")?, &who, u128::from(ttl) * 1000, now)? {
                shared::Acquire::Got(l) => println!("acquired {} (generation {}) until {}\ntoken: {}", l.resource, l.generation, delivery::iso8601(l.expires_ms), l.token),
                shared::Acquire::Held(l) => {
                    eprintln!("held by {} until {}", l.owner, delivery::iso8601(l.expires_ms));
                    return Ok(1);
                }
            }
        }
        ("lock", "renew") => {
            need(shared::LOCKS, Verb::Lock)?;
            let l = shared::lock_renew(&root, &arg(1, "RESOURCE")?, token.as_deref().ok_or("--token is needed")?, u128::from(ttl) * 1000, now)?;
            println!("renewed {} until {}", l.resource, delivery::iso8601(l.expires_ms));
        }
        ("lock", "release") => {
            need(shared::LOCKS, Verb::Lock)?;
            shared::lock_release(&root, &arg(1, "RESOURCE")?, token.as_deref().ok_or("--token is needed")?)?;
            println!("released");
        }
        ("lock", "status") => {
            need(shared::LOCKS, Verb::Read)?;
            match shared::lock_status(&root, &arg(1, "RESOURCE")?)? {
                Some(l) if l.live(now) => println!("held by {} until {} (generation {})", l.owner, delivery::iso8601(l.expires_ms), l.generation),
                Some(l) => println!("free (last held by {}, generation {})", l.owner, l.generation),
                None => println!("free"),
            }
        }
        ("task", "add") => {
            need(shared::TASKS, Verb::Create)?;
            let id = shared::task_add(&root, &who, &arg(1, "TITLE")?, &pos[2..].join(" "), now)?;
            println!("{id}");
        }
        ("task", "list") => {
            need(shared::TASKS, Verb::Read)?;
            for t in shared::task_list(&root, state.as_deref()) {
                println!("{}\t{}\t{}\t{}", t.id, t.state, if t.assignee.is_empty() { "-" } else { &t.assignee }, t.title);
            }
        }
        ("task", "move") => {
            need(shared::TASKS, Verb::Write)?;
            let t = shared::task_move(&root, &arg(1, "ID")?, &arg(2, "STATE")?, &who)?;
            println!("{} is now {}{}", t.id, t.state, if t.assignee.is_empty() { String::new() } else { format!(" ({})", t.assignee) });
        }
        ("conversation", "append") => {
            need(shared::CONVERSATIONS, Verb::Append)?;
            shared::conversation_append(&root, &arg(1, "NAME")?, &who, &pos[2..].join(" "), now)?;
            println!("appended");
        }
        ("conversation", "show") => {
            need(shared::CONVERSATIONS, Verb::Read)?;
            print!("{}", shared::conversation_read(&root, &arg(1, "NAME")?, tail)?);
        }
        _ => return Err(format!("usage: bot {group} <subcommand> (see `minimal-terminal bot`)")),
    }
    Ok(0)
}

/// `bot settings --bot NAME [--session S] [--root DIR]`: the generated `--settings` JSON (#140).
fn settings_cmd(args: &[String]) -> i32 {
    const USAGE: &str = "usage: bot settings --bot NAME [--session S] [--root DIR]";
    let (mut name, mut session, mut root) = (None, None, None);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match (a.as_str(), it.next()) {
            ("--bot", Some(v)) => name = Some(v.clone()),
            ("--session", Some(v)) => session = Some(v.clone()),
            ("--root", Some(v)) => root = Some(PathBuf::from(v)),
            _ => {
                eprintln!("{USAGE}");
                return 2;
            }
        }
    }
    let (Some(name), Some(root)) = (name, root.or_else(unit::default_root)) else {
        eprintln!("{USAGE}");
        return 2;
    };
    let session = session.unwrap_or_else(|| format!("mt-bot-{name}-01"));
    let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("minimal-terminal"));
    let home = std::env::var_os("HOME").map(PathBuf::from);
    match unit_settings::build_for(&root, home.as_deref(), &exe, &name, &session) {
        Ok(v) => {
            println!("{}", serde_json::to_string_pretty(&v).unwrap_or_default());
            0
        }
        Err(e) => {
            eprintln!("minimal-terminal bot settings: {e}");
            1
        }
    }
}

/// PreToolUse hook (`Bash`): the tool call arrives as JSON on stdin. Exit 2 (reason on stderr, which claude shows to
/// the model) when a `bot send` is chained with other commands; anything unreadable passes (a hook must not stall claude).
fn guard_send_cmd() -> i32 {
    let mut input = String::new();
    if std::io::Read::read_to_string(&mut std::io::stdin().lock(), &mut input).is_err() {
        return 0;
    }
    let command = serde_json::from_str::<serde_json::Value>(&input)
        .ok()
        .and_then(|v| v["tool_input"]["command"].as_str().map(str::to_string))
        .unwrap_or_default();
    match unit_settings::guard_send(&command) {
        Some(reason) => {
            eprintln!("{reason}");
            2
        }
        None => 0,
    }
}

/// `bot inbox [--all] [--root DIR]` (the owner, from a pane): print what bots wrote to the owner and move it to `delivered/`.
fn inbox_cmd(args: &[String]) -> i32 {
    const USAGE: &str = "usage: bot inbox [--all] [--root DIR]";
    let (mut all, mut root) = (false, None);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--all" => all = true,
            "--root" => match it.next() {
                Some(v) => root = Some(PathBuf::from(v)),
                None => {
                    eprintln!("{USAGE}");
                    return 2;
                }
            },
            _ => {
                eprintln!("{USAGE}");
                return 2;
            }
        }
    }
    let Some(root) = root.or_else(unit::default_root) else {
        eprintln!("minimal-terminal bot inbox: $HOME is not set");
        return 2;
    };
    let pane = std::env::var(ENV_PANE).ok().and_then(|p| p.parse::<u64>().ok());
    let got = delivery::owner_inbox(&root, pane, all);
    if got.is_empty() {
        println!("no new messages from bots");
    }
    for (from, path) in got {
        println!("{}", delivery::reply_line(&from, &path));
    }
    0
}

/// `bot unread --bot NAME [--root DIR]`: print the messages waiting in `mailbox/<bot>/pending/` and move them to
/// `delivered/`. For the SessionStart hook (hooks are not sandboxed, so this may write the mailbox). Prints nothing
/// when there is nothing.
fn unread_cmd(args: &[String]) -> i32 {
    let (mut bot_name, mut root) = (None, None);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match (a.as_str(), it.next()) {
            ("--bot", Some(v)) => bot_name = Some(v.clone()),
            ("--root", Some(v)) => root = Some(PathBuf::from(v)),
            _ => {
                eprintln!("usage: bot unread --bot NAME [--root DIR]");
                return 2;
            }
        }
    }
    let bot_name = bot_name.or_else(|| std::env::var(bot::ENV_BOT).ok().filter(|b| !b.is_empty()));
    let (Some(bot_name), Some(root)) = (bot_name, root.or_else(unit::default_root)) else {
        eprintln!("usage: bot unread --bot NAME [--root DIR]");
        return 2;
    };
    let got = delivery::take_unread(&root, &bot_name);
    if !got.is_empty() {
        println!("未読メッセージが {} 件あります:", got.len());
        for (from, path) in got {
            println!("{}", delivery::mention_line(&from, &path));
        }
    }
    0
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

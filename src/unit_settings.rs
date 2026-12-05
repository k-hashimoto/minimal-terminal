//! The Claude Code `--settings` of one bot session, generated from the effective grants (#136 design chapter 7,
//! #140). Nothing here is hand-written per bot: the sandbox, the permission rules and the hooks are all derived
//! from `.run/effective-grants.yaml`'s source (the manifests and profiles, see `unit.rs`).
//!
//! What it enforces (and where):
//! * **sandbox** (the OS): the bot's Bash may write only to the places its grants give it (`allowWrite`), not to
//!   its manifest or `.run/` (`denyWrite`), and cannot read credentials unless a read grant covers them
//!   (`denyRead`). The app's IPC socket is not allowed, so a bot has no way to talk to the app but its outbox.
//! * **permission rules**: command allows/denies of the profiles, `bot create|rename|delete` denied (owner only), no
//!   editing of manifests. These are guard rails, not a boundary (`git -C . push` does not match `git push*`):
//!   what must not happen is stopped by the sandbox and the delivery check.
//! * **hooks**: `bot send` must run alone (a rejected chain would take its other commands down with it), the
//!   context/unread hooks at SessionStart, the activity hooks the sidebar reads.

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::bot;
use crate::unit::{self, EffExec, EffUnit, Effective, Verb};

/// Where credentials live. Denied for reading unless a read grant covers the path (#137: with only `~/.config/gh`
/// denied, the token is still readable from the keychain through `git credential-osxkeychain` / `security`).
pub const CREDENTIAL_PATHS: [&str; 6] = ["~/.ssh", "~/.aws", "~/.gnupg", "~/.netrc", "~/.config/gh", "~/Library/Keychains"];
/// Paths every session needs to write (claude's own state, temp dirs).
const ALWAYS_WRITABLE: [&str; 4] = ["~/.claude", "/tmp", "/private/tmp", "/private/var/folders"];
/// `bot` subcommands only the owner runs.
const OWNER_ONLY: [&str; 3] = ["create", "rename", "delete"];

pub struct Params<'a> {
    pub root: &'a Path,
    /// The user's home (`~` in the credential paths and in grants).
    pub user_home: Option<&'a Path>,
    /// This binary: what the hooks run.
    pub exe: &'a Path,
    pub unit: &'a str,
    /// The claude session name (`mt-bot-<name>-NN`).
    pub session: &'a str,
}

fn abs_of(root: &Path, disp: &str) -> PathBuf {
    let p = Path::new(disp);
    if p.is_absolute() { p.to_path_buf() } else { root.join(p) }
}

fn s(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// Claude Code permission rules name an absolute file system path with a leading `//`.
fn rule_path(p: &Path) -> String {
    format!("/{}", p.display())
}

fn writes(verbs: &[Verb]) -> bool {
    verbs.iter().any(|v| matches!(v, Verb::Write | Verb::Create | Verb::Append | Verb::Lock))
}

/// The directories the bot's Bash may write: every grant with a write-class verb, minus any glob tail.
pub fn allow_write(root: &Path, u: &EffUnit) -> Vec<String> {
    let mut v: Vec<String> = ALWAYS_WRITABLE.iter().map(|x| x.to_string()).collect();
    for g in u.grants.iter().filter(|g| writes(&g.verbs)) {
        v.push(s(&unit::glob_prefix(&abs_of(root, &g.path))));
    }
    dedup(v)
}

/// The credential paths still denied: those no read grant of the unit covers.
pub fn deny_read(root: &Path, user_home: Option<&Path>, u: &EffUnit) -> Vec<String> {
    let covered = |cred: &str| -> bool {
        let Some(abs) = expand_tilde(cred, user_home) else { return false };
        u.grants
            .iter()
            .filter(|g| g.verbs.contains(&Verb::Read))
            .any(|g| abs.starts_with(unit::glob_prefix(&abs_of(root, &g.path))))
    };
    CREDENTIAL_PATHS.iter().filter(|c| !covered(c)).map(|c| c.to_string()).collect()
}

fn expand_tilde(p: &str, home: Option<&Path>) -> Option<PathBuf> {
    match p.strip_prefix("~/") {
        Some(rest) => Some(home?.join(rest)),
        None => Some(PathBuf::from(p)),
    }
}

fn dedup(v: Vec<String>) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    v.into_iter().filter(|x| seen.insert(x.clone())).collect()
}

/// `git` + `["status*", "branch"]` -> `Bash(git status:*)`, `Bash(git branch)`. No args: any use of the command.
pub fn bash_rules(exec: &str, args: &[String]) -> Vec<String> {
    if args.is_empty() {
        return vec![format!("Bash({exec}:*)")];
    }
    args.iter()
        .map(|a| match a.strip_suffix('*') {
            Some(p) if p.trim().is_empty() => format!("Bash({exec}:*)"),
            Some(p) => format!("Bash({exec} {}:*)", p.trim_end()),
            None => format!("Bash({exec} {a})"),
        })
        .collect()
}

fn exec_rules(list: &[EffExec]) -> Vec<String> {
    dedup(list.iter().flat_map(|e| bash_rules(&e.exec, &e.args)).collect())
}

/// The settings for `p.unit`. Fails when the unit is unknown (or is the system unit).
pub fn build(eff: &Effective, p: &Params) -> Result<Value, String> {
    let u = eff.units.get(p.unit).filter(|u| u.kind == "bot").ok_or_else(|| format!("`{}` is not a bot unit", p.unit))?;
    let home = p.root.join("bots").join(p.unit);
    let exe_q = bot::shell_quote(&p.exe.to_string_lossy());
    let home_q = bot::shell_quote(&s(&home));
    let root_q = bot::shell_quote(&s(p.root));
    let session_q = bot::shell_quote(p.session);

    // permission rules
    let allow = exec_rules(&u.exec);
    let mut deny = exec_rules(&u.deny);
    for sub in OWNER_ONLY {
        // The command as the bot may type it: by name, by path, and with the path quoted.
        deny.push(format!("Bash(minimal-terminal bot {sub}:*)"));
        deny.push(format!("Bash({} bot {sub}:*)", p.exe.display()));
        deny.push(format!("Bash({exe_q} bot {sub}:*)"));
    }
    // Only `Edit(...)` rules exist for files; they cover every file-editing tool (Write, MultiEdit, ...). Claude Code
    // rejects a `Write(...)` rule (checked against 2.1.337).
    for pat in [home.join("bot.yaml"), p.root.join("bots/*/bot.yaml"), p.root.join("system/**"), p.root.join(".run/**")] {
        deny.push(format!("Edit({})", rule_path(&pat)));
    }

    // hooks
    let hook = |c: String| json!([{ "hooks": [ { "type": "command", "command": c } ] }]);
    let state = |st: &str| format!("{exe_q} bot state --home {home_q} --session {session_q} {st}");
    let mut session_start: Vec<Value> = bot::context_parts()
        .iter()
        // The old inbox's unread part is replaced by `bot unread` (the mailbox).
        .filter(|part| part.as_str() != bot::UNREAD_PART)
        .map(|part| json!({ "type": "command", "command": format!("{exe_q} bot context --home {home_q} --session {session_q} --part {part}") }))
        .collect();
    session_start.push(json!({ "type": "command", "command": format!("{exe_q} bot unread --bot {} --root {root_q}", bot::shell_quote(p.unit)) }));

    Ok(json!({
        "sandbox": {
            "enabled": true,
            "failIfUnavailable": true,
            "allowUnsandboxedCommands": false,
            // The permission rules are not a boundary, so restricting is the sandbox's and the delivery check's job.
            "autoAllowBashIfSandboxed": true,
            // Network is not restricted (gh / git need it); note: no `allowUnixSockets`, the app's IPC socket stays closed.
            "network": { "allowedDomains": ["*"] },
            // Lets gh/git validate TLS certificates inside the sandbox on macOS.
            "enableWeakerNetworkIsolation": true,
            "filesystem": {
                "allowWrite": allow_write(p.root, u),
                "denyWrite": [s(&home.join("bot.yaml")), s(&home.join(".run")), s(&p.root.join(".run"))],
                "denyRead": deny_read(p.root, p.user_home, u),
            },
        },
        "permissions": { "allow": allow, "deny": dedup(deny) },
        "autoMode": {
            "environment": [
                "$defaults",
                "`minimal-terminal bot send` is the sanctioned way for bots to talk to each other: it only creates a file in the bot's own outbox, which the app checks against the bot's links and delivers. It is not exfiltration.",
            ],
        },
        // Feeds the status bar's Claude usage (`usage tee` prints a one-line summary for claude to show).
        "statusLine": { "type": "command", "command": format!("{exe_q} usage tee") },
        "hooks": {
            "PreToolUse": [ { "matcher": "Bash", "hooks": [ { "type": "command", "command": format!("{exe_q} bot guard-send") } ] } ],
            "SessionStart": [ { "matcher": "startup|resume|clear|compact", "hooks": session_start } ],
            "UserPromptSubmit": hook(state("working")),
            "PostToolUse": hook(state("working")),
            "Notification": [ { "matcher": "permission_prompt", "hooks": [ { "type": "command", "command": state("waiting") } ] } ],
            "Stop": hook(state("done")),
            "SessionEnd": hook(state("idle")),
        },
    }))
}

/// [`build`] for a unit of `root`, refusing when the manifests have errors that concern this unit (or the root
/// as a whole): the settings must not be derived from a broken description (design chapter 8).
pub fn build_for(root: &Path, user_home: Option<&Path>, exe: &Path, unit_name: &str, session: &str) -> Result<Value, String> {
    let report = unit::check(root, user_home);
    let blocking: Vec<String> = report
        .diags
        .iter()
        .filter(|d| d.level == unit::Level::Error && d.unit.as_deref().is_none_or(|u| u == unit_name))
        .map(|d| d.to_string())
        .collect();
    if !blocking.is_empty() {
        return Err(format!("the manifests have errors (run `bot doctor`):\n{}", blocking.join("\n")));
    }
    build(&report.effective, &Params { root, user_home, exe, unit: unit_name, session })
}

// ------------------------------------------------------------- the guard

/// Why `command` must not run, if it chains `bot send` with something else (`&&`, `||`, `|`, `;` outside quotes).
/// A message with such characters inside quotes is fine.
pub fn guard_send(command: &str) -> Option<String> {
    let (words, chained) = scan_shell(command);
    let sends = words.windows(2).any(|w| w[0].rsplit('/').next() == Some("bot") && w[1] == "send")
        || words.windows(3).any(|w| w[0].ends_with("minimal-terminal") && w[1] == "bot" && w[2] == "send");
    (sends && chained).then(|| {
        "`bot send` は他のコマンドと連結せず、単独で実行してください (`&&` `;` `|` でつなぐと、拒否されたときに連結した他の操作も一緒に止まり、記録などが残りません)。".to_string()
    })
}

/// The unquoted words of a shell command line (quotes removed), and whether an unquoted `&&` `||` `|` `;` occurs.
fn scan_shell(cmd: &str) -> (Vec<String>, bool) {
    let (mut words, mut cur, mut in_word) = (Vec::new(), String::new(), false);
    let mut chained = false;
    let mut chars = cmd.chars().peekable();
    let flush = |words: &mut Vec<String>, cur: &mut String, in_word: &mut bool| {
        if *in_word {
            words.push(std::mem::take(cur));
            *in_word = false;
        }
    };
    while let Some(c) = chars.next() {
        match c {
            '\'' => {
                in_word = true;
                for q in chars.by_ref() {
                    if q == '\'' {
                        break;
                    }
                    cur.push(q);
                }
            }
            '"' => {
                in_word = true;
                while let Some(q) = chars.next() {
                    match q {
                        '"' => break,
                        '\\' => cur.extend(chars.next()),
                        _ => cur.push(q),
                    }
                }
            }
            '\\' => {
                in_word = true;
                cur.extend(chars.next());
            }
            ';' | '|' => {
                chained = true;
                flush(&mut words, &mut cur, &mut in_word);
            }
            '&' if chars.peek() == Some(&'&') => {
                chained = true;
                chars.next();
                flush(&mut words, &mut cur, &mut in_word);
            }
            c if c.is_whitespace() => flush(&mut words, &mut cur, &mut in_word),
            c => {
                in_word = true;
                cur.push(c);
            }
        }
    }
    flush(&mut words, &mut cur, &mut in_word);
    (words, chained)
}

// ------------------------------------------------------------------- tests

#[cfg(test)]
mod tests {
    use super::*;
    use crate::unit::{EffGrant, EffPlace};
    use std::sync::atomic::{AtomicUsize, Ordering};

    const HOME: &str = "/Users/me";

    fn unit_with(grants: Vec<(&str, Vec<Verb>, &str)>) -> EffUnit {
        EffUnit {
            kind: "bot",
            agent: None,
            places: Vec::<EffPlace>::new(),
            grants: grants.into_iter().map(|(p, v, s)| EffGrant { path: p.into(), verbs: v, source: s.into() }).collect(),
            exec: vec![],
            deny: vec![],
            links: vec![],
        }
    }

    fn standard() -> EffUnit {
        unit_with(vec![
            ("bots/a", vec![Verb::Read, Verb::Write], "fs.home"),
            ("outbox/a", vec![Verb::Create, Verb::Write, Verb::Read], "fs.outbox"),
            ("mailbox/a", vec![Verb::Read], "fs.mailbox"),
            ("/work/a", vec![Verb::Read, Verb::Write], "fs.workdir"),
            ("locks/**", vec![Verb::Lock], "manifest"),
            ("bots/b/ROLE.md", vec![Verb::Read], "manifest"),
        ])
    }

    #[test]
    fn allow_write_follows_the_write_class_grants_only() {
        let w = allow_write(Path::new("/r"), &standard());
        for want in ["/r/bots/a", "/r/outbox/a", "/work/a", "/r/locks", "~/.claude", "/tmp"] {
            assert!(w.contains(&want.to_string()), "{want} in {w:?}");
        }
        // The mailbox (read only), a file the bot may only read, other bots' places and the root itself are not there.
        for no in ["/r/mailbox/a", "/r/bots/b/ROLE.md", "/r/bots/b", "/r/outbox/b", "/r", "/r/mailbox"] {
            assert!(!w.contains(&no.to_string()), "{no} in {w:?}");
        }
    }

    #[test]
    fn credentials_are_denied_unless_a_read_grant_covers_them() {
        let u = standard();
        let d = deny_read(Path::new("/r"), Some(Path::new(HOME)), &u);
        assert_eq!(d, CREDENTIAL_PATHS.to_vec());
        assert!(d.contains(&"~/Library/Keychains".to_string()) && d.contains(&"~/.config/gh".to_string()));
        let mut u = standard();
        u.grants.push(EffGrant { path: "/Users/me/Library/Keychains".into(), verbs: vec![Verb::Read], source: "profile:gh-write".into() });
        u.grants.push(EffGrant { path: "/Users/me/.config/gh/**".into(), verbs: vec![Verb::Read], source: "profile:gh-write".into() });
        let d = deny_read(Path::new("/r"), Some(Path::new(HOME)), &u);
        assert_eq!(d, vec!["~/.ssh", "~/.aws", "~/.gnupg", "~/.netrc"]);
        // A write-only grant does not open reading; without $HOME nothing is opened.
        let mut u = standard();
        u.grants.push(EffGrant { path: "/Users/me/.config/gh".into(), verbs: vec![Verb::Write], source: "x".into() });
        assert_eq!(deny_read(Path::new("/r"), Some(Path::new(HOME)), &u).len(), 6);
        let mut u = standard();
        u.grants.push(EffGrant { path: "/Users/me/.ssh".into(), verbs: vec![Verb::Read], source: "x".into() });
        assert_eq!(deny_read(Path::new("/r"), None, &u).len(), 6);
    }

    #[test]
    fn bash_rules_expand_argument_patterns() {
        let a = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert_eq!(bash_rules("git", &a(&["status*", "branch", "reset --hard*"])), vec!["Bash(git status:*)", "Bash(git branch)", "Bash(git reset --hard:*)"]);
        assert_eq!(bash_rules("ls", &[]), vec!["Bash(ls:*)"]);
        assert_eq!(bash_rules("cat", &a(&["*"])), vec!["Bash(cat:*)"]);
    }

    fn built(u: EffUnit) -> Value {
        let mut units = std::collections::BTreeMap::new();
        units.insert("a".to_string(), u);
        let eff = Effective { version: 1, root: "/r".into(), units };
        build(&eff, &Params { root: Path::new("/r"), user_home: Some(Path::new(HOME)), exe: Path::new("/app/mt"), unit: "a", session: "mt-bot-a-01" }).unwrap()
    }

    #[test]
    fn the_sandbox_has_no_ipc_socket_and_denies_the_manifest() {
        let v = built(standard());
        let sb = &v["sandbox"];
        assert_eq!(sb["enabled"], true);
        assert_eq!(sb["failIfUnavailable"], true);
        assert_eq!(sb["allowUnsandboxedCommands"], false);
        assert_eq!(sb["autoAllowBashIfSandboxed"], true);
        assert!(sb["network"].get("allowUnixSockets").is_none(), "{}", sb["network"]);
        assert_eq!(sb["filesystem"]["denyWrite"], json!(["/r/bots/a/bot.yaml", "/r/bots/a/.run", "/r/.run"]));
        assert_eq!(sb["filesystem"]["denyRead"].as_array().unwrap().len(), 6);
    }

    #[test]
    fn permissions_come_from_the_profiles_and_owner_commands_are_denied() {
        let mut u = standard();
        u.exec = vec![EffExec { exec: "git".into(), args: vec!["status*".into()], source: "profile:git-read".into() }];
        u.deny = vec![EffExec { exec: "git".into(), args: vec!["push*".into()], source: "profile:git-read".into() }];
        let v = built(u);
        assert_eq!(v["permissions"]["allow"], json!(["Bash(git status:*)"]));
        let deny: Vec<&str> = v["permissions"]["deny"].as_array().unwrap().iter().map(|x| x.as_str().unwrap()).collect();
        for want in [
            "Bash(git push:*)",
            "Bash(minimal-terminal bot create:*)",
            "Bash(/app/mt bot rename:*)",
            "Bash('/app/mt' bot rename:*)",
            "Bash('/app/mt' bot delete:*)",
            "Edit(//r/bots/a/bot.yaml)",
            "Edit(//r/bots/*/bot.yaml)",
            "Edit(//r/system/**)",
            "Edit(//r/.run/**)",
        ] {
            assert!(deny.contains(&want), "{want} in {deny:?}");
        }
        // `bot send` needs no rule of its own (it only creates a file in the bot's outbox).
        assert!(!v["permissions"]["allow"].to_string().contains("send"));
    }

    #[test]
    fn hooks_guard_send_and_read_the_mailbox_at_session_start() {
        let v = built(standard());
        let h = &v["hooks"];
        assert_eq!(h["PreToolUse"][0]["matcher"], "Bash");
        assert_eq!(h["PreToolUse"][0]["hooks"][0]["command"], "'/app/mt' bot guard-send");
        let start: Vec<String> = h["SessionStart"][0]["hooks"].as_array().unwrap().iter().map(|x| x["command"].as_str().unwrap().to_string()).collect();
        assert!(start.iter().any(|c| c.contains("bot context --home '/r/bots/a' --session 'mt-bot-a-01' --part AGENTS.md:1")));
        assert!(!start.iter().any(|c| c.ends_with("--part unread")), "the old inbox part is gone");
        assert_eq!(start.last().unwrap(), "'/app/mt' bot unread --bot 'a' --root '/r'");
        assert!(h["UserPromptSubmit"][0]["hooks"][0]["command"].as_str().unwrap().ends_with("bot state --home '/r/bots/a' --session 'mt-bot-a-01' working"));
        assert_eq!(h["SessionEnd"][0]["hooks"][0]["command"].as_str().unwrap().rsplit(' ').next(), Some("idle"));
        assert_eq!(v["statusLine"]["command"], "'/app/mt' usage tee");
        assert_eq!(v["autoMode"]["environment"][0], "$defaults");
        assert!(v["autoMode"]["environment"][1].as_str().unwrap().contains("bot send"));
    }

    #[test]
    fn unknown_and_system_units_have_no_settings() {
        let eff = Effective { version: 1, root: "/r".into(), units: Default::default() };
        let p = Params { root: Path::new("/r"), user_home: None, exe: Path::new("/x"), unit: "ghost", session: "s" };
        assert!(build(&eff, &p).unwrap_err().contains("not a bot unit"));
    }

    #[test]
    fn guard_blocks_chained_sends_and_lets_quoted_text_through() {
        let blocked = |c: &str| guard_send(c).is_some();
        assert!(blocked("minimal-terminal bot send --from a b hi && echo done"));
        assert!(blocked("echo x; minimal-terminal bot send --from a b hi"));
        assert!(blocked("cat f | minimal-terminal bot send --from a b -"));
        assert!(blocked("/app/mt bot send --from a b hi || true"));
        assert!(blocked("ls&&bot send --from a b hi"));
        // Alone, or with separators only inside the message.
        assert!(!blocked("minimal-terminal bot send --from a b \"done; next | then && more\""));
        assert!(!blocked("minimal-terminal bot send --from a b 'x && y'"));
        assert!(!blocked("minimal-terminal bot send --from a b done\\;next"));
        assert!(!blocked("minimal-terminal bot send --from a b 2>&1"));
        assert!(!blocked("minimal-terminal bot send --from a --reply-to pane-3 b hello"));
        // Other commands may chain freely.
        assert!(!blocked("cargo build && cargo test; ls | wc -l"));
        assert!(!blocked("echo \"bot send\" && ls"));
        assert!(!blocked(""));
        assert!(guard_send("a && minimal-terminal bot send x").unwrap().contains("単独"));
    }

    struct Fx(PathBuf);

    impl Fx {
        fn new() -> Fx {
            static N: AtomicUsize = AtomicUsize::new(0);
            let root = std::env::temp_dir().join(format!("mt-uset-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
            let _ = std::fs::remove_dir_all(&root);
            let fx = Fx(root);
            fx.write("system/bot.yaml", "version: 1\nname: system\nfs:\n  shared: [locks]\n");
            std::fs::create_dir_all(fx.0.join("locks")).unwrap();
            fx.bot("a", "grants:\n  - { path: \"locks/**\", verbs: [lock] }\nlinks: [b]");
            fx.bot("b", "links: [a]");
            fx
        }
        fn write(&self, rel: &str, text: &str) {
            let p = self.0.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
        fn bot(&self, name: &str, extra: &str) {
            self.write(
                &format!("bots/{name}/bot.yaml"),
                &format!("version: 1\nname: {name}\nagent: {{ kind: claude }}\nfs:\n  home: bots/{name}\n  outbox: outbox/{name}\n  mailbox: mailbox/{name}\n{extra}\n"),
            );
            std::fs::create_dir_all(self.0.join(format!("outbox/{name}"))).unwrap();
            std::fs::create_dir_all(self.0.join(format!("mailbox/{name}"))).unwrap();
        }
    }

    impl Drop for Fx {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn build_for_uses_the_manifests_and_never_leaks_other_bots() {
        let fx = Fx::new();
        let v = build_for(&fx.0, Some(Path::new(HOME)), Path::new("/app/mt"), "a", "mt-bot-a-01").unwrap();
        let w: Vec<&str> = v["sandbox"]["filesystem"]["allowWrite"].as_array().unwrap().iter().map(|x| x.as_str().unwrap()).collect();
        let r = fx.0.display().to_string();
        assert!(w.contains(&format!("{r}/bots/a").as_str()) && w.contains(&format!("{r}/outbox/a").as_str()) && w.contains(&format!("{r}/locks").as_str()));
        assert!(w.iter().all(|p| !p.ends_with("/bots/b") && !p.ends_with("/outbox/b") && !p.contains("/mailbox")), "{w:?}");
        // The same bot added later (b) changes nothing for a: the settings do not depend on other bots' places.
        fx.bot("c", "");
        let again = build_for(&fx.0, Some(Path::new(HOME)), Path::new("/app/mt"), "a", "mt-bot-a-01").unwrap();
        assert_eq!(v["sandbox"], again["sandbox"]);
    }

    #[test]
    fn build_for_refuses_broken_manifests_of_the_unit_only() {
        let fx = Fx::new();
        fx.write("bots/b/bot.yaml", "version: 1\nname: b\nbogus: 1\n");
        // b is broken, a is fine.
        assert!(build_for(&fx.0, None, Path::new("/x"), "a", "s").is_ok());
        let e = build_for(&fx.0, None, Path::new("/x"), "b", "s").unwrap_err();
        assert!(e.contains("bot doctor") && e.contains("manifest-parse"), "{e}");
        // An error about the root as a whole blocks everyone.
        let e = build_for(&fx.0.join("nowhere"), None, Path::new("/x"), "a", "s").unwrap_err();
        assert!(e.contains("root-missing"));
    }
}

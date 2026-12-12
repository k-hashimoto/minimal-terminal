//! The standard profiles (#136 design chapter 14, #143): named sets of grants shared by bots, in
//! `system/profiles/<name>.yaml`, and the report of what a change of the effective grants means for running bots.
//!
//! A profile is composed with the others by union; one `deny` anywhere wins for the whole bot; there is no
//! inheritance (a profile cannot name another one). Command rules are guard rails, not a boundary
//! (`git -C . push` does not match `git push*`): what must not happen is stopped by the sandbox, here by keeping the
//! credential stores (`unit::CREDENTIAL_PATHS`) unreadable for every bot whose profiles do not grant them.
//!
//! The credential grants are what separate the write profiles from the read ones: a bot with only `gh-read`
//! cannot authenticate `gh` (the token is in the keychain, which stays closed); the owner decides per bot which
//! write profile to add.

use std::collections::BTreeSet;
use std::path::Path;

use serde_yaml_ng::{Mapping, Value};

use crate::bot::unit::{ExecRule, Grant, Profile, ProfileGrant, Verb};
use crate::bot::unit::Effective;

/// Every standard profile, in the order they are listed.
pub const STANDARD: [&str; 6] = ["base", "git-read", "git-write", "git-push", "gh-read", "gh-write"];
/// What a new bot gets (GUI and `bot create`): `base` and the read-only `git-read` / `gh-read`. The write profiles
/// (`git-write`, `gh-write`, which also open `~/Library/Keychains` and `~/.config/gh` for reading) and `git-push`
/// are off until the owner adds them (#173).
pub const DEFAULT_PROFILES: [&str; 3] = ["base", "git-read", "gh-read"];
/// The profiles of the sample bots `mt-pdm` / `mt-dev`: they commit, push and open PRs.
pub const SAMPLE_PROFILES: [&str; 6] = ["base", "git-read", "git-write", "git-push", "gh-read", "gh-write"];

fn exec(cmd: &str, args: &[&str]) -> ProfileGrant {
    ProfileGrant::Exec(ExecRule { exec: cmd.to_string(), args: args.iter().map(|a| a.to_string()).collect() })
}

fn rule(cmd: &str, args: &[&str]) -> ExecRule {
    ExecRule { exec: cmd.to_string(), args: args.iter().map(|a| a.to_string()).collect() }
}

fn read(path: &str) -> ProfileGrant {
    ProfileGrant::Path(Grant { path: path.to_string(), verbs: vec![Verb::Read] })
}

/// What no profile lets through (design chapter 14, "破壊的な操作"): in every profile's `deny`.
fn destructive() -> Vec<ExecRule> {
    vec![
        rule(
            "git",
            &[
                "push --force*",
                "push -f*",
                "reset --hard*",
                "clean*",
                "branch -D*",
                // Rules are prefix matches, so the same push with the flag after the remote / branch needs its own
                // pattern. A `*` in the middle cannot use the `:*` form (Claude Code reads it literally and warns), so
                // `bash_rules` writes these as `Bash(git push * -f*)`. A test fixes the generated rule.
                // `push * :*` (delete by `:branch`) is left out: a rule ending in `:*` is always read as the legacy prefix form.
                "push * --force*",
                "push * -f*",
                "push * +*",
                "push --delete*",
                "push * --delete*",
            ],
        ),
        rule("gh", &["pr merge*", "repo delete*", "release delete*"]),
    ]
}

/// The standard profile `name`, if there is one.
pub fn standard(name: &str) -> Option<Profile> {
    let deny = destructive();
    let grants = match name {
        // The bot's own home, outbox, mailbox and workdir come from its manifest; this is the read-only toolbox.
        "base" => ["ls", "cat", "head", "tail", "wc", "grep", "rg", "pwd", "echo", "sort", "uniq", "diff", "stat", "file", "which", "date"]
            .iter()
            .map(|c| exec(c, &[]))
            .collect(),
        // No `push*` deny here: whether a bot may push is decided by `git-push` alone (a deny would win over it).
        "git-read" => vec![exec("git", &["status*", "diff*", "log*", "show*", "branch", "rev-parse*", "ls-files*"])],
        // `push` is deliberately not here: it needs its own profile, so a bot that may commit does not push by itself.
        "git-write" => vec![exec("git", &["add*", "commit*", "switch*", "fetch*", "pull*"]), read("~/Library/Keychains")],
        // The destructive pushes stay denied (`deny` above). Pushing over https needs the keychain.
        "git-push" => vec![exec("git", &["push*"]), read("~/Library/Keychains")],
        "gh-read" => vec![exec(
            "gh",
            &["pr view*", "pr list*", "pr diff*", "pr checks*", "issue view*", "issue list*", "repo view*", "run list*", "run view*"],
        )],
        "gh-write" => vec![
            exec("gh", &["issue create*", "issue edit*", "issue comment*", "pr create*", "pr edit*", "pr comment*"]),
            // gh reads its config from ~/.config/gh and the token from the keychain.
            read("~/.config/gh"),
            read("~/Library/Keychains"),
        ],
        _ => return None,
    };
    Some(Profile { name: name.to_string(), grants, deny })
}

fn s(v: &str) -> Value {
    Value::String(v.to_string())
}

fn rule_value(r: &ExecRule) -> Value {
    let mut m = Mapping::new();
    m.insert(s("exec"), s(&r.exec));
    if !r.args.is_empty() {
        m.insert(s("args"), Value::Sequence(r.args.iter().map(|a| s(a)).collect()));
    }
    Value::Mapping(m)
}

/// The profile as YAML (the file a profile is saved as).
pub fn profile_yaml(p: &Profile) -> String {
    let mut top = Mapping::new();
    top.insert(s("name"), s(&p.name));
    let grants: Vec<Value> = p
        .grants
        .iter()
        .map(|g| match g {
            ProfileGrant::Exec(r) => rule_value(r),
            ProfileGrant::Path(g) => {
                let mut m = Mapping::new();
                m.insert(s("path"), s(&g.path));
                m.insert(s("verbs"), serde_yaml_ng::to_value(&g.verbs).unwrap_or(Value::Null));
                Value::Mapping(m)
            }
        })
        .collect();
    if !grants.is_empty() {
        top.insert(s("grants"), Value::Sequence(grants));
    }
    if !p.deny.is_empty() {
        top.insert(s("deny"), Value::Sequence(p.deny.iter().map(rule_value).collect()));
    }
    serde_yaml_ng::to_string(&Value::Mapping(top)).unwrap_or_default()
}

pub fn profile_path(root: &Path, name: &str) -> std::path::PathBuf {
    root.join("system/profiles").join(format!("{name}.yaml"))
}

/// The standard profiles that have no file yet, as `(name, yaml)`.
pub fn missing(root: &Path) -> Vec<(String, String)> {
    STANDARD
        .iter()
        .filter(|n| !profile_path(root, n).exists())
        .filter_map(|n| standard(n).map(|p| (n.to_string(), profile_yaml(&p))))
        .collect()
}

/// `git-read.yaml` as it was before #162 (it denied every `push*`).
fn legacy_git_read_yaml() -> String {
    let p = Profile {
        name: "git-read".to_string(),
        grants: vec![exec("git", &["status*", "diff*", "log*", "show*", "branch", "rev-parse*", "ls-files*"])],
        deny: vec![
            rule("git", &["push --force*", "push -f*", "reset --hard*", "clean*", "branch -D*"]),
            rule("gh", &["pr merge*", "repo delete*", "release delete*"]),
            rule("git", &["push*"]),
        ],
    };
    profile_yaml(&p)
}

/// Bring an existing `git-read.yaml` up to the standard of #162 (no `push*` deny, so `git-push` can work).
/// Only a file that is exactly the old standard is replaced; an edited one is left alone. Returns what happened:
/// `Ok(true)` replaced, `Ok(false)` nothing to do (absent, or already without the deny), `Err(note)` edited and still
/// denying `push*`.
pub fn update_legacy_git_read(root: &Path) -> Result<bool, String> {
    let path = profile_path(root, "git-read");
    let Ok(text) = std::fs::read_to_string(&path) else { return Ok(false) };
    if text == legacy_git_read_yaml() {
        let new = standard("git-read").map(|p| profile_yaml(&p)).unwrap_or_default();
        std::fs::write(&path, new).map_err(|e| format!("{}: {e}", path.display()))?;
        return Ok(true);
    }
    let denies_push = serde_yaml_ng::from_str::<Profile>(&text)
        .is_ok_and(|p| p.deny.iter().any(|r| r.exec == "git" && r.args.iter().any(|a| a == "push*")));
    if denies_push {
        return Err(format!("{} was edited and still denies `git push*`, which cancels `git-push`: remove that line by hand", path.display()));
    }
    Ok(false)
}

/// Write the standard profiles that are missing (never overwrites a file: the owner may have changed it).
/// Returns the names written.
pub fn install_missing(root: &Path) -> Result<Vec<String>, String> {
    let dir = root.join("system/profiles");
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut done = Vec::new();
    for (name, yaml) in missing(root) {
        std::fs::write(profile_path(root, &name), yaml).map_err(|e| format!("{}: {e}", profile_path(root, &name).display()))?;
        done.push(name);
    }
    Ok(done)
}

// ------------------------------------------------------------------ changes

/// What changed for one unit between two effective-grants lists.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub unit: String,
    /// `+ ...` / `- ...` lines.
    pub lines: Vec<String>,
    /// A running session of this bot keeps its old sandbox and permission rules until restarted. (Its links apply at
    /// once: the delivery check reads the current ones every time.)
    pub needs_restart: bool,
}

/// One line per entry of `list` (a YAML sequence of maps) of `unit.key`, without the `source`, plus the source for
/// the display.
fn entries(unit: &Value, key: &str) -> Vec<(String, String)> {
    let Some(seq) = unit.get(key).and_then(Value::as_sequence) else { return vec![] };
    seq.iter()
        .filter_map(|e| {
            let get = |k: &str| e.get(k);
            let strs = |k: &str| get(k).and_then(Value::as_sequence).map(|v| v.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(",")).unwrap_or_default();
            let source = get("source").and_then(Value::as_str).unwrap_or("");
            let body = match (get("path").and_then(Value::as_str), get("exec").and_then(Value::as_str)) {
                (Some(p), _) => format!("{p} [{}]", strs("verbs")),
                (_, Some(c)) => format!("{c} {}", strs("args")).trim().to_string(),
                _ => return None,
            };
            Some((body, source.to_string()))
        })
        .collect()
}

fn set_diff(label: &str, old: &[(String, String)], new: &[(String, String)], out: &mut Vec<String>) -> bool {
    let (o, n): (BTreeSet<&str>, BTreeSet<&str>) = (old.iter().map(|x| x.0.as_str()).collect(), new.iter().map(|x| x.0.as_str()).collect());
    let mut changed = false;
    for (body, src) in old.iter().filter(|x| !n.contains(x.0.as_str())) {
        out.push(format!("- {label}: {body}{}", if src.is_empty() { String::new() } else { format!(" ({src})") }));
        changed = true;
    }
    for (body, src) in new.iter().filter(|x| !o.contains(x.0.as_str())) {
        out.push(format!("+ {label}: {body}{}", if src.is_empty() { String::new() } else { format!(" ({src})") }));
        changed = true;
    }
    changed
}

/// What the new effective list changes for the bots, compared with the text of the previous file (`None`: there was
/// none: every bot is new). Sandbox-relevant changes (grants, command rules, agent) need a restart of the running
/// session; links do not.
pub fn diff_effective(old_yaml: Option<&str>, new: &Effective) -> Vec<Change> {
    let new_v = serde_yaml_ng::to_value(new).unwrap_or(Value::Null);
    let old_v: Value = old_yaml.and_then(|t| serde_yaml_ng::from_str(t).ok()).unwrap_or(Value::Null);
    let units = |v: &Value| -> Vec<(String, Value)> {
        v.get("units")
            .and_then(Value::as_mapping)
            .map(|m| m.iter().filter_map(|(k, v)| Some((k.as_str()?.to_string(), v.clone()))).collect())
            .unwrap_or_default()
    };
    let (old_units, new_units) = (units(&old_v), units(&new_v));
    let find = |l: &[(String, Value)], n: &str| l.iter().find(|x| x.0 == n).map(|x| x.1.clone());
    let mut out = Vec::new();
    let mut names: Vec<&String> = old_units.iter().map(|x| &x.0).chain(new_units.iter().map(|x| &x.0)).collect();
    names.sort();
    names.dedup();
    for name in names {
        let (o, n) = (find(&old_units, name), find(&new_units, name));
        let kind = n.as_ref().or(o.as_ref()).and_then(|u| u.get("kind")).and_then(Value::as_str).unwrap_or("bot").to_string();
        match (o, n) {
            (None, Some(_)) => {
                if old_yaml.is_some() {
                    out.push(Change { unit: name.clone(), lines: vec![format!("+ new {kind}")], needs_restart: false });
                }
            }
            (Some(_), None) => out.push(Change { unit: name.clone(), lines: vec![format!("- removed {kind}")], needs_restart: false }),
            (Some(o), Some(n)) => {
                let mut lines = Vec::new();
                let mut restart = false;
                for key in ["grants", "exec", "deny"] {
                    restart |= set_diff(key, &entries(&o, key), &entries(&n, key), &mut lines);
                }
                if o.get("agent") != n.get("agent") {
                    let show = |v: &Value| v.get("agent").map(|a| format!("{}/{}", a.get("kind").and_then(Value::as_str).unwrap_or("?"), a.get("model").and_then(Value::as_str).unwrap_or("-"))).unwrap_or_else(|| "none".into());
                    lines.push(format!("~ agent: {} -> {}", show(&o), show(&n)));
                    restart = true;
                }
                let links = |v: &Value| -> Vec<(String, String)> { v.get("links").and_then(Value::as_sequence).map(|l| l.iter().filter_map(Value::as_str).map(|x| (x.to_string(), String::new())).collect()).unwrap_or_default() };
                set_diff("links", &links(&o), &links(&n), &mut lines);
                if !lines.is_empty() {
                    out.push(Change { unit: name.clone(), lines, needs_restart: restart });
                }
            }
            (None, None) => {}
        }
    }
    out
}

/// The notice for the owner after the effective grants changed: the running bots whose sandbox, rules or agent changed
/// keep the old ones until restarted (`open(bot)`: the bot has a session open). `None` when there is nothing to say.
pub fn restart_notice(changes: &[Change], open: &dyn Fn(&str) -> bool) -> Option<String> {
    let hit: Vec<&Change> = changes.iter().filter(|c| c.needs_restart && open(&c.unit)).collect();
    if hit.is_empty() {
        return None;
    }
    let parts: Vec<String> = hit
        .iter()
        .map(|c| {
            let first = c.lines.first().map(String::as_str).unwrap_or("");
            let more = if c.lines.len() > 1 { format!(" 他{}件", c.lines.len() - 1) } else { String::new() };
            format!("{} ({first}{more})", c.unit)
        })
        .collect();
    Some(format!("権限が変わりました。再起動で反映されます: {}", parts.join(", ")))
}

/// The bots whose grants or rules come from `source` (`profile:gh-write`, ...).
#[cfg(test)]
pub fn units_using(eff: &Effective, source: &str) -> Vec<String> {
    eff.units
        .iter()
        .filter(|(_, u)| u.grants.iter().any(|g| g.source == source) || u.exec.iter().chain(u.deny.iter()).any(|e| e.source == source))
        .map(|(n, _)| n.clone())
        .collect()
}

// ------------------------------------------------------------------- tests

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bot::unit::{self, EffUnit};
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct Fx(std::path::PathBuf);

    impl Fx {
        fn new() -> Fx {
            static N: AtomicUsize = AtomicUsize::new(0);
            let root = std::env::temp_dir().join(format!("mt-prof-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
            let _ = std::fs::remove_dir_all(&root);
            std::fs::create_dir_all(&root).unwrap();
            let fx = Fx(root);
            fx.write("system/bot.yaml", "version: 1\nname: system\nfs:\n  shared: [locks]\n");
            std::fs::create_dir_all(fx.0.join("locks")).unwrap();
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
        fn check(&self) -> unit::Report {
            unit::check(&self.0, Some(Path::new("/Users/me")))
        }
    }

    impl Drop for Fx {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn all_deny(p: &Profile) -> Vec<String> {
        p.deny.iter().flat_map(|r| r.args.iter().map(move |a| format!("{} {a}", r.exec))).collect()
    }

    #[test]
    fn every_standard_profile_exists_denies_the_destructive_and_round_trips() {
        for n in STANDARD {
            let p = standard(n).unwrap_or_else(|| panic!("{n}"));
            assert_eq!(p.name, n);
            let d = all_deny(&p);
            for must in ["git push --force*", "git reset --hard*", "gh pr merge*", "git clean*", "git branch -D*"] {
                assert!(d.contains(&must.to_string()), "{n}: {must} in {d:?}");
            }
            assert_eq!(serde_yaml_ng::from_str::<Profile>(&profile_yaml(&p)).unwrap(), p, "{n}");
        }
        assert!(standard("nope").is_none());
        // Every default is a standard profile (git-push is not one of them); whether a bot may push is decided by
        // `git-push` alone: no profile denies every push (a deny would win over the allow).
        assert!(DEFAULT_PROFILES.iter().all(|d| STANDARD.contains(d)));
        assert!(!DEFAULT_PROFILES.contains(&"git-push"));
        // No write profile by default (#173); the samples keep theirs.
        assert_eq!(DEFAULT_PROFILES, ["base", "git-read", "gh-read"]);
        assert!(SAMPLE_PROFILES.iter().all(|d| STANDARD.contains(d)));
        assert_eq!(STANDARD.len(), 6);
        for n in STANDARD {
            assert!(!all_deny(&standard(n).unwrap()).contains(&"git push*".to_string()), "{n}");
        }
    }

    #[test]
    fn only_the_write_profiles_open_credentials() {
        let reads = |n: &str| -> Vec<String> {
            standard(n)
                .unwrap()
                .grants
                .iter()
                .filter_map(|g| match g {
                    ProfileGrant::Path(g) => Some(g.path.clone()),
                    _ => None,
                })
                .collect()
        };
        for n in ["base", "git-read", "gh-read"] {
            assert!(reads(n).is_empty(), "{n}");
        }
        assert_eq!(reads("git-write"), vec!["~/Library/Keychains"]);
        assert_eq!(reads("git-push"), vec!["~/Library/Keychains"]);
        assert_eq!(reads("gh-write"), vec!["~/.config/gh", "~/Library/Keychains"]);
        // Only `git-push` pushes.
        for n in STANDARD {
            let p = standard(n).unwrap();
            let pushes = p.grants.iter().any(|g| matches!(g, ProfileGrant::Exec(r) if r.exec == "git" && r.args.iter().any(|a| a.starts_with("push"))));
            assert_eq!(pushes, n == "git-push", "{n}");
        }
    }

    #[test]
    fn install_missing_writes_only_what_is_absent() {
        let fx = Fx::new();
        fx.write("system/profiles/base.yaml", "name: base\ngrants:\n  - { exec: ls }\n");
        let done = install_missing(&fx.0).unwrap();
        assert_eq!(done, vec!["git-read", "git-write", "git-push", "gh-read", "gh-write"]);
        assert_eq!(std::fs::read_to_string(profile_path(&fx.0, "base")).unwrap(), "name: base\ngrants:\n  - { exec: ls }\n", "the owner's file is kept");
        assert!(install_missing(&fx.0).unwrap().is_empty());
        assert!(missing(&fx.0).is_empty());
        // The installed files are valid for doctor.
        fx.bot("a", "profiles: [base, git-read, git-write, git-push, gh-read, gh-write]");
        let r = fx.check();
        assert_eq!((r.errors(), r.warnings()), (0, 0), "{:?}", r.diags.iter().map(|d| d.to_string()).collect::<Vec<_>>());
    }

    fn effective_of(fx: &Fx, bot: &str) -> EffUnit {
        fx.check().effective.units.remove(bot).unwrap()
    }

    #[test]
    fn credential_grants_come_from_the_write_profiles_with_their_source() {
        let fx = Fx::new();
        install_missing(&fx.0).unwrap();
        fx.bot("reader", "profiles: [base, git-read, gh-read]");
        fx.bot("writer", "profiles: [base, git-read, gh-write, git-write]");
        let r = fx.check();
        assert_eq!(r.errors(), 0, "{:?}", r.diags.iter().map(|d| d.to_string()).collect::<Vec<_>>());
        let reader = &r.effective.units["reader"];
        let writer = &r.effective.units["writer"];
        assert!(!reader.grants.iter().any(|g| g.path.contains("Keychains") || g.path.contains(".config/gh")));
        let cred: Vec<(&str, &str)> = writer.grants.iter().filter(|g| g.source.starts_with("profile:")).map(|g| (g.path.as_str(), g.source.as_str())).collect();
        assert!(cred.contains(&("/Users/me/Library/Keychains", "profile:gh-write")), "{cred:?}");
        assert!(cred.contains(&("/Users/me/.config/gh", "profile:gh-write")));
        assert!(cred.contains(&("/Users/me/Library/Keychains", "profile:git-write")));
        // The composition is a union: the writer has the reader's rules too, and the destructive deny from every profile.
        assert!(writer.exec.iter().any(|e| e.exec == "git" && e.args.contains(&"status*".to_string()) && e.source == "profile:git-read"));
        assert!(writer.deny.iter().filter(|d| d.exec == "gh" && d.args.contains(&"pr merge*".to_string())).count() >= 4);
        // That reaches the sandbox: the reader keeps every credential store closed, the writer opens exactly those.
        let sb = |u: &EffUnit| crate::bot::unit_settings::deny_read(Path::new("/r"), Some(Path::new("/Users/me")), u);
        assert_eq!(sb(&effective_of(&fx, "reader")).len(), 6);
        assert_eq!(sb(&effective_of(&fx, "writer")), vec!["~/.ssh", "~/.aws", "~/.gnupg", "~/.netrc"]);
        assert_eq!(units_using(&r.effective, "profile:gh-write"), vec!["writer"]);
    }

    #[test]
    fn credentials_can_be_granted_for_reading_only_and_only_exactly() {
        let fx = Fx::new();
        fx.write("system/profiles/p.yaml", "name: p\ngrants:\n  - { path: ~/.ssh, verbs: [write] }\n  - { path: ~/.config, verbs: [read] }\n  - { path: ~/.aws/credentials, verbs: [read] }\n");
        fx.bot("a", "profiles: [p]\ngrants:\n  - { path: ~/.netrc, verbs: [read] }");
        let r = fx.check();
        let codes: Vec<&str> = r.diags.iter().map(|d| d.code).collect();
        assert!(codes.contains(&"grant-credential"), "{codes:?}");
        // `~/.config` is the parent of a credential store, not one: nobody owns it.
        assert!(codes.contains(&"grant-ownerless"), "{codes:?}");
        // A single file inside a store and a store itself (in the manifest) are fine.
        assert_eq!(codes.iter().filter(|c| c.starts_with("grant-")).count(), 2, "{codes:?}");
        let a = &r.effective.units["a"];
        assert!(a.grants.iter().any(|g| g.path == "/Users/me/.netrc" && g.source == "manifest"));
        // Without $HOME a `~` path cannot be resolved at all.
        let no_home = unit::check(&fx.0, None);
        assert!(no_home.diags.iter().any(|d| d.code == "grant-path" && d.message.contains("$HOME")), "{:?}", no_home.diags);
    }

    #[test]
    fn a_profile_cannot_name_another_profile() {
        let fx = Fx::new();
        fx.write("system/profiles/outer.yaml", "name: outer\nprofiles: [base]\n");
        fx.bot("a", "");
        assert!(fx.check().diags.iter().any(|d| d.code == "manifest-parse" && d.message.contains("outer.yaml")));
    }

    #[test]
    fn diff_lists_changes_per_bot_and_says_what_needs_a_restart() {
        let fx = Fx::new();
        install_missing(&fx.0).unwrap();
        fx.bot("a", "profiles: [base]\nlinks: [b]");
        fx.bot("b", "links: [a]");
        let old = fx.check().effective;
        let old_yaml = old.to_yaml();
        // Nothing changed: no changes.
        assert!(diff_effective(Some(&old_yaml), &old).is_empty());
        // A first list: every bot is new, which is not worth a message.
        assert!(diff_effective(None, &old).is_empty());
        // a gets gh-write, b gets a link to owner, c is new.
        fx.bot("a", "profiles: [base, gh-write]\nlinks: [b]");
        fx.bot("b", "links: [a, owner]");
        fx.bot("c", "");
        let new = fx.check().effective;
        let ch = diff_effective(Some(&old_yaml), &new);
        let by = |u: &str| ch.iter().find(|c| c.unit == u).unwrap_or_else(|| panic!("{u} in {ch:?}"));
        assert!(by("a").needs_restart);
        assert!(by("a").lines.iter().any(|l| l.starts_with("+ grants: /Users/me/Library/Keychains [read] (profile:gh-write)") || l.starts_with("+ grants: ") && l.contains("Keychains")), "{:?}", by("a").lines);
        assert!(by("a").lines.iter().any(|l| l.starts_with("+ exec: gh issue create*")));
        // gh-write's destructive deny is the same set `base` already has: nothing new to say.
        assert!(!by("a").lines.iter().any(|l| l.starts_with("+ deny:")), "{:?}", by("a").lines);
        // b only gained a link: applies at once, no restart.
        assert_eq!(by("b").lines, vec!["+ links: owner"]);
        assert!(!by("b").needs_restart);
        assert_eq!(by("c").lines, vec!["+ new bot"]);
        assert!(!by("c").needs_restart);
        // Removing a bot and changing an agent.
        fx.bot("a", "profiles: [base]\nlinks: [b]");
        std::fs::remove_dir_all(fx.0.join("bots/c")).unwrap();
        std::fs::remove_dir_all(fx.0.join("outbox/c")).unwrap();
        std::fs::remove_dir_all(fx.0.join("mailbox/c")).unwrap();
        let text = std::fs::read_to_string(fx.0.join("bots/b/bot.yaml")).unwrap().replace("kind: claude", "kind: claude, model: opus");
        fx.write("bots/b/bot.yaml", &text);
        let newer = fx.check().effective;
        let ch = diff_effective(Some(&new.to_yaml()), &newer);
        assert!(ch.iter().any(|c| c.unit == "c" && c.lines == vec!["- removed bot"]));
        let b = ch.iter().find(|c| c.unit == "b").unwrap();
        assert!(b.needs_restart && b.lines.iter().any(|l| l == "~ agent: claude/- -> claude/opus"), "{:?}", b.lines);
        let a = ch.iter().find(|c| c.unit == "a").unwrap();
        assert!(a.lines.iter().any(|l| l.starts_with("- grants: ")) && a.needs_restart);
    }

    #[test]
    fn restart_notice_names_only_open_bots_that_need_it() {
        let ch = vec![
            Change { unit: "a".into(), lines: vec!["+ grants: x [read]".into(), "- exec: y".into()], needs_restart: true },
            Change { unit: "b".into(), lines: vec!["+ links: owner".into()], needs_restart: false },
            Change { unit: "c".into(), lines: vec!["+ grants: z [write]".into()], needs_restart: true },
        ];
        let n = restart_notice(&ch, &|u| u == "a" || u == "b").unwrap();
        assert_eq!(n, "権限が変わりました。再起動で反映されます: a (+ grants: x [read] 他1件)");
        assert_eq!(restart_notice(&ch, &|_| false), None);
        assert_eq!(restart_notice(&[], &|_| true), None);
    }

    #[test]
    fn manifest_stamp_changes_with_any_manifest_or_profile() {
        let fx = Fx::new();
        install_missing(&fx.0).unwrap();
        fx.bot("a", "");
        let one = unit::manifest_stamp(&fx.0);
        assert_eq!(unit::manifest_stamp(&fx.0), one);
        fx.bot("b", "");
        let two = unit::manifest_stamp(&fx.0);
        assert_ne!(two, one);
        let p = profile_path(&fx.0, "base");
        std::fs::write(&p, "name: base\n").unwrap();
        std::fs::File::options().write(true).open(&p).unwrap().set_modified(std::time::SystemTime::UNIX_EPOCH).unwrap();
        assert_ne!(unit::manifest_stamp(&fx.0), two);
    }

    /// The permission rules (`allow`, `deny`) generated for `bot`.
    fn sb_rules(fx: &Fx, bot: &str) -> (Vec<String>, Vec<String>) {
        let u = effective_of(fx, bot);
        (crate::bot::unit_settings::exec_rules(&u.exec), crate::bot::unit_settings::exec_rules(&u.deny))
    }

    #[test]
    fn git_push_is_the_only_way_to_push_and_the_destructive_pushes_stay_denied() {
        let fx = Fx::new();
        install_missing(&fx.0).unwrap();
        fx.bot("plain", "profiles: [base, git-read, gh-read]");
        fx.bot("pusher", "profiles: [base, git-read, gh-read, git-push]");
        let r = fx.check();
        assert_eq!((r.errors(), r.warnings()), (0, 0), "{:?}", r.diags.iter().map(|d| d.to_string()).collect::<Vec<_>>());
        let (plain_allow, _) = sb_rules(&fx, "plain");
        assert!(!plain_allow.iter().any(|a| a.starts_with("Bash(git push")), "{plain_allow:?}");
        let (allow, deny) = sb_rules(&fx, "pusher");
        assert!(allow.contains(&"Bash(git push:*)".to_string()), "{allow:?}");
        // No blanket push deny; the destructive ones are kept.
        assert!(!deny.contains(&"Bash(git push:*)".to_string()), "{deny:?}");
        for want in ["Bash(git push --force:*)", "Bash(git push -f:*)", "Bash(gh pr merge:*)"] {
            assert!(deny.contains(&want.to_string()), "{want} in {deny:?}");
        }
        // The extra patterns as they are generated: a `*` in the middle uses the plain wildcard form, not `:*`.
        for want in [
            "Bash(git push * --force*)",
            "Bash(git push * -f*)",
            "Bash(git push * +*)",
            "Bash(git push --delete:*)",
            "Bash(git push * --delete*)",
        ] {
            assert!(deny.contains(&want.to_string()), "{want} in {deny:?}");
        }
        // The keychain is opened for the pusher only.
        assert!(effective_of(&fx, "pusher").grants.iter().any(|g| g.path.ends_with("Library/Keychains") && g.source == "profile:git-push"));
        assert!(!effective_of(&fx, "plain").grants.iter().any(|g| g.path.contains("Keychains")));
    }

    #[test]
    fn an_old_git_read_that_still_denies_push_is_reported_by_doctor() {
        let fx = Fx::new();
        install_missing(&fx.0).unwrap();
        fx.write("system/profiles/git-read.yaml", &legacy_git_read_yaml());
        fx.bot("a", "profiles: [base, git-read, git-push]");
        let r = fx.check();
        let w: Vec<String> = r.diags.iter().filter(|d| d.code == "allow-denied").map(|d| d.to_string()).collect();
        assert_eq!(w.len(), 1, "{w:?}");
        assert!(w[0].contains("git push*") && w[0].contains("profile:git-push") && w[0].contains("profile:git-read"), "{w:?}");
        // The fixed standard has no such warning.
        fx.write("system/profiles/git-read.yaml", &profile_yaml(&standard("git-read").unwrap()));
        assert!(!fx.check().diags.iter().any(|d| d.code == "allow-denied"));
    }

    #[test]
    fn update_legacy_git_read_replaces_only_an_unedited_old_file() {
        let fx = Fx::new();
        // Absent: nothing to do.
        assert_eq!(update_legacy_git_read(&fx.0), Ok(false));
        // The old standard as written by `bot profiles init` before #162: replaced.
        fx.write("system/profiles/git-read.yaml", &legacy_git_read_yaml());
        assert_eq!(update_legacy_git_read(&fx.0), Ok(true));
        let now = std::fs::read_to_string(profile_path(&fx.0, "git-read")).unwrap();
        assert_eq!(now, profile_yaml(&standard("git-read").unwrap()));
        assert!(!now.contains("push*"));
        assert_eq!(update_legacy_git_read(&fx.0), Ok(false));
        // An edited file that still denies push* is left as it is, with a note.
        let edited = format!("{}# mine\n", legacy_git_read_yaml());
        fx.write("system/profiles/git-read.yaml", &edited);
        let e = update_legacy_git_read(&fx.0).unwrap_err();
        assert!(e.contains("edited") && e.contains("git push*"), "{e}");
        assert_eq!(std::fs::read_to_string(profile_path(&fx.0, "git-read")).unwrap(), edited);
        // An edited file without the deny is also left alone, silently.
        fx.write("system/profiles/git-read.yaml", "name: git-read\ngrants:\n  - { exec: git, args: [\"status*\"] }\n");
        assert_eq!(update_legacy_git_read(&fx.0), Ok(false));
        assert!(std::fs::read_to_string(profile_path(&fx.0, "git-read")).unwrap().contains("status*"));
    }
}

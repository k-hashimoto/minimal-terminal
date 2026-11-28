//! `minimal-terminal team create|list|delete`: a team is a lead bot plus one worker bot, wired to each other
//! (docs/bot-spec.md, "チーム"). GUI-free. Bots are made with `bot::create_with`; the team file only records
//! their names: `<teams root>/<name>.yaml` (teams root = `teams/` next to the bots root).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::bot;

const USAGE: &str = "\
usage: minimal-terminal team <command>

commands:
  create <name> [--permission-mode P]
                         make the lead bot `<name>-lead` and the worker bot `<name>-w1`, wired to each other
                         (peers.yaml, SOUL.md); each gets its own workdir
  list                   teams with their lead and worker bots
  delete <name> [--yes]  delete the team file and both bots' homes (asks first); workdirs are never touched

Teams live in ~/.minimal-terminal/teams/<name>.yaml, next to the bots root (follows $MINIMAL_TERMINAL_BOTS_DIR).
";

pub const LEAD_SUFFIX: &str = "-lead";
pub const WORKER_SUFFIX: &str = "-w1";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TeamConfig {
    pub name: String,
    pub lead: String,
    pub worker: String,
}

/// `teams/` next to the bots root (`~/.minimal-terminal/bots` -> `~/.minimal-terminal/teams`).
pub fn teams_root(bots_root: &Path) -> Option<PathBuf> {
    Some(bots_root.parent()?.join("teams"))
}

/// Team names follow the bot-name rules, and `<name>-lead` / `<name>-w1` must be valid bot names too.
pub fn validate_name(name: &str) -> Result<(), String> {
    bot::validate_name(name).map_err(|e| e.replacen("bot name", "team name", 1))?;
    bot::validate_name(&format!("{name}{LEAD_SUFFIX}")).map_err(|_| "team name is too long (`<name>-lead` must be at most 64)".to_string())
}

fn team_file(teams: &Path, name: &str) -> PathBuf {
    teams.join(format!("{name}.yaml"))
}

pub fn load(teams: &Path, name: &str) -> Result<TeamConfig, String> {
    validate_name(name)?;
    let p = team_file(teams, name);
    let text = std::fs::read_to_string(&p).map_err(|_| format!("no such team `{name}` ({})", p.display()))?;
    let cfg: TeamConfig = serde_yaml_ng::from_str(&text).map_err(|e| format!("{}: {e}", p.display()))?;
    if cfg.name != name {
        return Err(format!("{}: name `{}` does not match the file name", p.display(), cfg.name));
    }
    bot::validate_name(&cfg.lead).and(bot::validate_name(&cfg.worker)).map_err(|e| format!("{}: {e}", p.display()))?;
    Ok(cfg)
}

/// All readable teams, sorted by name.
pub fn list(teams: &Path) -> Vec<TeamConfig> {
    let mut v: Vec<TeamConfig> = std::fs::read_dir(teams)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            load(teams, n.strip_suffix(".yaml")?).ok()
        })
        .collect();
    v.sort_by(|a, b| a.name.cmp(&b.name));
    v
}

fn soul_lead(team: &str, lead: &str, worker: &str) -> String {
    format!(
        "\
# {lead} (チーム {team} の司令塔)

チーム `{team}` の司令塔 bot。自由に書き換えてよい。作業ディレクトリ (workdir) は bot.yaml の `workdir` で変更できる。

## 役割
- ユーザーの要望を聞き、作業に分解して作業 bot `{worker}` に振る: `minimal-terminal bot send --from {lead} {worker} '<依頼内容>'`
- 作業 bot からの報告を受け取り、結果をまとめてユーザーに伝える。
- 自分では実装などの作業をせず、進捗と判断を握る。
"
    )
}

fn soul_worker(team: &str, lead: &str, worker: &str) -> String {
    format!(
        "\
# {worker} (チーム {team} の作業)

チーム `{team}` の作業 bot。自由に書き換えてよい。作業ディレクトリ (workdir) は bot.yaml の `workdir` で変更できる。

## 役割
- 司令塔 `{lead}` から依頼された作業を実行する。
- **報告先は司令塔 `{lead}`**。完了・失敗・質問は司令塔に送る: `minimal-terminal bot send --from {worker} {lead} '<報告内容>'`
- 仕様が曖昧なときは推測せず司令塔に質問する。
"
    )
}

/// Make the team: both bots (each with its own workdir `<workdir_base>/<random>`), peers, SOUL.md, team file.
/// Refuses an existing team or bot. On a failure half way, everything made so far is removed again.
pub fn create(root: &Path, teams: &Path, name: &str, permission_mode: Option<&str>, workdir_base: &Path) -> Result<TeamConfig, String> {
    validate_name(name)?;
    if let Some(m) = permission_mode {
        if m.is_empty() || m.starts_with('-') || m.contains(|c: char| c.is_whitespace() || c.is_control()) {
            return Err(format!("invalid permission mode `{m}`"));
        }
    }
    let cfg = TeamConfig { name: name.into(), lead: format!("{name}{LEAD_SUFFIX}"), worker: format!("{name}{WORKER_SUFFIX}") };
    let file = team_file(teams, name);
    if file.exists() {
        return Err(format!("team `{name}` already exists: {}", file.display()));
    }
    for b in [&cfg.lead, &cfg.worker] {
        if root.join(b).exists() {
            return Err(format!("bot `{b}` already exists: {}", root.join(b).display()));
        }
    }
    let mut made_dirs: Vec<PathBuf> = Vec::new();
    let result = build(root, teams, &cfg, permission_mode, workdir_base, &mut made_dirs, &file);
    if result.is_err() {
        let _ = std::fs::remove_file(&file);
        for d in made_dirs.iter().rev() {
            let _ = std::fs::remove_dir_all(d);
        }
    }
    result.map(|()| cfg)
}

fn build(
    root: &Path,
    teams: &Path,
    cfg: &TeamConfig,
    permission_mode: Option<&str>,
    workdir_base: &Path,
    made: &mut Vec<PathBuf>,
    file: &Path,
) -> Result<(), String> {
    let claude = bot::ClaudeOpts { permission_mode: permission_mode.map(String::from), ..Default::default() };
    let souls = [(&cfg.lead, soul_lead(&cfg.name, &cfg.lead, &cfg.worker)), (&cfg.worker, soul_worker(&cfg.name, &cfg.lead, &cfg.worker))];
    for (b, soul) in souls {
        let workdir = workdir_base.join(bot::random_suffix());
        std::fs::create_dir_all(&workdir).map_err(|e| format!("cannot create {}: {e}", workdir.display()))?;
        made.push(workdir.clone());
        let home = root.join(b);
        made.push(home.clone()); // before create: a half-written home is removed too
        bot::create_with(root, b, &workdir, claude.clone())?;
        std::fs::write(home.join("SOUL.md"), soul).map_err(|e| format!("cannot write {}: {e}", home.display()))?;
    }
    let peer = |bot: &str, alias: &[&str], description: &str| bot::Peer {
        bot: bot.into(),
        session: None,
        alias: alias.iter().map(|s| s.to_string()).collect(),
        description: Some(description.into()),
    };
    bot::add_peer(root, &cfg.lead, peer(&cfg.worker, &["作業", "worker"], "作業 bot。依頼された作業の実行と、司令塔への報告を担当"))?;
    bot::add_peer(root, &cfg.worker, peer(&cfg.lead, &["司令塔", "lead"], "司令塔。作業の依頼元・報告先。仕様の確認や判断を担当"))?;
    std::fs::create_dir_all(teams).map_err(|e| format!("cannot create {}: {e}", teams.display()))?;
    let yaml = serde_yaml_ng::to_string(cfg).map_err(|e| e.to_string())?;
    std::fs::write(file, yaml).map_err(|e| format!("cannot write {}: {e}", file.display()))
}

/// Delete the team's bot homes (those still there) and the team file. Workdirs are never touched.
pub fn delete(root: &Path, teams: &Path, name: &str, trash: Option<&Path>) -> Result<Vec<(String, bot::Deleted)>, String> {
    let cfg = load(teams, name)?;
    let mut done = Vec::new();
    for b in [&cfg.lead, &cfg.worker] {
        if root.join(b).symlink_metadata().is_err() {
            continue; // already gone
        }
        done.push((b.clone(), bot::delete(root, b, trash)?));
    }
    let f = team_file(teams, name);
    std::fs::remove_file(&f).map_err(|e| format!("cannot delete {}: {e}", f.display()))?;
    Ok(done)
}

pub fn run(args: &[String]) -> i32 {
    let Some(root) = bot::default_root() else {
        eprintln!("minimal-terminal team: $HOME is not set");
        return 2;
    };
    let Some(teams) = teams_root(&root) else {
        eprintln!("minimal-terminal team: cannot place the teams folder next to {}", root.display());
        return 2;
    };
    let rest = &args[args.len().min(1)..];
    let result = match args.first().map(String::as_str) {
        Some("create") => create_cmd(&root, &teams, rest),
        Some("list") => list_cmd(&teams),
        Some("delete") => delete_cmd(&root, &teams, rest),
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
            eprintln!("minimal-terminal team: {e}");
            1
        }
    }
}

fn create_cmd(root: &Path, teams: &Path, args: &[String]) -> Result<(), String> {
    const USAGE: &str = "usage: team create <name> [--permission-mode P]";
    let (mut name, mut mode) = (None, None);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--permission-mode" => mode = Some(it.next().ok_or("--permission-mode needs a value")?.clone()),
            s if s.starts_with('-') => return Err(format!("unknown option `{s}`")),
            s if name.is_none() => name = Some(s.to_string()),
            s => return Err(format!("unexpected argument `{s}`")),
        }
    }
    let name = name.ok_or(USAGE)?;
    let cfg = create(root, teams, &name, mode.as_deref(), Path::new(bot::SAMPLE_WORKDIR_BASE))?;
    println!("created team `{}`: lead `{}`, worker `{}` ({})", cfg.name, cfg.lead, cfg.worker, team_file(teams, &cfg.name).display());
    println!("start the lead: minimal-terminal bot run {}", cfg.lead);
    Ok(())
}

fn list_cmd(teams: &Path) -> Result<(), String> {
    let v = list(teams);
    if v.is_empty() {
        println!("no teams in {} (create one: minimal-terminal team create <name>)", teams.display());
    }
    for t in v {
        println!("{}\t{}\t{}", t.name, t.lead, t.worker);
    }
    Ok(())
}

fn delete_cmd(root: &Path, teams: &Path, args: &[String]) -> Result<(), String> {
    let yes = args.iter().any(|a| a == "--yes" || a == "-y");
    let mut names = args.iter().filter(|a| *a != "--yes" && *a != "-y");
    let name = names.next().ok_or("usage: team delete <name> [--yes]")?;
    if let Some(extra) = names.next() {
        return Err(format!("unexpected argument `{extra}`"));
    }
    let cfg = load(teams, name)?;
    if !yes {
        let trash = bot::trash_dir().is_some();
        let answer = crate::bot_cli::ask(&format!(
            "delete team `{name}` and its bots `{}` and `{}`{}? The workdirs are not touched. [y/N]",
            cfg.lead,
            cfg.worker,
            if trash { ", moved to the Trash" } else { " permanently" }
        ))?;
        if !matches!(answer.to_ascii_lowercase().as_str(), "y" | "yes") {
            println!("cancelled");
            return Ok(());
        }
    }
    for (b, d) in delete(root, teams, name, bot::trash_dir().as_deref())? {
        match d {
            bot::Deleted::Trashed(p) => println!("moved bot `{b}` to {}", p.display()),
            bot::Deleted::Removed => println!("deleted bot `{b}`"),
        }
    }
    println!("deleted team `{name}`");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `<tmp>/bots` (bots root) and `<tmp>/teams` next to it, plus a workdir base.
    fn setup(tag: &str) -> (PathBuf, PathBuf, PathBuf) {
        let d = std::env::temp_dir().join(format!("mt-team-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("bots")).unwrap();
        std::fs::create_dir_all(d.join("wd")).unwrap();
        (d.join("bots"), d.join("teams"), d.join("wd"))
    }

    #[test]
    fn teams_root_is_next_to_bots_root() {
        let r = bot::bots_root(Some(Path::new("/tmp/x/bots")), None).unwrap();
        assert_eq!(teams_root(&r), Some(PathBuf::from("/tmp/x/teams")));
        let r = bot::bots_root(None, Some(Path::new("/home/u"))).unwrap();
        assert_eq!(teams_root(&r), Some(PathBuf::from("/home/u/.minimal-terminal/teams")));
    }

    #[test]
    fn name_rules_follow_bot_names() {
        assert!(validate_name("alpha").is_ok());
        assert!(validate_name(&"a".repeat(64 - LEAD_SUFFIX.len())).is_ok());
        for bad in ["", "-a", "a b", "a/b", "..", "../x", &"a".repeat(64 - LEAD_SUFFIX.len() + 1)] {
            assert!(validate_name(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn create_wires_lead_and_worker() {
        let (root, teams, wd) = setup("create");
        let cfg = create(&root, &teams, "alpha", Some("acceptEdits"), &wd).unwrap();
        assert_eq!((cfg.lead.as_str(), cfg.worker.as_str()), ("alpha-lead", "alpha-w1"));
        assert_eq!(load(&teams, "alpha").unwrap(), cfg);
        assert_eq!(list(&teams), vec![cfg.clone()]);
        let (l, w) = (bot::load(&root, "alpha-lead").unwrap(), bot::load(&root, "alpha-w1").unwrap());
        assert_ne!(l.workdir, w.workdir);
        assert!(Path::new(&l.workdir).is_dir() && Path::new(&w.workdir).is_dir());
        assert_eq!(l.claude.permission_mode.as_deref(), Some("acceptEdits"));
        assert_eq!(w.claude.permission_mode.as_deref(), Some("acceptEdits"));
        let lp = bot::load_peers(&root.join("alpha-lead")).unwrap();
        let wp = bot::load_peers(&root.join("alpha-w1")).unwrap();
        assert_eq!((lp.len(), lp[0].bot.as_str()), (1, "alpha-w1"));
        assert_eq!((wp.len(), wp[0].bot.as_str()), (1, "alpha-lead"));
        assert!(lp[0].description.is_some() && wp[0].description.is_some());
        let soul = std::fs::read_to_string(root.join("alpha-w1/SOUL.md")).unwrap();
        assert!(soul.contains("報告先は司令塔") && soul.contains("alpha-lead"));
        assert!(std::fs::read_to_string(root.join("alpha-lead/SOUL.md")).unwrap().contains("alpha-w1"));
        // bot.yaml has no team key
        assert!(!std::fs::read_to_string(root.join("alpha-lead/bot.yaml")).unwrap().contains("team:"));
    }

    #[test]
    fn default_permission_mode_is_unset() {
        let (root, teams, wd) = setup("perm");
        create(&root, &teams, "t", None, &wd).unwrap();
        assert_eq!(bot::load(&root, "t-lead").unwrap().claude.permission_mode, None);
        assert!(create(&root, &teams, "u", Some("--x"), &wd).is_err());
        assert!(create(&root, &teams, "u", Some("a b"), &wd).is_err());
        assert!(!root.join("u-lead").exists());
    }

    #[test]
    fn duplicates_are_refused_and_nothing_is_touched() {
        let (root, teams, wd) = setup("dup");
        create(&root, &teams, "a", None, &wd).unwrap();
        assert!(create(&root, &teams, "a", None, &wd).unwrap_err().contains("already exists"));
        // an existing bot of the same name blocks the team
        bot::create(&root, "b-w1", &wd).unwrap();
        assert!(create(&root, &teams, "b", None, &wd).unwrap_err().contains("already exists"));
        assert!(!root.join("b-lead").exists() && !teams.join("b.yaml").exists());
        assert!(root.join("b-w1").is_dir());
    }

    #[test]
    fn failure_half_way_cleans_up() {
        let (root, teams, wd) = setup("fail");
        // a file where the teams folder should be -> the last step fails
        std::fs::write(&teams, "").unwrap();
        assert!(create(&root, &teams, "c", None, &wd).is_err());
        assert!(!root.join("c-lead").exists() && !root.join("c-w1").exists());
        assert_eq!(std::fs::read_dir(&wd).unwrap().count(), 0, "workdirs made for the team are removed");
    }

    #[test]
    fn delete_removes_bots_and_team_file_but_not_workdirs() {
        let (root, teams, wd) = setup("del");
        let cfg = create(&root, &teams, "e", None, &wd).unwrap();
        let wdirs: Vec<String> = [&cfg.lead, &cfg.worker].iter().map(|b| bot::load(&root, b).unwrap().workdir).collect();
        std::fs::write(Path::new(&wdirs[0]).join("keep.txt"), "x").unwrap();
        create(&root, &teams, "keep", None, &wd).unwrap();
        let done = delete(&root, &teams, "e", None).unwrap();
        assert_eq!(done.len(), 2);
        assert!(!root.join("e-lead").exists() && !root.join("e-w1").exists() && !teams.join("e.yaml").exists());
        assert!(Path::new(&wdirs[0]).join("keep.txt").is_file() && Path::new(&wdirs[1]).is_dir());
        assert!(root.join("keep-lead").is_dir() && teams.join("keep.yaml").is_file());
        assert!(delete(&root, &teams, "e", None).is_err());
    }

    #[test]
    fn delete_tolerates_a_missing_bot_and_rejects_traversal() {
        let (root, teams, wd) = setup("trav");
        create(&root, &teams, "f", None, &wd).unwrap();
        std::fs::remove_dir_all(root.join("f-w1")).unwrap();
        assert_eq!(delete(&root, &teams, "f", None).unwrap().len(), 1);
        assert!(!teams.join("f.yaml").exists());
        for bad in ["..", "../x", "a/b", "", "-a"] {
            assert!(delete(&root, &teams, bad, None).is_err(), "{bad}");
        }
        // a team file pointing at a traversing bot name is refused, nothing outside is deleted
        let victim = root.parent().unwrap().join("victim");
        std::fs::create_dir_all(&victim).unwrap();
        std::fs::write(victim.join("bot.yaml"), "").unwrap();
        std::fs::create_dir_all(&teams).unwrap();
        std::fs::write(teams.join("g.yaml"), "name: g\nlead: ../victim\nworker: g-w1\n").unwrap();
        assert!(delete(&root, &teams, "g", None).is_err());
        assert!(victim.join("bot.yaml").is_file() && teams.join("g.yaml").is_file());
    }

    #[test]
    fn delete_moves_to_trash_when_given() {
        let (root, teams, wd) = setup("trash");
        let trash = wd.join("trash");
        std::fs::create_dir_all(&trash).unwrap();
        create(&root, &teams, "h", None, &wd).unwrap();
        let done = delete(&root, &teams, "h", Some(&trash)).unwrap();
        assert!(done.iter().all(|(_, d)| matches!(d, bot::Deleted::Trashed(_))));
        assert!(trash.join("h-lead").is_dir() && trash.join("h-w1").is_dir());
    }
}

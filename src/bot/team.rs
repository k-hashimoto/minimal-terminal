//! `minimal-terminal team create|list|delete`: a team is a lead bot plus one worker bot, wired to each other
//! (docs/bot-spec.md, "チーム"). GUI-free. Bots are made with `bot::create_with`; the team file only records
//! their names: `<teams root>/<name>.yaml` (teams root = `teams/` next to the bots root).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::bot::bot;

const USAGE: &str = "\
usage: minimal-terminal team <command>

commands:
  create <name>
                         make the lead bot `<name>-lead` and the worker bot `<name>-w1`, wired to each other
                         (links, ROLE.md); both share one new workdir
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

/// All readable teams, sorted by name. Unreadable / broken files are skipped (see `list_checked` for why).
pub fn list(teams: &Path) -> Vec<TeamConfig> {
    list_checked(teams).0
}

/// Like `list`, plus a warning per team file that could not be used (broken yaml, name mismatch, invalid bot names).
pub fn list_checked(teams: &Path) -> (Vec<TeamConfig>, Vec<String>) {
    let mut v = Vec::new();
    let mut warns = Vec::new();
    for e in std::fs::read_dir(teams).into_iter().flatten().flatten() {
        let n = e.file_name().to_string_lossy().into_owned();
        let Some(name) = n.strip_suffix(".yaml") else { continue };
        match load(teams, name) {
            Ok(c) => v.push(c),
            Err(e) => warns.push(e),
        }
    }
    v.sort_by(|a, b| a.name.cmp(&b.name));
    warns.sort();
    (v, warns)
}

/// Cheap change signature of the teams dir (the dir itself + each file's name and mtime), so the sidebar's
/// poller notices `team create` / `team delete` / edits made outside the app.
pub fn stamp(teams: &Path) -> Vec<(String, Option<std::time::SystemTime>)> {
    let mt = |p: &Path| std::fs::metadata(p).ok()?.modified().ok();
    let mut v: Vec<_> = std::fs::read_dir(teams)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| (e.file_name().to_string_lossy().into_owned(), mt(&e.path())))
        .collect();
    v.push((String::new(), mt(teams)));
    v.sort_by(|a, b| a.0.cmp(&b.0));
    v
}

/// One team as the sidebar shows it: the members that exist as bots, as indices into the bot list (lead first).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TeamGroup {
    pub name: String,
    pub members: Vec<usize>,
}

/// Split the sidebar's bot list into teams and the rest. `bots` are bot names in display order.
/// A bot belongs to at most one team (the first by team name). Names a team lists that are not bots are
/// dropped and reported in the warnings; a team with no existing member is hidden. Never fails.
pub fn group(bots: &[String], teams: &[TeamConfig]) -> (Vec<TeamGroup>, Vec<usize>, Vec<String>) {
    let mut taken = vec![false; bots.len()];
    let mut groups = Vec::new();
    let mut warns = Vec::new();
    for t in teams {
        let mut members = Vec::new();
        for b in [&t.lead, &t.worker] {
            match bots.iter().position(|n| n == b) {
                Some(i) if !taken[i] => {
                    taken[i] = true;
                    members.push(i);
                }
                Some(_) => warns.push(format!("team `{}`: bot `{b}` already belongs to another team", t.name)),
                None => warns.push(format!("team `{}`: bot `{b}` does not exist", t.name)),
            }
        }
        if !members.is_empty() {
            groups.push(TeamGroup { name: t.name.clone(), members });
        }
    }
    let rest = (0..bots.len()).filter(|&i| !taken[i]).collect();
    (groups, rest, warns)
}

fn role_lead(team: &str, lead: &str, worker: &str) -> String {
    format!(
        "\
# {lead} (チーム {team} の司令塔)

チーム `{team}` の司令塔 bot。自由に書き換えてよい。作業ディレクトリ (workdir) は bot.yaml の `workdir` で変更できる。

## 役割
- ユーザーの要望を聞き、作業に分解して作業 bot `{worker}` に振る: `bot send --from {lead} {worker} '<依頼内容>'` (コマンドは起動時の案内文にある bot send の絶対パスで実行する)
- 作業 bot からの報告を受け取り、結果をまとめてユーザーに伝える。
- 自分では実装などの作業をせず、進捗と判断を握る。
"
    )
}

fn role_worker(team: &str, lead: &str, worker: &str) -> String {
    format!(
        "\
# {worker} (チーム {team} の作業)

チーム `{team}` の作業 bot。自由に書き換えてよい。作業ディレクトリ (workdir) は bot.yaml の `workdir` で変更できる。

## 役割
- 司令塔 `{lead}` から依頼された作業を実行する。
- **報告先は司令塔 `{lead}`**。完了・失敗・質問は司令塔に送る: `bot send --from {worker} {lead} '<報告内容>'` (コマンドは起動時の案内文にある bot send の絶対パスで実行する)
- 仕様が曖昧なときは推測せず司令塔に質問する。
"
    )
}

/// Make the team: both bots (sharing one new workdir `<workdir_base>/<random>`), linked both ways, ROLE.md, team file.
/// Refuses an existing team or bot. On a failure half way, everything made so far is removed again.
pub fn create(root: &Path, teams: &Path, name: &str, workdir_base: &Path) -> Result<TeamConfig, String> {
    create_with(root, teams, name, workdir_base, &TeamOpts::default())
}

/// What the creation form decides for both bots of a team (#173): the same profiles and extra links on each.
#[derive(Clone, Debug, Default)]
pub struct TeamOpts {
    /// `None`: `profiles::DEFAULT_PROFILES`.
    pub profiles: Option<Vec<String>>,
    /// Bots (or `owner`) both team bots may message, besides each other.
    pub links: Vec<String>,
    /// Profiles of the worker only. `None`: the same as `profiles`.
    pub worker_profiles: Option<Vec<String>>,
}

/// [`create`] with the profiles and links of the bots.
pub fn create_with(root: &Path, teams: &Path, name: &str, workdir_base: &Path, opts: &TeamOpts) -> Result<TeamConfig, String> {
    validate_name(name)?;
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
    let result = build(root, teams, &cfg, workdir_base, opts, &mut made_dirs, &file);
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
    workdir_base: &Path,
    opts: &TeamOpts,
    made: &mut Vec<PathBuf>,
    file: &Path,
) -> Result<(), String> {
    let roles = [
        (&cfg.lead, role_lead(&cfg.name, &cfg.lead, &cfg.worker), None, opts.profiles.clone()),
        (&cfg.worker, role_worker(&cfg.name, &cfg.lead, &cfg.worker), Some(&cfg.lead), opts.worker_profiles.clone().or_else(|| opts.profiles.clone())),
    ];
    // One workdir for the whole team; each bot keeps its own home (memory, journal).
    let workdir = workdir_base.join(bot::random_suffix());
    std::fs::create_dir_all(&workdir).map_err(|e| format!("cannot create {}: {e}", workdir.display()))?;
    made.push(workdir.clone());
    for (b, role, link, profiles) in roles {
        let home = root.join(b);
        made.push(home.clone()); // before create: a half-written home is removed too
        // The worker is linked to the lead on creation, which links them both ways.
        let links: Vec<String> = link.into_iter().cloned().chain(opts.links.iter().cloned()).collect();
        bot::create_linked(root, b, &workdir, &links, profiles)?;
        std::fs::write(home.join("ROLE.md"), role).map_err(|e| format!("cannot write {}: {e}", home.display()))?;
    }
    std::fs::create_dir_all(teams).map_err(|e| format!("cannot create {}: {e}", teams.display()))?;
    let yaml = serde_yaml_ng::to_string(cfg).map_err(|e| e.to_string())?;
    std::fs::write(file, yaml).map_err(|e| format!("cannot write {}: {e}", file.display()))
}

/// Name of the team the first run puts next to the sample bots (#202): `issue-team-lead` files issues,
/// `issue-team-w1` implements one and opens the PR.
pub const ISSUE_TEAM: &str = "issue-team";

/// The issuer files issues; it never commits or pushes (no `git-write` / `git-push`).
pub const ISSUER_PROFILES: [&str; 4] = ["base", "git-read", "gh-read", "gh-write"];

fn role_issuer(lead: &str, worker: &str) -> String {
    format!(
        "\
# {lead} (Issuer: Issue を起票し続ける)

デフォルトの Bot チーム `{ISSUE_TEAM}` の司令塔。自由に書き換えてよい。作業ディレクトリ (workdir) は bot.yaml の `workdir` で、チームの 2 体で共有する。対象リポジトリは **workdir にある repo** (`git remote -v` で確認する。リポジトリ名はここに決め打ちしない)。

## 役割
- repo の現状 (コード・README・既存 Issue) を読み、足りない機能・不具合・改善点を GitHub Issue として起票する。
- Issue は単体で読める品質にする: 題、期待する動作、実際の動作、再現手順、根拠 (ファイル・行・ログ)。`gh issue create` を使う。
- 起票の前に `gh issue list --state all --search '<キーワード>'` で既存 Issue を検索し、重複は起票しない。
- 実装はしない。commit / push もできない (権限が無い)。
- 起票した Issue のうち着手してよいものを **1 件ずつ**、番号つきで `{worker}` に渡す: `bot send --from {lead} {worker} '#<番号> を実装して PR まで作成してください'` (コマンドは起動時の案内文にある bot send の絶対パスで実行する)
- `{worker}` から PR 番号の報告が届いたら次の Issue を渡す。マージは持ち主が行う。
"
    )
}

fn role_planner_dev(lead: &str, worker: &str) -> String {
    format!(
        "\
# {worker} (企画・開発: Issue を実装して PR を作る)

デフォルトの Bot チーム `{ISSUE_TEAM}` の作業 bot。自由に書き換えてよい。作業ディレクトリ (workdir) は bot.yaml の `workdir` で、チームの 2 体で共有する。対象リポジトリは **workdir にある repo**。

## 役割
- Issuer `{lead}` から Issue 番号を受け取ったら、`gh issue view <番号>` で読み、必要なら要件と受け入れ条件を整理する。
- ブランチ作成 → 実装 → テスト → commit → push → `gh pr create` まで行う。PR 本文に `Closes #<番号>` を書く。
- 完了したら PR 番号を Issuer に返す: `bot send --from {worker} {lead} 'PR #<番号> を作成しました (Issue #<番号>)'` (コマンドは起動時の案内文にある bot send の絶対パスで実行する)
- 仕様が曖昧なときは推測せず Issuer に質問する。
- `gh pr merge` と強制 push はしない (拒否される)。マージは持ち主が行う。
"
    )
}

/// First-run default team (#202): Issuer (lead, no push) + 企画・開発 (worker, the sample profiles), wired like
/// `team create`. Never overwrites: an existing team file or bot of the same name means nothing is made (`Ok(None)`).
pub fn seed_issue_team(root: &Path, teams: &Path, workdir_base: &Path) -> Result<Option<TeamConfig>, String> {
    let (lead, worker) = (format!("{ISSUE_TEAM}{LEAD_SUFFIX}"), format!("{ISSUE_TEAM}{WORKER_SUFFIX}"));
    if team_file(teams, ISSUE_TEAM).exists() || root.join(&lead).exists() || root.join(&worker).exists() {
        return Ok(None);
    }
    let opts = TeamOpts {
        profiles: Some(ISSUER_PROFILES.iter().map(|p| p.to_string()).collect()),
        worker_profiles: Some(crate::bot::profiles::SAMPLE_PROFILES.iter().map(|p| p.to_string()).collect()),
        links: Vec::new(),
    };
    let cfg = create_with(root, teams, ISSUE_TEAM, workdir_base, &opts)?;
    for (b, role) in [(&cfg.lead, role_issuer(&cfg.lead, &cfg.worker)), (&cfg.worker, role_planner_dev(&cfg.lead, &cfg.worker))] {
        let p = root.join(b).join("ROLE.md");
        std::fs::write(&p, role).map_err(|e| format!("cannot write {}: {e}", p.display()))?;
    }
    Ok(Some(cfg))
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

/// Sidebar "new team": the typed name (surrounding spaces ignored) goes through the same `create` as the CLI,
/// The error is shown as is in the prompt.
pub fn create_from_input(root: &Path, teams: &Path, input: &str, workdir_base: &Path, opts: &TeamOpts) -> Result<TeamConfig, String> {
    let name = input.trim();
    if name.is_empty() {
        return Err("Enter a team name".into());
    }
    create_with(root, teams, name, workdir_base, opts)
}

/// Sidebar delete: the same `delete` as the CLI, and the notice for the toast.
pub fn delete_notice(root: &Path, teams: &Path, name: &str, trash: Option<&Path>) -> String {
    match delete(root, teams, name, trash) {
        Ok(done) => {
            let trashed = done.iter().any(|(_, d)| matches!(d, bot::Deleted::Trashed(_)));
            format!("Team {name} {} (workdirs untouched)", if trashed { "moved to the Trash" } else { "deleted" })
        }
        Err(e) => e,
    }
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
    const USAGE: &str = "usage: team create <name>";
    let mut name = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            s if s.starts_with('-') => return Err(format!("unknown option `{s}`")),
            s if name.is_none() => name = Some(s.to_string()),
            s => return Err(format!("unexpected argument `{s}`")),
        }
    }
    let name = name.ok_or(USAGE)?;
    let cfg = create(root, teams, &name, &bot::default_workdirs_root())?;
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
        let answer = crate::bot::bot_cli::ask(&format!(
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
    #[test]
    fn generated_roles_do_not_use_the_bare_command() {
        for r in [role_lead("t", "t-lead", "t-w1"), role_worker("t", "t-lead", "t-w1")] {
            assert!(!r.contains("minimal-terminal bot send"), "{r}");
            assert!(r.contains("bot send --from") && r.contains("案内文にある bot send の絶対パス"), "{r}");
        }
    }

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
        assert_eq!(teams_root(Path::new("/tmp/x/bots")), Some(PathBuf::from("/tmp/x/teams")));
        assert_eq!(teams_root(Path::new("/home/u/.minimal-terminal/bots")), Some(PathBuf::from("/home/u/.minimal-terminal/teams")));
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
        let cfg = create(&root, &teams, "alpha", &wd).unwrap();
        assert_eq!((cfg.lead.as_str(), cfg.worker.as_str()), ("alpha-lead", "alpha-w1"));
        assert_eq!(load(&teams, "alpha").unwrap(), cfg);
        assert_eq!(list(&teams), vec![cfg.clone()]);
        let (l, w) = (bot::load(&root, "alpha-lead").unwrap(), bot::load(&root, "alpha-w1").unwrap());
        assert_eq!(l.workdir, w.workdir, "the team shares one workdir");
        assert!(Path::new(&l.workdir).is_dir());
        assert_eq!(std::fs::read_dir(&wd).unwrap().count(), 1, "exactly one workdir is made");
        assert_ne!(root.join("alpha-lead"), root.join("alpha-w1"), "homes stay separate");
        let links = |n: &str| -> Vec<String> {
            let m: crate::bot::unit::Manifest = serde_yaml_ng::from_str(&std::fs::read_to_string(root.join(n).join("bot.yaml")).unwrap()).unwrap();
            m.links
        };
        assert_eq!((links("alpha-lead"), links("alpha-w1")), (vec!["alpha-w1".to_string()], vec!["alpha-lead".to_string()]));
        let role = std::fs::read_to_string(root.join("alpha-w1/ROLE.md")).unwrap();
        assert!(role.contains("報告先は司令塔") && role.contains("alpha-lead"));
        assert!(std::fs::read_to_string(root.join("alpha-lead/ROLE.md")).unwrap().contains("alpha-w1"));
        // bot.yaml has no team key
        assert!(!std::fs::read_to_string(root.join("alpha-lead/bot.yaml")).unwrap().contains("team:"));
    }

    #[test]
    fn duplicates_are_refused_and_nothing_is_touched() {
        let (root, teams, wd) = setup("dup");
        create(&root, &teams, "a", &wd).unwrap();
        assert!(create(&root, &teams, "a", &wd).unwrap_err().contains("already exists"));
        // an existing bot of the same name blocks the team
        std::fs::create_dir_all(wd.join("own")).unwrap();
        bot::create(&root, "b-w1", &wd.join("own")).unwrap();
        assert!(create(&root, &teams, "b", &wd).unwrap_err().contains("already exists"));
        assert!(!root.join("b-lead").exists() && !teams.join("b.yaml").exists());
        assert!(root.join("b-w1").is_dir());
    }

    #[test]
    fn failure_half_way_cleans_up() {
        let (root, teams, wd) = setup("fail");
        // a file where the teams folder should be -> the last step fails
        std::fs::write(&teams, "").unwrap();
        assert!(create(&root, &teams, "c", &wd).is_err());
        assert!(!root.join("c-lead").exists() && !root.join("c-w1").exists());
        assert_eq!(std::fs::read_dir(&wd).unwrap().count(), 0, "workdirs made for the team are removed");
    }

    #[test]
    fn a_team_gets_the_given_profiles_and_links_on_both_bots_and_defaults_have_no_write_profile() {
        let (root, teams, wd) = setup("opts");
        let ext_wd = wd.parent().unwrap().join("extwd");
        std::fs::create_dir_all(&ext_wd).unwrap();
        bot::create_linked(&root, "ext", &ext_wd, &[], None).unwrap();
        let plain = create(&root, &teams, "p", &wd).unwrap();
        for b in [&plain.lead, &plain.worker] {
            let m = std::fs::read_to_string(root.join(b).join("bot.yaml")).unwrap();
            assert!(m.contains("profiles:") && m.contains("git-read") && !m.contains("git-write") && !m.contains("gh-write"), "{b}: {m}");
        }
        let opts = TeamOpts { profiles: Some(vec!["base".into(), "git-write".into()]), links: vec!["ext".into(), "owner".into()], ..Default::default() };
        let cfg = create_with(&root, &teams, "q", &wd, &opts).unwrap();
        let man = |b: &str| -> crate::bot::unit::Manifest { serde_yaml_ng::from_str(&std::fs::read_to_string(root.join(b).join("bot.yaml")).unwrap()).unwrap() };
        let (lead, worker, ext) = (man(&cfg.lead), man(&cfg.worker), man("ext"));
        assert_eq!(lead.profiles, vec!["base", "git-write"]);
        assert_eq!(worker.profiles, vec!["base", "git-write"]);
        assert!(lead.links.contains(&"ext".to_string()) && lead.links.contains(&"owner".to_string()) && lead.links.contains(&cfg.worker));
        assert!(worker.links.contains(&cfg.lead) && worker.links.contains(&"ext".to_string()));
        assert!(ext.links.contains(&cfg.lead) && ext.links.contains(&cfg.worker), "links are two-way: {:?}", ext.links);
    }

    #[test]
    fn issue_team_is_seeded_with_split_profiles_and_links() {
        let (root, teams, wd) = setup("issue-seed");
        let cfg = seed_issue_team(&root, &teams, &wd).unwrap().unwrap();
        assert_eq!((cfg.lead.as_str(), cfg.worker.as_str()), ("issue-team-lead", "issue-team-w1"));
        assert_eq!(list(&teams), vec![cfg.clone()]);
        let man = |b: &str| -> crate::bot::unit::Manifest { serde_yaml_ng::from_str(&std::fs::read_to_string(root.join(b).join("bot.yaml")).unwrap()).unwrap() };
        let (lead, worker) = (man(&cfg.lead), man(&cfg.worker));
        assert!(lead.profiles.contains(&"gh-write".to_string()) && lead.profiles.contains(&"gh-read".to_string()));
        assert!(!lead.profiles.contains(&"git-push".to_string()) && !lead.profiles.contains(&"git-write".to_string()), "{:?}", lead.profiles);
        for p in ["git-write", "git-push", "gh-write"] {
            assert!(worker.profiles.contains(&p.to_string()), "{p}");
        }
        assert_eq!((lead.links, worker.links), (vec![cfg.worker.clone()], vec![cfg.lead.clone()]), "linked both ways");
        assert_eq!(bot::load(&root, &cfg.lead).unwrap().workdir, bot::load(&root, &cfg.worker).unwrap().workdir);
        let (r_lead, r_worker) = (std::fs::read_to_string(root.join(&cfg.lead).join("ROLE.md")).unwrap(), std::fs::read_to_string(root.join(&cfg.worker).join("ROLE.md")).unwrap());
        assert!(r_lead.contains("issue-team-w1") && r_lead.contains("既存 Issue") && !r_lead.contains("minimal-terminal bot send"));
        assert!(r_worker.contains("Closes #") && r_worker.contains("issue-team-lead") && !r_worker.contains("minimal-terminal bot send"));
    }

    #[test]
    fn issue_team_never_overwrites_an_existing_team_or_bot() {
        let (root, teams, wd) = setup("issue-keep");
        // an existing bot of the same name
        std::fs::create_dir_all(wd.join("own")).unwrap();
        bot::create(&root, "issue-team-w1", &wd.join("own")).unwrap();
        std::fs::write(root.join("issue-team-w1/ROLE.md"), "mine").unwrap();
        assert_eq!(seed_issue_team(&root, &teams, &wd).unwrap(), None);
        assert_eq!(std::fs::read_to_string(root.join("issue-team-w1/ROLE.md")).unwrap(), "mine");
        assert!(!root.join("issue-team-lead").exists() && !teams.join("issue-team.yaml").exists());
        // an existing team file of the same name
        let (root2, teams2, wd2) = setup("issue-keep2");
        std::fs::create_dir_all(&teams2).unwrap();
        std::fs::write(teams2.join("issue-team.yaml"), "mine").unwrap();
        assert_eq!(seed_issue_team(&root2, &teams2, &wd2).unwrap(), None);
        assert_eq!(std::fs::read_to_string(teams2.join("issue-team.yaml")).unwrap(), "mine");
        assert!(!root2.join("issue-team-lead").exists());
    }

    #[test]
    fn delete_removes_bots_and_team_file_but_not_workdirs() {
        let (root, teams, wd) = setup("del");
        let cfg = create(&root, &teams, "e", &wd).unwrap();
        let wdirs: Vec<String> = [&cfg.lead, &cfg.worker].iter().map(|b| bot::load(&root, b).unwrap().workdir).collect();
        std::fs::write(Path::new(&wdirs[0]).join("keep.txt"), "x").unwrap();
        create(&root, &teams, "keep", &wd).unwrap();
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
        create(&root, &teams, "f", &wd).unwrap();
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
        create(&root, &teams, "h", &wd).unwrap();
        let done = delete(&root, &teams, "h", Some(&trash)).unwrap();
        assert!(done.iter().all(|(_, d)| matches!(d, bot::Deleted::Trashed(_))));
        assert!(trash.join("h-lead").is_dir() && trash.join("h-w1").is_dir());
    }

    #[test]
    fn sidebar_create_trims_validates_and_reuses_create() {
        let (root, teams, wd) = setup("ui-create");
        assert!(create_from_input(&root, &teams, "  ", &wd, &TeamOpts::default()).unwrap_err().contains("Enter"));
        for bad in ["a b", "../x", "-a", &"a".repeat(64)] {
            assert!(create_from_input(&root, &teams, bad, &wd, &TeamOpts::default()).is_err(), "{bad}");
        }
        assert!(!teams.exists() && std::fs::read_dir(&root).unwrap().next().is_none());
        let cfg = create_from_input(&root, &teams, " alpha ", &wd, &TeamOpts::default()).unwrap();
        assert_eq!((cfg.name.as_str(), cfg.lead.as_str(), cfg.worker.as_str()), ("alpha", "alpha-lead", "alpha-w1"));
        assert!(root.join("alpha-lead/bot.yaml").is_file() && root.join("alpha-w1/bot.yaml").is_file());
        assert!(create_from_input(&root, &teams, "alpha", &wd, &TeamOpts::default()).unwrap_err().contains("already exists"));
    }

    #[test]
    fn sidebar_delete_notice_removes_team_and_reports() {
        let (root, teams, wd) = setup("ui-delete");
        create(&root, &teams, "beta", &wd).unwrap();
        let wds: Vec<_> = std::fs::read_dir(&wd).unwrap().flatten().map(|e| e.path()).collect();
        assert_eq!(wds.len(), 1);
        let msg = delete_notice(&root, &teams, "beta", None);
        assert!(msg.contains("deleted") && msg.contains("workdirs untouched"), "{msg}");
        assert!(!root.join("beta-lead").exists() && !root.join("beta-w1").exists() && !teams.join("beta.yaml").exists());
        assert!(wds.iter().all(|p| p.is_dir()));
        assert!(delete_notice(&root, &teams, "beta", None).contains("no such team"));
    }

    #[test]
    fn group_splits_teams_and_rest_and_survives_missing_bots() {
        let bots: Vec<String> = ["a-lead", "a-w1", "solo", "b-lead"].iter().map(|s| s.to_string()).collect();
        let t = |n: &str| TeamConfig { name: n.into(), lead: format!("{n}-lead"), worker: format!("{n}-w1") };
        let (g, rest, warns) = group(&bots, &[t("a"), t("b"), t("ghost")]);
        assert_eq!(g, vec![TeamGroup { name: "a".into(), members: vec![0, 1] }, TeamGroup { name: "b".into(), members: vec![3] }]);
        assert_eq!(rest, vec![2]);
        assert_eq!(warns.len(), 3); // b-w1, ghost-lead, ghost-w1
        // a bot claimed by two teams stays with the first
        let dup = TeamConfig { name: "z".into(), lead: "solo".into(), worker: "a-w1".into() };
        let (g, rest, _) = group(&bots, &[t("a"), dup]);
        assert_eq!(g[1], TeamGroup { name: "z".into(), members: vec![2] }); // a-w1 stays with `a`
        assert_eq!(g[0].members, vec![0, 1]);
        assert_eq!(rest, vec![3]);
        assert_eq!(group(&bots, &[]).1, vec![0, 1, 2, 3]);
    }

    #[test]
    fn list_checked_warns_on_broken_files_and_stamp_tracks_changes() {
        let d = std::env::temp_dir().join(format!("mt-team-chk-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let empty = stamp(&d);
        std::fs::write(d.join("ok.yaml"), "name: ok\nlead: ok-lead\nworker: ok-w1\n").unwrap();
        std::fs::write(d.join("bad.yaml"), "name: [oops\n").unwrap();
        std::fs::write(d.join("liar.yaml"), "name: other\nlead: x\nworker: y\n").unwrap();
        std::fs::write(d.join("notes.txt"), "ignored").unwrap();
        let (v, warns) = list_checked(&d);
        assert_eq!(v.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["ok"]);
        assert_eq!(warns.len(), 2);
        assert_ne!(stamp(&d), empty);
        assert_eq!(stamp(&d.join("missing")).len(), 1);
        let _ = std::fs::remove_dir_all(&d);
    }
}

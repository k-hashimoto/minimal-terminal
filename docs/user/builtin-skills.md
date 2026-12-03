# 同梱の Claude Code スキル (任意でインストール)

minimal-terminal は、Claude Code 用のスキルをいくつか同梱しています。**自動では何も入りません**。使いたいものだけ、自分でインストールします (設定を AI に変更させるスキル `minimal-terminal-config` は別の仕組みです: [claude-skill.md](claude-skill.md))。

同梱しているスキルは次のとおりです。

| スキル | 内容 |
|---|---|
| `deep-research-and-synthesis` | 依頼を、表面的な情報の羅列ではなく「意思決定や行動に転用できるレベル」まで調査・構造化して報告する |
| `structural-analysis` | 複雑な対象 (システム・概念・業務・コードベースなど) を解剖し、構成要素・階層・関係性・境界線からなる「設計図」を抽出・可視化する |

## 入れ方

### メニューから (チェックボックス)

**Terminal > Manage Built-in Skills…** が新しいタブで一覧を開きます。

```
 [x] 1  deep-research-and-synthesis    not-installed     v1
```

| 入力 | 動作 |
|---|---|
| 番号 (`1`、`1 3`) | チェックを付ける / 外す (複数可) |
| `a` / `c` | 全部選ぶ / 全部外す |
| `i` / `u` / `r` | 選んだものを Install / Update / Remove |
| `q` (または Enter) | 何も入れずに閉じる |

Install の前に、スキルの説明・SKILL.md の見出し・ファイル一覧が表示され、`[y/N]` で同意を取ります。

### コマンドで

```
minimal-terminal skills list [--json | --tsv]
minimal-terminal skills show <name>
minimal-terminal skills install <name>... | --all [--yes] [--force]
minimal-terminal skills update [<name>... | --all] [--yes] [--force]
minimal-terminal skills uninstall <name>... | --all [--yes] [--force]
```

メニューと同じ処理 (同じ関数) を使うので、結果は同じです。端末が無い (スクリプトや AI から実行する) ときは確認できないので `--yes` が必要です。

## 何がどこに入るか

`~/.claude/skills/<name>/` (`CLAUDE_CONFIG_DIR` があれば `$CLAUDE_CONFIG_DIR/skills/<name>/`) にファイルがコピーされ、`<name>/.minimal-terminal-installed.json` (バージョンと内容ハッシュ) が置かれます。スコープは user のみです (プロジェクトの `.claude/skills/` には入れません)。`~/.claude/skills/synced/` には書きません。

## 状態と、守られる規則

| 状態 | 意味 | Install / Update | Remove |
|---|---|---|---|
| `not-installed` | 入っていない | 入れる | - |
| `installed` | 入っていて最新 | 何もしない | 消す |
| `update-available` | アプリ同梱のほうが新しい | Update で更新 | 消す |
| `edited` | 入れたあとに中身を変えた | **確認してから**上書き (`--force` で確認なし) | 確認してから消す |
| `foreign` | 同名のディレクトリがあるが、このアプリが入れたものではない (自作) | **上書きしない** (確認して `y` のときだけ。`update` / `uninstall` は常に触らない) | 触らない |

- 更新は**手動のみ**です。アプリ起動時に通知することも、自動で更新することもありません (アプリを更新したあと `skills list` で `update-available` になっていたら `skills update`)。
- Remove は印のあるディレクトリだけを消します。自作のスキルには触れません。
- 書き込みは一時ディレクトリに作ってから入れ替えるので、途中で失敗しても元のスキルは壊れません。

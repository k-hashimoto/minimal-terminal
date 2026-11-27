# Claude Code スキル (設定を AI に変更させる)

minimal-terminal には、Claude Code に **minimal-terminal 自身の設定** (config.yaml・テーマ・キーバインド・起動レイアウト・フォント・透過など) を安全に変更させるためのスキル `minimal-terminal-config` が同梱されています。「テーマをライトにして」「透過にして」「ショートカットを変えて」のように頼むと、Claude Code が `minimal-terminal config keys` で項目を調べ、`config.yaml` を編集し、`config validate` で検証するところまで行います。

## 何が入るか・どこに入るか

`~/.claude/skills/minimal-terminal-config/` に次のファイルが書き出されます。

| ファイル | 内容 |
|---|---|
| `SKILL.md` | 手順 (場所の確認 → 項目検索 → 編集 → 検証 → 実効値の確認)・反映タイミング・テーマの優先順位・してはいけないこと |
| `reference.md` | 補足 (背景画像・キーバインド・起動レイアウト・テーマの自作) |

環境変数 `CLAUDE_CONFIG_DIR` が設定されているときは、`~/.claude` の代わりにそのディレクトリの `skills/` に入ります。

## 初回起動時の確認 (`ai.claude_skill.install: ask`、既定)

`~/.claude` (または `CLAUDE_CONFIG_DIR`) が存在し、スキルがまだ入っていないとき、起動して少し後に **新しいタブ** が開き、インストーラ (`~/.config/minimal-terminal/scripts/claude-skill-install.sh`) が何をするかを説明して尋ねます。

```
Install now? [y]es / [n]o (ask again in 7 days) / [N]ever ask again:
```

| 入力 | 結果 |
|---|---|
| `y` | スキルをインストールする。以後、アプリ更新時の更新は確認なしで行う |
| `n` (または Enter) | 今回は入れない。7 日間は聞かない |
| `N` / `never` | 以後聞かない・自動でも入れない (手動 `config skill install` / メニューは使える) |

タブはインストーラが終わると閉じます (Enter キーを押したとき)。インストーラはアプリが直接実行するので、シェルの履歴には残りません。端末でない環境では何もしません。

## 入れ方・守られる規則

他アプリ (Claude Code) の領域に書くため、控えめに動きます。

- `~/.claude` (または `CLAUDE_CONFIG_DIR`) が **存在するときだけ** 動きます。無ければ何もせず (新規作成しません)、次回の起動で再確認します。
- インストール済みの印 (バージョンと内容ハッシュ) と回答は `~/.config/minimal-terminal/state/claude-skill.json` に記録されます。
- 同名のディレクトリが既にあり、印が無い (自作した) とき、またはアプリが書いた内容から変わっている (編集した) ときは、**何もせず上書きしません**。
- アプリが書いたままの内容なら、アプリの更新に合わせて最新版へ更新します。
- 自分でスキルを削除した場合 (印はあるのにディレクトリが無い) は、**復活させません**。
- 書き込みに失敗しても警告だけで、起動は続きます。

## 設定 (`ai.claude_skill.install`)

アプリ起動時にだけ参照します (再起動で反映)。

| 値 | 動作 |
|---|---|
| `ask` (既定) | 上記の確認 (初回起動時にターミナルタブで) |
| `always` | 確認せず起動時に自動インストール・更新 |
| `never` | 確認も自動インストールもしない |

```yaml
ai:
  claude_skill:
    install: never
```

## 手動操作

```sh
minimal-terminal config skill install [--force]   # インストール (--force: 編集済み/自作の既存ディレクトリも上書き)
minimal-terminal config skill uninstall           # アプリが書き出したものだけを削除
minimal-terminal config skill path                # インストール先
minimal-terminal config skill status [--json]     # 状態 (installed / outdated / removed / foreign / absent) と回答
minimal-terminal config skill decline [--never]   # 「今はしない」/「今後聞かない」を記録
```

メニュー **Terminal > Install Claude Code Skill…** は、新しいタブで同じインストーラを実行します (「今後聞かない」にしていても使え、n / never を選んでも記録済みの回答は変わりません)。

- 削除は `uninstall` でも `rm -r ~/.claude/skills/minimal-terminal-config` でも構いません。どちらも以後は自動では復活しません。
- スキルを自分用に書き換えたいときは、そのまま編集して構いません (以後アプリは上書きしません)。最新版に戻したいときは `config skill install --force`。

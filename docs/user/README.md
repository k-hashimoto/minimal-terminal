# minimal-terminal 設定ガイド

minimal-terminal の設定方法をまとめたドキュメントです。

## 目次

| ファイル | 内容 |
|---|---|
| [README.md](README.md) | このファイル。設定の全体像 |
| [config-reference.md](config-reference.md) | 全設定項目のリファレンス表 |
| [theme.md](theme.md) | テーマ (設定プロファイル) の作り方・切り替え方 |
| [startup.md](startup.md) | 起動時のグループ / タブ / ペイン分割 / 自動実行コマンド |
| [keybindings.md](keybindings.md) | キーバインド一覧 |
| [filetree.md](filetree.md) | サイドバーのファイルツリー (切り替え・ルート・表示・キー操作・エディタで開く・自動更新・設定) |
| [claude-skill.md](claude-skill.md) | Claude Code スキル (設定を AI に変更させる。自動インストールの規則・オプトアウト・削除方法) |
| [builtin-skills.md](builtin-skills.md) | 同梱の Claude Code スキルを任意でインストール (メニュー / `skills` コマンド・状態・上書きしない規則) |
| [bots.md](bots.md) | bot (実験的。設定済みの Claude Code セッションを開く)・チーム・サイドバーの BOTS・`bot` / `team` コマンド |
| [claude-usage.md](claude-usage.md) | 下バーの Claude Code 使用量 (5h / 週の %。データの取り方・statusLine への組み込み・設定) |
| [editor.md](editor.md) | 組み込みエディタ (ペインとして開く・シェルから `mt-edit`・`$EDITOR` 連携・編集・インデント・名前を付けて保存・外部変更の検知・起動時のセッション復元・設定) |

## 設定ファイルの場所

設定ファイルは YAML 形式の `config.yaml` です。場所は次の優先順位で決まります (上ほど優先)。

1. 起動引数 `--config <path>`
2. 環境変数 `MINIMAL_TERMINAL_CONFIG`
3. `~/.config/minimal-terminal/config.yaml` (既定)

- 既定のパスで起動したとき `config.yaml` が無ければ、最小内容 (`theme: dark.yaml` とコメント) で自動生成されます。組み込みテーマは `themes/builtin/` に書き出されます (差分があるものだけ、起動のたび)。既存の `config.yaml` や `themes/` 直下のファイルは上書きされません。
- `--config` / 環境変数で明示したパスのファイルが存在しない場合は、自動生成されず既定値で起動します。
- ファイルが無い場合は既定値、YAML の構文エラーの場合は全項目が既定値になり、いずれも stderr に警告が出ます。値が不正な項目だけは、その項目のみ既定値に戻ります。未知のキーは警告のみで無視されます。

## テーマの置き場所

テーマは **設定プロファイル** で、`config.yaml` と同じ書式のファイルです。`config.yaml` と同じディレクトリの `themes/` に置きます (既定では `~/.config/minimal-terminal/themes/`)。`theme_dirs` で探すディレクトリを増やせ、組み込みテーマは `themes/builtin/` にあります。

```yaml
theme: dark.yaml    # themes/ → themes/builtin/ → 組み込みの順に探す
```

優先順位は `埋め込み既定 < テーマファイル < config.yaml に明示したキー` です。詳細は [theme.md](theme.md) を参照してください。

## `config` サブコマンド

ウィンドウを開かずに設定を調べる・検証するコマンドです (スクリプトや AI エージェント向け。`--json` で機械可読)。`--config PATH` / `MINIMAL_TERMINAL_CONFIG` で対象の設定ファイルを選べます。何も書き換えません。

| コマンド | 内容 |
|---|---|
| `minimal-terminal config validate [FILE]` | 設定ファイル (省略時は使用中のもの) をアプリと同じローダで検証する。終了コード 0 = 問題なし / 1 = 問題あり (構文エラー・不正な値・未知のキーなど) / 2 = 使い方の誤り・読めない |
| `minimal-terminal config show [--resolved]` | 有効な値を、既定 / テーマ / config のどこ由来かを添えて表示する |
| `minimal-terminal config keys [PREFIX]` | 全設定項目の型・取りうる値・既定値・説明・反映タイミング |
| `minimal-terminal config actions` | キーバインドのアクション名とスコープ・既定のキー ([keybindings.md](keybindings.md)) |
| `minimal-terminal config schema` | 設定ファイルの JSON Schema を出力する |

ほかに `config path` / `themes` / `theme-export` / `skill ...` があります ([theme.md](theme.md)、[claude-skill.md](claude-skill.md))。

## 設定の開き方・反映方法

| 操作 | 内容 |
|---|---|
| `Cmd+,` (メニュー「Settings…」) | `config.yaml` を内蔵エディタで開く (開いていればそのタブへ移動、保存で自動リロード)。既定パスで無ければ生成してから開く |
| `Cmd+Shift+R` (メニュー「Reload Config」) | 設定を手動でリロード |
| 自動リロード | `config.yaml` と使用中のテーマファイルを約 0.5 秒間隔で監視し、保存すると自動反映 |

- リロードに成功するとステータスバーに「Config reloaded」と表示されます。警告があれば件数も表示され、詳細は stderr に出ます。
- YAML の構文エラーなどでリロードに失敗した場合は、直前の設定が維持されます。

## セッション復元

終了時のレイアウト (グループ / タブ / ペイン分割 / ターミナルの作業ディレクトリ / 開いていたファイルとカーソル位置) は `~/.config/minimal-terminal/state/session.json` に保存され、次の起動で復元されます (`session.restore`、既定 true)。未保存の編集内容は復元されません。自分で `startup:` を書いているときは startup が優先され、復元も保存も行いません (テーマ既定の `startup` は保存済みセッションが無いときだけ使われます)。複数のインスタンスを同時に動かすと最後に書いたものが勝ちます。詳細は [editor.md](editor.md)。サイドバーの表示モード (グループ / ファイルツリー)・開閉・幅と展開中のディレクトリ ([filetree.md](filetree.md))、ウィンドウの大きさ・位置・最大化状態 (`session.restore_window`、既定 true。自分で `startup:` を書いたときは復元しない) も保存されます。

## 再起動が必要な項目

次の項目は変更しても実行中のウィンドウには反映されません (旧値を維持し、ステータスバーに通知されます)。

- `window.columns` / `window.rows`
- `window.opacity` を 1.0 をまたいで変更したとき (不透明 ⇔ 半透明)
- `window.blur`
- `startup` (起動時のみ適用)

`terminal.*` (shell / args / working_directory / env / scrollback) と `editor.set_editor_env` は、**新しく開くタブ / ペインから** 反映されます (既存のものは変わりません)。

全項目の反映タイミングは [config-reference.md](config-reference.md) を参照してください。

## これらのドキュメントについて

`~/.config/minimal-terminal/docs/` 以下のファイルは minimal-terminal の起動時に自動生成されます。内容が更新された場合のみ上書きされるため、**ここを編集しても保持されません**。メモなどは別の場所に置いてください (docs/ 内に置いた他のファイルは削除・変更されません)。

## サンプル bot

初回起動時に、サンプル bot `mt-pdm` (プロダクトマネージャー役) と `mt-dev` (開発者役) が `~/.minimal-terminal/bots/` (`$MINIMAL_TERMINAL_ROOT` でルートを変更可) に 1 回だけ配置されます。互いに送れるよう `links` が設定済みで、すぐ `bot send` で送り合えます (`claude` が必要)。workdir は bot ごとに `~/.minimal-terminal/workdirs/<ランダム文字列>` です (`$MINIMAL_TERMINAL_WORKDIRS_DIR` で変更可。以前の `/tmp/minimal-terminal/bots/…` の bot は `minimal-terminal bot migrate` で移せます)。`bot.yaml` / `ROLE.md` は自由に編集できます。削除しても復活しません (配置済みマーカー `.samples-seeded`。消すと再配置)。同名の既存 bot は上書きされません。あわせて Issue 起票〜PR 作成のチーム `issue-team` (Issuer と企画・開発) も配置されます。詳細は [bots.md](bots.md)。

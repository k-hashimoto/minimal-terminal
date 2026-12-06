---
name: minimal-terminal-config
description: >-
  Use when the user wants to change or check the settings of minimal-terminal (the terminal/editor app
  itself): config.yaml, themes (dark/light/colors), keybindings, startup layout (groups/tabs/split panes),
  font, window opacity/transparency/blur/background image, sidebar, editor options. Also when asked why a
  setting has no effect. / minimal-terminal(このターミナルアプリ)の設定・テーマ・キーバインド・起動レイアウト・
  フォント・透過・背景画像・サイドバーなどを変更/確認したい時に使う。「ターミナルの設定を変えて」
  「テーマをライトにして」「透過にして」「フォントサイズを上げて」「ショートカットを変更」「起動時にこのコマンドを
  自動実行して」「設定が効かない」といった依頼で起動する。Do not use for other terminals (Ghostty, iTerm, etc.).
---

# minimal-terminal の設定を変更する

minimal-terminal は `config` サブコマンドで、設定の場所・項目一覧・検証・実効値の確認ができる(どれも GUI を開かず、ファイルも書き換えない)。**項目名や値を推測で書かず、必ず下の手順で確認しながら編集する。** 補足(レシピ・起動レイアウト・テーマの詳細)は同じディレクトリの `reference.md`。

## 0. コマンドを見つける

`minimal-terminal --version` ではなく `minimal-terminal config path` が通るかで確認する。PATH に無ければ次を順に探し、見つかったパスを以降 `minimal-terminal` の代わりに使う:

1. `/Applications/minimal-terminal.app/Contents/MacOS/MinimalTerminal`(`scripts/bundle.sh` は実行ファイルを `MinimalTerminal` という名前で入れる。中身は `minimal-terminal` と同一。`Contents/MacOS/minimal-terminal` の場合もある)。旧名 `/Applications/MinimalTerminal.app/Contents/MacOS/MinimalTerminal` も試す
2. `~/Library/Mobile Documents/com~apple~CloudDocs/minimal-terminal/` 配下の `*.app/Contents/MacOS/MinimalTerminal`(同じく `minimal-terminal` の場合もある)
3. cargo build したリポジトリの `target/release/minimal-terminal`
4. 起動中のプロセス: `ps -axo command | grep '[m]inimal-terminal'` で出るパス

## 手順

1. **場所を確認**: `minimal-terminal config path --json`(設定本体 `~/.config/minimal-terminal/config.yaml`、`themes/` ディレクトリなど。`--config PATH` / `$MINIMAL_TERMINAL_CONFIG` で変わる)。
2. **項目を探す**: `minimal-terminal config keys [PREFIX] [--json]`(型・許容値・既定値・説明・反映タイミング)。例: `config keys window`。キーバインドは `config actions`、テーマ名は `config themes`。**`config keys` に無いキーは存在しない。**
3. **編集**: `config.yaml`(または自作テーマファイル)を編集する。**書くのは変更したいキーだけ。** 既存のコメントや他の項目は残し、ファイルを丸ごと書き換えない。色は `#rrggbb`。
4. **検証**: `minimal-terminal config validate [--json]`。終了コード 0=問題なし、1=問題あり(行・列つき)、2=読めない。**警告(不正値・未知キー)も 1 を返す。アプリは警告して無視するだけなので「書いたのに効かない」状態になる。必ず直して 0 にする。**
5. **反映**: 保存すると起動中のアプリが約 0.5 秒で自動リロードする(Cmd+Shift+R でも可)。構文エラーのときは直前の設定が保たれる。
6. **確認**: `minimal-terminal config show --resolved [--json]` で実効値と由来(`default` / `theme` / `config`)を確認する。

## 反映タイミング(`config keys` の apply 列)

| apply | 意味 |
|---|---|
| `immediate` | 保存で即時反映 |
| `new_panes` | 以降に開く新規タブ/ペインから(開いているペインは変わらない) |
| `restart` | **アプリの再起動が必要**。リロードしても旧値のまま |
| `conditional` | `window.opacity` は 1.0 を跨ぐ変更(不透明⇔透過)のみ再起動が必要 |

再起動が必要な項目(`window.columns/rows/blur`、`startup.*`、`ai.*`)を変えたら、**ユーザーに再起動をお願いする**。AI がアプリを終了・再起動・kill してはいけない(ユーザーの作業中ターミナルが消える)。`config show` は再起動までは旧値のままのことがある。

## テーマの優先順位

```
埋め込み既定 (= dark)  <  テーマファイル (config.yaml の `theme:` で指定)  <  config.yaml に書いたキー
```

- テーマ切替は config.yaml の `theme: light.yaml`(または `dark.yaml`)の書き換え。キー単位でマージされる。
- テーマを替えても色が変わらないなら、config.yaml 側に `theme.*` / `font.*` が残っている。`config show --resolved` で `origin: config` の項目を探し、不要なら config.yaml から消す。
- 組み込みテーマ名: `dark` / `light` / `solarized-dark` / `solarized-light` / `gruvbox-dark` / `gruvbox-light` / `dracula` / `nord` / `tokyo-night` / `lagoon-dark` / `lagoon-light` / `cyberpunk` / `dark-glass` / `modern-roomy`(dark の配色で `ui.corner_radius` 12・`pane_padding` 6・`sidebar_padding` 12・`tab_bar_height` 42、`show_tab_meta` と `editor.wrap` を true、`window.titlebar_style` を hidden にした、ゆったり・角丸の版) (dark の配色に `window.opacity: 0.6` と `blur: true` を足した透過版)。`theme: nord` のように名前で選ぶ(`config themes` で一覧)。
- グループタブの置き場所は `ui.tab_layout: sidebar | titlebar`(従来の `ui.group_tabs` は非推奨だが読む)。この 2 キーだけは、キー単位ではなく**層単位**で解決する: テーマと config.yaml のうち、どちらかのキーを書いている一番上の層が勝つ(組み込みテーマが書く `group_tabs: false` は config.yaml を上書きしない)。同じ層に両方あれば `tab_layout` 優先。自作テーマに `tab_layout` を書かない。`ui.mascot` は `titlebar` が前提。
- タイトルバーは `window.titlebar_style: transparent | hidden`(macOS。`hidden` は信号機ボタンを隠すだけで、上端の行は残りドラッグで移動できる。OS 標準タイトルバー(`native`)は選べない)。再起動不要。
- 「ダーク時だけ/ライト時だけ」の設定は config.yaml ではなく自作テーマファイル(`config theme-export light > <config dir>/themes/mylight.yaml` で作り、`theme: mylight.yaml`)に書く。
- **`themes/builtin/` 配下と `config.schema.json`、`docs/` は編集しない**(アプリが起動のたびに書き戻す)。リポジトリの `themes/*.yaml` も個人設定として書き換えない。

## 典型レシピ

```yaml
# 透過を強くする (opacity 0.0 透明〜1.0 不透明。現在 1.0 からの変更は再起動が必要)
window:
  opacity: 0.7
  blur: true            # 再起動が必要 (macOS)
```
```yaml
theme: light.yaml       # ライト/ダーク切替
```
```yaml
font:                   # ターミナルとエディタ共通 (エディタだけなら editor.font)
  family: JetBrains Mono
  size: 13.0
keybindings:
  new_tab: "cmd-n"      # 既定の cmd-t から変更。null で無効化。[ ] , を含むキーは引用符で囲む
```

その他(背景画像、起動時レイアウト `startup:`、テーマの自作)は `reference.md`。

## してはいけないこと

- `config validate` を省略する/警告を残したまま完了にしない。
- `config keys` に無い項目を推測で書かない。config.yaml を丸ごと上書きしない。
- `startup.*.command` は起動時にシェルへそのまま入力・実行される。ユーザーが明示していないコマンドを書かない。
- アプリの終了・再起動を勝手にしない(必要ならユーザーに依頼)。
- `themes/builtin/`・`config.schema.json` を編集しない。
- 設定と無関係なファイルや、`~/.claude` 側(このスキル自身)を変更しない。

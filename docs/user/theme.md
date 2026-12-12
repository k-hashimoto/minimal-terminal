# テーマ

minimal-terminal のテーマは **設定プロファイル** です。テーマファイルは `config.yaml` と同じ書式で、配色だけでなくフォント・ウィンドウ・ターミナル設定・起動レイアウトもテーマごとに持てます。

## 使い方

`config.yaml` に、テーマファイルを文字列で指定します。

```yaml
theme: dark.yaml
```

初回起動 (既定パス) では最小内容の `config.yaml` が生成されます。組み込みテーマ (`dark` / `light` など) は `themes/builtin/` に書き出されます (下記)。light は GitHub Light 風の配色 (背景 `#ffffff`、前景 `#1f2328`) で、他の項目は dark と同じです (ただし余白・角丸は下記のとおり dark より控えめ)。

ほかに `solarized-dark` / `solarized-light` / `gruvbox-dark` / `gruvbox-light` / `dracula` / `nord` / `tokyo-night` (いずれも公式パレット準拠で、出典とライセンスは各ファイル先頭のコメントに記載)、このアプリ独自配色の `lagoon-dark` / `lagoon-light` / `cyberpunk` (design/sidebar-mockup.html の Neo Cypher 配色。深い藍黒の背景にエレクトリックシアン・サイバーバイオレット・ローズマゼンタ・ミント。サイドバー・上部バー・選択行・hover・境界線は青紫 (`theme.surface_tint`) へ寄せた藍色で、選択行の左線とフォーカス枠はシアン (`theme.accent`)、サイドバーの文字は選択中が氷白・非選択が鋼青 (`theme.sidebar_text` / `theme.sidebar_text_dim`。ターミナル・エディタの文字色は変えない)、アンバーは警告 (`attention`) だけ。`window.opacity: 0.95`・`ui.corner_radius: 3`・`ui.show_tab_meta: true`・`window.titlebar_style: hidden`) と、dark の配色で `window.opacity: 0.6`・`blur: true` にした透過テーマ `dark-glass`、dark の配色で余白と角丸を広げた `modern-roomy` (`ui.corner_radius: 12` / `pane_padding: 6` / `sidebar_padding: 12` / `tab_bar_height: 42`。あわせて `ui.tab_layout: sidebar` / `ui.show_tab_meta: true` / `editor.wrap: true` / `window.titlebar_style: hidden` (信号機ボタンを隠す。ウィンドウの移動は上端の行の空き領域のドラッグでできる) を既定にする。これらは config.yaml で上書きできる。config.yaml に `group_tabs` / `tab_layout` を書いていれば、そちらが優先) があります。`theme: nord` のように名前で選べます (`blur` の変更は再起動が必要)。

### 余白・角丸の既定 (変更のお知らせ)

`dark` / `solarized-dark` / `solarized-light` は、余白と角丸を「ゆったり・角丸あり」に揃えました: `ui.corner_radius: 12` / `ui.pane_padding: 6` / `ui.sidebar_padding: 12` / `ui.tab_bar_height: 42` (配色・フォントなどは変えていません)。`dark` は既定のテーマなので、テーマを指定していない場合も見た目が変わります。それ以外のテーマ (`dark-glass` / `light` / `dracula` / `gruvbox-dark` / `gruvbox-light` / `lagoon-dark` / `lagoon-light` / `nord` / `tokyo-night`。`cyberpunk` は独自の値を持つ) は従来の値 (7 / 1 / 8 / 38) のままです。

変更前の見た目に戻すには、config.yaml に次を書きます (config.yaml の指定はテーマより優先されます)。

```yaml
ui:
  corner_radius: 7
  pane_padding: 1
  sidebar_padding: 8
  tab_bar_height: 38
```

## 優先順位

```
埋め込み既定 (= themes/dark.yaml)  <  テーマファイル  <  config.yaml に明示したキー
```

- `config.yaml` は「テーマに対する上書き」です。キー単位でマージされ、マップは再帰マージ、リストは置換、`null` は下位の値を消しません。
- **すでに完全な設定が書かれた config.yaml** では、書かれた値がテーマより優先されます。テーマを切り替えても、config.yaml に書いた項目は変わりません。テーマの値を使いたい項目は config.yaml から削除してください。

```yaml
# config.yaml: テーマを使いつつ一部だけ上書き
theme: light.yaml
font:
  size: 13.0
window:
  opacity: 0.9
```

## テーマ名の探索順

`theme: <名前>` の名前だけを書いた場合 (`dark` / `dark.yaml` / `mine`)、次の順に探し、**最初に見つかったもの** を使います。同じ名前が複数あれば上が優先です。

| 順 | 場所 | 用途 |
|---|---|---|
| 1 | `theme_dirs` に書いたディレクトリ (書いた順) | 共有・別管理のテーマ置き場 |
| 2 | `<config.yaml のあるディレクトリ>/themes/` | あなた自身のテーマ |
| 3 | `<config.yaml のあるディレクトリ>/themes/builtin/` | アプリが書き出す組み込みテーマ (編集しない) |
| 4 | アプリに埋め込まれたコピー | `builtin/` が無い・消えたときの最後の砦 |

- 既定では `~/.config/minimal-terminal/themes/` です。`--config` / `MINIMAL_TERMINAL_CONFIG` で config の場所を変えた場合は、その config と同じディレクトリの `themes/` を使います。
- 拡張子は省略可能です (`theme: dark` → `dark.yaml` → `dark.yml` → `dark` の順に探します)。
- パス指定 (`~/…` / `/…` / `./…` / `../…`) は探索せず、そのパスを使います。`./…` `../…` は config.yaml のあるディレクトリ基準です。
- 設定値の中の相対パス (`window.background_image.path: ./bg.png` など) は、**その値を書いたファイルのディレクトリ基準** です。
- 何が使えるかは `minimal-terminal config themes` で一覧できます (`dir` / `user` / `builtin` / `embedded` のどこに解決されるか付き)。

### `theme_dirs` (config.yaml)

```yaml
theme_dirs:
  - ~/dotfiles/mt-themes     # ~ は展開されます
  - ./team-themes            # 相対パスは config.yaml のあるディレクトリ基準
```

- 上から順に探します。`themes/` より前なので、同名なら `theme_dirs` のテーマが優先されます。
- 存在しないディレクトリは警告してスキップします (アプリは起動します)。
- このキーを読むのは `config.yaml` だけです (テーマファイルに書いても効きません)。

### 組み込みテーマ (`themes/builtin/`)

- 起動のたびに、組み込みテーマのうち **ファイルが無い・内容が違うものだけ** を `themes/builtin/` に書き出します。アプリを更新すると、更新されたテーマに自動で入れ替わります。
- 各ファイルの先頭に「アプリが管理するファイルです」というコメントが付きます。**ここは編集しないでください** (次回起動で元に戻ります)。編集したい場合は `themes/` にコピーします。
  ```sh
  minimal-terminal config theme-export dark > ~/.config/minimal-terminal/themes/mydark.yaml
  ```
- `themes/` 直下のファイルは **一切上書きされません**。書き出しに失敗しても警告だけで、埋め込みのコピーで動き続けます。
- アプリから消えた (廃止された) 組み込みテーマのファイルは、自動では削除されません。不要なら手で消してください。

### 以前のバージョンで生成された `themes/dark.yaml` / `themes/light.yaml`

以前のバージョンは `themes/` 直下に `dark.yaml` と `light.yaml` を書き出していました。それらは **あなたのテーマとして従来どおり動きます** (探索順 2 番目なので `builtin/` より優先)。ただし古いコピーなので、**アプリ更新によるテーマの変更は反映されません**。更新を反映したいときは、そのファイルを削除してください。削除すると `themes/builtin/` の最新版が使われます。手を加えていた場合は、別名 (`mydark.yaml` など) にしてから使うと安全です。

## テーマファイルに書ける内容

`ui` / `font` / `editor` / `session` / `filetree` / `window` / `terminal` / `theme` / `startup` の各セクションを `config.yaml` と同じ書式で書けます (項目は [config-reference.md](config-reference.md) を参照)。省略した項目は下位 (埋め込み既定) の値になります。

```yaml
# ~/.config/minimal-terminal/themes/solarized.yaml
font:
  size: 12.0
window:
  opacity: 0.92
theme:
  mode: dark
  foreground: "#839496"
  background: "#002b36"
  ansi:
    normal: ["#073642", "#dc322f", "#859900", "#b58900", "#268bd2", "#d33682", "#2aa198", "#eee8d5"]
    bright: ["#002b36", "#cb4b16", "#586e75", "#657b83", "#839496", "#6c71c4", "#93a1a1", "#fdf6e3"]
```

旧形式 (トップレベルに `mode` / `foreground` / `background` / `ansi` を直接書く) も使えます。新形式の `theme:` セクションがあればそちらが優先されます。

> 注意: テーマファイルにも `startup` を書け、そこに書いたコマンドは起動時に自動実行されます。他人のテーマを使う前に中身を確認してください。

## 反映のタイミング

`config.yaml` と使用中のテーマファイルは約 0.5 秒間隔で監視され、保存すると自動で反映されます (`Cmd+Shift+R` でも手動リロード可)。`theme:` の指定を変えた場合も検知されます。

| 項目 | 反映 |
|---|---|
| `font.*`、`theme.*` (配色 / mode)、`ui.*` (サイドバー幅・グループアイコン)、`window.opacity` (1.0 をまたがない変更)、`window.background_image` | 即時 |
| `terminal.shell` / `args` / `working_directory` / `env` / `scrollback` | 新しく開くタブ/ペインから |
| `window.columns` / `rows`、`window.opacity` の 1.0 またぎ、`window.blur`、`startup` | 再起動が必要 (旧値を維持しステータスバーに通知) |

## フォールバック

- テーマファイルが無い、または構文エラーの場合: 警告して埋め込みの dark を使います。
- 名前が `dark` / `light` で実ファイルが無い場合: 警告なしで埋め込みの同名テーマを使います。
- 値が不正な項目は項目単位で既定値に戻り (警告あり)、未知のキーは警告のみで無視されます。

## 補足

- `mode: system` は起動時に OS の外観に合わせるだけで、OS の light/dark 切り替えへの自動追従はしません。
- `Cmd+,` が開くのは常に `config.yaml` です (テーマファイルは直接編集してください)。

## 承認待ちの色

`theme.attention` に `"#rrggbb"` で指定します。サイドバーで、Claude Code が権限確認 (許可プロンプト) を待っているグループ名と、BOTS の bot 名 (`ui.show_bot_activity` が有効なとき。[bots.md](bots.md)) をこの色にします。No / Esc で確認が終われば元の色に戻ります。dark 系の組み込みテーマは `#e3b341`、light 系は `#9a6700` です。省略すると、背景色から導出した琥珀色になります。

```yaml
theme:
  attention: "#e3b341"
```

### 完了の色

`theme.attention_done` に `"#rrggbb"` で指定します。Claude Code が処理を終えて入力待ちになった (まだ見ていない) グループ名と BOTS の bot 名をこの色にします。承認待ちと同時なら `theme.attention` が優先です。dark 系の組み込みテーマは `#58a6ff`、light 系は `#0969da` です。省略すると背景色から導出した青になります。`ui.notify_on_done: false` で通知自体を止められます。

```yaml
theme:
  attention_done: "#58a6ff"
```

### サイドバー最下部の「承認待ち」一覧

いずれかのペイン (bot のペインも通常のペインも) で Claude Code が権限確認を待っている間、サイドバーの一番下に「承認待ち」の一覧が出ます。行には `bot 名 · セッション名` または `グループ名 · タブ名` が出て、クリックするとそのペインへ移動します (別グループ・別タブでも)。複数あるときは待ち始めた順 (古い順) に全部並び、承認・拒否して待ちが解消すると行は自動で消えます。待ちが 0 件のときは何も出ず、領域も取りません。bot のペインは `ui.show_bot_activity` が有効なときだけ対象です。通知音・Dock・件数バッジはありません。

## エディタの配色

組み込みエディタ ([editor.md](editor.md)) の色は、`theme:` セクション内の `editor:` で指定します (`line_number` 行番号 / `current_line` 現在行の背景 / `selection` 選択範囲 / `cursor` カーソル / `search_match` 検索の一致の背景 / `search_current` 現在の一致の背景 / `syntax` シンタックスハイライト)。dark / light には値が入っています。これらを持たない旧形式のテーマは、前景色と背景色から自動導出されます。エディタの設定項目 (`editor:` セクション: `tab_width` など) もテーマごとに持てます。

```yaml
theme:
  editor:
    selection: "#264f78"
    cursor: "#aeafad"
    search_match: "#613214"
    search_current: "#9e6a03"
    syntax:
      keyword: "#569cd6"
      comment: "#6a9955"
```

## ファイルツリーの配色

サイドバーのファイルツリー ([filetree.md](filetree.md)) の色は `theme:` 内の `filetree:` で指定します (`foreground` 文字 / `directory` ディレクトリ / `selection` 選択行の背景 / `active_file` アクティブなエディタのファイル / `muted` アイコン・ルートのパス・「…他 N 件」 / `git_modified` git で変更ありのファイル (M) / `git_added` 新規・未追跡のファイル (U/A))。dark / light には値が入っています。持たない旧形式のテーマは前景色と背景色から導出されます。半透明 (`window.opacity`) のときの背景はサイドバーと同じ扱いです。`filetree:` セクション (`root` / `show_hidden` など) もテーマごとに持てます。

```yaml
theme:
  filetree:
    directory: "#569cd6"
    selection: "#37373d"
    active_file: "#e5c07b"
```

### シンタックスの色

`theme.editor.syntax.<カテゴリ>` に `"#rrggbb"` で指定します。config.yaml やテーマで一部のカテゴリだけ書いても、他のカテゴリは (テーマ → 埋め込み既定の順に) 引き継がれます。どこにも色が無いカテゴリは前景色で表示されます。言語ごとのトークンは、各 grammar のハイライト定義の名前 (`@keyword.control` など) をこの表のカテゴリへ割り当てています。

| キー (`theme.editor.syntax.<キー>`) | 対象 | dark 既定 | light 既定 |
|---|---|---|---|
| `keyword` | キーワード (`fn` `if` `class` …) | `"#569cd6"` | `"#cf222e"` |
| `string` | 文字列・文字リテラル | `"#ce9178"` | `"#0a3069"` |
| `escape` | 文字列内のエスケープ (`\n` など) | `"#d7ba7d"` | `"#0550ae"` |
| `comment` | コメント | `"#6a9955"` | `"#6e7781"` |
| `function` | 関数・メソッド・マクロ名 | `"#dcdcaa"` | `"#8250df"` |
| `type` | 型・クラス・名前空間 | `"#4ec9b0"` | `"#953800"` |
| `number` | 数値リテラル | `"#b5cea8"` | `"#0550ae"` |
| `constant` | 定数・`true`/`false`/`null` など | `"#4fc1ff"` | `"#0550ae"` |
| `variable` | 変数・引数 | `"#9cdcfe"` | `"#24292f"` |
| `property` | プロパティ・フィールド・JSON/YAML のキー | `"#9cdcfe"` | `"#0550ae"` |
| `operator` | 演算子 | `"#d4d4d4"` | `"#cf222e"` |
| `punctuation` | 括弧・区切り記号 | `"#9b9b9b"` | `"#57606a"` |
| `tag` | HTML/JSX のタグ名 | `"#569cd6"` | `"#116329"` |
| `attribute` | 属性名・Rust の `#[...]` など | `"#9cdcfe"` | `"#0550ae"` |
| `heading` | Markdown の見出し | `"#569cd6"` | `"#0550ae"` |
| `link` | リンク・URL | `"#3794ff"` | `"#0969da"` |
| `emphasis` | Markdown の強調 (`*em*` `_em_`) | `"#c586c0"` | `"#8250df"` |
| `strong` | Markdown の太字 (`**strong**`) | `"#e5c07b"` | `"#953800"` |
| `code` | Markdown のインラインコード・コードブロック (言語未対応のもの) | `"#ce9178"` | `"#0a3069"` |

旧形式のテーマ (`theme.editor` を持たず foreground/background だけを指定) は、背景の明るさで上の dark / light どちらかのパレットが使われます。

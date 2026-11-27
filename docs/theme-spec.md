# テーマ仕様 (テーマ = 設定プロファイル)

テーマファイルは **config.yaml と同じスキーマ** で、全ての設定をテーマごとに持てる。

## 合成の優先順位
```
埋め込み既定 (= themes/dark.yaml)  <  テーマファイル  <  config.yaml に明示されたキー
```
- config.yaml は「テーマに対する上書き」。キー単位でマージする (マップは再帰マージ、リストは置換、`null` は下位の値を消さない)。
- **既に完全な設定が書かれている config.yaml** は、書かれた値がテーマに勝つ (テーマを切り替えても、config.yaml に書かれた項目は変わらない)。テーマの値を使いたい項目は config.yaml から削除する。
- config.yaml の `theme:` がマップの従来形式は、そのまま config.yaml 側の上書きとして働く (後方互換)。

## config.yaml
```yaml
theme: dark.yaml      # 文字列 => テーマファイル参照
font:
  size: 13.0          # テーマより優先される上書き
```
初回起動 (既定パス) では config.yaml は `theme: dark.yaml` とコメントのみの最小内容で生成される (内容は `config.example.yaml`)。

## テーマファイル
受け付けるセクション: `startup`(起動時レイアウト。docs/startup-spec.md) / `ui`(sidebar_width) / `font` / `window`(columns, rows, opacity, blur, background_image) / `terminal`(shell, args, working_directory, scrollback, env) / `theme`(mode, foreground, background, ansi.normal/bright)。省略した項目は下位の値になる。

旧形式 (トップレベルに `mode` / `foreground` / `background` / `ansi` を直接書く) も引き続き使える。新形式の `theme:` セクションがあればそちらが優先。

## パス解決
| 指定 | 解決先 |
|---|---|
| `dark.yaml` (名前のみ) | `<config.yaml のあるディレクトリ>/themes/dark.yaml` |
| `~/…` / `/…` | そのパス |
| `./…` / `../…` | config.yaml のあるディレクトリ基準 |

- 既定では `~/.config/minimal-terminal/themes/`。`--config` / `$MINIMAL_TERMINAL_CONFIG` で config の場所を変えた場合は、その config と同じディレクトリの `themes/` を使う。
- 拡張子省略可 (`theme: dark` => `dark.yaml` → `dark.yml` → `dark`)。
- 設定値内の相対パス (`window.background_image.path: ./bg.png` 等) は、**その値を書いたファイルのディレクトリ基準**: テーマファイル内ならテーマファイルのディレクトリ、config.yaml 内なら config.yaml のディレクトリ。`~` と絶対パスは従来通り。

## 初回書き出し
既定パスで起動し config.yaml が無いとき:
- `config.yaml` — 最小内容 (`theme: dark.yaml` + 上書きの書き方のコメント)
- `themes/dark.yaml` / `themes/light.yaml` — 全設定項目を含む完全な内容 (コメント付き)。light は GitHub Light 風配色 (背景 `#ffffff`、前景 `#1f2328`、`mode: light`) で、他の項目は dark と同じ。
- 既存ファイルは上書きしない。失敗は警告のみ。`--config` / 環境変数で明示したパスでは書き出さない。
- 埋め込み既定 (`Config::default()`) は `themes/dark.yaml` (`include_str!`) から導出され、テストで整合を保つ。

## フォールバック
- テーマファイルが無い / 構文エラー: 警告して埋め込み dark (既定) を使う。名前が `dark` / `light` で実ファイルが無い場合は警告なしで埋め込みの同名テーマ。
- 値が不正な項目: 項目単位で既定 + 警告。未知キー: 警告のみ。

## リロードと反映
mtime ポーリング (500ms) / Reload Config (Cmd+Shift+R) が config.yaml と使用中のテーマファイルを監視する。テーマファイルの変更・`theme:` の指定変更の両方を検知する。Cmd+, が開くのは従来どおり config.yaml。

| 項目 | テーマ切替/リロード時 |
|---|---|
| `font.*`, `theme.*` (配色/mode), `ui.sidebar_width`, `window.opacity` (1.0 を跨がない変更), `window.background_image` | 即時反映 |
| `terminal.shell/args/working_directory/env/scrollback` | 新規タブ/ペインから反映 |
| `window.columns/rows`, `window.opacity` の 1.0 跨ぎ, `window.blur` | 再起動が必要 (旧値を維持しステータスバーに通知) |

## mode: system
`mode` の値に従うだけ。OS の light/dark に応じた自動切替は対象外。

## 今後の課題
- OS の外観に連動したテーマ自動切替、テーマ選択UI。
- `theme.active_pane_border` など色項目の追加。

## エディタの配色・設定 (追加)

- `theme.editor.{line_number,current_line,selection,cursor}` (`#rrggbb`) を追加。dark/light の themes/*.yaml に値を持つ。`editor:` セクション (tab_width / insert_spaces / line_numbers / wrap / font) も設定プロファイルの一部として同じ合成ルール (埋め込み既定 < テーマ < config.yaml、キー単位マージ) に従う。
- 旧形式テーマ (`theme.editor` なし) で、そのレイヤーが foreground/background を指定している場合、editor 色は前景/背景から導出する (`config::derive_editor_colors`)。指定が無ければ埋め込み既定を維持。
- 段階2-b: `theme.editor.search_match` / `search_current` (検索の一致 / 現在の一致の背景) と `theme.editor.syntax.<カテゴリ>` (16 カテゴリ: keyword string escape comment function type number constant variable property operator punctuation tag attribute heading link) を追加。`editor.syntax_highlight` / `editor.syntax_max_bytes` も設定プロファイルの一部。合成は同じ (埋め込み既定 < テーマ < config.yaml、カテゴリ単位)。旧形式テーマ (そのレイヤーが foreground/background を指定し editor 色が無い) は search 色を前景/背景から導出し、syntax は背景の明るさで dark/light の組み込みパレット (`config::derive_syntax_colors`) を使う。
- 仕様全体は `docs/editor-spec.md`。

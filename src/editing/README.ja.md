# src/editing/

[English](README.md) | 日本語

組み込みエディタ。`editor.rs` と `markdown_view.rs` 以外は GUI 非依存で、単体テストされる。

| ファイル | 役割 |
|---|---|
| `editor.rs` | エディタペイン。描画・キー/マウス/IME・ファイル入出力 |
| `buffer.rs` | テキストバッファ。rope・カーソル/選択・undo/redo |
| `syntax.rs` | シンタックスハイライト (tree-sitter) |
| `sqllex.rs` | 手書きの SQL レキサ (dbt の Jinja 対応) |
| `search.rs` | 検索バーの検索・置換モデル |
| `diskwatch.rs` | 開いているファイルの外部変更の検出 |
| `filetabs.rs` | 1 つのエディタペイン内のファイルタブの管理 |
| `largefile.rs` | 大きなファイルを開く前のサイズ確認 |
| `markdown_preview.rs` | Markdown プレビュー (ブロックの木) |
| `markdown_view.rs` | プレビューのブロックを gpui 要素として描画 |

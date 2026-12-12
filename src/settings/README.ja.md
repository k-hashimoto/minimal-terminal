# src/settings/

[English](README.md) | 日本語

設定まわり。項目の型・説明の定義は `schema.rs` だけ。`docs/ai-config.md`、`docs/contributing.md` も参照。

| ファイル | 役割 |
|---|---|
| `config.rs` | `config.yaml` とテーマの読み込み、組み込みの既定値 |
| `schema.rs` | 設定の型定義。生成ファイルの元 |
| `keymap.rs` | キーの割り当て可能なアクションと既定キー |
| `themes.rs` | テーマの探索 |
| `startup.rs` | 起動レイアウト (グループ・タブ・分割ペイン) |
| `ui_tokens.rs` | 共通の UI デザイントークン (混色比・角丸・余白) |
| `docs.rs` | 同梱のユーザー向けドキュメントを起動時に設定ディレクトリへ書き出す |

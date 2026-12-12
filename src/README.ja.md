# src/

[English](README.md) | 日本語

| 場所 | 役割 |
|---|---|
| `main.rs` | エントリポイント。サブコマンドの振り分けとウィンドウの起動 |
| `cli.rs` | `config validate` などの設定まわりの CLI |
| `workspace.rs` | アプリ本体。グループ・タブ・ペイン・サイドバーの状態、描画、キー処理 |
| `bin/` | 補助バイナリ (`mt-edit`: ターミナルからファイルをエディタで開く) |
| `bot/` | bot (unit) の定義・管理・メッセージ配送・CLI。仕様は `docs/bot-spec.md` |
| `editing/` | 組み込みエディタ。バッファ、シンタックスハイライト、検索、Markdown プレビュー |
| `github/` | GitHub Issues の一覧・詳細画面 (`gh` コマンド経由) |
| `pane/` | ペインの実体。ターミナル、`mt-edit` 用の IPC、セッションの保存・復元、パス入力プロンプト |
| `settings/` | `config.yaml`、スキーマ、テーマ、キーマップ、起動レイアウト、ユーザー向けドキュメントの書き出し |
| `skills/` | Claude Code 用スキルの同梱とインストール |
| `ui/` | 小さな UI 部品。エージェントアイコン、ファイルツリー、git 状態、タブのメタ情報 |

## 置き場所の目安

- GUI に依存しない判断ロジックは、各フォルダの中に分けて置く (単体テストしやすくするため)。
- 設定項目の定義は `settings/schema.rs` だけ。生成ファイルの再生成手順は `docs/contributing.md`。
- `pane/ipc_proto.rs` は `mt-edit` と共有するため、`#[path]` で読み込まれている。移動するときは `src/bin/mt-edit.rs` と `tests/mt_edit.rs` も直す。

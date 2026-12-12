# src/bot/

[English](README.md) | 日本語

bot (unit) の定義・管理・メッセージ配送・CLI。仕様は `docs/bot-spec.md`、`docs/bot-units.md`。

| ファイル | 役割 |
|---|---|
| `bot.rs` | bot の中核。作成・起動・一覧。bots ルート配下のファイルが正 |
| `unit.rs` | unit のマニフェスト (`bot.yaml`)、system unit、実効 grants |
| `unit_ops.rs` | unit 全体の操作 (作成・改名・削除) |
| `unit_settings.rs` | 実効 grants から作る Claude Code の `--settings` |
| `profiles.rs` | 標準プロファイル (grants の名前付きセット) |
| `shared.rs` | system unit の共有領域 (`locks/`・`tasks/`・`conversations/`) |
| `delivery.rs` | outbox 方式のメッセージ配送 |
| `bot_cli.rs` | `bot create\|run\|list` サブコマンド |
| `bot_cleanup.rs` | `bot cleanup`: 溜まったものの一覧とゴミ箱への移動 |
| `bot_sessions.rs` | bot に属する過去の Claude Code セッション |
| `botedit.rs` | 右パネルの編集モードと作成フォームの共通ロジック |
| `botpanel.rs` | bot 作成フォームの状態と作成計画 |
| `repo_clone.rs` | 新規 bot の workdir への `git clone` |
| `team.rs` | `team create\|list\|delete`: リード bot とワーカー bot の組 |
| `usage.rs` | ステータスバー用の Claude Code プラン使用量 |

# src/bot/

English | [日本語](README.ja.md)

Bots (units): definitions, management, message delivery and CLI. Spec: `docs/bot-spec.md`, `docs/bot-units.md`.

| File | Role |
|---|---|
| `bot.rs` | Core of a bot: create, run, list; files under the bots root are the source of truth |
| `unit.rs` | Unit manifest (`bot.yaml`), the system unit, and effective grants |
| `unit_ops.rs` | Whole-unit operations: create, rename, delete |
| `unit_settings.rs` | Claude Code `--settings` generated from the effective grants |
| `profiles.rs` | Standard profiles (named sets of grants) |
| `shared.rs` | Shared places of the system unit: `locks/`, `tasks/`, `conversations/` |
| `delivery.rs` | Message delivery by outbox |
| `bot_cli.rs` | `bot create\|run\|list` subcommands |
| `bot_cleanup.rs` | `bot cleanup`: list and trash leftovers |
| `bot_sessions.rs` | Past Claude Code sessions belonging to a bot |
| `botedit.rs` | Shared logic of the panel's edit mode and creation form |
| `botpanel.rs` | State and plan of the bot-creation form |
| `repo_clone.rs` | `git clone` into a new bot's workdir |
| `team.rs` | `team create\|list\|delete`: a lead bot plus a worker bot |
| `usage.rs` | Claude Code plan usage for the status bar |

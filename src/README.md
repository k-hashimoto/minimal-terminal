# src/

English | [日本語](README.ja.md)

| Path | Role |
|---|---|
| `main.rs` | Entry point. Dispatches subcommands and opens the window |
| `cli.rs` | Config-related CLI such as `config validate` |
| `workspace.rs` | The app itself: groups, tabs, panes and sidebar state, rendering, key handling |
| `bin/` | Helper binaries (`mt-edit`: open a file in the editor from a terminal) |
| `bot/` | Bot (unit) definitions, management, message delivery and CLI. Spec: `docs/bot-spec.md` |
| `editing/` | Built-in editor: buffer, syntax highlighting, search, Markdown preview |
| `github/` | GitHub Issues list and detail screens (via the `gh` command) |
| `pane/` | What lives in a pane: the terminal, IPC for `mt-edit`, session save/restore, the path prompt |
| `settings/` | `config.yaml`, schema, themes, keymap, startup layout, writing out the user docs |
| `skills/` | Bundled Claude Code skills and their installer |
| `ui/` | Small UI parts: agent icons, file tree, git status, tab metadata |

## Where things go

- Keep GUI-independent decision logic separate inside each folder, so it can be unit tested.
- Config items are defined only in `settings/schema.rs`. For regenerating generated files, see `docs/contributing.md`.
- `pane/ipc_proto.rs` is shared with `mt-edit` through `#[path]`. If you move it, also fix `src/bin/mt-edit.rs` and `tests/mt_edit.rs`.

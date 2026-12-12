# src/pane/

English | [日本語](README.ja.md)

What lives in a pane, and the plumbing around it.

| File | Role |
|---|---|
| `terminal.rs` | A terminal pane: PTY, alacritty grid, rendering, key input |
| `ipc.rs` | App side of `mt-edit`: Unix socket server |
| `ipc_proto.rs` | Wire protocol and client, shared with `mt-edit` via `#[path]` |
| `session.rs` | Save and restore of the workspace layout |
| `prompt.rs` | Single-line input for the open / save-as path prompts |

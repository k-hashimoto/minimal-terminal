# src/settings/

English | [日本語](README.ja.md)

Configuration. Item types and descriptions are defined only in `schema.rs`; see `docs/ai-config.md` and `docs/contributing.md`.

| File | Role |
|---|---|
| `config.rs` | Loads `config.yaml` and the theme; built-in defaults |
| `schema.rs` | Typed definition of the settings; source of the generated files |
| `keymap.rs` | Rebindable actions and default keys |
| `themes.rs` | Theme discovery |
| `startup.rs` | Startup layout (groups, tabs, split panes) |
| `ui_tokens.rs` | Shared UI design tokens (blend weights, radii, spacing) |
| `docs.rs` | Writes the embedded user docs to the config directory at startup |

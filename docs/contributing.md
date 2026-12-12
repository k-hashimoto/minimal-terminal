# Contributing: generated files

Some files are produced from the implementation, so they cannot drift from it. Do not edit them by hand.

| File | Generated from |
|---|---|
| `config.schema.json` | `src/settings/schema.rs` (JSON Schema of config.yaml) |
| the table between the `GENERATED: config-keys` markers in `docs/ai-config.md` | `src/settings/schema.rs` |
| `docs/generated/config-keys.md` | `src/settings/schema.rs`: every config.yaml item with type, allowed values, default, when it applies |
| `docs/generated/keybindings.md` | `src/settings/keymap.rs` (`ACTIONS`) + the built-in default keys: every action, scope, label, default keys |

## Regenerating

After changing a setting, its default (`themes/dark.yaml`), an action or a default key:

```
UPDATE_GENERATED=1 cargo test generated_files_are_current
```

and commit the changed files. Without `UPDATE_GENERATED`, the same test **fails** when any of them is stale (so CI catches a forgotten regeneration). New settings are defined in `src/settings/schema.rs` only; a default that is not in `themes/dark.yaml` is written on the field with `#[schemars(extend("default" = ...))]`, and a test checks it against the loader's built-in value.

Hand-written explanations live in `docs/user/*.md` and `docs/ai-config.md` (outside the markers); generated tables are kept in separate files (`docs/generated/`) or between markers, so the two are never mixed by accident.

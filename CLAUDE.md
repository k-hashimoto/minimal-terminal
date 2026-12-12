# minimal-terminal

- 設定 (config.yaml / テーマ / keybindings) を AI が変更するときは `docs/ai-config.md` を先に読むこと。編集後は `minimal-terminal config validate` で検証する。
- 設定項目の型・説明は `src/settings/schema.rs` が唯一の定義。項目を足したら `UPDATE_GENERATED=1 cargo test generated_files_are_current` で `config.schema.json` と `docs/ai-config.md` の表を再生成する。
- 生成ファイル (config.schema.json / docs/ai-config.md の表 / docs/generated/) の再生成手順は `docs/contributing.md` に 1 か所だけ書いてある。

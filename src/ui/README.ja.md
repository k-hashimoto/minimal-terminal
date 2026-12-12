# src/ui/

[English](README.md) | 日本語

小さな UI 部品。多くは GUI 非依存のモデルで、描画は `workspace.rs`。

| ファイル | 役割 |
|---|---|
| `agent_icons.rs` | グループで動く AI エージェント CLI の検出とサイドバーのアイコン |
| `filetree.rs` | サイドバーのファイルツリーのモデル |
| `gitstatus.rs` | ツリー内ファイルの git 状態 |
| `tab_meta.rs` | グループ行の 1 行要約 (ブランチと前景コマンド) |
| `mascot.rs` | タブバーのマスコット (猫) |
| `openplan.rs` | `mt-edit` の判断部分。ファイルの行き先と `--wait` の管理 |

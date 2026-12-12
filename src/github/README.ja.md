# src/github/

[English](README.md) | 日本語

GitHub Issues 画面 (`gh` CLI 経由)。ここに GUI 型はなく、描画は `workspace.rs`。仕様は `docs/issues-spec.md`。

| ファイル | 役割 |
|---|---|
| `gh_issues.rs` | `gh` の実行と JSON の型付き parse |
| `gh_repos.rs` | リポジトリ候補と選択 |
| `issues_screen.rs` | Issue 一覧画面の状態 |
| `issue_detail.rs` | 詳細・編集画面の状態と保存の手順 |

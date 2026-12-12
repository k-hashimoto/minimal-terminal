# src/pane/

[English](README.md) | 日本語

ペインの実体と、その周辺の仕組み。

| ファイル | 役割 |
|---|---|
| `terminal.rs` | ターミナルペイン。PTY・alacritty のグリッド・描画・キー入力 |
| `ipc.rs` | `mt-edit` のアプリ側。Unix ソケットサーバ |
| `ipc_proto.rs` | 通信プロトコルとクライアント。`#[path]` で `mt-edit` と共有 |
| `session.rs` | ワークスペースのレイアウトの保存・復元 |
| `prompt.rs` | パス入力 (開く・名前を付けて保存) 用の 1 行入力 |

# bot 機能 仕様 (実験的・段階1)

Orca の bot を参考に、「設定済みの Claude Code セッションを一発で開く」仕組み。常駐・メッセージ受信はしない。ファイルを正本とし、`run` のたびに新しい `claude` を起動するだけ。

## 置き場

`~/.minimal-terminal/bots/<name>/` に bot ごとに集約する (既存設定 `~/.config/minimal-terminal` とは別。触らない)。
ルートは環境変数 `MINIMAL_TERMINAL_BOTS_DIR` で差し替え可能 (テスト用)。

| ファイル | 内容 |
|---|---|
| `bot.yaml` | `name`, `workdir` (絶対パス), `claude:` (任意。`model`, `permission_mode`, `extra_args`) |
| `CLAUDE.md` | `@AGENTS.md` の1行 (bot home を開いたとき用) |
| `AGENTS.md` | create 時に生成。役割・ルール文 (SOUL.md を読む / MEMORY.md は1行1事実の索引・日付付き・秘密を書かない / 詳細は memory/ / 完了作業は memory/journal/ に日付付き1行) |
| `SOUL.md` | 役割。ユーザーが書く (create 後にエディタペインで開く) |
| `MEMORY.md` | 索引。create 時は空の雛形 |
| `memory/`, `memory/journal/` | 詳細メモ / 完了作業ログ |

名前は英数字・`-`・`_` のみ (先頭は `-` 不可、64 文字まで)。重複は拒否。

## コマンド

アプリの端末ペイン内から使う (IPC: `MINIMAL_TERMINAL_IPC`。`mt-edit` と同じソケット)。

```
minimal-terminal bot create [NAME] [--workdir DIR]
minimal-terminal bot run <name> [--continue]
minimal-terminal bot list
```

- `create`: NAME、続けて workdir を対話入力 (引数で省略可)。workdir は `~` 展開し、存在するディレクトリのみ許可して絶対パスで保存。ファイル生成後、新規ペインのエディタで `SOUL.md` を開く。
- `run`: workdir を cwd とする新規ペインで下記を実行 (IPC op `term`)。`--continue` は `claude --continue` を付け前回会話を再開する。
  ```
  claude --append-system-prompt '<導入文>' [--model M] [--permission-mode P] [extra_args...] [--continue]
  ```
  導入文は run のたびに生成: 「あなたは bot <name>。home は <絶対パス>。最初に SOUL.md と MEMORY.md を読む。memory は <home>/memory/ に絶対パスで書く」。SOUL.md/MEMORY.md の中身は埋め込まない。
- `list`: 名前・workdir・SOUL.md の最初の非空行を表示 (アプリ外でも可)。

## 今後 (今回はやらない)

サイドバー連携、startup.yaml からの bot 起動、常駐・メッセージ受信。

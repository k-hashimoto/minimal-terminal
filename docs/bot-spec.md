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

## サイドバー連携 (段階2)

Groups 表示のグループ一覧の下に折りたたみ可能な `BOTS <件数>` セクションを出す (bot が 0 件、または `ui.show_bots: false` のときは出さない)。

- 一覧は `bot list` と同じ (`~/.minimal-terminal/bots` または `$MINIMAL_TERMINAL_BOTS_DIR`)。更新は起動時・設定リロード時・セクションを開いたときに加え、既存の設定ファイル監視 (500ms ポーリング) に相乗りして bots ディレクトリ (bot ごとの dir / `bot.yaml` / `SOUL.md` の mtime) の変化を検知したとき。アプリ内で `bot create` した直後や、外部で bot を作成/削除/SOUL.md を編集した場合も自動で反映され、0 件→1 件でセクションが現れる (開閉状態は既定の開)。
- 行をクリックすると `bot run <name>` と同じコマンド (workdir を cwd、導入文付き `claude`) を新規タブで実行する。`--continue` 相当はサイドバーからは出せない (端末から `bot run <name> --continue`)。
- その bot をサイドバーから起動したペインがまだ開いていれば、再クリックは新規起動せずそのペインへ切り替える。起動中は行頭が `●` (閉じていれば `○`)。`bot run` を端末から打った場合は対象外 (別ペインになる)。
- 実行中の `claude` は既存のグループアイコン (`ui.show_group_icons`) でそのまま分かる。追加実装なし。
- 設定: `ui.show_bots` (既定 `true`、即時反映)。

### startup.yaml からの自動起動

追加実装なしで書ける。startup のペイン `command` は PTY 起動直後に対話シェルへ入力されるだけで、`minimal-terminal` はペインの PATH に入っている (アプリと同じディレクトリが先頭)。`bot run` は IPC 経由で呼び出し元ペインの隣に新規ペインを開くので、そのタブは「シェルのペイン + bot のペイン」の2分割になる。

```yaml
startup:
  groups:
    - name: Bots
      tabs:
        - cwd: ~
          command: minimal-terminal bot run alpha
```

## 今後 (今回はやらない)

常駐・メッセージ受信。startup から bot を単独ペイン (シェルを挟まない) で起動したくなった場合は、startup に bot 専用の指定 (例 `bot: <name>`) を足す必要がある。

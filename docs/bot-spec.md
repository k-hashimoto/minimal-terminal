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
  claude --append-system-prompt '<導入文>' --settings '<SessionStart フックの JSON>' [--model M] [--permission-mode P] [extra_args...] [--continue]
  ```
  導入文は run のたびに生成する短い文: 「あなたは bot <name>。home は <絶対パス>。SOUL.md と MEMORY.md は SessionStart フックで注入される (されていなければ自分で読む)。memory は <home>/memory/ に絶対パスで書く」。
  - **SOUL.md / MEMORY.md の注入**: `--settings` で SessionStart フック (matcher `startup|resume|clear|compact`) を渡す。フックのコマンドは `'<minimal-terminal の絶対パス>' bot context --home '<bot home>'` (各パスはシングルクォート)。`bot context` が SOUL.md → MEMORY.md の順に見出し付きで標準出力し、claude はこの標準出力を会話のコンテキストに追加する。起動・resume・`/clear`・`/compact` のたびに発火するので、会話が空になった後も役割と記憶が戻る。毎回ファイルを読むため常に最新で、固定コピーは持たない。空・欠落のファイルは出力しない。
  - `--settings` はユーザー/プロジェクトの settings・hooks を上書きせず、フックは併用される。
  - 「最初に読む」を導入文に置かない理由: 導入文 (システムプロンプト) は残るが、指示としての「最初のターンに読む」は `/clear`・`/compact` 後に実行されないため。
- `context --home DIR`: 上記フックが呼ぶ内部用。bot home の SOUL.md と MEMORY.md を見出し付きで標準出力する (アプリ外でも可)。
- `list`: 名前・workdir・SOUL.md の最初の非空行を表示 (アプリ外でも可)。

## サイドバー連携 (段階2)

Groups 表示のグループ一覧の下に折りたたみ可能な `BOTS <件数>` セクションを出す (bot が 0 件、または `ui.show_bots: false` のときは出さない)。

- 一覧は `bot list` と同じ (`~/.minimal-terminal/bots` または `$MINIMAL_TERMINAL_BOTS_DIR`)。更新は起動時・設定リロード時・セクションを開いたときに加え、既存の設定ファイル監視 (500ms ポーリング) に相乗りして bots ディレクトリ (bot ごとの dir / `bot.yaml` / `SOUL.md` の mtime) の変化を検知したとき。アプリ内で `bot create` した直後や、外部で bot を作成/削除/SOUL.md を編集した場合も自動で反映され、0 件→1 件でセクションが現れる (開閉状態は既定の開)。
- 行をクリックすると `bot run <name>` と同じコマンド (workdir を cwd、導入文付き `claude`) を新規タブで実行する。`--continue` 相当はサイドバーからは出せない (端末から `bot run <name> --continue`)。
- その bot をサイドバーから起動したペインがまだ開いていれば、再クリックは新規起動せずそのペインへ切り替える。起動中は行頭が `●` (閉じていれば `○`)。`bot run` を端末から打った場合は対象外 (別ペインになる)。
- アイコン: bot の home に `icon.svg` / `icon.png` / `icon.jpg` / `icon.jpeg` / `icon.webp` (この順で最初に見つかったもの) があればそれを使う。無ければアプリ内蔵の `assets/icons/bots/*.svg` から bot 名で決まる1つを割り当てる (名前の FNV-1a ハッシュ → 添字。ランダムに見えるが、再起動しても同じ bot は同じアイコン。保存はしない)。内蔵アイコンは `build.rs` が `assets/icons/bots/` の SVG を全部埋め込むので、追加は SVG を置くだけでよい (`viewBox="0 0 24 24"`、`currentColor` の単色)。行頭の ○/● の代わりに表示し、実行中は通常の濃さ、停止中は半透明。SVG は文字色で塗られる。内蔵が 0 個で `icon.*` も無い bot だけ従来どおり ○/●。ファイル名の割当は内蔵の追加・削除で変わりうる。`icon.*` を同名で差し替えただけだと反映は次の更新契機 (セクションを開き直す等)。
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

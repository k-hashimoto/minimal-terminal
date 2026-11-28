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
minimal-terminal bot run <name> [--continue | --resume ID]
minimal-terminal bot list
minimal-terminal bot sessions <name>
minimal-terminal bot delete <name> [--yes]
```

- `create`: NAME、続けて workdir を対話入力 (引数で省略可)。workdir は `~` 展開し、存在するディレクトリのみ許可して絶対パスで保存。ファイル生成後、新規ペインのエディタで `SOUL.md` を開く。
- `run`: workdir を cwd とする新規ペインで下記を実行 (IPC op `term`)。`--continue` は `claude --continue` を付け前回会話を再開する。`NN` は連番 (下記「セッション名」)。
  ```
  claude --name 'mt-bot-<name>-NN' --append-system-prompt '<導入文>' --settings '<SessionStart フックの JSON>' [--model M] [--permission-mode P] [extra_args...] [--continue | --resume <id>]
  ```
  導入文は run のたびに生成する短い文: 「あなたは bot <name>。home は <絶対パス>。SOUL.md と MEMORY.md は SessionStart フックで注入される (されていなければ自分で読む)。memory は <home>/memory/ に絶対パスで書く」。
  - **SOUL.md / MEMORY.md の注入**: `--settings` で SessionStart フック (matcher `startup|resume|clear|compact`) を渡す。フックのコマンドは `'<minimal-terminal の絶対パス>' bot context --home '<bot home>'` (各パスはシングルクォート)。`bot context` が SOUL.md → MEMORY.md の順に見出し付きで標準出力し、claude はこの標準出力を会話のコンテキストに追加する。起動・resume・`/clear`・`/compact` のたびに発火するので、会話が空になった後も役割と記憶が戻る。毎回ファイルを読むため常に最新で、固定コピーは持たない。空・欠落のファイルは出力しない。
  - `--settings` はユーザー/プロジェクトの settings・hooks を上書きせず、フックは併用される。
  - 「最初に読む」を導入文に置かない理由: 導入文 (システムプロンプト) は残るが、指示としての「最初のターンに読む」は `/clear`・`/compact` 後に実行されないため。
- `context --home DIR`: 上記フックが呼ぶ内部用。bot home の SOUL.md と MEMORY.md を見出し付きで標準出力する (アプリ外でも可)。
- `sessions <name>`: その bot の過去セッション (id・セッション名・経過時間・要約) を新しい順に最大10件表示 (アプリ外でも可)。`run --resume <id>` で再開する。
- `delete <name> [--yes]`: bot home を削除する。確認 (y/N、`--yes` で省略)。詳細は「削除」節。
- `list`: 名前・workdir・SOUL.md の最初の非空行を表示 (アプリ外でも可)。

## サイドバー連携 (段階2)

Groups 表示のグループ一覧の下に折りたたみ可能な `BOTS <件数>` セクションを出す (bot が 0 件、または `ui.show_bots: false` のときは出さない)。

- 一覧は `bot list` と同じ (`~/.minimal-terminal/bots` または `$MINIMAL_TERMINAL_BOTS_DIR`)。更新は起動時・設定リロード時・セクションを開いたときに加え、既存の設定ファイル監視 (500ms ポーリング) に相乗りして bots ディレクトリ (bot ごとの dir / `bot.yaml` / `SOUL.md` の mtime) の変化を検知したとき。アプリ内で `bot create` した直後や、外部で bot を作成/削除/SOUL.md を編集した場合も自動で反映され、0 件→1 件でセクションが現れる (開閉状態は既定の開)。
- 行を通常クリックすると、その bot の**開いているセッションのうち直近に使ったもののタブをアクティブにする**。1つも開いていなければ `bot run <name>` と同じコマンドを、その bot **専用のグループ**の新規タブで実行する (下記「専用グループ」)。`--continue` 相当はサイドバーからは出せない (端末から `bot run <name> --continue`)。
- **複数セッション**: 2つ目以降は、行の **Shift+クリック**、または `▸` で展開した一覧先頭の「＋ 新規セッション」行で、必ず新規タブ・新規セッション (連番の次の名前) として起動する。サイドバーから起動したペインは bot ごとに**全て追跡**し (閉じたものは自動で外れる)、1つでも開いていれば行頭は `●`、全て閉じていれば `○`。`bot run` を端末から打ったものは追跡しない (別ペインになる)。
- **セッションは複製しない**: 同じセッション (同じ名前) を2つ開くことはない。一覧の開いているセッションをクリックしてもタブをアクティブにするだけで、resume はしない。旧「開いているペインへ切替」行と巡回クリックは廃止し、この操作に一本化した。
- アイコン: bot の home に `icon.svg` / `icon.png` / `icon.jpg` / `icon.jpeg` / `icon.webp` (この順で最初に見つかったもの) があればそれを使う。無ければアプリ内蔵の `assets/icons/bots/*.svg` から bot 名で決まる1つを割り当てる (名前の FNV-1a ハッシュ → 添字。ランダムに見えるが、再起動しても同じ bot は同じアイコン。保存はしない)。内蔵アイコンは `build.rs` が `assets/icons/bots/` の SVG を全部埋め込むので、追加は SVG を置くだけでよい (`viewBox="0 0 24 24"`、`currentColor` の単色)。行頭の ○/● の代わりに表示し、実行中は通常の濃さ、停止中は半透明。SVG は文字色で塗られる。内蔵が 0 個で `icon.*` も無い bot だけ従来どおり ○/●。ファイル名の割当は内蔵の追加・削除で変わりうる。`icon.*` を同名で差し替えただけだと反映は次の更新契機 (セクションを開き直す等)。
- 実行中かどうかは行頭の ●/○ (またはアイコンの濃さ) で分かる。bot のペインは GROUPS 側に出ないので、グループアイコン (`ui.show_group_icons`) の対象外。
- 設定: `ui.show_bots` (既定 `true`、即時反映)。

### 専用グループ

サイドバーから起動した bot のペインは、通常のグループとは別の **bot 専用グループ** に入る。

- bot ごとに1グループ (名前は bot 名)。初回起動時に末尾へ作り、同じ bot の2つ目以降のセッションはそのグループのタブになる。起動すると、そのグループへ切り替わる。
- GROUPS の一覧には出さない。グループ切替 (`next_group` / `prev_group`) の巡回にも含めない (bot グループ選択中に切り替えると通常グループの先頭/末尾へ戻る)。bot へは BOTS の行から行く。
- 最後のタブを閉じるとグループごと消える。通常グループが無くなった場合 (残りが bot グループだけ) は、空のシェルのグループを自動で1つ作る。「最後の1グループは消せない」の判定は通常グループだけを数える。
- **セッション保存の対象外**。再起動後に bot グループは復元されない (bot のペインは `bot run` が組み立てるため。再開は展開した一覧から)。保存される `active_group` は通常グループだけを数えた添字。
- `bot run` を端末から打った場合は従来どおり呼び出し元ペインの隣 (通常グループ内) に開く。

### 削除

- CLI `bot delete <name>` / サイドバーの行にホバーで出る `×` (押すと行が「削除? ✓ ✗」に変わり、`✓` で実行)。
- 消すのは bot home (`~/.minimal-terminal/bots/<name>/` または `$MINIMAL_TERMINAL_BOTS_DIR` 配下) だけ。**workdir には一切触れない**。名前は create と同じ規則で検証し (`..`・`/` 等はパストラバーサルとして拒否)、対象は実ディレクトリ (シンボリックリンク不可) かつ `bot.yaml` を持つものに限る。
- macOS では `~/.Trash/<name>` (重複時は `<name> 1` …) へ移動する (Finder の「戻す」は使えないが中身はそのまま)。移動できない場合 (他ボリューム等)・macOS 以外のみ完全削除。確認文言に「Trash へ移動 / 完全削除」を出す。
- その bot のペインが開いていても**閉じない** (警告のみ: 行に「実行中のペインは閉じない」と出る)。ペインの claude は SOUL/MEMORY フックが空出力になるだけで動き続ける。サイドバーの紐づけ (●/○) は削除時に外れる。
- 一覧は削除直後に更新され、外部から消した場合も既存の stamp 監視で反映される (0 件になれば BOTS セクションが消える)。

### セッション名

`bot run` / サイドバー起動は `claude --name mt-bot-<name>-NN` (`NN` は 2 桁以上の連番: `-01`, `-02` …) で起動する。

- 次の番号 = 「ディスク上のこの bot のセッション名 (最大 40 ファイルを走査) と、サイドバーで開いているペインの名前」の最大番号 + 1。何も無ければ `-01`。名前は欠番を再利用しない (最大 + 1)。
- 旧版の番号なし名 `mt-bot-<name>` も bot のセッションとして認識し、**番号 1 として数える** (存在すれば次は `-02`)。旧名のセッションを resume するときは、新しい連番の名前を付け直して起動する (同名の複数セッションが残らない)。番号付きセッションの resume は元の名前をそのまま使う。
- 判定は名前が `mt-bot-<name>` または `mt-bot-<name>-<数字>` と完全一致するもの。別の bot 名が `<name>-01` のような場合は区別できない (制限)。端末の `bot run` は開いているペインを知らないため、ディスク上の名前だけから採番する (起動直後の連続実行は同じ番号になりうる)。

### 紐づくセッション

「セッション」は Claude の会話 1 つ。Claude は会話を cwd 単位で `~/.claude/projects/<cwd をハイフン化>/<session-id>.jsonl` (`$CLAUDE_CONFIG_DIR` があればその下) に保存するので、同じ workdir の他セッションと混ざる。区別のため上記の名前を付ける。claude は jsonl に `custom-title` / `agent-name` 行 (その名前) を書くので、**名前が上記の形のセッション = その bot のセッション**とする (複数あれば最後の名前)。bot 側に記録は持たない。

- 判定の限界: セッション内で `/rename` すると bot のセッションから外れる。`--name` 導入前に作られたセッション、`--name` 無しで手動起動した claude は含まれない。claude の jsonl 形式が変われば拾えなくなる (「セッションなし」になるだけで run には影響しない)。
- 要約: `ai-title` (あれば最後のもの)、なければ最初のユーザー発話 (system-reminder 等の `<` 始まりは除く)。80 文字・1 行。
- 負荷対策: 展開/`bot sessions` 実行時のみ読む。cwd ディレクトリの jsonl を更新が新しい順に最大 40 ファイル調べ、各ファイルは先頭 64KB と末尾 32KB だけ読み、最大 10 件返す。
- **サイドバーの一覧**: 各 bot 行の `▸`/`▾` で開閉 (既定は閉。状態は保存しない)。展開時と、その bot の新規起動時に読み込む。先頭に「＋ 新規セッション」、続けて作成済みセッションを新しい順に「`●`/`○` 番号 経過時間 要約」で表示する。
  - `●` = 開いている (サイドバーから起動した生きているペインがある)。クリックでそのタブをアクティブにする。
  - `○` = 閉じている。クリックで新規タブに `claude --resume <id>` (導入文・フック・`--name` は通常の run と同じ)。
  - 開いているのにまだ jsonl が無いセッション (起動直後) も `●` 行として先頭に出す。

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

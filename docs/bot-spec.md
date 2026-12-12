# bot 機能 仕様 (実験的・段階1)

Orca の bot を参考に、「設定済みの Claude Code セッションを一発で開く」仕組み。常駐はしない。bot 間メッセージ・権限は [bot-units.md](bot-units.md)。ファイルを正本とし、`run` のたびに新しい `claude` を起動するだけ。

## 置き場

`~/.minimal-terminal/bots/<name>/` に bot ごとに集約する (既存設定 `~/.config/minimal-terminal` とは別。触らない)。
ルートは `$MINIMAL_TERMINAL_ROOT` (既定 `~/.minimal-terminal`) で差し替え可能 (テスト用)。bot のホームは `<ルート>/bots/<name>/`。

| ファイル | 内容 |
|---|---|
| `bot.yaml` | ユニットの manifest ([bot-units.md](bot-units.md)): `version`, `name`, `agent: { kind: claude\|agy, model }`, `fs` (home/outbox/mailbox/workdir/shared), `profiles`, `grants`, `links`。旧 `claude:` / `agy:` の設定項目 (`permission_mode` `extra_args` `extra_write_paths` `agy.sandbox`) は無い。書き込みの許可は `grants` で与える |
| `CLAUDE.md` | `@AGENTS.md` の1行 (bot home を開いたとき用) |
| `AGENTS.md` | create 時に生成。環境とツールの手順用 (ROLE.md は持ち主が頼んだときだけ変える / 絶対パスで書く / 秘密を書かない)。**記録のルールは書かず**、導入文に任せる。古い AGENTS.md に記録ルールが残っていても導入文を優先する (#61) |
| `ROLE.md` | 役割。ユーザーが書く (create 後にエディタペインで開く) |
| `MEMORY.md` | 長期記憶。雛形は「持ち主の指示」(持ち主が書く。bot は勝手に変えない・消さない。矛盾したらこちらを優先) と「学んだこと」(bot が書く) の 2 欄 |
| `memory/`, `memory/journal/` | 詳細メモ / 作業の引き継ぎ (`YYYY-MM-DD.md`、1 行 1 件) |

> 役割ファイルは以前 `SOUL.md` だった (Orca の SOUL.md と紛らわしいため #51 で `ROLE.md` に改名)。**既存 bot は移行しない**: `SOUL.md` の互換読み込み・移行コマンド・警告は無く、`SOUL.md` しか無い bot は `ROLE.md` を作るまで `bot context` が役割を注入しない (`bot list` の役割欄も空)。

名前は英数字・`-`・`_` のみ (先頭は `-` 不可、64 文字まで)。重複は拒否。

## コマンド

アプリの端末ペイン内から使う (IPC: `MINIMAL_TERMINAL_IPC`。`mt-edit` と同じソケット)。

```
minimal-terminal bot create [NAME] [--workdir DIR] [--repo URL [--branch B] [--depth 1]]
minimal-terminal bot run <name> [--continue | --resume ID]
minimal-terminal bot list
minimal-terminal bot sessions <name>
minimal-terminal bot copy <name> <new-name> [--workdir DIR] [--no-owner-notes] [--yes]
minimal-terminal bot cleanup <name> [--dry-run] [--older-than 30d] [--clear-learned] [--permanent] [--yes]
minimal-terminal bot delete <name> [--yes]
```

- `create`: NAME、続けて workdir を対話入力 (引数で省略可)。workdir は `~` 展開し、存在するディレクトリのみ許可して絶対パスで保存。`--workdir` なしで workdir の質問に空 Enter を返すと、`bot copy` と同じく `~/.minimal-terminal/workdirs/<random>` に専用ディレクトリを新規作成して使う (#131。`--workdir ''` と明示した空文字は従来どおりエラー)。ファイル生成後、新規ペインのエディタで `ROLE.md` を開く。
- `create --repo URL` (#161): bot を作った後、workdir の `<repo名>/` に `git clone` する(`--branch B`、`--depth 1` は浅い clone)。clone はアプリ側のプロセスが実行する(bot のサンドボックスは `.git/config` と hooks への書き込みを拒否するため)。認証は既存の環境(ssh-agent、credential helper)を使い、トークンは保存しない。`--workdir` が空でないと拒否、clone 先が空でなければ上書きせずエラー。成功したときだけ bot.yaml に `repo: URL` を記録する。失敗しても bot は残り、終了コードは 1。GUI の新規 bot ダイアログ(「リポジトリを clone する」、既定オフ)も同じ処理(`src/bot/repo_clone.rs`)を使い、進捗表示・キャンセル(途中の clone 先を削除)・「再試行」「clone なしで続行」がある。
- `run`: workdir を cwd とする新規ペインで下記を実行 (IPC op `term`)。`--continue` は `claude --continue` を付け前回会話を再開する。`NN` は連番 (下記「セッション名」)。
  ```
  claude --name 'mt-bot-<name>-NN' --append-system-prompt-file <.run/<session>.intro.md> --settings <.run/<session>.settings.json> [--model M] [--continue | --resume <id>]
  ```
  導入文は run のたびに生成する (既存の bot にも届く): 「あなたは bot <name>。このセッションの名前は <--name の値>。home は <絶対パス>。AGENTS.md (環境)・ROLE.md・MEMORY.md は SessionStart フックで注入される (されていなければ自分で読む)。memory は <home>/memory/ に絶対パスで書く」に、**記録のルール** (`record_rules`) を続ける (#61)。
  - **記録のルール**: ① `MEMORY.md` は「持ち主の指示」「学んだこと」の 2 欄。持ち主の欄は勝手に変えない・消さない、矛盾したら持ち主の欄を優先。訂正された・決定した・失敗の原因が分かった時点ですぐ「学んだこと」に `- YYYY-MM-DD 事実` を書く。詳細は `memory/<topic>.md`。書く前に読み直し、同じ事実があればその行を直す (全体を書き直さない)。② `memory/journal/YYYY-MM-DD.md` に、作業の開始・区切り・完了・中断のたびに `>>` で 1 行追記: `- HH:MM [セッション名] [開始|途中|完了|中断] 何を / 次の一手 / 場所`。**書く時点を固定する** (#61 追加修正): 書くのは「作業」(ファイル・設定・コードを作る/変える、状態を変えるコマンドを実行するなど結果が残るもの) だけ。質問への回答・調べ物 (読む・grep・数えるなど、ツールを使っても読むだけ) は作業ではなく何も書かない。調べ物が途中で作業に変わったらその時点で開始を書く (#68。実機で、行数を数えて答えただけの会話に開始・完了が書かれたため。原因は「1 コマンドで済む短い作業でも書く」と実行例が、質問への回答との線引きなしに効いていたこと)。作業では、最初に状態を変えるツールの前に開始、区切りごとに途中、最後の返事の前に完了 (中断)。区切りは「複数ある成果物・手順の 1 つを終えたとき」(ファイル 5 つなら 1 つごと) と方針を変えたとき。1 つだけの作業に途中は要らない (実機で「区切り」の基準が曖昧で [途中] が 0 行だったため、具体例で基準を示した。任意にはしない: 途中終了時の引き継ぎ精度が下がる)。1 コマンドで済む短い作業でも開始と完了は書く (開始が最初に残る効きは #61/#65 のまま)。セッション名と絶対パスを埋め込んだ**そのまま実行できる例** `echo "- $(date +%H:%M) [<セッション名>] 開始 何を / 次の一手 / 場所" >> <home>/memory/journal/$(date +%F).md` を導入文に入れる (実機で、ルールは届いているのに「いつ・どう書くか」が曖昧で 1 度も書かれなかったため)。SessionStart フックでの念押しは**しない**: フックはセッション名を知らず例を作れない上、システムプロンプトの導入文と二重になるだけで効きが増える根拠がない。「記録した」という報告・秘密は書かない。導入文はこのルールを AGENTS.md の古い記録ルールより優先すると明記する。
  - **インライン引数の 1,024 バイト制限**: 導入文は約 1.5 KB 増えるので、ファイル渡し (`--append-system-prompt-file`) が前提。`.run/` に書けないときのインライン fallback は、記録のルールを**入れない**短い導入文 (セッション名は入れる) にする。fallback は `--settings` も inline で、もともと 1,024 バイトを超えうる最後の手段のため。その run は AGENTS.md の記録ルール (新しい雛形には無い) に頼ることになる。
  - **同時追記**: journal は `>>` (O_APPEND) の 1 行追記なので、同じ bot の複数セッションが書いても行は消えない (テストで確認)。`MEMORY.md` の編集は読んで書く方式で競合しうるため、書く直前に読み直させ、全体を書き直させない。
  - **やらないこと**: 発言ごとの MEMORY.md 再注入 (持ち主の修正は起動・resume・`/clear`・compact で届く)、bot 間の記憶共有、`SessionEnd` などのフックによる記録の補完。
  - **作業状況 hook**: 同じ `--settings` に UserPromptSubmit / PostToolUse / Notification / Stop / SessionEnd の hook も入る (「作業状況の表示」)。
  - **AGENTS.md / ROLE.md / MEMORY.md の注入**: `--settings` で SessionStart フック (matcher `startup|resume|clear|compact`) を渡す。claude はフック 1 つの標準出力を 10,000 文字までしか文脈に入れず、超えた分は先頭約 2,000 文字のプレビューとファイル退避になる (#60)。そのため出力を切り詰めず、**フックを分けて** 全文を渡す。フックは `'<minimal-terminal の絶対パス>' bot context --home '<bot home>' --part <PART>` (パスはシングルクォート) で、`<PART>` は順に `AGENTS.md:1` `AGENTS.md:2` `ROLE.md:1` `MEMORY.md:1`〜`MEMORY.md:4` `journal` `unread` の 9 本 (コマンドには `--session '<セッション名>'` も付く)。各フックは見出し (`# <ファイル> (<絶対パス>)`) を付けてそのファイルの行境界で切った 9,000 文字までを出力する (1 行が 9,000 文字を超える場合のみ行の途中で切る)。複数部に分かれたファイルは見出しに `[n/m]` を付ける。起動・resume・`/clear`・`/compact` のたびに発火し、毎回ファイルを読むので常に最新。空・欠落のファイルや、部数が足りず出番のない枠は何も出力しない。
  - **フック数の根拠**: フック一覧は起動時に確定するので、起動後に増える分は予約した枠でしか受けられない。MEMORY.md は追記で増えるため 4 枠 (36,000 文字)、AGENTS.md は 2 枠 (18,000)、ROLE.md は 1 枠 (9,000)。実測の bot は MEMORY.md 94 文字・AGENTS.md 718 文字・ROLE.md 541 文字で、枠は十分に余る。
  - **枠を超えたとき**: そのファイルの最後の枠のフックが `⚠ <ファイル> は長すぎて…続きは <絶対パス> を直接読むこと` と全文のパスを出す (出力は 10,000 文字未満に収まる)。内容は切り詰めない。
  - **直近の journal の注入** (#62): `journal` フックが `memory/journal/` の直近の行を出す。他の注入と別のフックなので、10,000 文字の上限を MEMORY.md などと奪い合わない (次のセッションの冒頭に journal は注入されず、bot が自分で開かない限り前の作業が引き継がれなかったため)。
    - **範囲**: 日付の新しい 3 ファイル (日付またぎで空にならないため) の `- ` で始まる行のうち、**新しい 10 行**を古い順に、日付 (`YYYY-MM-DD`) を前に付けて出す。1 行は 240 文字で切る (`…`)。全体は最大でも 約 4,000 文字で、9,000 文字の枠に収まる。journal が無い・行が無いときは何も出さない。
    - **複数セッションの行で埋まる場合**: 直近 10 行に入らなかった行のうち、セッションごとの最後の行が `開始`/`途中` (未完了) のものを、新しい順に最大 5 件足す。完了済みの行ばかりが多いと、未完了の作業が押し出されて引き継ぎ漏れになるため。上限は行形式 (`- HH:MM [セッション名] [開始|途中|完了|中断] ...`、1 行 100〜200 文字) で 10 行が 1〜2 画面分に収まる量、未完了は並行セッション数の現実的な上限として決めた。
    - **他セッションの作業**: 見出しの直後に「他のセッションが `[開始]`/`[途中]` のまま終わっている作業は、そのセッションがまだ動いている可能性がある。持ち主に確認せずに引き継がない」と明記する。
    - **自分の行**: 除外せず、`← このセッション` を付ける。resume (同じセッション名を引き継ぐ)・`/clear`・compact の後は、自分の journal が文脈を取り戻す手がかりになるため。新しいセッションには自分の行がまだ無い。
    - **フック数と順序**: フックは 8 本から 9 本になり、各フックは別プロセスで出力の上限は個別 (各 9,000 文字以内) なので既存フックの出力・上限は変わらない。journal は MEMORY.md の後、unread の前。順序が保証されない前提は変わらず、journal は自分の見出しを持つので順序に依存しない。
  - **未読メッセージ**: `unread` フックだけが出す。1 回のセッション開始につき 1 回 (ほかのフックは出さない)。
  - **順序**: 複数フックの出力が文脈に並ぶ順序は公式ドキュメントで保証されていない (未確認)。順序に依存しないよう、分割した部には `[n/m]` を付け、各部の見出しにファイル名を含める。
  - AGENTS.md を注入する理由: bot の cwd は workdir で bot home はその祖先でも子でもないため、`CLAUDE.md` (`@AGENTS.md`) は claude に自動では読まれない。注入しないと journal や MEMORY.md の書式の規則が届かない (#54)。
  - `--settings` はユーザー/プロジェクトの settings・hooks を上書きせず、フックは併用される。
  - 「最初に読む」を導入文に置かない理由: 導入文 (システムプロンプト) は残るが、指示としての「最初のターンに読む」は `/clear`・`/compact` 後に実行されないため。
- `state --home DIR --session NAME working|waiting|done|idle`: 作業状況 hook が呼ぶ内部用。状態ファイルを書く。常に exit 0。
- `context --home DIR`: 上記フックが呼ぶ内部用。bot home の AGENTS.md・ROLE.md・MEMORY.md を見出し付きで標準出力する (アプリ外でも可)。
- `sessions <name>`: その bot の過去セッション (id・セッション名・経過時間・要約) を新しい順に最大10件表示 (アプリ外でも可)。`run --resume <id>` で再開する。
- `delete <name> [--yes]`: bot home を削除する。確認 (y/N、`--yes` で省略)。詳細は「削除」節。
- `list`: 名前・workdir・ROLE.md の最初の非空行を表示 (アプリ外でも可)。

## サンプル bot (初回起動時)

アプリの初回起動時に、サンプル bot `mt-pdm` (プロダクトマネージャー: 要件整理・issue 作成・優先度付け。実装は mt-dev に依頼) と `mt-dev` (開発者: 実装・テスト・PR 作成。仕様は mt-pdm に質問) をバックグラウンドで配置する。

- 構成は `bot create` と同じ(ユニット: ホーム・送信箱・受信箱・manifest)。`ROLE.md` に役割を日本語で書き、manifest の `links` で互いに送り合える(双方向)。すぐ `bot send` で送り合える (`claude` が PATH に必要)。生成する `ROLE.md` (サンプル bot とチームの司令塔・作業) は素の `minimal-terminal bot send` を書かず、「コマンドは起動時の案内文にある `bot send` の絶対パスで実行する」と書く (実バイナリ名は `MinimalTerminal` で PATH にも無いため)。生成済みの `ROLE.md` は書き換えない。
- workdir は 2 体で共有する 1 つの `~/.minimal-terminal/workdirs/<8 桁の英数字小文字>` (配置時に作成し `bot.yaml` に書く。乱数は標準ライブラリのハッシュキー+時刻+PID+カウンタで生成し、依存は増やさない)。サンプルなので `bot.yaml` の `workdir` や `ROLE.md` は自由に編集してよい。
- **デフォルトの Bot チーム `issue-team`** (issue #202): 同じ初回起動で、上の 2 体に加えてチーム `issue-team` (司令塔 `issue-team-lead` = Issuer、作業 `issue-team-w1` = 企画・開発。合計 4 体) を配置する (`bot::seed_first_run` → `team::seed_issue_team`)。`team create` と同じ形式 (`~/.minimal-terminal/teams/issue-team.yaml`、2 体は互いに `links`、workdir 共有)。対象リポジトリは ROLE.md に決め打ちせず、チームの workdir にある repo。
  - Issuer: repo と既存 Issue を読み、重複を検索したうえで `write-issue` 相当の品質で Issue を起票し、着手してよいものを 1 件ずつ番号つきで作業 bot に `bot send` する。実装しない。権限は `base` `git-read` `gh-read` `gh-write` (`git-write` / `git-push` なし)。
  - 企画・開発: 受け取った Issue を読み、ブランチ → 実装 → テスト → commit → push → `gh pr create` (本文に `Closes #N`) まで行い、PR 番号を Issuer に返す。権限はサンプルと同じ標準プロファイル (`git-write` `git-push` `gh-write` を含む)。`gh pr merge` と強制 push は拒否のまま。
  - 配置はサンプルと同じマーカーに乗る (マーカーがあれば何もしない = 2 回目以降は再配置せず、削除しても復活しない。既にサンプル配置済みの環境へは足されない)。同名のチームファイルまたは bot (`issue-team-lead` / `issue-team-w1`) が既にあれば、チームごと作らず上書きもしない。失敗は stderr の警告のみ。
- 配置は **1 回きり**: bots ルートに空のマーカー `.samples-seeded` を作る。マーカーがあれば何もしないので、ユーザーが bot を削除しても復活しない。再配置したいときはマーカーを消す。
- **既存は上書きしない**: 同名のディレクトリがあればその bot は飛ばす (中身も触らない)。他の bot があっても、同名がなければ追加する。
- ルートは `$MINIMAL_TERMINAL_ROOT` に従う (workdir の置き場は `~/.minimal-terminal/workdirs`、環境変数 `MINIMAL_TERMINAL_WORKDIRS_DIR` で差し替え可。bots ルートの兄弟にして、bot 一覧の走査や home の `CLAUDE.md` の自動読み込みに混ざらないようにする)。失敗は stderr の警告のみ。
- **workdir が消えたとき** (issue #59): `bot run` とサイドバー起動は、workdir が無ければ従来エラーだが、`~/.minimal-terminal/workdirs/` 配下、または旧置き場 `/tmp/minimal-terminal/bots/` 配下 (どちらも `..` を含まない絶対パス) の場合に限り `create_dir_all` で再作成して続行する (`bot::ensure_workdir`)。旧置き場も許すのは、`bot migrate` 前の既存 bot も動かすため。それ以外のパス (ユーザーが指定した workdir) はタイプミスや外付けディスクの未接続を黙って作ってしまわないよう、従来どおりエラーにする。
- **`bot migrate`** (issue #59): 既存 bot の移行は黙って自動で行わず、明示コマンドにする (SOUL.md → ROLE.md の改名と同じく、ユーザーの `bot.yaml` を黙って書き換えない)。`bot.yaml` の `workdir` が `/tmp/minimal-terminal/bots/<name>` (直下) の bot だけが対象で、残っているディレクトリを `~/.minimal-terminal/workdirs/<name>` へ移動 (rename、別ファイルシステムなら copy + 削除) し、`bot.yaml` の `workdir` を更新する。ディレクトリが既に無ければ新置き場に空で作る。ユーザー指定の workdir には触らない。移動先が既にあれば上書きせずエラーにして、その bot はそのまま残す。冪等 (2 回目は何もしない)。`/tmp` に残った他のディレクトリは消さない。
- **会話履歴**: Claude の会話履歴 (`~/.claude/projects/`) は cwd 単位で、移行しない。workdir のパスが変わる (消えて作り直す場合も含む) と、以前のセッションは `--continue` / `--resume` で見つからなくなる。切れるものとして割り切る。

## サイドバー連携 (段階2)

Groups 表示のグループ一覧の下に折りたたみ可能な `BOTS <件数>` セクションを出す (`ui.show_bots: false` のときは出さない。bot が 0 件でもヘッダは出し、最初のチームを作れるようにする)。

- 一覧は `bot list` と同じ (`<ルート>/bots`)。更新は起動時・設定リロード時・セクションを開いたときに加え、既存の設定ファイル監視 (500ms ポーリング) に相乗りして bots ディレクトリ (bot ごとの dir / `bot.yaml` / `ROLE.md` の mtime) の変化を検知したとき。アプリ内で `bot create` した直後や、外部で bot を作成/削除/ROLE.md を編集した場合も自動で反映され、0 件→1 件で一覧が現れる (開閉状態は既定の開)。同じ周期で、manifest とプロファイルの変化を見て `.run/effective-grants.yaml` を作り直し、開いているセッションのサンドボックス・権限ルール・agent が変わった bot があれば「権限が変わりました。再起動で反映されます: …」を通知する (`links` の変更や新しい bot の追加は通知しない。manifest にエラーがあれば一覧は更新せず、最初のエラーを通知する)。
- **チームごとの表示** (issue #47 段階2): `~/.minimal-terminal/teams/<name>.yaml` (「チーム」節) があれば、チームに属さない bot を従来どおり先に並べ、その下にチームごとの見出し (`▾`/`▸` + チーム名) と、その下にインデントした司令塔・作業 bot を並べる。見出しのクリックで折りたたみ/展開。チームに属さない bot の見た目は変えない。折りたたみ状態は BOTS セクション自体の開閉 (`bots_open`) と同じくメモリのみで保存せず、起動時は全チーム展開。更新は bots の stamp 監視に相乗りし、teams ディレクトリ (ディレクトリと各 yaml の名前・mtime) の変化も検知する (アプリ内外の `team create` / `team delete` が自動で反映)。定義が指す bot が存在しない場合・壊れた yaml・名前不一致は落とさず stderr に警告のみで、存在するメンバーだけを表示する (メンバーが 1 体も無いチームは出さない)。同じ bot を複数チームが指す場合は先勝ち (チーム名順)。作成・削除のサイドバー操作は下記「チームの作成と削除」。
- 行を通常クリックすると、その bot の**開いているセッションのうち直近に使ったもののタブをアクティブにする**。1つも開いていなければ `bot run <name>` と同じコマンドを、その bot **専用のグループ**の新規タブで実行する (下記「専用グループ」)。`--continue` 相当はサイドバーからは出せない (端末から `bot run <name> --continue`)。
- **複数セッション**: 2つ目以降は、行の **Shift+クリック**、または `▸` で展開した一覧先頭の「＋ 新規セッション」行で、必ず新規タブ・新規セッション (連番の次の名前) として起動する。サイドバーから起動したペインは bot ごとに**全て追跡**し (閉じたものは自動で外れる)、1つでも開いていれば行頭は `●`、全て閉じていれば `○`。`bot run` を端末から打ったものは追跡しない (別ペインになる)。
- **セッションは複製しない**: 同じセッション (同じ名前) を2つ開くことはない。一覧の開いているセッションをクリックしてもタブをアクティブにするだけで、resume はしない。旧「開いているペインへ切替」行と巡回クリックは廃止し、この操作に一本化した。
- アイコン: bot の home に `icon.svg` / `icon.png` / `icon.jpg` / `icon.jpeg` / `icon.webp` (この順で最初に見つかったもの) があればそれを使う。無ければアプリ内蔵の `assets/icons/bots/*.svg` から bot 名で決まる1つを割り当てる (名前の FNV-1a ハッシュ → 添字。ランダムに見えるが、再起動しても同じ bot は同じアイコン。保存はしない)。内蔵アイコンは `build.rs` が `assets/icons/bots/` の SVG を全部埋め込むので、追加は SVG を置くだけでよい (`viewBox="0 0 24 24"`、`currentColor` の単色)。行頭の ○/● の代わりに表示し、実行中は通常の濃さ、停止中は半透明。SVG は文字色で塗られる。内蔵が 0 個で `icon.*` も無い bot だけ従来どおり ○/●。ファイル名の割当は内蔵の追加・削除で変わりうる。`icon.*` を同名で差し替えただけだと反映は次の更新契機 (セクションを開き直す等)。
- 実行中かどうかは行頭の ●/○ (またはアイコンの濃さ) で分かる。bot のペインは GROUPS 側に出ないので、グループアイコン (`ui.show_group_icons`) の対象外。
- 設定: `ui.show_bots` (既定 `true`、即時反映)。作業状況の表示は `ui.show_bot_activity` (既定 `true`、即時反映。下記「作業状況の表示」)。

### 作業状況の表示

どの bot が今 claude の応答を生成中か、承認待ちかを行の右端の点で示す (`ui.show_bot_activity`、既定 `true`)。

- **表示**: 作業中 = 緑の点が脈動 (不透明度 0.3〜1.0、1.2 秒周期、最大 20fps)、承認待ち (権限確認) = 琥珀色の静止点、待機中 = 点なし (従来の濃さのまま)。点の枠は常に同じ大きさで、行は並べ替えず位置も動かない。展開した各セッション行にも個別に出す。
- **複数セッション**: bot の行は、開いているセッションのうち承認待ちが 1 つでもあれば承認待ち、なければ作業中が 1 つでもあれば作業中 (`bot::aggregate`)。承認待ちを優先するのは、ユーザーの操作が要るのがそちらだから。
- **判定方法 = claude の hooks**: 端末出力の更新有無 (誤判定が多い: 出力が止まっても考え中、出力が続いても待機のことがある) や jsonl の更新時刻 (書き込みが遅れ、承認待ちが分からない) より誤判定が少ない。`bot run` が `--settings` で渡す JSON に、SessionStart に加えて下記を足す。コマンドは `'<minimal-terminal>' bot state --home '<bot home>' --session '<セッション名>' <状態>`。起動コマンド行は増えない (settings はこれまでどおりファイルで渡す。1024 バイト制限のテストも維持)。

  | hook | 書く状態 |
  |---|---|
  | `UserPromptSubmit` (作業開始) | working |
  | `PostToolUse` (承認後の再開と、長い作業中の時刻更新) | working |
  | `Notification` (matcher `permission_prompt`) | waiting |
  | `Stop` (作業終了) | done (完了して入力待ち。#85) |
  | `SessionEnd` | idle |

  `idle_prompt` の通知は使わない: 作業が終わってしばらく入力が無いだけで、「承認待ち」ではなく待機中だから。
- **状態ファイル**: `<bot home>/.run/<セッション名>.state`。1 行 `working|waiting|done|idle <unix 秒>`。一時ファイルへ書いて rename (原子的)。`bot state` は失敗しても常に exit 0 で、claude を止めない。
- **並べ替え (#87)**: 単体 bot の行 (チーム所属は除く) をドラッグ&ドロップで並べ替える。下の行へ落とすとその行の後ろ、上の行へ落とすと前に入り、その側に線 (`theme.attention_done` 色) を出す。順序は bot 名の JSON 配列として `~/.config/minimal-terminal/state/bot_order.json` に保存 (session.restore に依存しない)。一覧は保存順→未登録 (新規) は末尾 (名前順)、存在しない名前は無視 (`bot::sort_by_saved_order` / `bot::reorder`)。行のクリック (Shift で新規セッション) は mouse-up の click で処理し、ドラッグ開始では bot を切り替えない。
- **完了通知 (#85)**: `done` はサイドバーの bot 名・点・セッション行 (`✓`) を `theme.attention_done` 色にする (許可待ちの `theme.attention` とは別色)。表示の優先は waiting > working > done。**解除**は、そのペインが画面に出ている (今のグループのアクティブタブにある。入力もこれに含まれる) と app が状態ファイルに `idle` を書くことで行う。UserPromptSubmit で working に戻る。`ui.notify_on_done: false` なら done は表示しない。通常グループには hook を入れず、画面判定 (`claude_is_working`: `esc to interrupt` 行が出ていたペインから 2 回連続で消えた) で同じ通知を出す (`agent_icons::DoneDetector`)。
- **読み方**: 既存の 500ms ポーリングに相乗りし、**サイドバーから起動して今開いているペインのセッションだけ**の状態ファイル (数個の小さなファイル) を読む。bots の stamp (ディレクトリ/yaml/ROLE.md の mtime) には含めず、読んだ結果が変わったときだけ再描画する。アニメーションは作業中の点がある間だけ gpui が再描画する (無ければ常時再描画は走らない)。
- **異常終了への備え**: ペインが閉じたセッションの状態は読まない (claude が Stop なしで落ちて `working` が残っても点かない)。`working` は 10 分、`waiting` は 60 分更新が無ければ無効 (待機扱い)。Esc での中断は Stop が来ないことがあり、その場合は最大 10 分 (または次の hook まで) 作業中のまま残る。1 回のツール実行が 10 分を超えると、その間は待機に見える。
- **Reduce Motion**: gpui が起動時に macOS の「視差効果を減らす」を読む (`App::reduce_motion`)。有効なら脈動せず緑の静止点。設定側にアニメーションだけを止める項目は持たない (`ui.show_bot_activity: false` で表示ごと消せる)。
- **既存セッション**: hook は起動時に `--settings` で渡す仕組みなので、**この機能が入る前から開いているセッションには入っていない**。そのセッションは従来の表示のまま (点が出ない)。開き直す (展開した一覧から resume) と有効になる。claude 未導入や settings の書き込み失敗時も従来どおり動く (後者はインラインの `--settings` に切り替わるだけで hook は同じ)。
- 対象外: チーム機能 (別 issue) の集約表示。
- 未確認 (GUI 未起動): 実際の脈動の見え方、hook の発火、Reduce Motion の反映。

### 専用グループ

サイドバーから起動した bot のペインは、通常のグループとは別の **bot 専用グループ** に入る。

- bot ごとに1グループ (名前は bot 名)。初回起動時に末尾へ作り、同じ bot の2つ目以降のセッションはそのグループのタブになる。起動すると、そのグループへ切り替わる。
- GROUPS の一覧には出さない。グループ切替 (`next_group` / `prev_group`) の巡回にも含めない (bot グループ選択中に切り替えると通常グループの先頭/末尾へ戻る)。bot へは BOTS の行から行く。
- 最後のタブを閉じるとグループごと消える。通常グループが無くなった場合 (残りが bot グループだけ) は、空のシェルのグループを自動で1つ作る。「最後の1グループは消せない」の判定は通常グループだけを数える。
- **セッション保存の対象外**。再起動後に bot グループは復元されない (bot のペインは `bot run` が組み立てるため。再開は展開した一覧から)。保存される `active_group` は通常グループだけを数えた添字。
- `bot run` を端末から打った場合は従来どおり呼び出し元ペインの隣 (通常グループ内) に開く。

### 設定を開く (BOTS ヘッダの `⚙`)

BOTS セクションのヘッダ右 (`▾` の左) の `⚙` から、bot の設定ファイルを見て編集できる。GROUPS 側には置かない。BOTS セクションは `ui.show_bots` が有効なら表示される (bot が 0 件でもヘッダは出る。0 件では `+` だけ)。

- クリックで**新規タブ**を開き (設定タブが既に開いていれば新規には開かず、そのタブをアクティブにする。下記)、`cd '<bots ルート>' && ls */` を入力する (ルートは `<ルート>/bots`。パスは `shell_quote` でクォート。ルートが無ければ作る)。ペインの cwd もルートで始める。
- 同時にサイドバーを **Files** に切り替え、ファイルツリーのルートを bots ルートにする。`filetree.root: auto` の「cwd 連動」はタブ切替時の再判定なので、開いた直後に確実に出るよう明示的に設定している (固定 `filetree.root` を設定していても、このクリックの直後は bots ルートを表示する。以降はユーザーの設定に従う)。これで各 bot の `bot.yaml` / `ROLE.md` / `MEMORY.md` / `memory/` などが Files から開ける。フォーカスは新しいターミナルに置く。
- タブは bot 専用グループではなく**通常のグループ**に追加する。通常グループ選択中ならそのグループ、bot グループ選択中なら直近にアクティブだった通常グループ (無効なら先頭の通常グループ) へ切り替えてから追加する (`bot::pick_normal_group`)。
- 設定タブのペインは追跡し (`bot_config_pane`)、閉じられたら自動で外す (`bot::live_tracked`。bot セッションの `PaneTracker` と同じく、生存判定でそのつど掃除)。⚙ を押したとき生きていれば、別グループにあってもそのグループへ切り替えてそのタブをアクティブにする。`cd`/`ls` は再実行しない (実行中のシェルや手元の状態をそのまま残す)。サイドバーの Files 切替・ツリーのルート (bots ルートに明示設定) は新規に開いたときと同じ扱い。

### 削除

- CLI `bot delete <name>` / サイドバーの行にホバーで出る `×` (押すと行が「削除? ✓ ✗」に変わり、`✓` で実行)。
- 消すのは bot のホーム・送信箱・受信箱 (`<ルート>/bots/<name>/`、`outbox/<name>/`、`mailbox/<name>/`) で、まとめてゴミ箱へ移す (`unit_ops::delete`。他の manifest の `links` からも外す)。**workdir には一切触れない**。名前は create と同じ規則で検証し (`..`・`/` 等はパストラバーサルとして拒否)、対象は実ディレクトリ (シンボリックリンク不可) かつ `bot.yaml` を持つものに限る。
- macOS では `~/.Trash/<name>` (重複時は `<name> 1` …) へ移動する (Finder の「戻す」は使えないが中身はそのまま)。移動できない場合 (他ボリューム等)・macOS 以外のみ完全削除。確認文言に「Trash へ移動 / 完全削除」を出す。
- その bot のペインが開いていても**閉じない** (警告のみ: 行に「実行中のペインは閉じない」と出る)。ペインの claude は ROLE/MEMORY フックが空出力になるだけで動き続ける。サイドバーの紐づけ (●/○) は削除時に外れる。
- 一覧は削除直後に更新され、外部から消した場合も既存の stamp 監視で反映される (0 件になれば一覧が消え、ヘッダだけ残る)。

### セッション名

`bot run` / サイドバー起動は `claude --name mt-bot-<name>-NN` (`NN` は 2 桁以上の連番: `-01`, `-02` …) で起動する。

- 次の番号 = 「ディスク上のこの bot のセッション名 (最大 40 ファイルを走査) と、サイドバーで開いているペインの名前」の最大番号 + 1。何も無ければ `-01`。名前は欠番を再利用しない (最大 + 1)。
- **番号の予約**: 採番した名前は、その場で `<bot home>/.run/<セッション名>.reserved` を排他的に作成 (`create_new`) して確保する。既に存在すれば (別の起動が先に取った) 次の番号で再試行する。`.reserved` も「使用済みの名前」に数えるので、claude が起動してセッションファイルが書かれる前に続けて 2 つ起動しても、`-NN` と `-NN+1` になる (#66。原因は、番号がディスクと開いているペインの名前だけから決まり、別プロセスの `bot run` 同士・サイドバーとの間で、claude がセッションを書くまで互いが見えなかったこと)。番号付きセッションの resume は元の名前を使うため予約しない。`.run/` に書けないときは予約なしの best effort。`.reserved` は消さない (番号は再利用しない方針と同じ)。
- 旧版の番号なし名 `mt-bot-<name>` も bot のセッションとして認識し、**番号 1 として数える** (存在すれば次は `-02`)。旧名のセッションを resume するときは、新しい連番の名前を付け直して起動する (同名の複数セッションが残らない)。番号付きセッションの resume は元の名前をそのまま使う。
- 判定は名前が `mt-bot-<name>` または `mt-bot-<name>-<数字>` と完全一致するもの。別の bot 名が `<name>-01` のような場合は区別できない (制限)。端末の `bot run` は開いているペインを知らないため、ディスク上の名前と予約から採番する。

### 紐づくセッション

「セッション」は Claude の会話 1 つ。Claude は会話を cwd 単位で `~/.claude/projects/<cwd をハイフン化>/<session-id>.jsonl` (`$CLAUDE_CONFIG_DIR` があればその下) に保存するので、同じ workdir の他セッションと混ざる。区別のため上記の名前を付ける。claude は jsonl に `custom-title` / `agent-name` 行 (その名前) を書くので、**名前が上記の形のセッション = その bot のセッション**とする (複数あれば最後の名前)。bot 側に記録は持たない。

- 判定の限界: セッション内で `/rename` すると bot のセッションから外れる。`--name` 導入前に作られたセッション、`--name` 無しで手動起動した claude は含まれない。claude の jsonl 形式が変われば拾えなくなる (「セッションなし」になるだけで run には影響しない)。
- 要約: `ai-title` (あれば最後のもの)、なければ最初のユーザー発話 (system-reminder 等の `<` 始まりは除く)。80 文字・1 行。
- 負荷対策: 展開/`bot sessions` 実行時のみ読む。cwd ディレクトリの jsonl を更新が新しい順に最大 40 ファイル調べ、各ファイルは先頭 64KB と末尾 32KB だけ読み、最大 10 件返す。
- **サイドバーの一覧**: 各 bot 行の `▸`/`▾` で開閉 (既定は閉。状態は保存しない)。展開時と、その bot の新規起動時に読み込む。先頭に「＋ 新規セッション」、続けて作成済みセッションを新しい順に「`●`/`○` 番号 経過時間 要約」で表示する。
  - **整理 (#20)**: 行は**セッション名ごとに 1 行** (`/clear` や resume は新しい .jsonl を作るが名前を引き継ぐので、同名の古いファイルは代表 (最新ファイル) の行に折りたたみ、行末に `(+N)` と出す。要約・経過時間は最新のもの。`bot_sessions::list` は名前単位で、`Session.earlier` に古い `(id, modified)` を持つ。resume は代表の id)。**開いているセッションを先頭**にまとめ (件数に含めず常に全部)、過去分は下に「過去」として既定 3 件 (`bot_sessions::PAST_DEFAULT`)、残りは「もっと見る (+N)」/「閉じる」で展開 (保存しない)。開いているものと過去の両方があるときだけ「開いている」「過去」の見出しを出す。
  - **状態バッジ**: 行頭の記号と色で区別する (色だけに頼らず記号も変える): `▶` 緑 = working、`!` 注意色 = waiting、`✓` 完了色 (`theme.attention_done`) = done (完了して未確認)、`●` 通常色 = 開いていて idle (state なし)、`○` 薄色 = 閉じている。右端の点 (`activity_dot`) は従来どおり。**フォーカス中**のセッション (今のタブのアクティブペイン) は行の背景と文字色を強調し、タブ切替に追従する。
  - 古いファイルの展開表示・自動アーカイブは範囲外。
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

## bot 間メッセージ・権限・サンドボックス

[bot-units.md](bot-units.md) に移した(ユニット・送信箱/受信箱の配送・ペインとのやりとり・プロファイル・認証情報の保護・サンドボックスの設定)。旧仕様の `inbox/`・`peers.yaml`・IPC の `send` は廃止した。

## チーム (司令塔 bot + 作業 bot の組)

issue #47。段階1は CLI、サイドバーのチーム表示は段階2 (「サイドバー連携」節)、サイドバーからの作成・削除は段階3 (下記「チームの作成と削除」)。

- 置き場: `~/.minimal-terminal/teams/<name>.yaml` (bots ルートの隣の `teams/`)。中身は `name` / `lead` / `worker` (bot 名) のみ。`bot.yaml` に `team:` は足さない。
- 名前: チーム名は bot 名と同じ規則で、`<name>-lead` が 64 文字に収まること。司令塔 `<name>-lead`、作業 `<name>-w1` (1体固定)。チーム・bot のどちらかが既存なら拒否する。

```
minimal-terminal team create <name>
minimal-terminal team list
minimal-terminal team delete <name> [--yes]
```

- `create`: `bot create` と同じ手順で 2 体を作る (ユニット)。workdir は 2 体で 1 つを共有する (新規の `~/.minimal-terminal/workdirs/<random>` を 1 つだけ作る。home の memory / journal は別々のまま)。作業は司令塔と `links` で結ばれる (双方向)。`ROLE.md` は司令塔用・作業用の雛形 (作業の雛形に「報告先は司令塔」と書く)。途中で失敗したら作りかけの bot home・workdir・チームファイルを片付ける。アプリ外でも使える。
- `list`: チーム名・司令塔・作業を表示する。
- `delete`: 確認 (y/N、`--yes` で省略) のあと、所属 bot 2 体 (「削除」節と同じ: macOS は Trash へ移動、他は完全削除) と `teams/<name>.yaml` を消す。**workdir には触れない**。名前はパストラバーサルを拒否し、チームファイル内の bot 名も同じ規則で検証する。既に無い bot はスキップする。

### チームの作成と削除 (サイドバー、段階3)

- **作成**: BOTS ヘッダの `+` (⚙ の左。GROUPS ヘッダの `+` と同じ作法) で、画面上部にチーム名の入力プロンプト (Open file などと同じミニプロンプト) を開く。Enter で作成、Esc で中止。中身は CLI と同じ `team::create` (`team::create_from_input`: 前後の空白を除いて呼ぶだけ)。permission_mode は未設定 (CLI の省略時と同じ)、workdir は bot ごとに `~/.minimal-terminal/workdirs/<random>`。名前の検証エラー (不正文字・長さ・既存チーム/bot) はプロンプト内に赤字で出し、プロンプトは開いたまま (入力すると消える)。成功すると一覧を即更新し、「Team X created」を通知する (外部の変更と同じ stamp 監視でも拾える)。bot が 0 件でも `+` は押せる。
- **単独 bot の作成** (issue #58): 同じプロンプトで Tab を押すと「チーム」と「単独 bot」を切り替える (ラベルとヒントで現在の種別を表示)。単独 bot では名前を入力して Enter で `bot::create_from_input` (検証後に `bot::create`、workdir は入力せずチーム作成と同じ `~/.minimal-terminal/workdirs/<random>`、`claude:` 欄は未指定) を呼ぶ。作成後は一覧を即更新し「Bot X created」を通知、`ROLE.md` をエディタペインで開く (CLI の `bot create` と同じ)。起動はしない。検証エラーはプロンプト内に赤字で出し、開いたまま。
- **削除**: チーム見出しにホバーで出る `×` を押すと見出しが「削除? <チーム名> ✓ ✗」に変わり、下に「<lead> と <worker> も削除します (workdir は消えません)」と出す。`✓` で `team::delete` (CLI の `team delete` と同じ関数。所属 bot の home と `teams/<name>.yaml` だけを消し、macOS は Trash へ移動) を実行し、結果を通知する。
- **開いているセッション**: 「削除」節の bot 削除と同じ方針で、ペインは閉じない (実行中の bot があれば確認文に「実行中のペインは閉じません」と出す)。サイドバーの紐づけ・セッション一覧の開閉は外す。
- 範囲外: 作業 bot の追加 (1体固定)、チーム名の変更。
- 未確認: GUI 上の見た目 (実機確認の結果は PR を参照)。

## 今後 (今回はやらない)

常駐。startup から bot を単独ペイン (シェルを挟まない) で起動したくなった場合は、startup に bot 専用の指定 (例 `bot: <name>`) を足す必要がある。

## agy (Antigravity CLI) bot とサンドボックスの方針 (#122, 親 #82)

> `agent: agy` の起動は #123 で実装した (下の「agent: agy」)。ここは方針の記録。

- **上の「サンドボックス (#15)」は Claude Code 固有**: `claude` の `--settings` の `sandbox` キーで、**claude が実行する Bash ツールのコマンド**を包むもの。minimal-terminal が bot プロセス自体を包んでいるわけではない。agy にはこの仕組みが掛からない。
- **既定は何も足さない**: agy bot はペインのシェルから `agy` を直接起動する。minimal-terminal のサンドボックスは掛からず、`~/.gemini` への書き込みやローカルの listen (言語サーバ) は通常ペインの agy と同じに動く。起動に必要な許可を足す必要はなく、`~/.gemini` 向けの `extra_write_paths` 相当も作らない。代わりに、**claude bot にある書き込み制限 (他 bot のホームや送信箱を壊さない等) は agy bot には無い**。
- **制限したい場合は agy 自身の `--sandbox`**: bot.yaml の agy 設定で `sandbox: true` のとき `agy --sandbox` を付けて起動する (#123 で実装)。`--sandbox` 付きでも `bot send` (自分の送信箱 `outbox/<自分>/` への書き込み) が通るかは実機確認が必要。確認が済むまでは「動く」と書かない。
- **確認で分かった落とし穴**: claude bot のサンドボックス内 (Bash ツール) から `agy` を起動すると、`~/.gemini/antigravity-cli/{log,crashes}/` への書き込みと `127.0.0.1` の bind が拒否されて起動できない (#121)。agy を bot のシェルから試すときは、サンドボックスの外 (通常ペイン) で行う。
- **認証情報 (OAuth トークン等、`~/.gemini` 配下) の扱い**: minimal-terminal は agy の認証ファイルを**読まない・コピーしない・ログや通知に出さない**。agy bot は agy 自身の動作として `~/.gemini` を使えるので、agy が実行するコマンドがそれに触れうる点は、claude bot が `~/.claude` を書き込み許可にしているのと同じ性質で避けられない。許可を `antigravity-cli/` 配下に絞る設計は、agy を包む仕組みが無いため対象外。

### agent: agy の bot (#123)

`bot.yaml` に `agent: agy` を書くと、その bot は `claude` の代わりに Antigravity CLI (`agy`) で起動する (`bot create --agent agy` でも作れる)。`agent` 省略 = claude で、既存 bot の挙動・`bot.yaml` の書式は変わらない (`claude` のとき `agent` は書き出さない)。対象は claude / agy の 2 種だけ (汎用のカスタム CLI 定義は無い)。

- **起動** (`bot::agy_command`): `MINIMAL_TERMINAL_BOT_SESSION=<セッション名> agy [--mode M] [--sandbox] -i '<初回プロンプト>'`。cwd は workdir。初回プロンプトは `<home>/.run/<session>.intro.md` を読んで従え、という 1 行 (起動行は 1 KB 制限のため)。ファイルを書けないときは短い導入文と「自分で読むファイルの一覧」を直接渡す。
- **文脈の役割分担 (#124)**: agy には `--append-system-prompt` も SessionStart フックも無い。
  - **`<home>/AGENTS.md`** (bot の home。`bot create` が生成): 環境の説明 (ROLE.md の扱い・記憶は home に絶対パスで書く・秘密を書かない) だけで、claude / agy 共通。記録ルールは書かない (古い bot の AGENTS.md にある古いルールより導入文が優先、と書いてある)。agy が自動で読む `AGENTS.md` は **cwd (workdir) のもの**で、bot の home のものではない。workdir の `AGENTS.md` は持ち主のプロジェクト用で、minimal-terminal は書き込まない。
  - **intro ファイル** (毎回の起動で再生成): セッション名・記録ルール (journal の例にセッション名入り)・`bot send` の案内・agy 向けの一文に加え、**claude の SessionStart フックが注入するものと同じ内容を末尾に埋め込む** (`bot::agy_context`: home の AGENTS.md・ROLE.md・MEMORY.md・直近の journal・未読メッセージ。`bot context` の全 part と同じ出力)。agy は 1 つのファイルを読めば claude の bot と同じ文脈になり、個別に読みに行かせない。起動時点のスナップショットなので、記録前には読み直すよう導入文が指示する。
  - 未読メッセージは埋め込みと同時に `mailbox/<自分>/delivered/` へ移す (`bot unread` と同じ。agy がファイルを読めなかった場合も、メッセージは delivered に残る)。
- **再開**: `--continue` → `agy --continue`、`--resume ID` → `agy --conversation ID`。会話は cwd (workdir) 単位。既定では初回プロンプトを付けないので、再開した会話は元のセッション名で journal を書き続ける一方、`bot send` のヘッダ (`MINIMAL_TERMINAL_BOT_SESSION`) は新しいセッション名になる。`agy.resume_intro: true` で再開時にも `-i` で導入文を渡し直す (新しいセッション名と最新の文脈を伝える)。**`--continue`/`--conversation` と `-i` の併用が agy で動くかは未確認**のため既定は false (確認手順は #124)。
- **権限**: manifest に `permission_mode` が無くなったため、agy は `--mode` なしの既定で起動する。
- **サンドボックス**: `agy.sandbox: true` で `agy --sandbox` を付ける (既定 false)。上の方針のとおり minimal-terminal のサンドボックスは agy には掛からない (プロファイルの権限ルール・認証情報の保護も agy には効かない)。**`--sandbox` 付きで `bot send` (送信箱への書き込み) が通るかは持ち主の実機確認待ち (#123)**。結果が出るまで「通る」とは書かない。
- **claude 専用で agy bot には効かないもの**: `agent.model`、サンドボックス設定・プロファイルのコマンドルール・認証情報の保護 (どちらも claude の `--settings` で掛ける)、`--settings` のフック (作業状況の表示、使用量、承認待ち検出)、スキル配布、セッション一覧 (`bot sessions`) / 再開 UI。これらは agy bot では表示が出ない・使えないだけで、壊れはしない。
- **agy が無いとき**: `bot run` / サイドバー起動は「`agent: agy` だが `agy` が無い」と分かるエラーで止まる (PATH と `~/.local/bin/agy` を見る。`bot::agent_preflight`)。PATH に無く `~/.local/bin/agy` だけにあるときは、起動行にその絶対パスを使う (`bot::agy_program`)。
- **メッセージ**: 受信 (セッションへの `@file` 入力) は agy でも動くことを #121 で確認済み。送信は送信箱へのファイル書き込みだけなので、`bot send` の有効判定は `claude` か `agy` のどちらかがあればよい (`bot::messaging_available`)。
- **`bot list`**: claude 以外の bot の行の末尾に `[agy]` を足す (claude の行は従来どおり)。

### agy bot の確認状況 (#124)

| 項目 | 状態 |
|---|---|
| cwd の `AGENTS.md` を agy が自動で読む | 確認済み (#121) |
| 手動起動した agy → `bot send`、bot の返信 → agy の入力欄 (@file) | 確認済み (#121) |
| 起動行・クォート・埋め込み内容の組み立て | 単体テストで確認 (agy 実機なし) |
| `agy -i '<intro を読め>'` で intro が読まれ、ROLE/MEMORY/journal の内容を答えられる | **未確認** (持ち主の実機) |
| journal / MEMORY.md の記録ルールが agy bot で守られる | **未確認** |
| `--continue` / `--conversation` と `-i` の併用 | **未確認** (manifest から `agy.resume_intro` は無くなり、再開では渡し直さない) |
| agy の hooks (`hooks.json`) で SessionStart 相当が使えるか・設置場所 | **未確認** (公式と第三者の記述が食い違う)。使えるなら intro の埋め込みを `bot context` フックへ置き換える余地がある |

サンドボックス(書き込みと認証情報の読み取りの制限)は [bot-units.md](bot-units.md)「サンドボックスと認証情報」。

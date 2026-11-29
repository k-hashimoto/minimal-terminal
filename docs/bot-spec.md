# bot 機能 仕様 (実験的・段階1)

Orca の bot を参考に、「設定済みの Claude Code セッションを一発で開く」仕組み。常駐はしない (bot 間メッセージは段階3)。ファイルを正本とし、`run` のたびに新しい `claude` を起動するだけ。

## 置き場

`~/.minimal-terminal/bots/<name>/` に bot ごとに集約する (既存設定 `~/.config/minimal-terminal` とは別。触らない)。
ルートは環境変数 `MINIMAL_TERMINAL_BOTS_DIR` で差し替え可能 (テスト用)。

| ファイル | 内容 |
|---|---|
| `bot.yaml` | `name`, `workdir` (絶対パス), `claude:` (任意。`model`, `permission_mode`, `extra_args`) |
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
minimal-terminal bot create [NAME] [--workdir DIR]
minimal-terminal bot run <name> [--continue | --resume ID]
minimal-terminal bot list
minimal-terminal bot sessions <name>
minimal-terminal bot delete <name> [--yes]
```

- `create`: NAME、続けて workdir を対話入力 (引数で省略可)。workdir は `~` 展開し、存在するディレクトリのみ許可して絶対パスで保存。ファイル生成後、新規ペインのエディタで `ROLE.md` を開く。
- `run`: workdir を cwd とする新規ペインで下記を実行 (IPC op `term`)。`--continue` は `claude --continue` を付け前回会話を再開する。`NN` は連番 (下記「セッション名」)。
  ```
  claude --name 'mt-bot-<name>-NN' --append-system-prompt '<導入文>' --settings '<SessionStart フックの JSON>' [--model M] [--permission-mode P] [extra_args...] [--continue | --resume <id>]
  ```
  導入文は run のたびに生成する (既存の bot にも届く): 「あなたは bot <name>。このセッションの名前は <--name の値>。home は <絶対パス>。AGENTS.md (環境)・ROLE.md・MEMORY.md は SessionStart フックで注入される (されていなければ自分で読む)。memory は <home>/memory/ に絶対パスで書く」に、**記録のルール** (`record_rules`) を続ける (#61)。
  - **記録のルール**: ① `MEMORY.md` は「持ち主の指示」「学んだこと」の 2 欄。持ち主の欄は勝手に変えない・消さない、矛盾したら持ち主の欄を優先。訂正された・決定した・失敗の原因が分かった時点ですぐ「学んだこと」に `- YYYY-MM-DD 事実` を書く。詳細は `memory/<topic>.md`。書く前に読み直し、同じ事実があればその行を直す (全体を書き直さない)。② `memory/journal/YYYY-MM-DD.md` に、作業の開始・区切り・完了・中断のたびに `>>` で 1 行追記: `- HH:MM [セッション名] [開始|途中|完了|中断] 何を / 次の一手 / 場所`。**書く時点を固定する** (#61 追加修正): 最初のツール実行の前に開始、区切りごとに途中、最後の返事の前に完了 (中断)。1 コマンドで済む短い作業でも開始と完了は書く。セッション名と絶対パスを埋め込んだ**そのまま実行できる例** `echo "- $(date +%H:%M) [<セッション名>] 開始 何を / 次の一手 / 場所" >> <home>/memory/journal/$(date +%F).md` を導入文に入れる (実機で、ルールは届いているのに「いつ・どう書くか」が曖昧で 1 度も書かれなかったため)。SessionStart フックでの念押しは**しない**: フックはセッション名を知らず例を作れない上、システムプロンプトの導入文と二重になるだけで効きが増える根拠がない。質問に答えただけの会話・「記録した」という報告・秘密は書かない。導入文はこのルールを AGENTS.md の古い記録ルールより優先すると明記する。
  - **インライン引数の 1,024 バイト制限**: 導入文は約 1.5 KB 増えるので、ファイル渡し (`--append-system-prompt-file`) が前提。`.run/` に書けないときのインライン fallback は、記録のルールを**入れない**短い導入文 (セッション名は入れる) にする。fallback は `--settings` も inline で、もともと 1,024 バイトを超えうる最後の手段のため。その run は AGENTS.md の記録ルール (新しい雛形には無い) に頼ることになる。
  - **同時追記**: journal は `>>` (O_APPEND) の 1 行追記なので、同じ bot の複数セッションが書いても行は消えない (テストで確認)。`MEMORY.md` の編集は読んで書く方式で競合しうるため、書く直前に読み直させ、全体を書き直させない。
  - **やらないこと**: 発言ごとの MEMORY.md 再注入 (持ち主の修正は起動・resume・`/clear`・compact で届く)、bot 間の記憶共有、`SessionEnd` などのフックによる記録の補完。
  - **作業状況 hook**: 同じ `--settings` に UserPromptSubmit / PostToolUse / Notification / Stop / SessionEnd の hook も入る (「作業状況の表示」)。
  - **AGENTS.md / ROLE.md / MEMORY.md の注入**: `--settings` で SessionStart フック (matcher `startup|resume|clear|compact`) を渡す。claude はフック 1 つの標準出力を 10,000 文字までしか文脈に入れず、超えた分は先頭約 2,000 文字のプレビューとファイル退避になる (#60)。そのため出力を切り詰めず、**フックを分けて** 全文を渡す。フックは `'<minimal-terminal の絶対パス>' bot context --home '<bot home>' --part <PART>` (パスはシングルクォート) で、`<PART>` は順に `AGENTS.md:1` `AGENTS.md:2` `ROLE.md:1` `MEMORY.md:1`〜`MEMORY.md:4` `unread` の 8 本。各フックは見出し (`# <ファイル> (<絶対パス>)`) を付けてそのファイルの行境界で切った 9,000 文字までを出力する (1 行が 9,000 文字を超える場合のみ行の途中で切る)。複数部に分かれたファイルは見出しに `[n/m]` を付ける。起動・resume・`/clear`・`/compact` のたびに発火し、毎回ファイルを読むので常に最新。空・欠落のファイルや、部数が足りず出番のない枠は何も出力しない。
  - **フック数の根拠**: フック一覧は起動時に確定するので、起動後に増える分は予約した枠でしか受けられない。MEMORY.md は追記で増えるため 4 枠 (36,000 文字)、AGENTS.md は 2 枠 (18,000)、ROLE.md は 1 枠 (9,000)。実測の bot は MEMORY.md 94 文字・AGENTS.md 718 文字・ROLE.md 541 文字で、枠は十分に余る。
  - **枠を超えたとき**: そのファイルの最後の枠のフックが `⚠ <ファイル> は長すぎて…続きは <絶対パス> を直接読むこと` と全文のパスを出す (出力は 10,000 文字未満に収まる)。内容は切り詰めない。
  - **未読メッセージ**: `unread` フックだけが出す。1 回のセッション開始につき 1 回 (ほかのフックは出さない)。
  - **順序**: 複数フックの出力が文脈に並ぶ順序は公式ドキュメントで保証されていない (未確認)。順序に依存しないよう、分割した部には `[n/m]` を付け、各部の見出しにファイル名を含める。
  - AGENTS.md を注入する理由: bot の cwd は workdir で bot home はその祖先でも子でもないため、`CLAUDE.md` (`@AGENTS.md`) は claude に自動では読まれない。注入しないと journal や MEMORY.md の書式の規則が届かない (#54)。
  - `--settings` はユーザー/プロジェクトの settings・hooks を上書きせず、フックは併用される。
  - 「最初に読む」を導入文に置かない理由: 導入文 (システムプロンプト) は残るが、指示としての「最初のターンに読む」は `/clear`・`/compact` 後に実行されないため。
- `state --home DIR --session NAME working|waiting|idle`: 作業状況 hook が呼ぶ内部用。状態ファイルを書く。常に exit 0。
- `context --home DIR`: 上記フックが呼ぶ内部用。bot home の AGENTS.md・ROLE.md・MEMORY.md を見出し付きで標準出力する (アプリ外でも可)。
- `sessions <name>`: その bot の過去セッション (id・セッション名・経過時間・要約) を新しい順に最大10件表示 (アプリ外でも可)。`run --resume <id>` で再開する。
- `delete <name> [--yes]`: bot home を削除する。確認 (y/N、`--yes` で省略)。詳細は「削除」節。
- `list`: 名前・workdir・ROLE.md の最初の非空行を表示 (アプリ外でも可)。

## サンプル bot (初回起動時)

アプリの初回起動時に、サンプル bot `mt-pdm` (プロダクトマネージャー: 要件整理・issue 作成・優先度付け。実装は mt-dev に依頼) と `mt-dev` (開発者: 実装・テスト・PR 作成。仕様は mt-pdm に質問) をバックグラウンドで配置する。

- 構成は `bot create` と同じ。`ROLE.md` に役割を日本語で書き、`peers.yaml` で mt-pdm→mt-dev (alias `開発者`, `dev`) / mt-dev→mt-pdm (alias `PM`, `プロダクトマネージャー`, `pdm`) を description 付きで登録済み。すぐ `bot send` で送り合える (`claude` が PATH に必要)。
- workdir は bot ごとに別々の `/tmp/minimal-terminal/bots/<8 桁の英数字小文字>` (配置時に作成し `bot.yaml` に書く。乱数は標準ライブラリのハッシュキー+時刻+PID+カウンタで生成し、依存は増やさない)。サンプルなので `bot.yaml` の `workdir` や `ROLE.md` は自由に編集してよい。
- 配置は **1 回きり**: bots ルートに空のマーカー `.samples-seeded` を作る。マーカーがあれば何もしないので、ユーザーが bot を削除しても復活しない。再配置したいときはマーカーを消す。
- **既存は上書きしない**: 同名のディレクトリがあればその bot は飛ばす (中身も触らない)。他の bot があっても、同名がなければ追加する。
- ルートは `$MINIMAL_TERMINAL_BOTS_DIR` に従う (workdir の置き場 `/tmp/minimal-terminal/bots` は固定。テストでは `seed_samples` の引数で差し替える)。失敗は stderr の警告のみ。
- **workdir が消えたとき**: `/tmp` は再起動やクリーンアップで消えうる。`bot run` とサイドバー起動は、workdir が無ければ従来エラーだが、`/tmp/minimal-terminal/bots/` 配下 (`..` を含まない絶対パス) の場合に限り `create_dir_all` で再作成して続行する (`bot::ensure_workdir`)。理由: サンプル bot が再起動後に毎回エラーになるのは不便で、再作成しても失うものが無い (中身は元々使い捨ての置き場)。それ以外のパス (ユーザーが指定した workdir) はタイプミスや外付けディスクの未接続を黙って作ってしまわないよう、従来どおりエラーにする。会話履歴は cwd 単位なので、消えた workdir の過去セッションは残らない場合がある。

## サイドバー連携 (段階2)

Groups 表示のグループ一覧の下に折りたたみ可能な `BOTS <件数>` セクションを出す (`ui.show_bots: false` のときは出さない。bot が 0 件でもヘッダは出し、最初のチームを作れるようにする)。

- 一覧は `bot list` と同じ (`~/.minimal-terminal/bots` または `$MINIMAL_TERMINAL_BOTS_DIR`)。更新は起動時・設定リロード時・セクションを開いたときに加え、既存の設定ファイル監視 (500ms ポーリング) に相乗りして bots ディレクトリ (bot ごとの dir / `bot.yaml` / `ROLE.md` の mtime) の変化を検知したとき。アプリ内で `bot create` した直後や、外部で bot を作成/削除/ROLE.md を編集した場合も自動で反映され、0 件→1 件で一覧が現れる (開閉状態は既定の開)。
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
  | `Stop` (作業終了)、`SessionEnd` | idle |

  `idle_prompt` の通知は使わない: 作業が終わってしばらく入力が無いだけで、「承認待ち」ではなく待機中だから。
- **状態ファイル**: `<bot home>/.run/<セッション名>.state`。1 行 `working|waiting|idle <unix 秒>`。一時ファイルへ書いて rename (原子的)。`bot state` は失敗しても常に exit 0 で、claude を止めない。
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

- クリックで**新規タブ**を開き (設定タブが既に開いていれば新規には開かず、そのタブをアクティブにする。下記)、`cd '<bots ルート>' && ls */` を入力する (ルートは `$MINIMAL_TERMINAL_BOTS_DIR` または `~/.minimal-terminal/bots`。パスは `shell_quote` でクォート。ルートが無ければ作る)。ペインの cwd もルートで始める。
- 同時にサイドバーを **Files** に切り替え、ファイルツリーのルートを bots ルートにする。`filetree.root: auto` の「cwd 連動」はタブ切替時の再判定なので、開いた直後に確実に出るよう明示的に設定している (固定 `filetree.root` を設定していても、このクリックの直後は bots ルートを表示する。以降はユーザーの設定に従う)。これで各 bot の `bot.yaml` / `ROLE.md` / `MEMORY.md` / `peers.yaml` / `memory/` などが Files から開ける。フォーカスは新しいターミナルに置く。
- タブは bot 専用グループではなく**通常のグループ**に追加する。通常グループ選択中ならそのグループ、bot グループ選択中なら直近にアクティブだった通常グループ (無効なら先頭の通常グループ) へ切り替えてから追加する (`bot::pick_normal_group`)。
- 設定タブのペインは追跡し (`bot_config_pane`)、閉じられたら自動で外す (`bot::live_tracked`。bot セッションの `PaneTracker` と同じく、生存判定でそのつど掃除)。⚙ を押したとき生きていれば、別グループにあってもそのグループへ切り替えてそのタブをアクティブにする。`cd`/`ls` は再実行しない (実行中のシェルや手元の状態をそのまま残す)。サイドバーの Files 切替・ツリーのルート (bots ルートに明示設定) は新規に開いたときと同じ扱い。

### 削除

- CLI `bot delete <name>` / サイドバーの行にホバーで出る `×` (押すと行が「削除? ✓ ✗」に変わり、`✓` で実行)。
- 消すのは bot home (`~/.minimal-terminal/bots/<name>/` または `$MINIMAL_TERMINAL_BOTS_DIR` 配下) だけ。**workdir には一切触れない**。名前は create と同じ規則で検証し (`..`・`/` 等はパストラバーサルとして拒否)、対象は実ディレクトリ (シンボリックリンク不可) かつ `bot.yaml` を持つものに限る。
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

## bot 間メッセージ (段階3・実験的)

bot A に「B にこれをやらせて」と言うと、A の claude が `bot send` を実行し、B の**開いているセッションに Claude Code の `@ファイル` メンションとして届く**。Claude Code 専用で、`claude` が PATH に無ければ無効 (下記)。

### 方式と選定理由

「メンション」の実体を調べた (claude 2.1.x の `--help` と公式 docs)。

| 案 | 内容 | 採否 |
|---|---|---|
| **A. ファイルのメールボックス + `@ファイル` メンションを相手ペインへ入力 (採用)** | メッセージ本文を相手の `inbox/` に書き、`@<そのファイル> を読んで対応して` の1行を、アプリが相手の pane の PTY へ入力する。claude は `@path` でファイル内容を会話に取り込む | 既存の「アプリが claude の pane を持つ」構造にそのまま乗る。実行中の対話セッションに届く。追加依存なし |
| B. Channels (`--channels`、MCP の `claude/channel` で外部イベントを実行中セッションへ push) | bot ごとに MCP サーバを同梱して inbox を監視 | 研究プレビュー。独自チャンネルは開発用フラグと許可プロンプトが要り、claude.ai ログイン/組織設定にも依存。サーバ同梱で重い。将来の置換候補 |
| C. サブエージェントの `@agent-名` メンション | claude 内のサブエージェント呼び出し | 同一プロセス内の話で、別セッション (別 bot) には届かない。不採用 |
| D. `claude -p --resume <id>` で相手セッションへ追記 | 非対話実行 | 相手のセッションが対話で開いている最中は競合する。不採用 |

A の限界: 届けられるのはサイドバー (BOTS) から起動した、開いているセッションだけ (アプリはそのペインしか知らない。端末から打った `bot run` のペインは対象外)。相手が実行中のターンの途中なら、入力は claude の入力欄に積まれる。

### ファイル (`~/.minimal-terminal/bots/<name>/`、ルートは `$MINIMAL_TERMINAL_BOTS_DIR`)

送信元 bot の `peers.yaml` (宛先の事前登録。無ければ `bot peers add` が作る。手書きでもよい。**宛先が登録されるまで `send` は送れない**):

```yaml
peers:
  - bot: reviewer              # 宛先 bot 名 (必須)
    alias: [レビュアー, review]  # 「レビュアーにやらせて」の呼び名 (任意。大小文字は区別しない)
    description: コードレビュー担当   # claude が宛先を選ぶ材料 (任意)
    session: mt-bot-reviewer-01   # 任意。固定のセッション。省略 = 相手の直近に使った開いているセッション
```

受信側 bot の `inbox/`:

| パス | 内容 |
|---|---|
| `inbox/pending/<unix-ms>-<from>.md` | 未配信。同一 ms は `<ms>.<n>-<from>.md`。先頭 `# メッセージ from X to Y`、続けて本文 |
| `inbox/delivered/<同名>` | 配信済み (相手のペインへ入力できたものをここへ移す。入力した `@` の指す先もこちら) |

宛先は `peers.yaml` に登録したものだけ。名前は bot 名か alias で解決し、不明な宛先は拒否し、エラーに現在の宛先一覧 (bot 名・alias・description。空なら「宛先が未登録」) と登録方法 (`bot peers add <自分> <宛先bot>`) を添える (`bot::unknown_peer_message`)。claude がそれを読んで自分で直せる。`claude` 未導入時の無効メッセージは従来どおり。メッセージは 64KB まで。

### 流れ

1. claude があれば、`peers.yaml` の有無に関わらず導入文 (`--append-system-prompt`) に短い案内を足す: 依頼は `bot send --from <自分> <宛先> '<内容>'`、宛先は事前登録制で未登録なら先に `bot peers add <自分> <宛先bot> [--alias 呼び名]` (「送信先に XXX を追加して」も同じ)、登録は開いたままのセッションでも `send` が送信時に読む、確認は `bot peers <自分>`、起動時点の宛先候補。これで bot が自分でコマンドを実行して宛先を足せる。
2. 「XXX にやらせて」で claude がそれを実行する。`send` は peers.yaml から宛先 (bot とセッション) を決め、本文を `inbox/pending/` に書き、`delivered/` へ移して、IPC op `send` でアプリへ依頼する。
3. アプリは宛先 bot の開いているセッション (指定があればその名前、無ければ直近) の PTY に `bot <from> からメッセージが届きました: @<file> を読んで、依頼内容に対応してください。返信が必要なら … bot send --from <宛先> <from> '<内容>' …` を入力し、**約 400ms 後に Enter (`\r`) を別書き込みで送る** (制御文字を含む行は IPC で拒否)。本文と `\r` を1回で書くと Claude Code (Ink) が貼り付けと解釈し、`\r` が改行になって送信されないため。IPC の ack は「PTY の入力キューに積んだ」ことまでで、claude が処理した保証ではない。ack が返った後に `send` は送信元を宛先の `peers.yaml` へ自動登録する (未登録のときだけ。既存の alias/session は触らない)。登録に失敗したら警告を出す。
4. 宛先に開いているセッションが無ければ `pending/` に残し、`bot send` はその旨を表示する。受信側 bot は次のセッション開始時、SessionStart フック (`bot context`) が `# 未読メッセージ` として `@<file>` を一覧するので、そこで拾う (pending から自動では動かさない)。

返信は受信側が同じ仕組みで `bot send` するだけ。受信行に返信コマンド (と未登録時の `bot peers add`) が添えてあり、送信元は上記のとおり自動登録されるので、そのまま返信できる。送信元の `inbox/` は返信が来るまで作られない (`write_message` が初回書き込み時に作る) ので、無くて正常。

### コマンド

```
minimal-terminal bot send --from NAME <to> <message...>   # message が `-` なら標準入力
minimal-terminal bot peers <name>                          # peers.yaml の一覧
minimal-terminal bot peers add <from> <to> [--alias A]... [--description D] [--session S]
minimal-terminal bot peers remove <from> <to>
```

`peers add`:
- 検証: 送信元・宛先とも作成済みの bot であること、宛先が自分自身でないこと、名前規則 (create と同じ)、`--session` は宛先 bot のセッション名 (`mt-bot-<to>-…`)、alias が他の宛先の名前/alias と衝突しないこと。不正ならエラーで何も書かない。
- `peers.yaml` が無ければ作成する。
- **同じ宛先がすでにある場合は重複拒否ではなく更新**: alias は和集合 (大小文字無視で重複排除)、`--description` / `--session` は指定したときだけ置換。
- コメントの保持: 新しい宛先の追加は末尾へのテキスト追記なので、既存のコメント・体裁・インデントは保たれる。**更新・`remove`・`peers: []` など単純なブロックリストでない形からの追加はファイル全体を書き直すため、コメントは失われる** (内容は保たれる)。
- `claude` が無いときは `send` と同じく無効 (エラー)。`remove` も同様。

### claude が無いとき

`claude` が PATH に実行可能として無い場合、機能全体を無効にする: `bot send` / `bot peers add|remove` は「無効 (Claude Code 未インストール)」で失敗、導入文に案内を足さず、SessionStart の未読一覧も出さない。`bot peers` は無効である旨を表示する。UI は CLI のみで GUI に新しい要素は無いため、無効時に隠す対象も無い (BOTS 一覧はこれまでどおり)。

### 未確認・制約

- GUI を起動しての実機確認 (相手ペインへの入力と `@` メンションの補完メニューが Enter と干渉しないか) は未実施。ユニットテストはファイル形式・解決・IPC 検証までで、PTY への入力は未検証。
- 相手の claude が権限確認などで入力待ちの間は、入力した行が別の入力として解釈されうる。
- Channels (案 B) が安定すれば、PTY への入力をやめて置き換えられる (inbox の形式はそのまま使える)。

## チーム (司令塔 bot + 作業 bot の組)

issue #47。段階1は CLI、サイドバーのチーム表示は段階2 (「サイドバー連携」節)、サイドバーからの作成・削除は段階3 (下記「チームの作成と削除」)。

- 置き場: `~/.minimal-terminal/teams/<name>.yaml` (bots ルートの隣の `teams/`。`$MINIMAL_TERMINAL_BOTS_DIR=/x/bots` なら `/x/teams/`)。中身は `name` / `lead` / `worker` (bot 名) のみ。`bot.yaml` に `team:` は足さない。
- 名前: チーム名は bot 名と同じ規則で、`<name>-lead` が 64 文字に収まること。司令塔 `<name>-lead`、作業 `<name>-w1` (1体固定)。チーム・bot のどちらかが既存なら拒否する。

```
minimal-terminal team create <name> [--permission-mode P]
minimal-terminal team list
minimal-terminal team delete <name> [--yes]
```

- `create`: `bot create` と同じ手順で 2 体を作る (`bot::create_with`)。workdir は bot ごとに別 (サンプル bot と同じ `/tmp/minimal-terminal/bots/<random>`)。`--permission-mode` は両方の `bot.yaml` の `claude.permission_mode` に同じ値を入れる (省略時は未設定 = `bot create` と同じ)。司令塔の `peers.yaml` に作業、作業の `peers.yaml` に司令塔を description 付きで登録する。`ROLE.md` は司令塔用・作業用の雛形 (作業の雛形に「報告先は司令塔」と書く)。途中で失敗したら作りかけの bot home・workdir・チームファイルを片付ける。アプリ外でも使える。
- `list`: チーム名・司令塔・作業を表示する。
- `delete`: 確認 (y/N、`--yes` で省略) のあと、所属 bot 2 体 (「削除」節と同じ: macOS は Trash へ移動、他は完全削除) と `teams/<name>.yaml` を消す。**workdir には触れない**。名前はパストラバーサルを拒否し、チームファイル内の bot 名も同じ規則で検証する。既に無い bot はスキップする。

### チームの作成と削除 (サイドバー、段階3)

- **作成**: BOTS ヘッダの `+` (⚙ の左。GROUPS ヘッダの `+` と同じ作法) で、画面上部にチーム名の入力プロンプト (Open file などと同じミニプロンプト) を開く。Enter で作成、Esc で中止。中身は CLI と同じ `team::create` (`team::create_from_input`: 前後の空白を除いて呼ぶだけ)。permission_mode は未設定 (CLI の省略時と同じ)、workdir は bot ごとに `/tmp/minimal-terminal/bots/<random>`。名前の検証エラー (不正文字・長さ・既存チーム/bot) はプロンプト内に赤字で出し、プロンプトは開いたまま (入力すると消える)。成功すると一覧を即更新し、「Team X created」を通知する (外部の変更と同じ stamp 監視でも拾える)。bot が 0 件でも `+` は押せる。
- **削除**: チーム見出しにホバーで出る `×` を押すと見出しが「削除? <チーム名> ✓ ✗」に変わり、下に「<lead> と <worker> も削除します (workdir は消えません)」と出す。`✓` で `team::delete` (CLI の `team delete` と同じ関数。所属 bot の home と `teams/<name>.yaml` だけを消し、macOS は Trash へ移動) を実行し、結果を通知する。
- **開いているセッション**: 「削除」節の bot 削除と同じ方針で、ペインは閉じない (実行中の bot があれば確認文に「実行中のペインは閉じません」と出す)。サイドバーの紐づけ・セッション一覧の開閉は外す。
- 範囲外: 作業 bot の追加 (1体固定)、チーム名の変更。
- 未確認: GUI 上の見た目 (実機確認の結果は PR を参照)。

## 今後 (今回はやらない)

常駐。startup から bot を単独ペイン (シェルを挟まない) で起動したくなった場合は、startup に bot 専用の指定 (例 `bot: <name>`) を足す必要がある。

# bot (実験的)

bot は「役割 (ROLE.md) と記憶 (MEMORY.md) を持たせた Claude Code セッション」を一発で開く仕組みです。常駐はせず、起動のたびに新しい `claude` を開きます (`claude` が PATH に必要)。ファイルが正本です。

## 置き場

`~/.minimal-terminal/bots/<name>/` に bot ごとにまとまります (`$MINIMAL_TERMINAL_ROOT` で、ルート全体を変更可)。bot が作業するディレクトリ (workdir) は既定で `~/.minimal-terminal/workdirs/<ランダム文字列>` です (`$MINIMAL_TERMINAL_WORKDIRS_DIR` で変更可)。

| ファイル | 内容 |
|---|---|
| `bot.yaml` | `name`、`workdir` (絶対パス)、`fs`(置き場)、`profiles`、`grants`、`links`、`agent:` (`kind`: `claude` / `agy`、`model`) |
| `ROLE.md` | 役割。自分で書く (作成後にエディタで開く) |
| `MEMORY.md` | 長期記憶。「持ち主の指示」(bot は勝手に変えない) と「学んだこと」(bot が書く) |
| `AGENTS.md` | 環境の説明。作成時に生成 |
| `memory/` `memory/journal/` | 詳細メモ / 日ごとの作業記録 |

名前は英数字・`-`・`_` のみ (先頭は `-` 不可、64 文字まで)。

## `minimal-terminal bot` コマンド

アプリのターミナルペイン内で使います (`create` / `run` はペインを開くため)。

| コマンド | 内容 |
|---|---|
| `bot create [NAME] [--workdir DIR] [--agent claude\|agy]` | bot を作る (足りない項目は対話で聞く。workdir の質問に空 Enter を返すと `~/.minimal-terminal/workdirs/` 配下に専用ディレクトリを新規に割り当てる)。作成後に `ROLE.md` をエディタペインで開く |
| `bot run <name> [--continue \| --resume ID]` | workdir で新しいペインを開き、bot の文脈つきで `claude` を起動する。`--resume ID` は `sessions` に出る過去セッションを再開 |
| `bot list` | bot と workdir、`ROLE.md` の 1 行目 |
| `bot sessions <name>` | その bot の過去の Claude セッション (id・経過時間・要約)。新しい順 |
| `bot copy <name> <new-name> [--workdir DIR] [--no-owner-notes] [--yes]` | bot をコピーして別名の bot を作る。`bot.yaml` と `ROLE.md` (先頭に「<元> のコピー」の 1 行) を引き継ぎ、`AGENTS.md` と `MEMORY.md` は新しい名前で作り直す (「持ち主の指示」は元から取り込む。`--no-owner-notes` で外す)。`.run`・journal・過去の記録は引き継がない。workdir は新規に割り当て、`--workdir` で既存ディレクトリを指定できる (他の bot と共有になるときは確認)。サイドバーの bot 行にホバーで出る `⧉` でも同じコピーができる (workdir は新規) |
| `bot cleanup <name> [--dry-run] [--older-than 30d] [--clear-learned] [--permanent] [--yes]` | bot に溜まったものを片付ける。その bot の古いセッション、workdir 直下の成果物・一時ファイル、`memory/journal/` と `memory/*.md` を、`--older-than` (既定 30 日) より古いものだけ一覧表示し、番号で選んで確認してから**ゴミ箱へ移す** (`--permanent` で完全削除)。`--dry-run` は一覧のみで何も変えない。起動中のセッション、git リポジトリ (workdir 自体が git のときは workdir 全体)、`MEMORY.md` の「持ち主の指示」、`bot.yaml` / `ROLE.md` は対象外。`--clear-learned` で「学んだこと」を空にする項目も出す |
| `bot delete <name> [--yes]` | bot のホームをゴミ箱へ移す (確認あり)。workdir には触れない |
| `bot send --from NAME <to> <message...>` | 送信箱に書き、アプリが `NAME` の `links` を確かめて相手の受信箱へ配送する (`-` で標準入力)。結果(配送・拒否の理由)を表示する。`--from` なしでペインから送ると、持ち主の指示として任意の bot に送れる |
| `bot inbox [--all]` | bot からペインへの返信のうち、まだペインに入力されていないものを受け取る |
| `bot create/rename/delete`・`bot doctor [--write]`・`bot profiles [init]`・`bot settings` | ユニットの作成・改名・削除(持ち主だけ)、manifest・権限の検査と実効権限の生成、標準プロファイルの作成、セッションの設定の確認。詳しくは [bot-units.md](../bot-units.md) |
| `bot migrate` | 旧 `/tmp/minimal-terminal/bots/` 配下の workdir を `~/.minimal-terminal/workdirs/` へ移す |

### Antigravity CLI (`agy`) で動かす

`bot.yaml` に `agent: { kind: agy }` を書く (または `bot create --agent agy`) と、その bot は `claude` の代わりに `agy` で起動します (`agy` が PATH か `~/.local/bin` に必要)。

```yaml
version: 1
name: reviewer
agent: { kind: agy }
fs:
  home: bots/reviewer
  outbox: outbox/reviewer
  mailbox: mailbox/reviewer
  workdir: /Users/me/.minimal-terminal/workdirs/xxxx
```

- 役割 (`ROLE.md`)・記憶 (`MEMORY.md`)・直近の journal・未読メッセージは、起動時に 1 つのファイル (`.run/<セッション>.intro.md`) にまとめて埋め込み、agy に読ませます (claude の bot が起動時に受け取るものと同じ内容)。ただし agy が実際にそれを読んで記録ルールを守るかは、実機では未確認です。
- 再開 (`--continue` / `--resume ID`) では、既定では最初の指示を渡し直しません (セッション名は元のまま)。他の bot とのメッセージのやりとりは claude の bot と同じです。
- 作業状況の表示・使用量・承認待ち検出・スキル配布・セッション一覧は agy の bot では使えません (表示が出ないだけです)。
- bot のサンドボックスとプロファイル(下の節)は claude 用で、agy には掛かりません。

### 通常のペインの Claude Code から bot に送る

bot ではない普通のペインで動かしている Claude Code からも、スキル `minimal-terminal-bot-send` を入れておけば「mt-dev にこれをやらせて」と頼むだけで bot にメッセージを送れます。ペインは持ち主の代理なので、**どの bot にも送れ**(登録は要りません)、bot の返信は**同じペインに入力されます**。

- 入れ方は `minimal-terminal-config` と同じです。`ai.claude_skill.install` が `ask` (既定) なら起動時にインストーラのタブで 1 回聞かれ、`always` なら黙って入り、`never` なら入りません。後から入れるには `minimal-terminal config skill install --skill minimal-terminal-bot-send`、外すには `uninstall`。自分で消したスキルは勝手には戻りません。
- bot が返信できるのは、そのペインが先に送った bot だけです。ペインを閉じていた場合、返信は保留され、`minimal-terminal bot inbox --all` で受け取れます。
- 宛先の bot は、サイドバーの BOTS から起動して開いておくと、届いた時点でセッションに知らされます。開いていなければ、次に開いたときに読まれます。

`bot context` と `bot state` は `bot run` が claude の hook から呼ぶ内部用です。

## チーム (`minimal-terminal team`)

| コマンド | 内容 |
|---|---|
| `team create <name>` | 司令塔 `<name>-lead` と作業役 `<name>-w1` の 2 bot を、互いに送り合えるよう設定して作る |
| `team list` | チームと所属 bot |
| `team delete <name> [--yes]` | チーム定義と 2 bot のホームを削除 (確認あり。workdir は触れない) |

チーム定義は `~/.minimal-terminal/teams/<name>.yaml` です。

## サイドバーの BOTS

グループ一覧の下に、折りたたみできる `BOTS` セクションが出ます (`ui.show_bots`、既定 true)。

- **ヘッダ右のボタン**: `+` = 右サイドバー(作成モード)を開く。ペインは左へ縮み、左端のドラッグで幅を変えられる。項目は Bot名(チームとして作るときは「チーム名」)・「チームとして作る」(オンで `<Bot名>-lead` と `<Bot名>-w1` の 2 bot と `teams/*.yaml` を作る)・プロバイダ(プルダウン。`claude` / `agy`)とモデル(プルダウン。先頭の「既定」が選択済みで、そのまま作ると `bot.yaml` に `model` を書かず、従来どおりエージェントの既定になる。選択肢は claude が `fable` / `opus` / `sonnet` / `haiku` の固定リストで、プロバイダを切り替えるとそのプロバイダの一覧と「既定」に戻る。agy は `agent.model` が効かないので「既定」だけ。一覧にないモデルは `bot.yaml` の `agent.model` に書く)・プロファイルと連絡先(`links`)のチェックボックス(既定でオンなのは `base` `git-read` `gh-read` だけ。チームとして作るときは 2 bot に同じ値が付く)・workdir(専用ディレクトリを自動作成 / 既存ディレクトリ)・リポジトリの clone(URL・ブランチ・clone 先・浅い clone)。Enter で作成、↑↓ / Tab で項目移動、Space でチェック切替・プルダウンの値送り(行のクリックで一覧が開く)、Esc または × で閉じる。単体 bot は作成後に `ROLE.md` を開くだけで起動はしない。clone 中は閉じられず、Esc でキャンセルする。失敗したときはパネル内で「再試行」か「clone なしで続行」を選ぶ。`⚙` = bot が 1 つ以上あるとき、bots ルートを新しいタブで開き、サイドバーをそこを根にしたファイルツリーに切り替える。`▾/▸` = 開閉。
- **bot 行の `⚙`(ホバーで出る)**: その bot の設定を右サイドバー(編集モード)で開く(エディタは開かない)。項目は Bot名(読み取り専用)・プロバイダとモデル(作成フォームと同じプルダウン。現在の値が選択済みで、`bot.yaml` に書かれた一覧外のモデルも選択肢に出る。プロバイダを切り替えるとモデルは「既定」に戻る)・workdir(表示のみ)・`ROLE.md` を開くリンク・プロファイル(`▸` で許可するコマンド・場所と `deny` を読める。`git-write` / `git-push` / `gh-write` は `~/Library/Keychains` の読み取りを許可するため実質同じ強さで、`git push` が通るのは `git-push` だけ、強制 push・`reset --hard`・`gh pr merge` などはどれでも拒否される、という警告を常に出す)・連絡先(`links`。相手側にも同じ連絡先が付く / 外れる)・個別の権限(`grants`)のエディタ。`grants` は 1 行 = パス + `read` / `create` / `append` / `write` / `lock` のチェック(`exec` は出さない。コマンドの許可はプロファイルで行う)で、行の追加(＋)と削除(✕)ができる。パスは文字列で入力し、`locks/**` のように末尾のグロブを書ける。`create` / `append` / `write` / `lock` のどれかを選んだ行には「この場所に書き込めるようになります」と出る。入力のたびに `bot doctor` と同じ検査(`grant-path` `grant-verbs` `grant-too-broad` `grant-ownerless` `grant-channel` `grant-own-place` `grant-credential`)が走り、エラーは行の横に出て、あるあいだは保存できない。パネルの下には、実効権限(出どころつき: `fs.home` `profile:<名前>` `manifest` など。読み取り専用)と、保存で増える / 減る権限の差分が出る。認証情報の置き場(`~/.ssh` `~/.aws` `~/.gnupg` `~/.netrc` `~/.config/gh` `~/Library/Keychains`)を読めるようになる変更には赤い警告が出る。agy の bot では「サンドボックスとプロファイルは claude 用」と出る。Enter か「保存」で `bot.yaml` を書き直す(コメントは残らない。`repo`・`fs`・`grants` など他の項目はそのまま)。保存前に `bot doctor` と同じ検査を通し、エラーがあれば書かずに理由を出す。保存後は `.run/effective-grants.yaml` を作り直し、起動中のセッションがある bot の権限が変わったときは再起動を促す通知を出す(`links` だけの変更では出ない)。`bot.yaml` が外から変わったとき、未保存が無ければ読み直し、あれば警告で「読み直す / 自分の変更を残す」を選ぶ。壊れた `bot.yaml` はエラーと「`bot.yaml` をエディタで開く」リンクだけを出す。未保存のまま閉じる・別の bot に切り替えると確認する。パネルの「`bot.yaml` をエディタで開く」は Claude Code ペインの右に開く。
- **bot の行をクリック**: 開いているセッションがあれば直近のもののタブへ移動、無ければ `bot run <name>` 相当を、その bot 専用のグループの新規タブで実行します。**Shift+クリック**で必ず新規セッション。
- **行の `▸`**: セッション一覧を展開 (「＋ 新規セッション」と、過去のセッション)。同じセッション名の行は 1 行にまとまり (`/clear` 後も増えない。古いファイル数は `(+N)`)、開いているものが先頭、過去分は「過去」として新しい 3 件だけ (「もっと見る」で全部)。行頭: `▶` = 作業中、`!` = 承認待ち、`✓` = 完了して入力待ち、`●` = 開いている・待機中 (クリックでそのタブへ)、`○` = 閉じている (クリックで `claude --resume`)。今フォーカスしているセッションは背景で強調されます。
- **並べ替え**: 単体 bot の行をドラッグ&ドロップで並べ替えられます (少し動かすとドラッグ開始。クリックだけでは変わりません)。ドロップ先には線が出ます。順序は `~/.config/minimal-terminal/state/bot_order.json` に保存され、再起動しても保たれます。新しい bot は末尾、削除した bot は無視されます。チーム所属の bot は対象外です。
- **チーム**: チームがあれば、単体 bot の下にチーム名の見出し (`▾/▸`) と所属 bot が並びます。見出しから削除もできます (確認あり)。
- 行頭は bot ごとのアイコン (bot のホームに `icon.svg` / `.png` / `.jpg` / `.webp` があればそれ、無ければ名前から決まる組み込み) です。
- bot 専用のグループは GROUPS 一覧に出ず、グループ切替の巡回にも入りません。セッション復元の対象外です。

### 作業状況の表示

`ui.show_bot_activity` (既定 true) で、bot の行 (と展開した各セッション行) に状況を出します。

| 状態 | 表示 |
|---|---|
| 作業中 | 緑の点が脈動 (OS の「視差効果を減らす」が有効なら静止) |
| 権限確認待ち | 琥珀色の静止点 + bot 名が `theme.attention` 色 ([theme.md](theme.md#承認待ちの色)) |
| 完了して入力待ち | 青い静止点 + bot 名とセッション行の `✓` が `theme.attention_done` 色 (`ui.notify_on_done`、既定 true) |
| 待機中 | 表示なし |

完了の表示は、そのペインを見る (そのグループ・タブを開く)、またはそのペインに入力すると消えます。今見ているグループには出ません。権限確認待ちと同時なら権限確認待ちが優先です。

複数セッションがある bot は、承認待ち > 作業中 > 完了 の順で一番目立つものを行に出します。`bot run` が claude に渡す hook で判定するため、この機能が入る前から開いていたセッションは開き直すまで表示されません。

通常のグループ (bot ではないペイン) でも、Claude Code が権限確認を待っているとグループ名が `theme.attention` 色になります。処理が終わって入力待ちになったときは `theme.attention_done` 色になります (画面の「esc to interrupt」表示が消えたことで判定します。起動時にすでに待機中だったペインや、一度も処理を見ていないペインは対象外です)。`ui.notify_on_done: false` で完了の通知だけ止められます。

## サンプル bot

初回起動時に `mt-pdm` (プロダクトマネージャー役) と `mt-dev` (開発者役) が 1 回だけ配置されます。互いに `links` が設定済みで、すぐ `bot send` で送り合えます。削除しても復活しません (配置済みマーカー `~/.minimal-terminal/bots/.samples-seeded`。消すと再配置)。この 2 体には標準プロファイルの `git-write`・`git-push`・`gh-write` が付き、commit・push・PR 作成ができます (`gh pr merge` や強制 push は拒否のまま)。同名の既存 bot は上書きされません。

あわせて、Issue 起票から PR 作成までを回すチーム `issue-team` も 1 回だけ配置されます (合計 4 体)。`issue-team-lead` (Issuer) が workdir の repo の Issue を起票して番号つきで `issue-team-w1` (企画・開発) に渡し、`issue-team-w1` が実装して PR を作り PR 番号を返します。Issuer は `gh-write` はあっても `git-push` が無く、実装はしません。どちらも `gh pr merge` はできません (マージは持ち主)。同名のチーム・bot があれば作りません。

## 権限・認証情報・サンドボックス

bot の Bash は OS サンドボックスの中で動きます。書き込めるのは、自分の workdir と記憶、送信箱、持ち主が `grants` やプロファイルで与えた場所だけです。`bot.yaml` と他の bot のホーム・受信箱は書き換えられません。

- **認証情報**: `~/.ssh` `~/.aws` `~/.gnupg` `~/.netrc` は既定でどの bot も読めません。bot の既定のプロファイルは `base` `git-read` `gh-read` だけで、書き込み系(`git-write` / `gh-write` / `git-push`)は付きません。`git-write` / `git-push` / `gh-write` は `~/.config/gh` と**キーチェーン(`~/Library/Keychains`)の読み取り**を許可するため、付けた bot はキーチェーン内の `gh` のトークンを取れます。キーチェーンは分けられないので、この 3 つはどれも実質同じ強さです。commit や PR 作成をさせたい bot にだけ、`bot create --profile` か作成・編集パネルで付けてください。
- **push**: `git push` が通るのは、`git-push` プロファイルを付けた bot だけです(`git-write` には含まれません)。`bot create` は標準プロファイル 6 つをすべて `system/profiles/` に書き出しますが、付けない限り何も許可されません。force push とブランチ削除の拒否は前方一致の best effort で境界ではないので、`main` の保護は GitHub のブランチ保護で行ってください。以前から使っている環境は、`bot profiles init` を実行し(未編集の `git-read.yaml` が更新されます)、動いている bot を再起動してください。
- **止めるコマンド**: どのプロファイルでも `git push --force` `git reset --hard` `gh pr merge` などの破壊的な操作は拒否されます(ただしコマンドのルールだけでは完全な境界にならないため、重要なものはファイルの権限で守っています)。
- **権限が足りないとき**: bot は自分で権限を足さず、`owner`(あなた)に依頼します。依頼を受けたら、`bot.yaml` の `grants` / `profiles` / `links` を足し、`bot doctor --write` で反映します。実行中のセッションのサンドボックスと権限は、再起動するまで古いままです(`links` はすぐ効きます)。
- 持ち主の許可なしに、bot は `bot create` / `rename` / `delete` を実行できません。

仕様の全体は [bot-units.md](../bot-units.md) を参照してください。

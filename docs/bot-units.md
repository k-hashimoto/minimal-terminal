# Bot の構成(ユニット・ファイルシステム・権限) 仕様

設計書は issue #136。Bot を「ユニット」(Bot の持ち物)・「ファイルシステム」(置き場と配送)・「権限」(誰が何をしてよいか)の3つに分けた構成。`minimal-terminal bot create` などのコマンド、`bot doctor`、`bot settings`、配送(`src/bot/delivery.rs`)がこの仕様に従う。起動・セッション名・作業状況・agy・チームなど、ここに書かないことは [bot-spec.md](bot-spec.md)。

## ルートと置き場

ルートは `~/.minimal-terminal`(`$MINIMAL_TERMINAL_ROOT` で変更。`--root DIR` でコマンドごとに指定)。

```
<root>/
  bots/<name>/            ホーム: bot.yaml, ROLE.md, MEMORY.md, AGENTS.md, memory/, .run/
  outbox/<name>/          送信箱(bot が書く。配送の結果は .results/<id>.json)
  mailbox/<name>/         受信箱(アプリだけが書く。pending/ と delivered/)
  mailbox/owner/          持ち主宛て
  outbox/pane-<n>/        ペインからの送信箱(持ち主の代理。ペインは bot ではない)
  system/bot.yaml         システムユニット(共有の置き場だけを持つ)
  system/profiles/<名前>.yaml
  .run/effective-grants.yaml   実効権限(読み取り専用の生成物)
```

置き場は名前で決まる固定の配置(`bots/<name>`、`outbox/<name>`、`mailbox/<name>`)。送り主はディレクトリ名で識別するので、メッセージに書かれた `from` は信用しない。

## マニフェスト `bots/<name>/bot.yaml`

```yaml
version: 1
name: reviewer
agent: { kind: claude, model: opus }   # kind: claude | agy
fs:
  home: bots/reviewer
  outbox: outbox/reviewer
  mailbox: mailbox/reviewer
  workdir: ~/.minimal-terminal/workdirs/ab12cd34
  shared: [tasks]                      # システムユニットの共有の置き場の名前
profiles: [base, git-read, gh-read]    # 新しい bot の既定(書き込み系は付かない)
grants:                                # 個別の権限(path + verbs)
  - { path: ~/work/shared, verbs: [read, write] }
links: [mt-dev, owner]                 # 送ってよい相手
repo: https://github.com/owner/repo.git   # 任意。作成時に workdir へ clone した repo(#161)
```

- `grants` の `verbs` は `read` / `write` / `create`。**どの bot の送信箱・受信箱・ホームに対する権限も書けない**(`grant-channel`、`grant-own-place`)。所有者のいない場所も書けない(`grant-ownerless`)。
- `repo` は作成時の clone が成功したときだけアプリ/`bot create --repo` が書く記録で、`bot doctor` は中身を検査しない(任意の文字列)。`bot copy` は引き継がない。
- `links` は双方向のときだけ成立する(自分が相手を、相手が自分を持つ)。片側だけだと `link-one-sided`。`owner` は持ち主宛てで、`bot create` の既定には入らない(`--link owner` か manifest に足す)。
- 検査は `bot doctor [--write]`。`--write` で、エラーが無いときに `.run/effective-grants.yaml`(各権限の出どころつき)を作り直し、前回からの変更を bot ごとに表示する。サンドボックスや権限ルールが変わった bot は、実行中のセッションを再起動するまで古いまま。`links` は次の配送から効く。

## bot の操作(持ち主だけ)

`bot create` / `rename` / `delete` はユニット(ホーム・送信箱・受信箱・manifest)を1つの操作で作る・直す・消す。途中で失敗すると元に戻り、`bot doctor` のエラーが増える変更も戻す。bot のセッションからは実行できず(`MINIMAL_TERMINAL_BOT_SESSION` を見て拒否し、権限ルールでも deny)、削除はゴミ箱へ移す。

## 配送

`bot send --from <自分> <宛先> '<本文>'` は、`outbox/<自分>/<id>.md`(ヘッダ `to:`、任意で `reply-to:`)を一時ファイル+rename で書くだけ。アプリが次を検査して配送する。

- 送り主のディレクトリがユニットである / 宛先が存在する / 自分の `links` に宛先がある(双方向) / 256 KiB 以下 / ヘッダが正しい。
- 通れば `mailbox/<宛先>/pending/<送り主>__<id>.md` に、アプリが組み立てたヘッダ(`from`、`from-kind`、`delivered-at`)で書く。結果は `outbox/<自分>/.results/<id>.json`。拒否されたら理由が入り、`bot send` はそれを表示して終了コード 1 になる。
- 監視は ファイル監視 + 起動時 + 5 秒ごとの走査。大量に届いたときも、最大 5 秒ほどで配送される。同じファイルを2回配送しない。
- 宛先の bot にセッションが開いていれば、アプリが `pending/` → `delivered/` に移し、`bot X からメッセージが届きました: @<ファイル> を読んで対応してください` の1行(行末を `@<ファイル>` にしない。claude は行末の `@パス` でファイル補完を開き、送信の Enter が補完の確定に使われて未送信になる。#158)をそのセッションに入力する。開いていなければ `pending/` に残り、次のセッション開始時に `bot unread` が表示する。
- `from-kind`: `owner`(持ち主またはペインの指示)/ `bot`(同僚の依頼)。受け取った bot は区別して扱う。

bot は自分の送信箱以外には書けない(サンドボックスの `allowWrite`)。受信箱へ書けるのはアプリだけ。`bot send` を他のコマンドとつないで実行する呼び出しは `bot guard-send`(PreToolUse フック)が止める。

## 持ち主・ペイン

通常のターミナルペインは「作業中の持ち主」。

- ペインから bot へ: `bot send <bot> '<本文>'`(`--from` なし)。送信箱は `outbox/pane-<n>/`(`$MINIMAL_TERMINAL_PANE`)。どの bot にも送れ、`from-kind` は `owner`。別のペインを名乗ることは CLI が拒否する。
- bot からペインへ: `bot send --from <bot> pane-<n> '<本文>'`。`to: owner` + `reply-to: pane-<n>` に写され、**そのペインが先にその bot へ送った記録**(`mailbox/<bot>/{pending,delivered}/pane-<n>__*`)があるときだけ配送する。無ければ拒否。返信は `owner` の link が無くても通る。
- 返信が届いたとき、そのペインが開いていれば「bot X からの返信が届きました: @<ファイル> を読んでください」を入力する。閉じていれば `mailbox/owner/pending/` に残り、トーストで知らせる。`bot inbox [--all]` で受け取る。ペイン番号はアプリの再起動でリセットされるため、起動前の記録への返信はペインに入力せず `bot inbox --all` に回す。
- bot から持ち主への依頼(`to: owner`、`reply-to` なし)は、`links` に `owner` があるときだけ。権限が足りないとき、bot は自分で権限を足さず、持ち主に依頼する。

## プロファイル(`system/profiles/<名前>.yaml`)

名前つきの権限セット。`grants` は `exec`(コマンド+引数パターン。Claude Code の `Bash(...)` ルールに展開)か `path`+`verbs`、`deny` は実行を止めるコマンド。合成は和集合、`deny` は1か所にあれば全体に効く。プロファイルが別のプロファイルを参照する継承は無い。

標準は `base`(読み取り系コマンド)/ `git-read` / `git-write` / `git-push` / `gh-read` / `gh-write` の 6 つ。すべての `deny` に破壊的操作(`git push --force`、`reset --hard`、`clean`、`branch -D`、`gh pr merge`、`repo delete` など)が入る。`bot create` は不足している標準プロファイルを **すべて** `system/profiles/` に書き出す(bot に付けなくても。ファイルがあるだけでは何も許可されない。既存のファイルは上書きしない。アプリ起動時には書かない)。`bot create` とアプリの作成パネルの既定の割り当ては `base` `git-read` `gh-read` だけ(書き込み系の `git-write` `gh-write` と `git-push` は付けない。必要な bot にだけ `--profile` かパネルで付ける)。`bot profiles` で一覧、`bot profiles init` で不足分の作成。

`git-push` は `git push*` と `~/Library/Keychains` の `read` を許可する。push できるかは `git-push` を付けたかどうかだけで決まる(`git-read` は push を拒否しない。deny は allow に勝つので、全 push を拒否する deny が 1 つでもあると `git-push` は効かない)。`git-write` には含めない(commit できる bot が自動で push しないように)。main への push の拒否は入れない。保護は GitHub のブランチ保護で行うこと。

**force push・ブランチ削除の拒否は前方一致の best effort で、境界ではない。** 規則は `Bash(git push --force:*)` のような前方一致になるため、`git push origin --force` や `git push origin +main` のようにフラグが後ろに来る形には、追加のパターン(`push * --force*` `push * -f*` `push * +*` `push --delete*` `push * --delete*`)も入れている。これらは途中に `*` を含むので `:*` ではなく `Bash(git push * -f*)` の形で出力する(`:*` のままだと Claude Code が `*` を文字どおりに読み、起動時に警告が出る)。`git push origin :branch` のような空の refspec による削除と、`git -C . push` のような別の書き方も止まらない(末尾が `:*` のルールは旧形式の前置一致として読まれ、ワイルドカードで書けない)。

**既存の環境の移行**: すでにある `git-read.yaml` は上書きされない。#162 より前の標準のままなら `push*` の deny が残り、`git-push` を付けても push は通らない(`bot doctor` が `allow-denied` の警告を出す)。`bot profiles init` は、`git-read.yaml` が旧標準と完全に同じ(未編集)ときだけ新しい標準に更新する。編集してある場合は触らず、警告を出すので、`deny` から `git push*` の 1 行を手で消す。変更を反映するには、動いている bot を再起動する。

コマンドのルールは境界ではない(`git -C . push` は `git push*` に当たらない)。止めたいものはサンドボックス(次節)で止める。

## サンドボックスと認証情報

`bot settings --bot NAME` は、manifest と実効権限から claude の `--settings` JSON を作る。

- `allowWrite`: `write` 系の権限の置き場、自分の送信箱、ホームの記憶、workdir など。`denyWrite`: 自分の `bot.yaml`、`.run/`、ルートの `.run/`。`allowUnixSockets` は無い(アプリの IPC ソケットは閉じたまま)。
- **認証情報の置き場**は既定で `denyRead`: `~/.ssh` `~/.aws` `~/.gnupg` `~/.netrc` `~/.config/gh` `~/Library/Keychains`。持ち主がその置き場の `read` を権限として与えた bot(`git-write` と `git-push` は `~/Library/Keychains`、`gh-write` は `~/.config/gh` と `~/Library/Keychains`)だけが読める。認証情報の置き場に付けられるのは `read` だけ。
- 実機の確認: 既定のプロファイル(`base` `git-read` `gh-read`)には認証情報の `read` が含まれないため、既定の bot は `~/Library/Keychains` と `~/.config/gh` を読めず、`gh auth token`、`git credential-osxkeychain get`、`security find-generic-password` のいずれでもトークンを取れない(`git-write` / `gh-write` を付けた bot だけが読める)。`~/Library/Keychains` は分割できないため、`git-write` / `git-push` の bot も `security` でキーチェーン内の gh のトークンを取れる(`git-write` / `git-push` / `gh-write` は実質同じ強さ)。
- 副作用: 書き込み系のプロファイルを持たない bot は、https の `git push` も `gh` の認証もできない。
- 権限ルール: プロファイルの `exec` を許可、`deny` を拒否。持ち主だけの `bot create|rename|delete`、manifest・システム・`.run/` の編集も拒否する。ファイルの拒否は `Edit(...)` 規則だけが有効(Claude Code は `Write(...)` を受け付けない)。
- フック: SessionStart で ROLE/MEMORY/AGENTS の注入と `bot unread`、作業状況、`bot guard-send`。
- 未確認: `ssh-agent` のソケットと Linux の keyring。

## 共有の置き場(システムユニット)

`system/bot.yaml` の `fs.shared: [locks, tasks, conversations]` が、ルート直下の `locks/` `tasks/` `conversations/` を共有の置き場にする。`bot create` が初回に作り(`bot system init` でも作れる。既存の manifest は上書きしない)、`bot doctor` の `system-missing` の警告はそれで消える。bot は `grants` に置き場のパスを書いたときだけ使える。`--as BOT` を付けない呼び出しは持ち主として扱い、bot のセッションでは `--as` が必須。bot が付ける権限は次のとおり(足りなければ持ち主に依頼する)。

- **ロック**(`lock` 権限、`bot lock acquire|renew|release|status RESOURCE`): `locks/<resource>.<世代>.lock`。**最も新しい世代のファイルが現在のロック**で、中身は所有 bot・トークン・期限。取るのは「次の世代のファイルの排他作成(`link`)」で、解放済みか期限切れのときだけ試す。したがって空いている・期限切れのロックを何者が同時に取ろうとしても、1つだけが成功する(掃除用のプロセスは無い)。解放はファイルを残して期限を 0 にする(世代は増えるだけ)。更新・解放は取得時のトークンを持つ者だけ。読めない・壊れたファイルは「保持中」とみなす。リソース名は英数字・`-`・`_`。
- **タスク**(`create` / `write` / `read`、`bot task add|list|move`): `tasks/<todo|doing|done>/<id>.md`。状態の変更は別ディレクトリへの `rename` 1回で、同じタスクを同時に取ろうとしても成功するのは1つ。`doing` にすると `--as` の bot が frontmatter の `assignee` になる。他の bot が担当しているタスクは、担当者か持ち主だけが動かせる。
- **会話**(`append` / `read`、`bot conversation append|show`): `conversations/<name>.md` に1回の `O_APPEND` 書き込みで追記する。サンドボックスは書き込みの種類を区別できないため、`append` だけを与えた bot も、既存の内容を書き換えるコマンドを実行しようとすれば実行できてしまう(`write` を与えないことでの追記専用は、協調する bot の約束事)。肥大化したときの分割・要約のルールは未決(設計書の未決事項)。

## 持ち主向けのコマンド一覧

`bot create` / `rename` / `delete` / `doctor` / `profiles` / `system` / `settings` / `send` / `inbox` / `unread` / `guard-send` と、bot が使う `lock` / `task` / `conversation`。使い方は `minimal-terminal bot` の出力。

## 起動(`bot run`)と環境変数

`bot run <name>`(サイドバーのクリックも同じ)は、manifest を読み、`fs.workdir` を確かめ、セッション名 `mt-bot-<name>-NN` を払い出して、`claude --name … --append-system-prompt-file .run/<session>.intro.md --settings .run/<session>.settings.json [--model M]` を workdir の新しいペインで実行する。`--settings` は起動のたびに manifest から作り直す(`bot settings` と同じ。manifest にエラーがあれば起動せず `bot doctor` を促す)。`--continue` / `--resume ID` で再開。セッションの環境変数: `MINIMAL_TERMINAL_BOT=<名前>`(`bot send` の `--from`、`bot unread` の `--bot` の省略時の値)と `MINIMAL_TERMINAL_BOT_SESSION=<セッション名>`。名前の省略は入力の手間を省くだけで、送り手の証明ではない(できることは権限とサンドボックスが決める)。
manifest・プロファイルを編集すると、アプリが `.run/effective-grants.yaml` を作り直し、開いているセッションのサンドボックス・権限ルール・agent が変わった bot に「権限が変わりました。再起動で反映されます」を通知する。`links` の変更と新しい bot の追加は、再起動なしで効く。

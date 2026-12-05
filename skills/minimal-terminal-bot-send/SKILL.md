---
name: minimal-terminal-bot-send
description: >-
  Use when the user asks to send a message to, or ask/request something of, a minimal-terminal bot
  (e.g. "mt-dev にこれをやらせて", "mt-pdm に送って", "ask the research bot to ..."). The bot's reply is typed
  back into this pane. / minimal-terminal の bot にメッセージを送る・依頼する時だけ使う。
  Do not use for anything else.
---

# minimal-terminal の bot にメッセージを送る

通常のペインで動いている Claude Code から、minimal-terminal の bot(`bot list` に出るもの)へメッセージを送る。送り元は、このコマンドを実行したペイン自身(`pane-<id>`)。`--from` は付けない。bot が返信すると、**この同じペインに `@<ファイル>` を読ませる行として入力される**(届いたら読んでユーザーに伝える)。

## 0. コマンドを見つける

`minimal-terminal bot list` が通るか確認する。PATH に無ければ、見つかったパスを以降 `minimal-terminal` の代わりに使う:

1. `/Applications/minimal-terminal.app/Contents/MacOS/MinimalTerminal`(`MinimalTerminal` という名前で入っている。`minimal-terminal` の場合もある)
2. 起動中のプロセス: `ps -axo command | grep '[m]inimal-terminal\|[M]inimalTerminal'` で出るパス

アプリの GUI ペインの外では `$MINIMAL_TERMINAL_PANE` が無く、送り元が決まらない。その場合は送れない、とユーザーに伝える。

## 1. 送る

```
minimal-terminal bot send <宛先bot> '<自己完結の依頼内容>'
```

- 宛先は `bot list` に出る bot 名そのもの(別名は使えない)。曖昧なら推測せず `bot list` を見せてユーザーに選んでもらう。宛先の登録や `links` は要らない(ペインは持ち主の代理なので、どの bot にも送れる)。
- コマンドは単独で実行する(他のコマンドと `&&` や `;` でつながない)。
- 本文は宛先が単独で理解できるように書く(この会話の文脈は宛先に見えない)。長い本文は `-` を渡して標準入力から読ませてもよい。
- 秘密情報(トークン・パスワード等)は本文に入れない。
- 成功すると配送の結果(`delivered to ...`)が出る。拒否されたら理由が出て終了コード 1 になる。理由は `outbox/pane-<番号>/.results/<id>.json` にも残る。理由をそのままユーザーに伝える(宛先が存在しない、など)。アプリが動いていないときは結果を待たずに「queued」と出て、アプリが次に走査したときに配送される。配送には最大 5 秒ほどかかることがある。
- 宛先 bot にセッションが開いていれば、届いたことがその bot に知らされる。開いていなければ、次にその bot のセッションを開いたときに読まれる。
- 何を誰に送ったかをユーザーに一言で報告する。返信は待たずに続けてよい。返信が届いたときは、ペインに入る `bot <名前> からの返信が届きました: @<ファイル> を読んでください` の行に従ってそのファイルを読み、ユーザーに伝える。
- ペインを閉じた後の返信は保留される(エラーにはならない)。`minimal-terminal bot inbox --all` で受け取れる。

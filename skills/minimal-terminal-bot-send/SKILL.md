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

`minimal-terminal bot list` が通るか確認する(アプリの GUI ペインの中でだけ動く。`$MINIMAL_TERMINAL_IPC` が無ければアプリ外なので送れない、とユーザーに伝える)。PATH に無ければ、見つかったパスを以降 `minimal-terminal` の代わりに使う:

1. `/Applications/minimal-terminal.app/Contents/MacOS/MinimalTerminal`(`MinimalTerminal` という名前で入っている。`minimal-terminal` の場合もある)
2. 起動中のプロセス: `ps -axo command | grep '[m]inimal-terminal\|[M]inimalTerminal'` で出るパス

## 1. 送る

```
minimal-terminal bot send <宛先bot> '<自己完結の依頼内容>'
```

- 宛先は `bot list` に出る bot 名そのもの(別名は使えない)。曖昧なら推測せず `bot list` を見せてユーザーに選んでもらう。登録(peers)は要らない。
- 宛先 bot は事前に minimal-terminal のサイドバー(BOTS)から起動し、セッションを開いておく必要がある。開いていなければ宛先の次回起動時に読まれる(`not delivered ... queued` と出る)。
- 本文は宛先が単独で理解できるように書く(この会話の文脈は宛先に見えない)。長い本文は `-` を渡して標準入力から読ませてもよい。
- 秘密情報(トークン・パスワード等)は本文に入れない。
- `sent to <bot> session ...` と出れば成功。何を誰に送ったかをユーザーに一言で報告する。返信は待たずに続けてよい。返信が届いたときは、ペインに入る `bot <名前> から返信が届きました: @... ` の行に従って読む。
- ペインを閉じた後の返信は届かず保留される(エラーにはならない)。

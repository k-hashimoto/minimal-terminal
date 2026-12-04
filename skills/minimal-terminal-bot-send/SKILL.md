---
name: minimal-terminal-bot-send
description: >-
  Use when the user asks to send a message to, or ask/request something of, a minimal-terminal bot
  (e.g. "mt-dev にこれをやらせて", "mt-pdm に送って", "ask the research bot to ..."). Send only: replies do not
  come back to this session. / minimal-terminal の bot にメッセージを送る・依頼する時だけ使う。
  Do not use for anything else.
---

# minimal-terminal の bot にメッセージを送る(送信専用)

通常のペインで動いている Claude Code から、minimal-terminal の bot(`bot list` に出るもの)へメッセージを送る。**送るだけ。返信はこのセッションには戻らない**(返信は送り元に使う疑似 bot `pane` のセッション側に届く)。返事が要る依頼なら、そうなると先にユーザーへ伝える。

## 0. コマンドを見つける

`minimal-terminal bot list` が通るか確認する(アプリの GUI ペインの中でだけ動く。`$MINIMAL_TERMINAL_IPC` が無ければアプリ外なので送れない、とユーザーに伝える)。PATH に無ければ、見つかったパスを以降 `minimal-terminal` の代わりに使う:

1. `/Applications/minimal-terminal.app/Contents/MacOS/MinimalTerminal`(`MinimalTerminal` という名前で入っている。`minimal-terminal` の場合もある)
2. 起動中のプロセス: `ps -axo command | grep '[m]inimal-terminal\|[M]inimalTerminal'` で出るパス

## 1. 送り元 `pane` を用意する(初回だけ)

送り元は疑似 bot `pane` を使う。`minimal-terminal bot list` に `pane` が無ければ、ユーザーに「送信専用の送り元 bot `pane` を作ってよいか」を確認してから `minimal-terminal bot create pane` を実行する(対話で聞かれる項目は既定のままでよい。ROLE.md が開くが編集は不要)。

## 2. 宛先を登録する(宛先ごとに初回だけ)

宛先は `pane` の peers.yaml に載っている必要がある。`minimal-terminal bot peers pane` で確認し、無ければ:

```
minimal-terminal bot peers add pane <宛先bot> --alias <呼び名>
```

宛先名が曖昧なら、推測せず `minimal-terminal bot list` を見せてユーザーに選んでもらう。

## 3. 送る

```
minimal-terminal bot send --from pane <宛先bot> '<自己完結の依頼内容>'
```

- 宛先 bot は事前に minimal-terminal のサイドバー(BOTS)から起動し、セッションを開いておく必要がある。開いていなければ送れない。そのときはユーザーに開いてもらう。
- 本文は宛先が単独で理解できるように書く(この会話の文脈は宛先に見えない)。長い本文は `-` を渡して標準入力から読ませてもよい。
- 秘密情報(トークン・パスワード等)は本文に入れない。
- `sent to <bot> session ...` と出れば成功。送ったら、何を誰に送ったかをユーザーに一言で報告し、返信を待たない。

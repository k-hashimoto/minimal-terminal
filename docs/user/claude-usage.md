# Claude Code の使用量表示 (下バー)

下バーの右側 (使用率と現在時刻だけを常時表示します) に、Claude Code のプラン使用率を `5h 23%  ·  週 41%` の形で出します。

| ラベル | 意味 |
|---|---|
| `5h` | 5 時間枠の使用率 (日次の公式な値は Claude Code にありません。5 時間枠と週枠は別々に表示します) |
| `週` | 週枠の使用率 |

- 90% 以上になると `theme.attention` の色、それ以外は `theme.usage` の色になります。
- 表示するかは `ui.show_claude_usage` (既定 `true`、即時反映) で切り替えます。
- データが無い間は何も出しません。窓がリセット時刻を過ぎたら、その窓は消えます。Pro / Max 以外のプランなど `rate_limits` を返さない場合も出ません。

## データの取り方

使用率は Claude Code が statusLine のコマンドに渡す JSON の `rate_limits` だけが公式の取得元です。minimal-terminal は `minimal-terminal usage tee` をそのコマンドとして使い、受け取った 5h / 週の値だけを `~/.config/minimal-terminal/state/claude-usage.json` に書きます (トークン・プロンプト・パスなどは保存しません)。アプリはそのファイルを読むだけです。

- **bot セッション**: `bot run` が起動する claude には自動で statusLine が付きます。**この bot セッションでは、あなた自身の statusLine 設定は使われません** (代わりに `5h 23%  ·  週 41%` が claude の画面にも出ます)。
- **普通のグループの claude**: `~/.claude/settings.json` は書き換えません。表示したい場合だけ、自分の statusLine コマンドから `usage tee` を呼んでください。標準入力をそのまま渡します。

  ```sh
  #!/bin/sh
  payload=$(cat)
  printf '%s' "$payload" | minimal-terminal usage tee >/dev/null   # 記録だけ (出力は捨てる)
  # ... 既存の statusLine の処理 (必要なら "$payload" を使う)
  ```

  `usage tee` は常に終了コード 0 で、`rate_limits` が無い入力では何も書きません。

複数のセッションが同じファイルに書きます。後から来た値が優先され、片方にしかない窓 (まだ有効なもの) は残ります。

## 設定

| 項目 | 内容 |
|---|---|
| `ui.show_claude_usage` | 表示の on / off |
| `theme.usage` | 通常の色 (未指定なら背景から導出) |
| `theme.attention` | 90% 以上のときの色 |

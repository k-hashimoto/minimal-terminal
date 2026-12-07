# GitHub Issue 管理 仕様

アプリ内から GitHub Issue を扱う。親 #204。この文書は [1/3] #205(`gh` 連携層とリポジトリ選択)と [2/3] #206(サイドバーの導線と一覧画面)の範囲。詳細・編集画面 [3/3] #207 は追記する。

実装: `src/gh_issues.rs`(`gh` の実行と JSON の型付き parse)、`src/gh_repos.rs`(リポジトリ候補と選択)、`src/issues_screen.rs`(一覧画面の状態、GUI 非依存)、`src/workspace.rs`(導線・描画・キー)。

## 1. `gh` 連携層(#205)
- GitHub へは `gh` CLI を子プロセスで実行する(`repo_clone` の `git clone` と同じ方式)。認証は環境の `gh auth` に任せ、トークンは保存しない。
- 実行は worker スレッド(`GhClient::submit()` / `poll()`、`gitstatus` と同形)。UI を待たせない。1 回の実行は 30 秒でタイムアウトする。
- 一覧 `gh issue list -R <owner/name> --state open|closed|all --json number,title,state,labels,assignees,updatedAt --limit N`、詳細 `gh issue view`、更新 `gh issue edit`(本文は `--body-file -` で stdin)・`close`・`reopen`。
- 失敗は `GhError` で区別する: `NotInstalled` / `NotAuthenticated` / `PermissionDenied` / `Network` / `Timeout` / `Parse` / `Invalid` / `Failed`。メッセージは `gh` の出力のまま保持する。
- JSON は parse の境界で検証する(未知の state は `Parse` エラー)。

## 2. 対象リポジトリ
- 候補は ① 設定 `github.repos`(`owner/name` の配列、最大 50、不正な要素は警告して無視) ② 開いているターミナルペインの cwd と bot の workdir の `origin`(GitHub のもののみ)。① の後に ② を並べ、大文字小文字を無視して重複を除く。
- `origin` の取得は worker スレッド(`OriginScan`)。画面を開いたときと、開いている間は約 10 秒ごとに行う。
- 選択中のリポジトリは 1 つ。セッションファイルの `github_repo` に保存し、再起動後に復元する。候補に無い(消えた・範囲外・不正な)値は先頭の候補に丸める。復元した値の候補が後から(`origin` 取得の完了後に)現れたときは、利用者が選び直すまでその値を優先する。

## 3. 導線
- サイドバーの最上部(Groups / Files の切替や BOTS より上)に「Issues」行を置く。クリックで一覧画面を開き、もう一度クリックで閉じる。`ui.tab_layout` が `sidebar` でも `titlebar` でも出る(サイドバーを開いているとき)。
- 画面はタブ領域(タブバーとペイン)を置き換えて表示する。ペインとその中のプロセスは動き続ける。グループ・タブの選択や新規作成、`Esc` で閉じてペインに戻る。

## 4. 一覧画面
- 上部: リポジトリ切替、状態フィルタ(`open` / `closed` / `all`)、絞り込み入力、件数、再読み込み(`↻`、`⌘R`)。
- リポジトリ切替は選択中の名前を常に表示する。候補が 2 つ以上のときだけプルダウン(`▾`)になり、選ぶと一覧を取り直す。候補が無いときは「リポジトリ未設定」。
- 行: 番号・題・ラベル(先頭 3 つ、色付きの点)・担当(`@login`)・状態(`● open` / `✓ closed`)・更新日時(UTC、`YYYY-MM-DD HH:MM`)。
- 絞り込み: 画面を開いて文字を打つと入力される。題・ラベル名の部分一致(大文字小文字無視)、`#12` / `12` は番号の部分一致。`Backspace` で 1 文字、`⌘Backspace` で全消去、`Esc` で絞り込みを消す(空なら画面を閉じる)。
- 状態フィルタと取得件数: `gh issue list --limit 100`。状態フィルタを切り替えると取り直す。
- 表示の区別:
  - 候補なし: 「対象のリポジトリがありません」+ `github.repos` を書く / リポジトリでターミナルを開く案内。
  - 読み込み中、0 件(「Issue がありません」)、絞り込みで 0 件(「一致する Issue がありません」)。
  - 失敗は種類ごとに見出しと対処を変え、`gh` の出力を下に添える: `gh` 未導入 / 未ログイン(`gh auth login`)/ 権限なし(存在しないリポジトリを含む)/ ネットワーク / タイムアウト。
- 古い要求の結果(取得中にリポジトリや状態を切り替えた)は捨てる。
- キーボード: `↑` `↓` で行を移動、`Enter` で開く。クリックでも開く。開くと選択番号を保持し、下部に「選択中: #N」を出す。詳細画面([3/3])は未実装で、そこへの遷移は #207 で足す。
- 色・寸法は既存のテーマ(`sidebar_text`)と `ui_tokens` に従う。

## 5. 範囲外
詳細・編集([3/3] #207)、Issue の新規作成。

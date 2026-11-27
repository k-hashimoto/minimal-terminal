# キーバインド

macOS 前提です (`Cmd` = ⌘、`Ctrl` = ⌃、`Opt` = ⌥)。現在キーバインドは固定で、設定ファイルでは変更できません。

## アプリ

| キー | 動作 |
|---|---|
| `Cmd+Q` | 終了 |
| `Cmd+,` | 設定ファイル (config.yaml) を TextEdit で開く |
| `Cmd+Shift+R` | 設定をリロード |

## タブ

| キー | 動作 |
|---|---|
| `Cmd+T` | 新しいタブ |
| `Cmd+W` | アクティブなペインを閉じる (タブの最後のペインならタブを閉じ、グループの最後のタブならグループを閉じる。最後のグループが無くなると終了) |
| `Cmd+Shift+]` / `Ctrl+Tab` | 次のタブ |
| `Cmd+Shift+[` / `Ctrl+Shift+Tab` | 前のタブ |
| `Cmd+1` … `Cmd+9` | N 番目のタブへ移動 |

## ペイン

| キー | 動作 |
|---|---|
| `Cmd+D` | 左右に分割 |
| `Cmd+Shift+D` | 上下に分割 |
| `Cmd+]` | 次のペインへフォーカス移動 |

## エディタを開く

| キー | 動作 |
|---|---|
| `Cmd+Shift+E` | 新しいタブでエディタを開く (パス入力欄が出る) |
| `Cmd+Opt+E` | 左右に分割してエディタを開く |
| `Cmd+Opt+Shift+E` | 上下に分割してエディタを開く |

## グループ (サイドバー)

| キー | 動作 |
|---|---|
| `Cmd+Ctrl+S` | サイドバーの開閉 (ウィンドウ左上のボタンでも可) |
| `Cmd+Shift+N` | 新しいグループ |
| `Cmd+Opt+↓` | 次のグループ |
| `Cmd+Opt+↑` | 前のグループ |

サイドバーでグループ名をダブルクリックすると名前を変更できます (Enter で確定、Esc でキャンセル)。サイドバーの右端をドラッグすると幅を変更できます。

## ターミナル内

| キー | 動作 |
|---|---|
| `Cmd+C` | 選択範囲をコピー |
| `Cmd+V` | ペースト |
| マウスのドラッグ | 範囲選択 |
| ダブルクリック / トリプルクリック | 単語 / 行を選択 |
| `Ctrl+A` … `Ctrl+Z` | 対応する制御文字をシェルへ送信 |
| `Opt+文字` | `Esc` + 文字を送信 (Meta キー相当) |

Enter / Tab / Esc / Backspace / 矢印 / Home / End / Delete / PageUp / PageDown は通常どおりシェルに送られます。日本語などの IME 入力にも対応しています。

## エディタペイン内

詳細は [editor.md](editor.md) を参照してください。

| キー | 動作 |
|---|---|
| 矢印 / `Home` / `End` / `PageUp` / `PageDown` | カーソル移動 (`Shift` で範囲選択) |
| `Cmd+←` / `Cmd+→` | 行頭 / 行末 |
| `Cmd+↑` / `Cmd+↓` | 文書の先頭 / 末尾 |
| `Opt+←` / `Opt+→` | 単語単位で移動 |
| `Cmd+A` | 全選択 |
| `Cmd+C` / `Cmd+X` / `Cmd+V` | コピー / 切り取り / 貼り付け |
| `Cmd+Z` / `Cmd+Shift+Z` | 元に戻す / やり直す |
| `Opt+Backspace` / `Opt+Delete` | 単語単位で削除 |
| `Cmd+Backspace` | 行頭まで削除 |
| `Tab` | タブ幅の空白 (または `\t`) を入力 (`editor.insert_spaces`) |
| `Cmd+S` | 保存 |
| マウスのドラッグ / ダブル / トリプルクリック | 範囲選択 / 単語 / 行 |
| `Cmd+F` | 検索バーを開く (選択範囲が初期クエリ) |
| `Cmd+Opt+F` | 置換欄つきで検索バーを開く |
| `Cmd+G` / `Cmd+Shift+G` | 次 / 前の一致 |
| `Enter` / `Shift+Enter` (検索欄) | 次 / 前の一致 |
| `Enter` (置換欄) | 現在の一致を置換して次へ |
| `Cmd+Opt+Enter` | すべて置換 (1 回の `Cmd+Z` で戻る) |
| `Cmd+Opt+C` / `Cmd+Opt+R` / `Cmd+Opt+W` | 大文字小文字 / 正規表現 / 単語単位 の切り替え |
| `Tab` (検索バー内) | 検索欄 ↔ 置換欄 |
| `Esc` (検索バーが開いているとき) | 検索バーを閉じる |

パス入力欄・確認ダイアログでは `Enter` (決定) / `Esc` (中止)。確認ダイアログの「保存せず閉じる」は `D` です。

メニュー「Editor」から New Editor Tab / Split Editor Right / Split Editor Down / Save / Find… / Find and Replace… / Find Next / Find Previous も実行できます。

メニュー「Terminal」からも Settings… / Reload Config / Toggle Sidebar / New Group / Next Group / Previous Group / Quit を実行できます。

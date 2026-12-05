# キーバインド

macOS 前提です (`Cmd` = ⌘、`Ctrl` = ⌃、`Opt` = ⌥)。表のキーは既定値で、`config.yaml` の `keybindings:` で変更・無効化できます ([設定方法](#キーの変更-keybindings))。現在有効な一覧は、メニュー「Terminal → Keyboard Shortcuts」(`Cmd+Shift+/`) でエディタペインに開けます。メニュー項目には設定を反映したショートカットが表示されます。

「アクション名」列は `keybindings:` に書く名前です。

## アプリ・ウィンドウ

| キー | 動作 | アクション名 |
|---|---|---|
| `Cmd+Q` | 終了 (未保存のエディタは確認) | `quit` |
| `Cmd+,` | 設定ファイル (config.yaml) を内蔵エディタで開く (既に開いていればそのタブへ移動。保存すると自動リロード) | `open_config` |
| `Cmd+Shift+R` | 設定をリロード (キーバインドも再適用) | `reload_config` |
| (なし) | メニュー「Install Claude Code Skill…」: スキルのインストーラを新しいタブで実行 ([claude-skill.md](claude-skill.md)) | `install_claude_skill` |
| (なし) | メニュー「Manage Built-in Skills…」: 同梱スキルの一覧 (チェックボックス) を新しいタブで開く ([builtin-skills.md](builtin-skills.md)) | `manage_builtin_skills` |
| `Cmd+Shift+/` | ショートカット一覧を開く | `show_shortcuts` |
| `Cmd+H` | アプリを隠す | `hide_app` |
| `Cmd+M` | ウィンドウを最小化 | `minimize_window` |
| `Ctrl+Cmd+F` | フルスクリーン切り替え | `toggle_fullscreen` |

## タブ・ペイン

| キー | 動作 | アクション名 |
|---|---|---|
| `Cmd+T` | 新しいタブ | `new_tab` |
| `Cmd+W` | アクティブなペインを閉じる (タブの最後のペインならタブを、グループの最後のタブならグループを閉じる。最後のグループが無くなると終了) | `close_pane` |
| `Cmd+Shift+]` / `Ctrl+Tab` | 次のタブ | `next_tab` |
| `Cmd+Shift+[` / `Ctrl+Shift+Tab` | 前のタブ | `prev_tab` |
| `Cmd+1` … `Cmd+9` | N 番目のタブへ移動 | `select_tab_1` … `select_tab_9` |
| `Cmd+D` | 左右に分割 | `split_right` |
| `Cmd+Shift+D` | 上下に分割 | `split_down` |
| `Cmd+]` / `Cmd+[` | 次 / 前のペインへフォーカス移動 | `next_pane` / `prev_pane` |
| `Cmd+Shift+M` | フォーカス中のペインをバーに畳む (畳んだ状態で残りが 1 ペインのときは、畳んだペインを全部戻す) | `toggle_minimize_pane` |
| `Cmd+Shift+Enter` | フォーカス中のペインを最大化 (同じタブの他のペインを畳む)。最大化中にもう一度押すと、最大化前の畳み状態に戻す | `toggle_maximize_pane` |

## エディタを開く

| キー | 動作 | アクション名 |
|---|---|---|
| `Cmd+Shift+E` | 新しいタブでエディタを開く (パス入力欄が出る) | `new_editor_tab` |
| `Cmd+Opt+E` | 左右に分割してエディタを開く | `split_editor_right` |
| `Cmd+Opt+Shift+E` | 上下に分割してエディタを開く | `split_editor_down` |
| (未割り当て) | 左に分割してエディタを開く (エディタが左側) | `split_editor_left` |
| (未割り当て) | 上に分割してエディタを開く (エディタが上側) | `split_editor_up` |

## サイドバー (グループ・ファイルツリー)

| キー | 動作 | アクション名 |
|---|---|---|
| `Ctrl+Cmd+S` | サイドバーの開閉 (ウィンドウ左上のボタンでも可) | `toggle_sidebar` |
| `Cmd+Shift+B` | ファイルツリーの表示切り替え (閉じていれば開いてファイルツリーに。表示中はグループ一覧に戻る。`ui.group_tabs` 有効時はサイドバーの開閉のみ) | `toggle_file_tree` |
| (なし。メニューのみ) | アクティブなファイルをツリーで表示 | `reveal_in_tree` |
| `Cmd+Shift+N` | 新しいグループ | `new_group` |
| `Cmd+Opt+↓` / `Cmd+Opt+↑` | 次 / 前のグループ | `next_group` / `prev_group` |

ファイルツリーにフォーカス中は次のキーが使えます (固定)。詳細は [filetree.md](filetree.md)。

| キー | 動作 |
|---|---|
| `↑` `↓` / `←` `→` / `Home` `End` | 選択の移動 / 展開・折りたたみ・親へ / 先頭・末尾 |
| `Enter` | ファイルをエディタで開く / ディレクトリの展開・折りたたみ |
| `Esc` | アクティブなペインへフォーカスを戻す |

サイドバーでグループ名をダブルクリックすると名前を変更できます (Enter で確定、Esc でキャンセル)。サイドバーの右端をドラッグすると幅を変更できます。

## ターミナルペイン

| キー | 動作 | アクション名 |
|---|---|---|
| `Cmd+C` | 選択範囲をコピー | `terminal_copy` |
| `Cmd+V` | ペースト (bracketed paste 対応) | `terminal_paste` |
| `Cmd+K` | 表示とスクロールバックを消去し、シェルに再描画させる (`Ctrl+L` を送信) | `terminal_clear` |

以下は固定でシェルへ送られます (設定対象外)。

| キー | 送信内容 |
|---|---|
| `Ctrl+A` … `Ctrl+Z` | 対応する制御文字 |
| `Opt+←` / `Opt+→` | 単語単位の移動 (`Esc b` / `Esc f`) |
| `Opt+Backspace` | 単語削除 (`Esc DEL`) |
| `Cmd+←` / `Cmd+→` | 行頭 / 行末 (`Ctrl+A` / `Ctrl+E`) |
| `Cmd+Backspace` | 行頭まで削除 (`Ctrl+U`) |
| `Opt+文字` | `Esc` + 文字 (Meta キー相当) |
| `Tab` / `Shift+Tab` | `\t` / `Esc [ Z` (アプリのフォーカス移動ではなくシェルへ) |
| Enter / Esc / Backspace / 矢印 / Home / End / Delete / PageUp / PageDown | 通常どおり |

マウスのドラッグで範囲選択、ダブル / トリプルクリックで単語 / 行を選択できます。日本語などの IME 入力に対応しており、変換中のキーは IME が先に処理します。

## エディタペイン

詳細は [editor.md](editor.md) を参照してください。

| キー | 動作 | アクション名 |
|---|---|---|
| `Cmd+C` / `Cmd+X` / `Cmd+V` | コピー / 切り取り / 貼り付け | `editor_copy` / `editor_cut` / `editor_paste` |
| `Cmd+A` | 全選択 | `editor_select_all` |
| `Cmd+Z` / `Cmd+Shift+Z` | 元に戻す / やり直す | `editor_undo` / `editor_redo` |
| `Cmd+/` | 選択行のコメント切替 | `editor_toggle_comment` |
| `Cmd+Shift+V` | Markdown ファイルの編集 ⇔ プレビュー切替 | `editor_toggle_preview` |
| `Cmd+Opt+V` | Markdown ファイルの分割表示 (左=編集・右=プレビュー) オン/オフ | `editor_toggle_split` |
| `Cmd+S` | 保存 | `editor_save` |
| `Cmd+Shift+S` | 名前を付けて保存 (パス入力欄) | `editor_save_as` |
| `Cmd+F` | 検索バーを開く (選択範囲が初期クエリ) | `editor_find` |
| `Cmd+Opt+F` | 置換欄つきで検索バーを開く | `editor_find_replace` |
| `Cmd+G` / `Cmd+Shift+G` | 次 / 前の一致 | `editor_find_next` / `editor_find_prev` |
| `Cmd+Opt+C` / `Cmd+Opt+R` / `Cmd+Opt+W` | 大文字小文字 / 正規表現 / 単語単位 の切り替え | `editor_toggle_case` / `editor_toggle_regex` / `editor_toggle_word` |
| `Cmd+Opt+Enter` | すべて置換 (1 回の `Cmd+Z` で戻る) | `editor_replace_all` |

固定のキー (設定対象外):

| キー | 動作 |
|---|---|
| 矢印 / `Home` / `End` / `PageUp` / `PageDown` | カーソル移動 (`Shift` で範囲選択) |
| `Cmd+←` / `Cmd+→` | 行頭 / 行末 |
| `Cmd+↑` / `Cmd+↓` | 文書の先頭 / 末尾 |
| `Opt+←` / `Opt+→` | 単語単位で移動 |
| `Opt+↑` / `Opt+↓` | 段落 (空行区切り) 単位で移動 (`Shift` で範囲選択) |
| `Opt+Backspace` / `Opt+Delete` | 単語単位で削除 |
| `Cmd+Backspace` | 行頭まで削除 |
| `Tab` | タブ幅の空白 (または `\t`) を入力 (`editor.insert_spaces`)。複数行を選択中は選択行すべてをインデント |
| `Shift+Tab` | 選択行 (なければカーソル行) のインデントを 1 段解除 |
| マウスのドラッグ / ダブル / トリプルクリック | 範囲選択 / 単語 / 行 |
| `Enter` / `Shift+Enter` (検索欄) | 次 / 前の一致 |
| `Enter` (置換欄) | 現在の一致を置換して次へ |
| `Tab` (検索バー内) | 検索欄 ↔ 置換欄 |
| `Esc` (検索バーが開いているとき) | 検索バーを閉じる |

パス入力欄・確認ダイアログでは `Enter` (決定) / `Esc` (中止)。外部変更の警告バーの確認 (再読み込み / 上書き保存) も `Enter` / `Esc` です。確認ダイアログの「保存せず閉じる」は `D` です。パス入力欄や確認ダイアログが開いている間、タブ切り替えなどのアプリ操作は無効です。

## キーの変更 (`keybindings:`)

`config.yaml` (またはテーマファイル) の `keybindings:` に「アクション名: キー」を書くと、そのアクションだけ上書きされます。書かなかったアクションは既定のままです。全アクションと既定値は `themes/dark.yaml` の `keybindings:` にあります。

```yaml
keybindings:
  new_tab: "cmd-n"                       # 1 つ
  next_tab: ["cmd-shift-]", "ctrl-tab"]  # 複数 (リストは置き換え)
  terminal_clear: null                   # 無効化 (null / [] / "" のいずれか)
```

- キーは修飾キー `cmd` / `ctrl` / `alt` (`opt` も可) / `shift` を `-` でつなぎ、最後にキーを書きます。大文字小文字は区別しません。キーは 1 文字 (`t` `]` `,` など。`-` キーは `cmd--` と書く) または名前 (`enter` `tab` `escape` `backspace` `delete` `space` `up` `down` `left` `right` `home` `end` `pageup` `pagedown` `insert` `f1`…`f20`)。例: `cmd-shift-]` `alt-cmd-down` `f5`。
- **Cmd を含むキーだけ**指定できます。Ctrl+文字・Opt+キー・修飾なし/Shift のみのキーはシェルへ送られる (または文字入力になる) ため、衝突を避けて拒否されます。例外は関数キーと `Ctrl+Tab` / `Ctrl+PageUp` / `Ctrl+PageDown` です。
- キーの連続入力 (`cmd-k cmd-c` のようなコード) は未対応です。
- 同じキーを重複する範囲 (全体 と ターミナル/エディタ) で 2 つのアクションに割り当てることはできません。ターミナルとエディタは同時にフォーカスされないため同じキーを使えます (`Cmd+C` など)。自分で書いたキーが既定のキーより優先され、既定の持ち主はそのキーを失います (警告が出ます)。
- 不正なキー・未知のアクション名は警告を出してその項目だけ無視します (そのアクションは既定のまま)。
- 設定ファイルの保存 (自動リロード) または `Cmd+Shift+R` で再適用されます。古いキーは確実に外れ、メニューのショートカット表示も更新されます。
- `Tab` / `Shift+Tab` と `Ctrl+文字` は固定です。


## ペインの最小化

`Cmd+Shift+M` (`toggle_minimize_pane`) で、フォーカス中のペインをバーに畳みます。上下に並ぶペインは 1 行のバー (タイトル + `▸`)、左右に並ぶペインは細い縦帯 (アイコンのみ) になり、空いた領域は残りのペインに割り当てられます。

- 複数ペインのタブでは、マウスをペインに乗せると右上に小さなボタンが出ます。`–` で畳み、`□` で最大化します (最大化中は `❐` で、最大化前の畳み状態に戻します。最大化前から畳んでいたペインは畳んだまま)。ボタンの色は `theme.minimized` を使います。
- 最大化中に畳まれたバーをクリックすると、そのペインだけが戻り、最大化は解除扱いになります。
- バーをクリックすると元に戻り、フォーカスも移ります。
- 畳んでいる間もプロセスは動き続け、出力・スクロールバックは保持されます。
- 畳んでいないペインが 1 つだけのときは畳めません (そのときに `Cmd+Shift+M` を押すと、畳んだペインをすべて戻します)。
- 畳んだペインも閉じられます。畳み状態は保存されません (再起動で元に戻ります)。
- バーの色は `theme.minimized.background` / `theme.minimized.foreground` で変更できます。

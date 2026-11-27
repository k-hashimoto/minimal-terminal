# ビルトインエディタ 仕様

minimal-terminal に、ターミナルペインと並ぶ **エディタペイン** を追加する。大きな機能なので段階的に実装する。ユーザー向けの説明は `docs/user/editor.md`、設定は `docs/user/config-reference.md`。

## 全体方針

- エディタは「ペインの一種類」。タブ・分割・グループ・フォーカス移動・閉じる操作は既存の仕組みをそのまま使い、ペインの中身(ターミナル / エディタ)だけを選べる。
- 実装: `workspace.rs` の `enum Pane { Term(Entity<TerminalPane>), Edit(Entity<EditorPane>) }`。`Node::Leaf` / `TabState.active` はこの enum を持つ。ターミナルの挙動は変えない。
- テキスト保持は `ropey` (行末は LF のみ扱う設定)。UTF-8 のみ。
- 構成:
  - `src/buffer.rs`: 純粋ロジック (rope、カーソル/選択、undo/redo、LF/CRLF・BOM、表示桁計算、折り返し・描画セグメント)。単体テスト対象。
  - `src/editor.rs`: gpui の `EditorPane` (描画・キー/マウス/IME・ファイル読み書き)。
  - `src/prompt.rs`: 1行入力 `LineInput` とパス解決 (`~` 展開など)。
  - `src/workspace.rs`: ペイン種別、パス入力ミニプロンプト、未保存確認ダイアログ。

## 段階1 (実装済み)

### 開き方
- メニュー「Editor」とキー: 新規エディタタブ `Cmd+Shift+E` / 右に分割 `Cmd+Opt+E` / 下に分割 `Cmd+Opt+Shift+E`。
- 実行するとウィンドウ上部にパス入力のミニプロンプトを出す。Enter で開く、Esc (または外側クリック) で中止。`~` 展開・相対パス (`terminal.working_directory` 基準)・引用符/`\ ` の除去・IME 入力に対応。
- パスが存在しなければ新規ファイル (空バッファ、保存時に作成)。パス未入力で Enter すると無題の空バッファ。ディレクトリ・不正な UTF-8 のファイルはプロンプト内にエラーを出して開かない。

### 編集機能
- 表示: 等幅 (ターミナルと同じフォント設定を既定、`editor.font.*` で上書き)、全角は 2 桁 (`terminal::char_cols`)、タブは `editor.tab_width` のタブストップ、行番号 (`editor.line_numbers`)、現在行ハイライト、折り返し (`editor.wrap`、既定オフ=横スクロール)。
- カーソル: 矢印、Home/End、`Cmd+←/→` 行頭/行末、`Cmd+↑/↓` 文書の先頭/末尾、`Opt+←/→` 単語単位、PageUp/PageDown。Shift で範囲選択。上下移動は表示桁を保持。
- 入力: 文字 (IME 対応)、Backspace/Delete、`Opt+Backspace/Delete` 単語削除、`Cmd+Backspace` 行頭まで削除、Enter、Tab (`editor.insert_spaces` が true ならタブストップまで空白、false なら `\t`)。Shift+Tab はフォーカス移動を抑止するだけ (段階1ではインデント解除なし)。
- 選択: Shift+移動、ドラッグ、ダブルクリック=単語、トリプルクリック=行 (ドラッグで単語/行単位に拡張)。`Cmd+A` 全選択。
- クリップボード: `Cmd+C/X/V` (貼り付けの改行は `\n` に正規化)。
- Undo/Redo: `Cmd+Z` / `Cmd+Shift+Z`。連続した文字入力・Backspace・Delete は 1 まとまりにし、空白の入力・改行・貼り付け・選択置換・カーソル移動・保存で区切る。
- スクロール: マウスホイール (縦横)、カーソル追従。折り返し時のスクロールと上下移動は論理行単位。
- 保存: `Cmd+S`。無題バッファは保存先をミニプロンプトで確認 (既存ファイルは Enter をもう一度押すと上書き)。保存は直接書き込み (一時ファイル経由ではない)。
- 文字コード/改行: UTF-8 のみ。BOM は保持。LF/CRLF は検出して保持 (混在は多数派に統一、同数は CRLF)。
- 未保存表示: タブ/ペインのタイトルに `●`。ステータスバーに `Ln, Col · UTF-8 · 改行 · パス ●`。
- 未保存のままペイン/タブ/グループ/アプリ (`Cmd+W`・タブの×・サイドバーの削除・`Cmd+Q`・ウィンドウの閉じるボタン) を閉じるときは確認ダイアログ: 保存 (Enter) / 保存せず閉じる (D) / キャンセル (Esc)。「保存」で無題バッファがあれば保存先を聞き、全て保存できてから閉じる。保存に失敗したら閉じない。

### 設定・テーマ
- `editor:` セクション: `tab_width` (1–16、既定 4)、`insert_spaces` (既定 true)、`line_numbers` (既定 true)、`wrap` (既定 false)、`font.family/size/line_height` (未指定ならターミナルの `font`)。見た目系はリロードで即時反映。
- `theme.editor`: `line_number` / `current_line` / `selection` / `cursor`。dark/light の themes/*.yaml に値を持つ。editor 色を持たない旧形式テーマは、前景/背景から自動導出 (明るいテーマが暗い配色を引き継がない)。
- 合成ルール・不正値フォールバック・未知キー警告は既存と同じ。

### 段階1でやらないこと → 段階2

## 段階2 (未実装・仕様案)

| 項目 | 方針 |
|---|---|
| 検索 / 置換 | `Cmd+F` でインライン検索バー (ペイン下部)。`Cmd+G` / `Cmd+Shift+G` で次/前、大文字小文字・正規表現トグル。`Cmd+Opt+F` で置換 (1件/全件)。一致はハイライト、undo は 1 回の置換 = 1 グループ。 |
| シンタックスハイライト | `tree-sitter` + 言語別 grammar (拡張子判定)。ハイライト色は `theme.editor.syntax.*` に追加。大きなファイルは範囲/遅延パース。 |
| シェルから開く `mt-edit` | 小さなヘルパー実行ファイル。`mt-edit [+行] <path>...` が Unix ドメインソケット (`$XDG_RUNTIME_DIR` または `~/.config/minimal-terminal/run/ipc.sock`、環境変数 `MINIMAL_TERMINAL_IPC` でターミナル内シェルに伝える) へパスを送り、アプリが呼び出し元ペインの隣に分割でエディタを開く。`--wait` を付けると、そのエディタペインを閉じるまで終了しない。ソケットは所有者のみ (0600)。 |
| `$EDITOR` 連携 | ターミナル内シェルの環境に `EDITOR=mt-edit --wait` を設定するオプション (`terminal.env` と同様、`editor.set_editor_env`)。`git commit` などが組み込みエディタで開く。 |
| ファイルドロップ | ウィンドウ/ペインへのファイルドロップでエディタペインを開く。ターミナルペインへのドロップはパス貼り付け (現状維持)。 |
| `startup:` | ペイン定義に `editor: <path>` を追加 (`command` と排他)。 |
| 複数カーソル | `Cmd+クリック` / `Cmd+D` (次の一致を追加)。 |
| LSP | 診断・補完・定義ジャンプ。別プロセスの language server を stdio で接続。 |
| その他 | 外部でのファイル変更検知 (再読み込み/競合警告)、Shift+Tab/複数行のインデント、自動インデント、ファイルツリー、`Cmd+Shift+S` 名前を付けて保存、保存の原子化 (一時ファイル+rename)、`Cmd+Z` 後の未保存表示の細分化、大きなファイルの上限/遅延読み込み、エディタ状態の startup 復元。 |

## 未検証事項 (段階1)

GUI/IME を実機で操作した確認は未実施: 描画の見た目、IME 候補ウィンドウ位置、ドラッグ選択の端でのスクロール、折り返し表示、macOS メニュー、ウィンドウ閉じるボタンの確認ダイアログ。ロジック (buffer / prompt / config / ファイル読み書き) は単体テストで確認。

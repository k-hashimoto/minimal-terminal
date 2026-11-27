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

## 段階2-a (実装済み): シェル連携

### `mt-edit` (`src/bin/mt-edit.rs`、`src/ipc_proto.rs`、`src/ipc.rs`)
- 使い方: `mt-edit [--wait] [+行] <path>...` (`+行` は直後のパスに効く。最大 8 ファイル)。パスは `mt-edit` 側で cwd 基準の絶対パス (字句的に `.`/`..` を整理、シンボリックリンクは維持、存在確認なし) にして送る。
- **ソケット**: アプリ起動時に `$XDG_RUNTIME_DIR/minimal-terminal/ipc-<pid>.sock`、無ければ `~/.config/minimal-terminal/run/ipc-<pid>.sock` を作る (PID 入りなので複数インスタンスが衝突しない。`sun_path` 上限のため 100 バイト超なら無効化して警告)。親ディレクトリは実ディレクトリ (シンボリックリンク不可) で `0700`、ソケットは `0600`。起動時に、接続拒否になる古い `ipc-*.sock` を削除。終了時に自分のソケットを削除。
- **環境変数** (ターミナルペインのシェル、`terminal.env` より優先): `MINIMAL_TERMINAL_IPC=<ソケット>`、`MINIMAL_TERMINAL_PANE=<ペインの EntityId>`、`PATH` の先頭に `current_exe()` のディレクトリ (`.app` の `Contents/MacOS` を含む。`terminal.env` に `PATH` があればそれを基底に)。`ipc::shell_env` が純粋関数として合成。
- **プロトコル** (1 接続 = 1 要求): クライアントが JSON 1 行 `{"v":1,"op":"open","pane":123,"wait":true,"files":[{"path":"/abs","line":12}]}` を送る。サーバは JSON 行で `{"ok":true}` / `{"ok":false,"error":"…"}`、`wait` のときは最後に `{"event":"closed"}`。サイズ上限 64KiB、`deny_unknown_fields` で型検証、`v`/`op`/ファイル数 (1–8)/パス (絶対・4096B・NUL 不可)/行 (1–10,000,000) を検証。読み込みは 5 秒でタイムアウト、同時接続は 32 まで。
- **動作** (`Workspace::handle_ipc`): 全ファイルを先に読み込み、1 つでも失敗 (ディレクトリ・不正 UTF-8) なら何も開かずエラー応答。`MINIMAL_TERMINAL_PANE` のペインを探してそのタブを表示し、`editor.open_split` (right|down) で隣に分割してエディタを開く (複数ファイルは直前に開いたペインをさらに分割)。ペインが既に無ければアクティブペインの隣。すでに同じファイル (シンボリックリンク解決後に同一) を開いているエディタがあれば新規に開かずそこへフォーカス。`+行` はカーソルをその行頭へ。確認ダイアログ/プロンプト表示中は開くがフォーカスは奪わない。
- **`--wait`**: ペイン/タブ/グループが閉じられた時点 (保存して閉じる・破棄して閉じる どちらも) で `closed` を返し 0 終了。複数ファイルは全部閉じるまで。アプリ終了・接続切断は `closed` が来ないまま EOF になり、クライアントは 3 で終了。終了コード: 0 成功 / 1 接続失敗・拒否 / 2 使い方 / 3 待機中の切断。
- 配置: `cargo build --release` で `target/release/mt-edit` ができる。`.app` ではアプリ実行ファイルと同じ `Contents/MacOS/` に置く (`scripts/bundle.sh` が配置)。

### `$EDITOR` 連携
- `editor.set_editor_env` (既定 false)。true のとき、新規ターミナルペインのシェルに `EDITOR` / `VISUAL` = `mt-edit --wait`。`terminal.env` に明示された `EDITOR` / `VISUAL` はそちらを優先 (片方だけ明示ならもう片方だけ補う)。

### `startup:` のエディタ指定
- 仕様は `docs/startup-spec.md` の「エディタペイン」。

## 段階2-b (実装済み): 検索・置換とシンタックスハイライト

### 検索・置換 (`src/search.rs` = 純粋ロジック、UI は `editor.rs` の `render_bar` など)
- `Cmd+F` でペイン下部にインライン検索バー (行高 + 8px、置換欄を出すと 2 行)。`Cmd+Opt+F` で置換欄つき。`Esc` で閉じる。`Cmd+G` / `Cmd+Shift+G` で次/前 (バーが閉じていても、エディタにフォーカスがあれば開いて移動)。検索欄の `Enter` / `Shift+Enter` も次/前。トグル: `Cmd+Opt+C` 大文字小文字 / `Cmd+Opt+R` 正規表現 / `Cmd+Opt+W` 単語単位 (バーのボタンも同じ)。置換欄 `Enter` = 現在の一致を置換して次へ、`Cmd+Opt+Enter` またはボタン = すべて置換。`Tab` で検索欄 ↔ 置換欄。
- キーボードの行き先: バーの入力欄にフォーカスがある間 (`SearchModel.field` が `Some`)、通常の文字入力 / IME (`replace_text_in_range`) / `Cmd+V` はバーの `LineInput` へ。バッファには届かない。本文をクリックすると `field = None` (バーは開いたまま)。バッファとバーは同じ `FocusHandle` / 同じ IME ハンドラを共有する。
- 選択範囲があれば (1 行・200 文字以内) 初期クエリ (正規表現モードならエスケープ)。クエリ入力ごとにインクリメンタルに、バーを開いた時 (または直近の明示的な移動) のカーソル位置以降の最初の一致を選択する (文書端で折り返し)。現在の一致 = 選択範囲と一致範囲が等しいもの。
- マッチは `regex` クレート (`RegexBuilder`: 大文字小文字は既定で区別しない、`multi_line`)。非正規表現はエスケープ。単語単位は `\b(?:…)\b`。空一致は無視。不正な正規表現は `SearchModel.error` に 1 行のメッセージを持ち (バーのカウント欄に赤で表示)、検索しない。
- 置換: 正規表現モードでは `Captures::expand` で `$1` / `${name}` を展開 (`$$` = `$`、`\n` `\t` `\\` を先に解釈)。非正規表現モードは文字列そのまま。一致の上に選択が無いときの `Enter` は「次へ」だけ。単独置換は 1 回 = 1 undo グループ (`Buffer::replace_range`)、すべて置換は `Buffer::replace_many` で全件が **1 つの undo グループ** (後ろから適用し、undo は逆順で復元)。
- 一致のキャッシュ: `SearchModel.refresh` が (クエリ, オプション, `Buffer::revision`) の変化時だけ、全文のコピーと一致リストを作り直す。画面描画のたびに `refresh` を呼ぶので編集に追従する。一致リスト (件数・`3/12`) は先頭 `MATCH_LIMIT` = 1000 件までで、超えると `1000+` / `?/1000+`。ハイライトは可視範囲だけを `Regex::find_at` で別に探すので 1000 件を超えても表示される。すべて置換は全件対象。巨大バッファでの全文コピーは編集 1 回ごとに発生する (上限は設けていない。`todo.md` のバックログ参照)。
- 配色: `theme.editor.search_match` / `search_current` (背景)。描画順は 一致 → 選択 → 現在の一致 → 文字。

### シンタックスハイライト (`src/syntax.rs`)
- `tree-sitter` 0.27 + 言語別 grammar クレート。拡張子 (と `Gemfile` / `.zshrc` などのファイル名) から `Lang::from_path`。対応: Rust, Python, JavaScript (JSX), TypeScript, TSX, JSON, YAML, TOML, Markdown (ブロックのみ), Bash, HTML, CSS, Go, C, C++, Java, Ruby。見送り: SQL (`tree-sitter-sequel` だけで rlib 13.5MB・バイナリ +約 13MB)。
- ハイライトは各 grammar クレート同梱の highlights クエリ (TypeScript は JS + TS、TSX は JS + JSX + TS、C++ は C + C++ を連結)。`tree-sitter-highlight` は使わない (旧ツリーを再利用する増分パースができないため)。`QueryCursor` を可視範囲の `set_byte_range` で実行し、キャプチャ名を `category_of` でカテゴリ (keyword / string / escape / comment / function / type / number / constant / variable / property / operator / punctuation / tag / attribute / heading / link) に分類する (ドット区切りは前方の名前へフォールバック、`_` 始まりは無視)。同じ範囲のキャプチャが重なる場合は、小さい範囲が優先、同範囲では `variable` が最弱、次に名前が具体的 (ドットが多い) ほうが優先、最後は後のパターンが優先 (grammar のクエリごとに first-wins / last-wins の流儀が違うため)。
- 増分パース: `Buffer` が全てのテキスト変更 (`splice`) を `TextEdit` (バイトとポイント) としてログし、`Syntax::update` が `Tree::edit` で旧ツリーに適用して旧ツリーを渡して再パースする。`Buffer::revision()` で変更を検出。パースは 400ms で打ち切り、失敗時はツリー無し (色が付かないだけ) で動作継続。1 回の描画でハイライトするのは最大 256KB。
- 色は `theme.editor.syntax.<カテゴリ>` (`config::SyntaxColors`)。カテゴリ無色 (`None`) は前景色。dark/light の themes/*.yaml が全カテゴリを持ち、埋め込み既定は dark。旧形式テーマ (そのレイヤーが foreground/background を指定し `theme.editor` が無い) は `derive_syntax_colors` が背景の明るさで dark/light の組み込みパレットを選ぶ。パレットは `config.rs` の定数で、テストが themes/*.yaml との一致を検証する。
- 設定: `editor.syntax_highlight` (既定 true)、`editor.syntax_max_bytes` (既定 1048576)。バッファがこれを超える間はツリーを破棄 (ハイライト無効) し、ステータスバーに `<言語> (highlight off: over 1 MB)`、通常時は `<言語>` を表示。拡張子で判定できないファイルはハイライトなし。
- 描画: 行ごとに文字単位のカテゴリキーを作り、`buffer::segments_keyed` がキーの変わり目でセグメントを分け、色を付ける。
- ビルド影響: 依存は `tree-sitter` + 17 grammar クレート + `regex`。クリーンな grammar 17 個のビルドは約 6 秒 (壁時計、M 系 Mac、並列) 、リリースバイナリ 26.0MB → 40.4MB (+14.3MB)。

## 段階2 の残り (未実装・仕様案)

mt-edit / `$EDITOR` / startup のエディタ指定は「段階2-a」、検索・置換とシンタックスハイライトは「段階2-b」で実装済み。

| 項目 | 方針 |
|---|---|
| ファイルドロップ | ウィンドウ/ペインへのファイルドロップでエディタペインを開く。ターミナルペインへのドロップはパス貼り付け (現状維持)。 |
| 複数カーソル | `Cmd+クリック` / `Cmd+D` (次の一致を追加)。 |
| LSP | 診断・補完・定義ジャンプ。別プロセスの language server を stdio で接続。 |
| その他 | 外部でのファイル変更検知 (再読み込み/競合警告)、Shift+Tab/複数行のインデント、自動インデント、ファイルツリー、`Cmd+Shift+S` 名前を付けて保存、保存の原子化 (一時ファイル+rename)、`Cmd+Z` 後の未保存表示の細分化、大きなファイルの上限/遅延読み込み、エディタ状態の startup 復元。 |

## 未検証事項 (段階1)

GUI/IME を実機で操作した確認は未実施: 描画の見た目、IME 候補ウィンドウ位置、ドラッグ選択の端でのスクロール、折り返し表示、macOS メニュー、ウィンドウ閉じるボタンの確認ダイアログ。ロジック (buffer / prompt / config / ファイル読み書き) は単体テストで確認。

## 未検証事項 (段階2-b)

GUI は未確認: 検索バーの見た目/配置、IME (検索欄の変換中表示と候補ウィンドウ位置)、ボタンのクリック、Cmd+F/G 等のキーが実機で期待どおり届くか (`Cmd+Opt+文字` が gpui のキー表記と一致するか)、一致ハイライトの色、シンタックス色の見た目、大きなファイルでの体感速度。ロジック (検索・置換・undo グルーピング・正規表現と `$1`・拡張子判定・カテゴリ分類・増分パースが全文パースと一致すること・設定合成) は単体テストで確認。

## 未検証事項 (段階2-a)

実際の GUI・シェルでの確認は未実施: 実シェル内での `PATH` (rc ファイルが上書きする場合)・`EDITOR` の効き方 (`git commit` など)、`mt-edit` で分割して開いたときの見た目/フォーカス、`--wait` 中にペインを閉じたときの GUI 側の挙動、`.app` 起動 (Finder) での `Contents/MacOS` の PATH 追加、startup の `editor:` の実起動。ロジック (プロトコルの検証、パス解決、環境合成、設定合成、startup パース、mt-edit の引数、実ソケットでのサーバ⇔`mt-edit` 実バイナリの結合) は単体テスト/結合テストで確認。

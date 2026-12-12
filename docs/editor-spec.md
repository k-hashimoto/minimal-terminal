# ビルトインエディタ 仕様

minimal-terminal に、ターミナルペインと並ぶ **エディタペイン** を追加する。大きな機能なので段階的に実装する。ユーザー向けの説明は `docs/user/editor.md`、設定は `docs/user/config-reference.md`。

## 全体方針

- エディタは「ペインの一種類」。タブ・分割・グループ・フォーカス移動・閉じる操作は既存の仕組みをそのまま使い、ペインの中身(ターミナル / エディタ)だけを選べる。
- 実装: `workspace.rs` の `enum Pane { Term(Entity<TerminalPane>), Edit(Entity<EditorPane>) }`。`Node::Leaf` / `TabState.active` はこの enum を持つ。ターミナルの挙動は変えない。
- テキスト保持は `ropey` (行末は LF のみ扱う設定)。UTF-8 のみ。
- 構成:
  - `src/editing/buffer.rs`: 純粋ロジック (rope、カーソル/選択、undo/redo、LF/CRLF・BOM、表示桁計算、折り返し・描画セグメント)。単体テスト対象。
  - `src/editing/editor.rs`: gpui の `EditorPane` (描画・キー/マウス/IME・ファイル読み書き)。
  - `src/pane/prompt.rs`: 1行入力 `LineInput` とパス解決 (`~` 展開など)。
  - `src/workspace.rs`: ペイン種別、パス入力ミニプロンプト、未保存確認ダイアログ、外部変更の定期確認、セッションの保存・復元。
  - `src/editing/diskwatch.rs`: 外部変更の判定 (純粋なファイルロジック)。
  - `src/pane/session.rs`: セッション (`session.json`) のデータ・検証・原子的書き込み (純粋ロジック)。

## 段階1 (実装済み)

### 開き方
- メニュー「Editor」とキー: 新規エディタタブ `Cmd+Shift+E` / 右に分割 `Cmd+Opt+E` / 下に分割 `Cmd+Opt+Shift+E`。
- 実行するとウィンドウ上部にパス入力のミニプロンプトを出す。Enter で開く、Esc (または外側クリック) で中止。`~` 展開・相対パス (`terminal.working_directory` 基準)・引用符/`\ ` の除去・IME 入力に対応。
- パスが存在しなければ新規ファイル (空バッファ、保存時に作成)。パス未入力で Enter すると無題の空バッファ。ディレクトリ・不正な UTF-8 のファイルはプロンプト内にエラーを出して開かない。

### 編集機能
- 表示: 等幅 (ターミナルと同じフォント設定を既定、`editor.font.*` で上書き)、全角は 2 桁 (`terminal::char_cols`)、タブは `editor.tab_width` のタブストップ、行番号 (`editor.line_numbers`)、現在行ハイライト、折り返し (`editor.wrap`、既定オフ=横スクロール)。
- カーソル: 矢印、Home/End、`Cmd+←/→` 行頭/行末、`Cmd+↑/↓` 文書の先頭/末尾、`Opt+←/→` 単語単位、`Opt+↑/↓` 段落 (空白のみの行が境界。次/前の空行の行頭、無ければ文書の末尾/先頭) 単位、PageUp/PageDown。Shift で範囲選択。上下移動は表示桁を保持。
- 入力: 文字 (IME 対応)、Backspace/Delete、`Opt+Backspace/Delete` 単語削除、`Cmd+Backspace` 行頭まで削除、Enter、Tab (`editor.insert_spaces` が true ならタブストップまで空白、false なら `\t`)。複数行を選択して Tab = 選択行すべてをインデント、Shift+Tab = インデント解除 (「段階2-c」参照)。
- 選択: Shift+移動、ドラッグ、ダブルクリック=単語、トリプルクリック=行 (ドラッグで単語/行単位に拡張)。`Cmd+A` 全選択。
- クリップボード: `Cmd+C/X/V` (貼り付けの改行は `\n` に正規化)。
- Undo/Redo: `Cmd+Z` / `Cmd+Shift+Z`。連続した文字入力・Backspace・Delete は 1 まとまりにし、空白の入力・改行・貼り付け・選択置換・カーソル移動・保存で区切る。
- スクロール: マウスホイール (縦横)、カーソル追従、スクロールバー (右端=縦、下端=横。幅 8px の overlay でつまみのみ薄く描画、ドラッグ/トラッククリックで移動。内容が収まれば非表示。折り返し時は縦のみ)。範囲: 縦は最終行が下端に来るまで (折り返し時のみ最終行が先頭に来るまで)、横は最長行の桁数 + 2 桁まで (`widest` はバッファ revision ごとにキャッシュ)。折り返し時のスクロールと上下移動は論理行単位。
- 保存: `Cmd+S`。無題バッファは保存先をミニプロンプトで確認 (既存ファイルは Enter をもう一度押すと上書き)。保存は直接書き込み (一時ファイル経由ではない)。名前を付けて保存は「段階2-c」。
- 文字コード/改行: UTF-8 のみ。BOM は保持。LF/CRLF は検出して保持 (混在は多数派に統一、同数は CRLF)。
- 未保存表示: タブ/ペインのタイトルに `●`。ステータスバーに `Ln, Col · UTF-8 · 改行 · パス ●`。
- 未保存のままペイン/タブ/グループ/アプリ (`Cmd+W`・タブの×・サイドバーの削除・`Cmd+Q`・ウィンドウの閉じるボタン) を閉じるときは確認ダイアログ: 保存 (Enter) / 保存せず閉じる (D) / キャンセル (Esc)。「保存」で無題バッファがあれば保存先を聞き、全て保存できてから閉じる。保存に失敗したら閉じない。

### 設定・テーマ
- `editor:` セクション: `tab_width` (1–16、既定 2)、`insert_spaces` (既定 true)、`line_numbers` (既定 true)、`wrap` (既定 false)、`font.family/size/line_height` (未指定ならターミナルの `font`)。見た目系はリロードで即時反映。
- `theme.editor`: `line_number` / `current_line` / `selection` / `cursor`。dark/light の themes/*.yaml に値を持つ。editor 色を持たない旧形式テーマは、前景/背景から自動導出 (明るいテーマが暗い配色を引き継がない)。
- 合成ルール・不正値フォールバック・未知キー警告は既存と同じ。

### 段階1でやらないこと → 段階2

## 段階2-a (実装済み): シェル連携

### `mt-edit` (`src/bin/mt-edit.rs`、`src/pane/ipc_proto.rs`、`src/pane/ipc.rs`)
- 使い方: `mt-edit [--wait] [--here | --split right|down|left|up] [+行] <path>...` (`+行` は直後のパスに効く。最大 8 ファイル)。パスは `mt-edit` 側で cwd 基準の絶対パス (字句的に `.`/`..` を整理、シンボリックリンクは維持、存在確認なし) にして送る。
- **ソケット**: アプリ起動時に `$XDG_RUNTIME_DIR/minimal-terminal/ipc-<pid>.sock`、無ければ `~/.config/minimal-terminal/run/ipc-<pid>.sock` を作る (PID 入りなので複数インスタンスが衝突しない。`sun_path` 上限のため 100 バイト超なら無効化して警告)。親ディレクトリは実ディレクトリ (シンボリックリンク不可) で `0700`、ソケットは `0600`。起動時に、接続拒否になる古い `ipc-*.sock` を削除。終了時に自分のソケットを削除。
- **環境変数** (ターミナルペインのシェル、`terminal.env` より優先): `MINIMAL_TERMINAL_IPC=<ソケット>`、`MINIMAL_TERMINAL_PANE=<ペインの EntityId>`、`PATH` の先頭に `current_exe()` のディレクトリ (`.app` の `Contents/MacOS` を含む。`terminal.env` に `PATH` があればそれを基底に)。`ipc::shell_env` が純粋関数として合成。
- **プロトコル** (1 接続 = 1 要求): クライアントが JSON 1 行 `{"v":1,"op":"open","pane":123,"wait":true,"files":[{"path":"/abs","line":12}]}` を送る。サーバは JSON 行で `{"ok":true}` / `{"ok":false,"error":"…"}`、`wait` のときは最後に `{"event":"closed"}`。サイズ上限 64KiB、`deny_unknown_fields` で型検証、`v`/`op`/ファイル数 (1–8)/パス (絶対・4096B・NUL 不可)/行 (1–10,000,000) を検証。読み込みは 5 秒でタイムアウト、同時接続は 32 まで。
- **動作** (`Workspace::handle_ipc`): 全ファイルを先に読み込み、1 つでも失敗 (ディレクトリ・不正 UTF-8) なら何も開かずエラー応答。**再利用** (従来は常に分割していた。設定では変えられない): 1 つ目のファイルについて、(a) すでに同じファイル (シンボリックリンク解決後に同一) を開いているエディタがどこかにあればそこへフォーカス (最優先。`+行` も有効)、(b) なければ呼び出し元ペイン (`MINIMAL_TERMINAL_PANE`。無ければアクティブペイン) があるタブのエディタペインのうち **最後にフォーカスしたもの** (フォーカス履歴 `Workspace::editor_mru`。一度もフォーカスしていなければタブ内の最初のエディタ。別タブのエディタは対象外) のバッファを要求ファイルに入れ替える (新規ペインなし)、(c) そのタブにエディタが 1 つもなければ `editor.open_split` (auto|right|down|left|up、既定 auto。left/up は新エディタが呼び出しペインの左/上 = `Node::split` の `before`) の向きで呼び出し元ペインに分割して新規エディタを開く (ペインが既に無ければアクティブペイン)。**auto**: 呼び出しペインの祖先に「子が左右に並ぶ分割」(= 縦の境界線で区切られたペイン群。`Axis::Horizontal`) が 1 つでもあれば、呼び出しペインを上下に分割して **下側** にエディタを開く (これ以上横幅を狭くしない)。無い (分割なし / 上下の分割のみ) なら右。right/down は常にその向き。「縦に分割している」は「左右に並んだペイン (縦線で分割)」の意味に解釈する。向きは 1 リクエストにつき最初の分割で 1 回だけ決め (`OpenJob.axis`)、2 つ目以降は同じ向きで前のエディタに続けて分割する (auto で下なら 1 つ目の下に続く。連鎖分割。同一ファイルの重複は無視)。純粋な判定は `src/ui/openplan.rs` (`pick_target` / `decide` / `split_axis`)、祖先の走査は `Node::in_side_by_side`。入れ替え (`EditorPane::replace_file`): バッファ・パス・ディスク記録 (外部変更の監視対象)・シンタックス言語・タイトル・スクロール/検索状態を新ファイルに更新し、undo/redo 履歴は破棄。セッション保存は常に現在のパスを書くので復元対象も新ファイルになる。入れ替え対象に未保存の変更がある場合は未保存確認ダイアログ (「保存して入れ替え (Enter) / 保存せず入れ替え (D) / キャンセル (Esc)」) を出し、その間 mt-edit は応答待ち。キャンセル・保存失敗 (無題バッファは保存先未定のため失敗扱い、外部変更の衝突含む)・別のダイアログが既に開いている場合は何も入れ替えず `{"ok":false,...}` を返す (mt-edit は終了コード 1 とメッセージ)。2 つ目以降のファイルはダイアログ後に続けて開く。`+行` はカーソルをその行頭へ。確認ダイアログ/プロンプト表示中は開くがフォーカスは奪わない。
- **`--here`** (IPC `open` の `here: true`。`split` と併用不可、`parse_request` が拒否。mt-edit も終了コード 2): 1 つ目の新規ファイルを呼び出し **ターミナルペインそのもの** に表示する (`Workspace::open_files` の `here` → `OpenJob.here`)。ツリー上の `Pane::Term` リーフを新しい `Pane::Edit` に差し替え (`Workspace::cover_term` / `swap_leaf` / `Node::replace_leaf`。位置・タブのアクティブ・ペイン数は不変、タブの最大化状態は解除)、元のターミナルは `Workspace::covered` (エディタ id → ターミナル) に生きたまま保持する (PTY・履歴・実行中プロセスはそのまま)。エディタペインが閉じると `close_pane` → `uncover_term` が同じ位置にターミナルを戻してフォーカスする (`--wait` の応答は通常どおり閉じた時点)。裏のシェルが先に終了したら `covered` から外すだけで、エディタを閉じるとペインごと閉じる。エディタがタブ/グループごと閉じられたら `drop_orphan_covered` が裏のシェルを `shutdown` する。呼び出し元がターミナルでない/見つからない場合は通常の動作 (再利用/分割)。(a) 同一ファイルが開いていればフォーカスのみ。`covered` のターミナルは `all_panes()` に含まれないため、セッション保存の対象外 (エディタのファイルとして保存・復元)。2 つ目以降は前のエディタに続けて分割。
- **`--split DIR`** (`--split=DIR` 可。IPC `open` の `split` フィールド、`right|down|left|up` 以外は拒否): `Workspace::open_files` の `forced` (ファイルツリー右クリックと共通)。その 1 回だけ `editor.open_split` を無視し、(b) の入れ替えを行わず常に呼び出しペインの指定側へ新規分割する。(a) 同一ファイルが開いていればフォーカスのみ。2 つ目以降は従来どおり前のエディタに続けて同じ向きで分割。
- **`--wait`**: ペイン/タブ/グループが閉じられた時点 (保存して閉じる・破棄して閉じる どちらも)、または **ペインが別のファイルに入れ替えられた時点** で、そのファイルは閉じられた扱いで `closed` を返し 0 終了 (入れ替えで置き換えられたファイルを待っていた別の `mt-edit --wait` も 0 で終了する。`Waiters::release`)。新しく開いたファイルへの `--wait` は、そのペインが閉じる/さらに別ファイルに入れ替わるまで待つ。複数ファイルは全部閉じるまで。アプリ終了・接続切断は `closed` が来ないまま EOF になり、クライアントは 3 で終了。終了コード: 0 成功 / 1 接続失敗・拒否 / 2 使い方 / 3 待機中の切断。
- 配置: `cargo build --release` で `target/release/mt-edit` ができる。`.app` ではアプリ実行ファイルと同じ `Contents/MacOS/` に置く (`scripts/bundle.sh` が配置)。

### `$EDITOR` 連携
- `editor.set_editor_env` (既定 false)。true のとき、新規ターミナルペインのシェルに `EDITOR` / `VISUAL` = `mt-edit --wait`。`terminal.env` に明示された `EDITOR` / `VISUAL` はそちらを優先 (片方だけ明示ならもう片方だけ補う)。

### `startup:` のエディタ指定
- 仕様は `docs/startup-spec.md` の「エディタペイン」。

## 段階2-b (実装済み): 検索・置換とシンタックスハイライト

### 検索・置換 (`src/editing/search.rs` = 純粋ロジック、UI は `editor.rs` の `render_bar` など)
- `Cmd+F` でペイン下部にインライン検索バー (行高 + 8px、置換欄を出すと 2 行)。`Cmd+Opt+F` で置換欄つき。`Esc` で閉じる。`Cmd+G` / `Cmd+Shift+G` で次/前 (バーが閉じていても、エディタにフォーカスがあれば開いて移動)。検索欄の `Enter` / `Shift+Enter` も次/前。トグル: `Cmd+Opt+C` 大文字小文字 / `Cmd+Opt+R` 正規表現 / `Cmd+Opt+W` 単語単位 (バーのボタンも同じ)。置換欄 `Enter` = 現在の一致を置換して次へ、`Cmd+Opt+Enter` またはボタン = すべて置換。`Tab` で検索欄 ↔ 置換欄。
- キーボードの行き先: バーの入力欄にフォーカスがある間 (`SearchModel.field` が `Some`)、通常の文字入力 / IME (`replace_text_in_range`) / `Cmd+V` はバーの `LineInput` へ。バッファには届かない。本文をクリックすると `field = None` (バーは開いたまま)。バッファとバーは同じ `FocusHandle` / 同じ IME ハンドラを共有する。
- 選択範囲があれば (1 行・200 文字以内) 初期クエリ (正規表現モードならエスケープ)。クエリ入力ごとにインクリメンタルに、バーを開いた時 (または直近の明示的な移動) のカーソル位置以降の最初の一致を選択する (文書端で折り返し)。現在の一致 = 選択範囲と一致範囲が等しいもの。
- マッチは `regex` クレート (`RegexBuilder`: 大文字小文字は既定で区別しない、`multi_line`)。非正規表現はエスケープ。単語単位は `\b(?:…)\b`。空一致は無視。不正な正規表現は `SearchModel.error` に 1 行のメッセージを持ち (バーのカウント欄に赤で表示)、検索しない。
- 置換: 正規表現モードでは `Captures::expand` で `$1` / `${name}` を展開 (`$$` = `$`、`\n` `\t` `\\` を先に解釈)。非正規表現モードは文字列そのまま。一致の上に選択が無いときの `Enter` は「次へ」だけ。単独置換は 1 回 = 1 undo グループ (`Buffer::replace_range`)、すべて置換は `Buffer::replace_many` で全件が **1 つの undo グループ** (後ろから適用し、undo は逆順で復元)。
- 一致のキャッシュ: `SearchModel.refresh` が (クエリ, オプション, `Buffer::revision`) の変化時だけ、全文のコピーと一致リストを作り直す。画面描画のたびに `refresh` を呼ぶので編集に追従する。一致リスト (件数・`3/12`) は先頭 `MATCH_LIMIT` = 1000 件までで、超えると `1000+` / `?/1000+`。ハイライトは可視範囲だけを `Regex::find_at` で別に探すので 1000 件を超えても表示される。すべて置換は全件対象。巨大バッファでの全文コピーは編集 1 回ごとに発生する (上限は設けていない。GitHub issue で管理)。
- 配色: `theme.editor.search_match` / `search_current` (背景)。描画順は 一致 → 選択 → 現在の一致 → 文字。

### シンタックスハイライト (`src/editing/syntax.rs`)
- `tree-sitter` 0.27 + 言語別 grammar クレート。拡張子 (と `Gemfile` / `.zshrc` などのファイル名) から `Lang::from_path`。対応: Rust, Python, JavaScript (JSX), TypeScript, TSX, JSON, YAML, TOML, Markdown (ブロック + 行内 + コードフェンス), Bash, HTML, CSS, Go, C, C++, Java, Ruby, Terraform/HCL (`.tf` `.tfvars` `.hcl`、`tree-sitter-hcl`。同梱の highlight query が無いので `src/editing/syntax.rs` の `HCL_HIGHLIGHTS` が自前), Dockerfile (`tree-sitter-containerfile`。ファイル名 `Dockerfile` / `Dockerfile.*` / `*.dockerfile` / `Containerfile`、大文字小文字無視。`tree-sitter-dockerfile` 0.2 は tree-sitter 0.20 依存で 0.27 と共存できないため不採用)。**SQL は自前 lexer で対応** (`src/editing/sqllex.rs`、Jinja・BigQuery 含む。下の「SQL の字句解析」)。`tree-sitter-sequel` は rlib 13.5MB・バイナリ +約13MB のため不採用、`tree-sitter-sql-bigquery` は tree-sitter <0.23 依存で共存不可。
- SQL の字句解析 (`src/editing/sqllex.rs`, `Lang::Sql`): `Syntax` は `Engine::{TreeSitter, Lexer}` の enum。Lexer は `Buffer::revision` が変わるたびに全文 (`contents()`) を 1 回字句解析し、ソート済み・非重複の `(開始, 終了, Cat)` を保持する (増分化はしない。約 1MB で 15ms 程度 @release)。`highlights` は `partition_point` で可視窓の範囲だけを塗るので、窓が複数行コメントの途中から始まっても正しい。
  - 二層構造: Jinja (`{{ }}` `{% %}` `{# #}`) が外側。SQL の状態 (文字列/コメント/バッククォート識別子の中) は Jinja ブロックをまたいで保持され、ブロックの後で再開する。`{# #}` は区切りも含め全体 Comment。`{{ }}` `{% %}` の区切りは Punctuation、`{% %}` の先頭語と `if/for/in/not/and/or/...` は Keyword、`ident(` と `|` の後は Function、文字列・数値は String / Number、`true/false/none` は Constant。`{% raw %}` 〜 `{% endraw %}` の間は `{% endraw %}` 以外の Jinja を認識しない (中は普通の SQL)。未終端は EOF まで。
  - SQL: 大文字小文字無視の語表 (標準 SQL + BigQuery + PostgreSQL の和集合、`words()`)。`LEFT` `IF` `REPLACE` と型 `DATE` `TIMESTAMP` `ARRAY` `STRUCT` などは `(` が続けば Function、それ以外の `ident(` も Function。`"..."` は文字列、`#` / `--` は行コメント、`/* */` は入れ子なし、`'''` `"""` 三連引用符、接頭辞 `r b rb br` (r 付きはバックスラッシュ無効)、バッククォート識別子と `@param` は Variable。引用符 1 つの文字列/バッククォートは改行で終わる (閉じ忘れで以降が全部文字列色になるのを防ぐ)。
  - 色は既存の `Cat` を再利用 (テーマ/設定/スキーマの変更なし)。方言設定・言語上書き・Markdown フェンスの `sql` は未対応 (後続)。
- ハイライトは各 grammar クレート同梱の highlights クエリ (TypeScript は JS + TS、TSX は JS + JSX + TS、C++ は C + C++ を連結)。`tree-sitter-highlight` は使わない (旧ツリーを再利用する増分パースができないため)。`QueryCursor` を可視範囲の `set_byte_range` で実行し、キャプチャ名を `category_of` でカテゴリ (keyword / string / escape / comment / function / type / number / constant / variable / property / operator / punctuation / tag / attribute / heading / link / emphasis / strong / code) に分類する (ドット区切りは前方の名前へフォールバック、`_` 始まりは無視)。同じ範囲のキャプチャが重なる場合は、小さい範囲が優先、同範囲では `variable` が最弱、次に名前が具体的 (ドットが多い) ほうが優先、最後は後のパターンが優先 (grammar のクエリごとに first-wins / last-wins の流儀が違うため)。
- Markdown の層: ブロックツリー (`Lang::Markdown`) の `inline` ノード範囲を `set_included_ranges` に渡して inline grammar (内部の `Lang::MarkdownInline`、`tree-sitter-md` の `HIGHLIGHT_QUERY_INLINE` + `(strikethrough)`) を別パースし、`fenced_code_block` の `info_string > language` が `Lang::from_fence_name` で解決できる場合は `code_fence_content` 範囲をその言語で別パースする (最大 64 ブロック、1 ブロック 64KB まで)。描画時は block → inline → fence の順に塗り重ね、フェンスは範囲内をいったん無色にしてから注入言語の色で塗る。inline/fence の木は増分化せず、ブロック木を更新するたびに同じ 400ms の予算内で作り直す (`MdLayers::rebuild`)。ブロック木自体は従来どおり増分。テストで「編集を重ねた結果 = 新規パース」を検証。
- 増分パース: `Buffer` が全てのテキスト変更 (`splice`) を `TextEdit` (バイトとポイント) としてログし、`Syntax::update` が `Tree::edit` で旧ツリーに適用して旧ツリーを渡して再パースする。`Buffer::revision()` で変更を検出。パースは 400ms で打ち切り、失敗時はツリー無し (色が付かないだけ) で動作継続。1 回の描画でハイライトするのは最大 256KB。
- 色は `theme.editor.syntax.<カテゴリ>` (`config::SyntaxColors`)。カテゴリ無色 (`None`) は前景色。dark/light の themes/*.yaml が全カテゴリを持ち、埋め込み既定は dark。旧形式テーマ (そのレイヤーが foreground/background を指定し `theme.editor` が無い) は `derive_syntax_colors` が背景の明るさで dark/light の組み込みパレットを選ぶ。パレットは `config.rs` の定数で、テストが themes/*.yaml との一致を検証する。
- 設定: `editor.syntax_highlight` (既定 true)、`editor.syntax_max_bytes` (既定 1048576)。バッファがこれを超える間はツリーを破棄 (ハイライト無効) し、ステータスバーに `<言語> (highlight off: over 1 MB)`、通常時は `<言語>` を表示。拡張子で判定できないファイルはハイライトなし。
- 描画: 行ごとに文字単位のカテゴリキーを作り、`buffer::segments_keyed` がキーの変わり目でセグメントを分け、色を付ける。
- ビルド影響: 依存は `tree-sitter` + 17 grammar クレート + `regex`。クリーンな grammar 17 個のビルドは約 6 秒 (壁時計、M 系 Mac、並列) 、リリースバイナリ 26.0MB → 40.4MB (+14.3MB)。

## 段階2-c (実装済み): 外部変更・インデント・名前を付けて保存・セッション復元

### 外部でのファイル変更の検知 (`src/editing/diskwatch.rs`、UI は `editor.rs`、定期確認は `workspace.rs::watch_files`)
- 各エディタペインは、最後に読み込んだ/書き込んだ時点のディスク状態 `DiskRecord` (mtime・サイズ・内容ハッシュ) を持つ。`Workspace` が約 1 秒ごと (とウィンドウがアクティブになったとき) に全エディタの `poll_external` を呼び、`DiskRecord::check` で現在のディスクと比べる。
- 判定: mtime/サイズが同じ → 変更なし。違っても **内容ハッシュが同じなら変更なし** (touch)。内容が違う → `Modified`。ファイルが無い → `Deleted` (削除・移動)。パスが元々無かったバッファは、ファイルが現れるまで何も報告しない。自分の保存は、書き込み直後に `DiskRecord::after_io` で記録し直すので変更として扱わない。stat/読み込みが失敗したとき (権限など) は報告しない。
- 対処 (`diskwatch::decide`): 未変更バッファの `Modified` → 自動で再読み込み (`Buffer::reload_from`: カーソルの行/桁とスクロール位置を可能な限り保持、undo 履歴は破棄、シンタックス木は作り直し)。ステータスバーに「外部の変更を再読み込みしました: <名前>」を 6 秒表示。未保存の変更ありの `Modified` → 競合: ペイン上部に警告バー「ファイルが外部で変更されました」。`Deleted` → 警告バー「ファイルが削除または移動されました (保存すると再作成されます)」(未変更でも)。
- 警告バーの操作:
  - 競合: 「再読み込み (自分の変更を破棄)」→ 確認バー (Enter = 破棄して再読み込み / Esc = 戻る)。「自分の変更を保持」→ バーを閉じ、ディスクの現状を既知として記録する (この外部変更については以後警告せず、保存すると外部の変更を上書きする旨をステータスバーに表示)。その後さらに別の外部変更があれば再び警告する。
  - 削除/移動: 「保存して再作成」(= Cmd+S)、「閉じる」。保存で再作成すると警告は消える。ファイルが再び現れたら、未変更なら再読み込み、未保存なら競合バー。
  - 差分の表示は行わない (見送り)。
  - 競合/確認バーが出ている間は、そのペインの確認を止める。
- 保存時の確認: ディスク上の内容が最後の読み込み/書き込みと異なる (またはバーが競合状態) ときは、保存前に確認バー「ディスク上のファイルが外部で変更されています。保存すると外部の変更を上書きします」(Enter = 上書き保存 / Esc = キャンセル)。閉じるときの「保存」で確認が必要になった場合は、保存に失敗した扱いで閉じず、そのペインを表示して確認バーを出す。
- 内部の書き込みは従来どおり直接書き込み。

### Shift+Tab と複数行のインデント (`Buffer::indent_lines` / `outdent_lines`)
- 複数行にまたがる選択がある Tab は、選択がかかる全行の行頭に `editor.tab_width` 個の空白 (`insert_spaces: false` ならタブ 1 つ) を足す (空行は変えない)。選択が次の行の 0 桁目で終わるときはその行を含めない。単一行の選択や選択なしの Tab は従来どおり。
- Shift+Tab は選択行 (選択なしならカーソル行) から 1 段分を外す: 行頭がタブ文字ならそれ 1 つ、そうでなければ先頭の空白を最大 `tab_width` 個。外すものが無ければ何もしない。
- 1 回の操作 = undo 1 グループ。選択範囲はテキストに追従して維持される (範囲の始点が行頭にあるときは行頭のまま)。検索バーの入力中の Shift+Tab は従来どおりバー内の欄の切り替え。

### コメント切替 (`Cmd+/`、メニュー「Editor」›「Toggle Comment」、`editor_toggle_comment`)
- 対象は選択行 (選択なしならカーソル行)。選択が次の行の 0 桁目で終わるときはその行を含めない。1 回の操作 = undo 1 グループで、選択範囲は維持される (`Buffer::toggle_comment_lines`)。
- 記号は拡張子から決まる `Lang::comment_style`: `//` (Rust, JS/JSX, TS/TSX, Go, C, C++, Java)、`#` (Python, Ruby, Bash, YAML, TOML, Dockerfile, Terraform)、`--` (SQL。dbt の Jinja 入りも同じ)、行ごとに囲む `<!-- -->` (HTML, Markdown) と `/* */` (CSS)。JSON と言語不明 (無題・未対応拡張子) は何もせず、ステータスバーに控えめな通知だけ出す。
- 空白のみ・空の行は変えない。非空行がすべてコメント済みなら解除、1 行でも非コメントがあれば全非空行に付与する。
- 付与位置は対象の非空行の最小インデントの桁 (各行の先頭空白は保つ)。記号の後ろに空白 1 つ (`// foo`)。囲む形式は `<!-- foo -->` (末尾の空白は閉じ記号の外に残る)。解除は記号と直後の空白 1 つ (無ければ記号だけ)。
- 検索バーの入力中は何もしない。キーは `keybindings.editor_toggle_comment` で変更できる (既定 `cmd-/`)。

### 名前を付けて保存 (`Cmd+Shift+S`、メニュー「Editor」›「Save As…」)
- 既存のパス入力ミニプロンプトを再利用。初期値は現在のパス (無題は空)。`~` 展開・相対パス・IME は「開く」と同じ。
- `prompt::check_save_target`: 親ディレクトリが無い → エラー表示 (プロンプトは閉じない)。ディレクトリを指定 → エラー。現在のパスと同じ → 通常の保存 (外部変更の確認つき)。別の既存ファイル → 「already exists - press Enter again to overwrite」で 2 回目の Enter で上書き。
- 保存に成功したらバッファのパスを新しいパスにし、タイトル・拡張子→シンタックスの判定・外部変更の監視対象が新しいパスに切り替わる (undo 履歴・カーソルは維持)。失敗したら元のパスのまま。古いファイルは残る。

### 巨大ファイルのサイズ警告 (`src/editing/largefile.rs`)
- 設定 `editor.large_file_warn_bytes` (既定 20971520、0 = 無効、上限 1 TiB、不正値は項目単位で既定+警告)。判定 `largefile::exceeds(len, threshold)`: `threshold != 0 && len > threshold` (ちょうど同じなら警告しない)。サイズは `metadata().len()` (通常ファイルのみ。存在しない/ディレクトリは対象外) で、**読み込む前**に取得する。
- 対話経路 (確認ダイアログ `LargeState`。表示 = 「このファイルは XX.X MB です。開きますか? Enter=開く / Esc=キャンセル」。未保存確認と同じ見た目): パス入力欄 (`commit_prompt`: 入力欄を閉じてダイアログ、Enter で読み込み)、ファイルツリーと `mt-edit` (`open_files`: しきい値超のファイルは `Plan::Large` として読み込まずに計画へ入れ、`run_open_job` が順番が来たところでダイアログを出す。Enter で読み込んで `Plan::New` に置き換えて続行)。キャンセル/別ダイアログが開いている場合は `Reply::err("not opened: cancelled ...")` (mt-edit は終了コード 1、`--wait` も終了。ファイルツリーは通知しない)。
- **順序** (mt-edit の入れ替え): サイズ確認 → 未保存の確認。サイズ確認はエディタに触れる前に行い、キャンセルなら未保存エディタは何も変わらない。複数ファイルは順に 1 件ずつ確認。
- 非対話経路: セッション復元 (`Node::replace_large`) と `startup:` の `editor:` (`startup_editor`) は確認せず、しきい値超を開かずに同位置のターミナルに置き換える (ファイルのあるディレクトリが存在すればそこ)。ステータスバー「大きいため開きませんでした: <パス>」(`largefile::skipped_notice`)、stderr にも警告。
- 外部変更の自動再読み込み (`EditorPane::poll_external`): `Action::Reload` の前にサイズを確認し、超えていれば再読み込みせず `Banner::TooLarge` (「再読み込み」/「このまま」) とステータスバー通知。バー表示中は定期確認を止める。手動の「再読み込み」は確認なしで読む。
- シンタックスハイライトは `editor.syntax_max_bytes` (1 MB) による自動無効のまま (別機構)。

### ファイルツリーから開く (`docs/filetree-spec.md`)
- `mt-edit` の「開く」処理は `Workspace::open_files(files, anchor, wait, reply)` に共通化した。`handle_ipc` はこれを呼ぶだけで、ファイルツリー (`tree_open`) も同じ関数を使う (同一ファイル優先 → 最後にフォーカスしたエディタの入れ替え → 分割。基準 `anchor` = 現在選択中のグループのアクティブなタブのアクティブペイン)。エラー (UTF-8 以外など) は `reply` 経由でステータスバーに表示する。

### セッション復元 (`src/pane/session.rs`、`workspace.rs::snapshot` / `restore_session`)
- 保存先は **常に** `~/.config/minimal-terminal/state/session.json` (`--config` / 環境変数で別の設定を使っても同じ)。一時ファイル (同じディレクトリ、`0600`) に書いて `rename` する原子的な書き込み。ディレクトリは無ければ作る。
- 保存タイミング: 終了時 (`Cmd+Q`・ウィンドウの閉じるボタン。未保存確認の後) と、状態が変わってから最大 `session.save_interval_secs` 秒 (既定 2) 後。実装は間隔ごとにスナップショットを作り、前回書いた内容と違うときだけ書き込む (カーソル移動・スクロールも状態に含まれる)。最後のペインを閉じて終了する場合は書き込まず、直前の保存が残る。
- 内容 (`version` = 1): グループ (名前・順序・選択中)、各グループのタブ (固定タイトル・選択中のタブ)、ペイン分割の木 (方向 `right`/`down`・各子の割合 `ratios`)、フォーカスしているペイン (葉の順の index)、ターミナルペイン = シェルの最後の作業ディレクトリ (macOS は `proc_pidinfo`。取得できなければ省略)、エディタペイン = ファイルのパス・カーソル (行/桁)・スクロール (`top`/`left`)。**未保存の内容は保存しない**。パスの無い (無題) エディタは、保存時にターミナルペイン (cwd なし) として記録する。折り返しは `editor.wrap` の全体設定でペインごとの状態ではないため保存しない。実行中のコマンド・スクロールバックは保存しない。`version` は 1 のまま、省略可能なフィールド `sidebar` (`groups`|`files`)・`filetree_expanded` (展開中ディレクトリの絶対パス、最大 500)・`sidebar_open` (bool)・`sidebar_width` (px。ドラッグで変えたときだけ。`SIDEBAR_WIDTH_MIN..MAX` に丸める。あれば `ui.sidebar_width` に優先)・`window` (`width`/`height`/`x`/`y`/`mode` = windowed|maximized|fullscreen。`session.restore_window` が true のときだけ書く) を追加した (無い古いファイルもそのまま読める。古いビルドは未知のキーを無視する)。`window` のサニタイズ: 幅/高さが非有限・0 以下なら `window` ごと破棄、`200x120`〜`16384` に丸める、座標が非有限・片方欠け・`±100000` 超なら位置だけ破棄。最大化/フルスクリーンのサイズ・位置は gpui の `WindowBounds::Maximized/Fullscreen(b)` の復帰用 bounds。選択中のグループ/タブ/ペインは従来どおり保存済みで、範囲外は丸める。
- Claude Code の再開 (`session.resume_claude`、既定 true): 保存時に各ターミナルペインの前面プロセスから claude を探し (`agent_icons::claude_session`)、`~/.claude/sessions/<pid>.json` の `sessionId` と `cwd` を `claude_session` / `cwd` として保存する (pid 不一致・`kind` が interactive 以外・UUID 以外の文字を含む id は無視。`bot run` のペインは対象外)。復元時はそのペインに `claude --resume <id>` を入力する。cwd が消えていたら `claude_session` も捨てる。起動時のフラグ (`--dangerously-skip-permissions` など) は引き継がない。
- 復元 (起動時、`startup:` が無く `session.restore` が true のとき): ファイルを読み、`version` を確認し、`Session::sanitize` で添字・割合・名前を補正 (1 子の split は畳む。ネストが深すぎる/ペインが多すぎる/グループが無い は不正)。存在しないファイルのエディタペインはターミナルに置き換え (ファイルのあるディレクトリが存在すればそこで開く、警告をステータスバーと stderr に出す)、存在しない cwd は既定の作業ディレクトリ。ペイン分割の割合は `window.columns/rows` からの見積もりのサイズで初期化 (`startup` の `ratio` と同じ。ウィンドウを復元したときは復元後のウィンドウサイズ (`window.bounds()`) から枠・タイトルバー余白・ステータスバーを引いたサイズ)。ターミナルペインの cwd は各ペインの値を `session::effective_cwd(saved, terminal.working_directory)` で解決する (取得できなかった/消えたディレクトリは `terminal.working_directory`、無ければシェルの既定)。
- ウィンドウの復元 (`session.restore_window`、`main.rs::restored_bounds` + 純粋関数 `session::fit_window`): `session::enabled()` かつ `restore_window` のときだけ起動前にファイルを読み、`window_options.window_bounds` に反映 (無ければ従来の `columns x rows` + `TITLEBAR_INSET` で中央)。画面 (`cx.primary_display()` を先頭に `cx.displays()` の `visible_bounds`) のうち重なりが最大のものを選び、つかめる分 (幅 min(100, w) × 高さ min(60, h)) 見えなければ位置を破棄 (主画面中央)、はみ出しは画面内に寄せ、画面より大きければ縮める。画面が取れなければ大きさのみ。保存は `snapshot` が `window.window_bounds()` を整数ピクセルに丸めて含め、既存のデバウンス保存 (間隔ごとに前回と比較して違うときだけ書く) に乗る。復元サイズはウィンドウ全体で、ターミナルの桁・行は各ペインが描画時に実サイズから再計算する (columns x rows に固定されない)。**`startup:` 設定時はウィンドウ状態も復元しない** (`enabled()` が偽。判断: startup は起動時の見た目を宣言するため)。
- 失敗時: ファイルが壊れている/JSON でない/`version` が違う/構造が不正のとき、警告 (ステータスバー + stderr) を出して従来どおり 1 グループ 1 タブで起動し、元のファイルは `session.json.bad` に退避する (そのまま上書きされないように)。ファイルが無いときは何も言わず通常起動。
- `startup:` が設定されているときは **startup が優先**され、復元は行わず、**保存も行わない** (`session.json` には触れない)。`session.restore: false` のときも読み書きしない。判定は `session::enabled()` (リロードで切り替わる。`startup` は起動時の値のまま)。
- 複数インスタンスが同時に動くと、同じ `session.json` を最後に書いたものが勝つ (ロックなし)。

## Markdown プレビュー (issue #42 第1段階)

Markdown ファイル (`Lang::Markdown` と同じ判定: `md` / `markdown` / `mdx`) で、編集表示とプレビューを同じペイン内で切り替える。

- 操作: ペイン左上の「Preview」/「Edit」ボタン、`Cmd+Shift+V` (`keybindings.editor_toggle_preview`)、メニュー「Editor」›「Toggle Markdown Preview」。Markdown 以外のファイルではボタンを出さず、ショートカットは通知のみ。
- 描画: セルグリッドの装飾ではなく、別の gpui 要素ツリー (縦スクロールの列) を編集の行描画の代わりに表示する (`src/editing/markdown_view.rs`)。パースは `pulldown-cmark` (default features なし。`src/editing/markdown_preview.rs` が純粋なブロックモデルに変換)。
- 状態の保持: バッファ・カーソル・選択・スクロール位置・undo は一切触らない (表示だけを切り替える)。プレビュー中はテキスト編集・検索・貼り付けなどを無効にし、スクロールだけを受ける。戻すと編集前と同じ位置から続けられる。
- 未保存の編集を反映する (ディスクではなくバッファから描画する)。ファイル監視 (diskwatch) には関与しないので競合しない。
- 対象: 見出し、段落、太字・斜体、ネストしたリスト、引用、リンク (色+下線。開く操作はなし)、インラインコード、水平線、コードフェンス (`Lang::from_fence_name` でシンタックスハイライト。未対応言語は無着色)、表 (列寄せ対応)、チェックボックス (☑/☐)、取り消し線。画像と生 HTML は文字として表示 (`[image: url]`)。
- 色はテーマ (前景・背景・`editor.syntax`) から導出し、ダーク/ライトの両方で読める。
- 性能: 表示中だけ描画し、バッファのリビジョンが変わらない間はパース結果を使い回す。2000 行を超えるコードフェンスはハイライトしない。
- コピー: プレビュー上でドラッグして文字を選択し、`Cmd+C` でコピーできる。ダブルクリック=単語、トリプルクリック=段落/コード1行、`Shift+クリック`=範囲拡張、`Cmd+A`=全選択、ペインの上下端 (24px 以内) までドラッグするとスクロール (ペインの外ではイベントが届かないため端の手前で判定する)。選択は段落・見出し・表のセル・コードの各行を「1 行のかたまり (run)」として文書順に並べ、`StyledText` のレイアウトでヒットテストする (`src/editing/markdown_view.rs` の `Runs`)。コピー結果は表示テキスト (Markdown 記号なし) で、かたまりの間は改行で区切る。バッファのリビジョンが変わる/プレビューを切り替えると選択は解除する。貼り付け・切り取りはプレビューが読み取り専用なので無効のまま。
- 範囲外: 画像の描画、スクロール同期 (分割ビュー自体は下の「分割表示」)、プレビュー上での編集、エクスポート。
- Mermaid (第2段階): ` ```mermaid ` フェンスを図として表示する。`mermaid-rs-renderer` (MIT、純 Rust、default features なし) で SVG にし、gpui の画像 (SVG) として描く。描画はバックグラウンドスレッドで行い、ソースのハッシュをキーにペイン内でキャッシュする (同じ図は再描画しない)。描画中はコードブロックを出し、完了で図に差し替える。構文エラーなどで失敗したら、コードブロックのまま下に小さな控えめな文字で理由 (`Mermaid: …`) を出す。図は白背景で描かれる (テーマには追従しない)。

## Markdown 分割表示 (issue #46 第1段階)

Markdown ファイルで、編集 (左) とプレビュー (右) を同じペインに並べる。スクロール同期は第2段階 (下記)。

- 操作: ツールバーの「Split」ボタン (Preview/Edit ボタンの右、`SPLIT_BTN_X`)、`Alt+Cmd+V` (`keybindings.editor_toggle_split`)、メニュー「Editor」›「Toggle Markdown Split Preview」。Markdown 以外ではボタンを出さず、ショートカットは通知のみ。
- 状態: `EditorPane.split` (希望) と `split_active()` (希望 かつ `preview` でない かつ ペイン幅 ≥ `SPLIT_MIN_W` 640px かつ Markdown)。`preview` (プレビューのみ) とは排他 (片方を入れるともう片方が切れる)。
- 配置: 編集側の幅は `edit_w()` (有効時はペイン幅の 1/2)。`text_cols` と縦/横スクロールバーの軌道は `view.width` ではなく `edit_w()` を使う。右半分は `render_preview(split=true)` が絶対配置で重ね (背景は不透明のテーマ背景、左に境界線)、上端は `banner_h()` (ツールバー + ファイル変更バー)、下端は検索バーの高さ。ツールバー行 (`TOOLBAR_H`, #57) はそのまま全幅で確保し、ボタンは左上に並ぶ (#45)。
- 反映: プレビューはバッファのリビジョンをキーにしたパース結果を使い (未保存の編集を含む)、入力ごとに再パースする。
- 入力の振り分け: マウス/ホイールは位置 (`in_split_preview`) で左右に振り分ける。右側ではドラッグ選択+`Cmd+C` (選択があるときだけプレビューの文字をコピー、なければ編集のコピー)。キー入力・IME・検索・undo は常に編集側。右側のスクロールは独立。
- 狭いとき: 幅が足りないと編集だけを表示し (希望は保持)、ツールバーのファイル名の右に「· pane too narrow for split」を小さく出す。
- 分割を閉じても、バッファ・カーソル・スクロール・undo には一切触らない。別ファイルに差し替えたとき (`reset_preview`) は Markdown でなければ解除する。
- スクロール同期 (第2段階): 編集 → プレビューの一方向。`sync_preview_scroll` が「編集側の先頭行 / 最大先頭行」の割合をプレビューのスクロール量に掛けて設定する (ブロックと元の行の対応は持たない近似。表やコードが多いと行ずれがある)。編集スクロール・リビジョン・プレビュー高さのいずれかが変わったときだけ適用する (`sync_key`)。カーソル移動は `reveal_cursor` で編集の先頭行が動くので追従する。プレビューを手で動かした位置は次に編集側が動くまで保持。
- 性能: 毎入力の再パースは 12000 行 / 4000 ブロックで約 13ms (debug, `parse_thousands_of_lines_is_fast`)。2000 行超 (`DEBOUNCE_LINES`) では分割中の再パースを `REPARSE_MS` (120ms) に 1 回に間引き、その間は前のブロックを表示して落ち着いたら再描画する。要素ツリーの構築 (描画) コストは未計測。
- 未検証: 実機 (GUI) での見た目・操作・数千行での入力レスポンス。ロジックの単体テストは `edit_w` 等が gpui に依存するため無し。

## 段階2 の残り (未実装・仕様案)

mt-edit / `$EDITOR` / startup のエディタ指定は「段階2-a」、検索・置換とシンタックスハイライトは「段階2-b」、外部変更・インデント・名前を付けて保存・セッション復元は「段階2-c」で実装済み。

| 項目 | 方針 |
|---|---|
| ファイルドロップ | ウィンドウ/ペインへのファイルドロップでエディタペインを開く。ターミナルペインへのドロップはパス貼り付け (現状維持)。 |
| 複数カーソル | `Cmd+クリック` / `Cmd+D` (次の一致を追加)。 |
| LSP | 診断・補完・定義ジャンプ。別プロセスの language server を stdio で接続。 |
| その他 | 自動インデント、保存の原子化 (一時ファイル+rename)、`Cmd+Z` 後の未保存表示の細分化、大きなファイルの遅延読み込み (サイズ警告のみ実装済み。上記)、外部変更の差分表示、未保存バッファの復元。 |

## 未検証事項 (段階1)

GUI/IME を実機で操作した確認は未実施: 描画の見た目、IME 候補ウィンドウ位置、ドラッグ選択の端でのスクロール、折り返し表示、macOS メニュー、ウィンドウ閉じるボタンの確認ダイアログ。ロジック (buffer / prompt / config / ファイル読み書き) は単体テストで確認。

## 未検証事項 (段階2-b)

GUI は未確認: 検索バーの見た目/配置、IME (検索欄の変換中表示と候補ウィンドウ位置)、ボタンのクリック、Cmd+F/G 等のキーが実機で期待どおり届くか (`Cmd+Opt+文字` が gpui のキー表記と一致するか)、一致ハイライトの色、シンタックス色の見た目、大きなファイルでの体感速度。ロジック (検索・置換・undo グルーピング・正規表現と `$1`・拡張子判定・カテゴリ分類・増分パースが全文パースと一致すること・設定合成) は単体テストで確認。

## 未検証事項 (段階2-a)

実際の GUI・シェルでの確認は未実施: 実シェル内での `PATH` (rc ファイルが上書きする場合)・`EDITOR` の効き方 (`git commit` など)、`mt-edit` で分割して開いたときの見た目/フォーカス、`mt-edit` のエディタ再利用 (最後にフォーカスしたエディタの選択・未保存ダイアログ・入れ替え後の描画/シンタックス/外部変更検知)、`--wait` 中にペインを閉じたときの GUI 側の挙動、`.app` 起動 (Finder) での `Contents/MacOS` の PATH 追加、startup の `editor:` の実起動。ロジック (プロトコルの検証、パス解決、環境合成、設定合成、startup パース、mt-edit の引数、実ソケットでのサーバ⇔`mt-edit` 実バイナリの結合) は単体テスト/結合テストで確認。

## 未検証事項 (巨大ファイル警告)

実際の GUI では未確認: 確認ダイアログの見た目/Enter・Esc・クリック、パス入力欄・ファイルツリー・`mt-edit` (キャンセル時の終了コード 1 と `--wait`)・入れ替え時の「サイズ確認 → 未保存確認」の連続表示、セッション復元/`startup:` でのターミナル置き換えと通知、外部変更で巨大化したときのバー。ロジック (しきい値・0 で無効・境界値、設定の合成/不正値、復元時の置き換え、通知文) は単体テストで確認。

## 未検証事項 (段階2-c)

GUI は未確認: 警告バー/確認バーの見た目・配置とボタン、バーが出ているときのクリック位置 (テキスト領域の上端オフセット)、`Cmd+Shift+S` / Shift+Tab / Tab のキーが実機で期待どおり届くか、外部エディタで保存したときの自動再読み込み (実ファイル監視) とカーソル/スクロールの保持、ウィンドウをアクティブにしたときの再確認、実際の終了・再起動でのセッション復元 (分割比率の見た目、複数グループ/タブ、ターミナルの cwd 取得 (`proc_pidinfo`)、エディタのカーソル/スクロール位置、ウィンドウの大きさ/位置/最大化/フルスクリーンの実際の復元と複数ディスプレイでの補正、サイドバーの開閉・幅の復元、`auto` の分割向きの見た目)。ロジック (外部変更の判定・自分の保存の無視・内容が同じ touch の無視・削除/移動、再読み込み時のカーソル保持、インデント/解除の変換と undo 1 グループ・選択維持、名前を付けて保存のパス検証、`session.json` の直列化/検証/破損・バージョン違いのフォールバック/原子的書き込みと権限 0600/復元後の木の形の一致/存在しないファイルのターミナル置換、`session` 設定の検証と合成) は単体テストで確認。

## ファイル名の表示 (#78)
- エディタ上部のツールバー帯 (高さ 28px、既存の空き領域) の左側に、開いているファイル名を常時表示する (Markdown では Preview/Edit ボタンの右)。切り替え (`replace_file`) に追従する。
- 未保存 (`is_dirty`) のときは名前の左に `●` (theme.attention 色)。パス未設定は `Untitled`。
- 長い名前は中央を `…` で省略して先頭と拡張子を残す (`middle_ellipsis`)。ホバーでフルパスのツールチップ。

## ファイルタブ (#191)
1 つのエディタペイン (`Entity<EditorPane>`) に複数のファイルを持てる。アプリ全体のタブ・ペイン分割の仕組みは変えない。段階: ①複数バッファ・切替・閉じる (実装済み) → ②mt-edit/ツリー連携 → ③D&D → ④セッション復元。
- **持ち方**: ファイルごとの状態 (`Buffer`・path・top/left・`SearchModel`・`Syntax`・`DiskRecord`・banner・preview/split・preview キャッシュ) を `DocState` にまとめる。`EditorPane` の既存フィールドは常に*アクティブなファイル*のもので、`EditorPane::docs: Vec<Slot>` (`Slot { id, state: Option<DocState> }`、アクティブの `state` は `None`) に他のタブの `DocState` を持つ。タブ切替は `swap_doc` で両者を `mem::swap` するだけなので、描画・入力・検索・syntax には手を入れない。切替で捨てるもの: IME 変換中・ドラッグ・スクロールバーのつまみ・`widest` キャッシュ・プレビューの選択。
- **ID**: タブは安定した `id: u64` (`next_doc_id`) を持つ。ワークスペースは `Closing::FileTab(pane, doc_id)` でタブを指す。インデックスは使わない (並べ替え・閉じるでずれる)。
- **表示**: 2 つ以上のとき、ツールバー帯 (28px) のファイル名の代わりにタブ列 (`render_file_tabs`) を出す (1 つのときは従来のファイル名表示)。アクティブタブは濃い背景、未保存は `●` (theme.attention)、右に `×`。クリックで切替、`×` は `PaneEvent::CloseFileTab(id)` → `request_close(Closing::FileTab)`。帯の高さは変わらないのでテキスト領域の座標 (`banner_h`) は不変。
- **閉じる**: `Cmd+W` は、タブが 2 つ以上あるエディタでは*アクティブなタブだけ*を閉じる (`Closing::FileTab`)。最後の 1 つなら従来どおりペインを閉じる (`close_doc` が `TabClosed::LastOne`)。未保存なら既存の確認ダイアログ (保存/保存せず閉じる/キャンセル。保存は `save_dirty_docs`)。ペイン/アプリ/グループ/アプリのタブを閉じるときのダイアログは、全タブの未保存ファイルを列挙して全部保存する (`dirty_titles`)。閉じたあとのアクティブは右隣 (最後なら左隣、`filetabs::active_after_close`)。
- **外部変更**: `poll_external` は全タブを見る (非アクティブのタブは一時的に swap して `poll_active`)。バナーはタブごとに保持される。
- **`EditorPane::is_dirty`** は全タブの OR、タイトル・ステータスバーの `●` はアクティブのみ (`active_dirty`)。
- **②開き方 (実装済み)**: `Workspace::open_files` / `run_open_job` は、`Dest::Replace` (再利用するエディタが決まった) のとき `EditorPane::open_tab` で新しいファイルタブを足す (バッファの入れ替えと未保存確認は廃止。`replace_file` / `replace_editor` は削除。`OpenJob.replacing` と `replace_decided` はもう使われない)。同じファイルがどこかのファイルタブにあれば `Plan::Existing(e, key)` で `show_path` によりそのタブへ切替 (`editor_with` は `EditorPane::has_path` で全タブを見る)。`--split` / `--here` / 分割は従来どおり新しいペイン。
- **`--wait`**: `Waiters<(EntityId, u64)>` (ペイン, ファイルタブ id)。タブを閉じる (`Closing::FileTab`) と `waiters.release(&[(pane, doc)])`、ペインやタブ/グループ/アプリを閉じると `release_where` でそのペインの全タブ分を解放。複数ファイルの `--wait` は全部が閉じるまで待つ。
- パス入力 (`Cmd+O`、`PromptKind::Open`) は、開き先 (新しいタブ / 右 / 下 / 左 / 上) をその場で選ぶ操作なので従来どおり新しいペインで開く。
- **③D&D (実装済み)**: タブは `FileTabDrag { pane, id, name }` を `on_drag`、各タブが `on_drop::<FileTabDrag>` を受ける。`EditorPane::move_doc(from, to)` が `docs` を並べ替え (`Vec::remove` + `insert` で落としたタブの位置へ)、`filetabs::active_after_move` でアクティブを追従させる。別ペインのタブは受け付けない (`d.pane == pane`)。落とし先のタブは `drag_over` で左に線を描く。
- **④セッション復元 (実装済み)**: `session::Node::Editor` に省略可能な `tabs: Vec<EditorTab { path, view }>` を足した (`version` は 1 のまま。`skip_serializing_if = Vec::is_empty` + `#[serde(default)]` なので、古いファイルは `tabs` なしで読め、1 ファイルのときは従来と同じ形で書く)。`path`/`view` は常にアクティブなタブのもの (古い読み手・既存のチェックはそのまま動く)。保存は `EditorPane::tab_states` (パスのあるタブのみ。無題は復元不可なので省く) → `Node::editor_tabs`。復元は `build_restored` が先頭のファイルでペインを作り、残りを `open_tab` + `restore_view` で順に足し、最後に `show_path` でアクティブを戻す。読めないファイルのタブは stderr に警告して飛ばす。`replace_missing` / `replace_large` は存在しない・大きすぎるタブだけを落とし (`Node::prune_files`)、アクティブが落ちたら残りの先頭がアクティブ、全部落ちたら従来どおりターミナルに置き換える。

# TODO

今後のtodoはここに集約する。設計の元: YAML設定の提案書 (P0 = 実装済み)。

## 完了
- [x] P0: `config.rs` 新設、YAML読み込み (font / window / terminal / theme)
- [x] 設定パス解決 (`--config` > `MINIMAL_TERMINAL_CONFIG` > `~/.config/minimal-terminal/config.yaml`)
- [x] フォールバック方針 (ファイル無し/構文エラー/項目単位の不正値/未知キー警告)

- [x] 既定値を `config.example.yaml` に一本化し `include_str!` で埋め込み (`Config::default()` はその解釈結果)
- [x] 初回起動時、既定パスに config が無ければ埋め込み既定を書き出す (既存は上書きしない / 失敗は警告のみ / `--config`・環境変数の明示パスは書き出さない)
- [x] Tab/Shift-Tab をPTYへ送信 (gpui-base `Root` のフォーカス移動バインドを Terminal コンテキストで上書き、`terminal.rs::bind_keys`)
- [x] マウスドラッグ選択 (ダブルクリック=単語/トリプル=行)・選択ハイライト・Cmd+C コピー・Cmd+V ペースト (bracketed paste 対応)

- [x] タブバーを macOS Terminal.app 風に (全体を包む角丸ピル+選択タブのピル+右端の円形「+」、TAB_BAR_HEIGHT=48)
- [x] Cmd+, / メニュー「Settings…」で設定YAMLを TextEdit で開く (`open -a TextEdit`、失敗時 `open -t`。既定パスが無ければ既定を生成、明示パスが無ければ生成せず通知。保存後は mtime 監視の自動リロードで反映)

- [x] テーマ=設定プロファイル (テーマファイルは config.yaml と同スキーマ。優先順位: 埋め込み既定 < テーマ < config.yaml、キー単位マージ。旧形式テーマ・マップ直書き theme: は互換。相対パスは記述ファイル基準。初回は最小 config.yaml + 完全な themes/dark.yaml・light.yaml を生成。テーマファイルも自動リロード。仕様: `docs/theme-spec.md`)
- [x] 起動時レイアウト `startup:` (グループ/タブ/ペイン分割の木/固定タブ名/ペインごとの自動実行コマンド。起動時のみ適用、リロード時は「次回起動で反映」通知。テーマ/config 合成は既存ルール。仕様: `docs/startup-spec.md`)
- [x] 設定ドキュメントの自動生成 (docs/user/*.md を include_str! で埋め込み、起動時にバックグラウンドで `~/.config/minimal-terminal/docs/` へ書き出し。差分がある時のみ上書き、先頭に自動生成の注記、他ファイルは触らない。--config/環境変数に関わらず既定ディレクトリ。`src/docs.rs`。GUI起動での実機確認は未実施)
- 見送り: `mode: system` での OS light/dark 自動切替、テーマ選択UI/メニュー

## P1
- [ ] キーバインド設定 (`keybindings:`。アクション名→型の対応表が必要。`workspace.rs:30-39`)
- [ ] `terminal.cursor.style` (block/underline/beam) と `blinking` (描画側の実装も必要)
- [ ] `terminal.osc52` (disabled / copy_only / paste_only / copy_paste)
- [ ] `theme.active_pane_border` (アクティブペイン枠色、現状 `3b8eea` 直書き)
- [ ] `XDG_CONFIG_HOME` 対応
- [ ] 等幅でないフォント指定の検証 (`'m'` と `'i'` の advance 比較など)

## P2
- [ ] ステータスバー・タブ表示の書式 (`ui.tab_title_max_chars`、`ui.show_status_bar`)
- [ ] 特殊キーの送信エスケープ列の設定化
- [x] ウィンドウ透過 (`window.opacity` / `window.blur` / `window.background_image`)
- [ ] 埋め込みフォントの差し替え
- [ ] Cmd+1..9 のキー設定
- [ ] 256色パレットの上書き
- [ ] `kitty_keyboard`

## フェーズ2: 設定リロード
- [x] 手動リロード: Cmd+Shift+R / メニュー「Reload Config」(`ReloadConfig`)。既存の読み込みロジックを再利用 (`config::reload`)
- [x] 再読み込み失敗(読込/YAML構文エラー)時は旧設定を維持し、ステータスバー+stderrで通知。不正な項目は項目単位フォールバック+警告件数を表示
- [x] フォント/行高変更時のセル幅・グリッド再計算 (`TerminalPane::refresh_metrics`)
- [x] `config::get()` は `RwLock` + leak した `&'static Config` に変更 (API 互換)
- [x] 設定ファイルの自動リロード: mtime ポーリング(500ms)+安定確認のデバウンス。保存途中の壊れた内容は旧設定を維持 (`notify` は未使用)
- 即時反映: font.*, theme.* (色/ANSI/mode), window.opacity (0<->1 を跨がない変更), window.background_image
- 新規タブ/ペインから反映: terminal.shell/args/working_directory/env/scrollback (既存ペインはそのまま)
- **再起動が必要**: window.columns/rows (起動時ウィンドウサイズ), window.opacity の 1.0 <-> 未満 の切替 (ウィンドウ背景モード/タイトルバー/Root背景), window.blur。リロード時は旧値を維持し、ステータスバーで通知
- [ ] 必要なら `notify` + `notify-debouncer-mini` に置き換え (ポーリングで足りているので優先度低)
- [ ] 既存ペインの scrollback 変更反映
- [ ] キーバインド(`keybindings:`)のリロード (P1 のキーバインド設定が前提)

## 作業ディレクトリ
- [x] `terminal.working_directory` の既定を `~` (ホーム) に。Finder 起動 (cwd=/) 対策。`~` 展開対応、存在しないパスは警告してホームにフォールバック
- 分割ペイン(Cmd+D 等)も現状同じ設定値を使う (アクティブペインの cwd は引き継がない)。必要なら別途対応

## その他
- [x] タブバーは2タブ以上のときのみ表示、macOS風カスタム描画 (ホバーで×)。ウィンドウ高さはタブバー無し基準 (129x31)
- [x] タブグループ: 左サイドバー(200px、既定非表示)にグループ一覧・クリック切替・ダブル/右クリックで名前変更(Enter確定/Esc取消)・「+」で新規・ホバー×で削除(最後の1つは不可、削除時PTY終了)。タブバーは現在グループのタブ数(2以上)で表示。初期は「Group 1」1つ
- [x] サイドバー開閉ボタン(タイトルバー行、自前描画アイコン)。常に透明タイトルバー+上部28px行(背景 theme.background×opacity)。ウィンドウ高さに28pxを常に加算
- [x] キー: Cmd+Ctrl+S サイドバー開閉 / Cmd+Shift+N 新規グループ / Cmd+Option+↑↓ グループ切替 / Cmd+T は現在グループに新規タブ(メニューにも追加)
- 見送り: グループの永続化(再起動後の復元)、グループのキーバインド設定化、グループ/タブの並べ替え・タブのグループ間移動、名前変更のカーソル移動、グループ内最後のペイン終了時はそのグループを自動削除(最後の1つなら終了)
- [ ] `CHROME_HEIGHT` (`main.rs`、現状 ステータスバー24 の推定値) を実測化
- [ ] 設定項目ごとの単体テスト (`config::parse`)

## IME / サイドバー幅 (実装済み、実機未検証)
- [x] 日本語IME: `TerminalPane` に `EntityInputHandler` 実装 (`window.handle_input`)。未確定文字列はカーソル位置にインライン下線表示、確定は UTF-8 で通常入力としてPTYへ(bracketed pasteではない)、候補ウィンドウは `bounds_for_range` でカーソル位置に。特殊キー/Ctrl/Alt/Cmd は従来どおり `on_key_down` で処理 (`stop_propagation`)、通常文字は入力ハンドラ経由
- [x] ワイド文字: WIDE_CHAR は単独ランに分離し各文字をセル境界に固定 (フォールバックフォントの advance 差で崩れない)。カーソルが全角文字の2セルを覆う
- [x] サイドバーのグループ名変更でも IME 対応 (候補ウィンドウ位置は行位置からの概算)
- [x] サイドバー幅: 右端ドラッグ (col-resize, 140-400px クランプ)、既定は `ui.sidebar_width` (200)。ドラッグ後はその幅を実行中優先(リロードでも維持)、永続化なし
- [ ] IME: 未確定文字列の個別セグメント装飾(変換中の文節の太線など)、`text_for_range` による再変換/文脈取得は未対応
- [ ] IME: 未確定文字列が行末を超える場合の折返し表示 (現状は右端でクリップ)
- [ ] 幅判定 `char_cols` は簡易テーブル (絵文字の一部・結合文字は未対応。`unicode-width` 導入で置換可)
- [ ] 名前変更フィールドのカーソル移動(←→)・選択

## ユーザーが手入力したtodo
- [] また、終了時にいまのターミナルの状態(ウィンドウサイズ、タブグループ、タブの数やサイズ、開いてる数など)を保存して、再起動時に自動で全く同じ状態を再現したい。


## startup 関連の残課題
- [ ] 起動レイアウトの GUI 目視確認 (ratio の見た目、複数グループ/タブ、コマンド実行)
- [ ] 現在のレイアウトを `startup` として書き出す機能
- [ ] ratio を実サイズ基準で厳密に適用 (現状は window.columns/rows からの見積もり)

## ビルトインエディタ (仕様: `docs/editor-spec.md`)
- [x] 段階1: エディタをペインの一種類に (`Pane` enum、`src/buffer.rs` / `editor.rs` / `prompt.rs`)。新規エディタタブ `Cmd+Shift+E` / 右 `Cmd+Opt+E` / 下 `Cmd+Opt+Shift+E` (メニュー「Editor」)、パス入力ミニプロンプト (~展開・IME・Esc中止・新規ファイル・無題)、表示/移動/選択/入力/Undo-Redo/クリップボード/行番号/現在行/スクロール/折り返し、保存 `Cmd+S` (無題は保存先確認)、UTF-8のみ・LF/CRLF/BOM保持、未保存 `●` 表示、未保存のままペイン/タブ/グループ/アプリを閉じる際の確認ダイアログ、`editor:` 設定と `theme.editor` 配色、docs/user/editor.md (起動時自動生成の対象に追加)
- [ ] 段階1の GUI/IME 実機確認 (描画・IME候補位置・ドラッグ選択端スクロール・折り返し・メニュー・閉じるボタンの確認ダイアログ)
- [x] 段階2-a: シェルから開く `mt-edit` (第2バイナリ `src/bin/mt-edit.rs`、Unixソケット `ipc-<pid>.sock` 0600/親0700、`MINIMAL_TERMINAL_IPC` / `MINIMAL_TERMINAL_PANE`、`PATH` 先頭にアプリ実行ファイルのディレクトリ、呼び出し元ペインの隣に分割 (`editor.open_split`)、`+行`、`--wait`、既に開いていればフォーカス)
- [x] 段階2-a: `$EDITOR` 連携 (`editor.set_editor_env`、`EDITOR`/`VISUAL` = `mt-edit --wait`、`terminal.env` 優先)
- [x] 段階2-a: `startup:` のペイン/タブ定義で `editor: <path>` (`command` と排他、`~` 展開、相対は `terminal.working_directory` 基準)
- [ ] 段階2-a の実機確認 (実シェルでの PATH/EDITOR、`git commit`、分割表示、`--wait` 中にペインを閉じる、Finder 起動の `.app`、startup の `editor:`)
- [x] 段階2-b: 検索 `Cmd+F` / 置換 (インライン検索バー、`Cmd+Opt+F` 置換、`Cmd+G`/`Cmd+Shift+G`、大文字小文字/正規表現(`$1`)/単語、一致ハイライト・`3/12`・1000+ 上限、置換/すべて置換は undo 1 グループ。`src/search.rs`、仕様 `docs/editor-spec.md`)
- [x] 段階2-b: シンタックスハイライト (tree-sitter 0.27 の増分パース、17 言語、`theme.editor.syntax.<カテゴリ>`、`editor.syntax_highlight` / `syntax_max_bytes` で 1MB 超は自動無効。`src/syntax.rs`)
- [ ] 段階2-b の GUI/IME 実機確認 (検索バーの見た目・IME・ボタン・キーが届くか・ハイライト色・大きなファイルでの体感)
- [ ] 段階2: ファイルのドロップで開く
- [ ] 段階2: 複数カーソル / LSP

## エディタ: 細かい改善 (バックログ)
- [ ] シンタックス: SQL 対応 (`tree-sitter-sequel` はバイナリ +約 13MB のため見送り。軽量な grammar か feature 化を検討)
- [ ] シンタックス: Markdown の行内要素 (強調/リンク/コード、`tree-sitter-md` の inline grammar)・HTML 内 CSS/JS の入れ子 (injections)・shebang による言語判定・`.h` の C/C++ 判別
- [ ] シンタックス: Rust の演算子/数値の分類 (上流クエリは数値を `constant.builtin` にし `+` などは無色)、tree-sitter のパースを別スレッドに逃がす・編集直後の再パースが重い大きなファイルの扱い、1MB 超の可視範囲のみのハイライト
- [ ] シンタックス: 追加言語 (PHP / Kotlin / Swift / Lua / Zig / Dockerfile など) と、ユーザー定義の拡張子→言語マップ
- [ ] 検索: 編集のたびの全文コピー (巨大バッファで重い) を rope 直接検索に、検索履歴 (↑↓)・検索欄内の範囲選択/コピー、選択範囲内だけの置換、一致数の上限設定、バー幅が狭いときの折り返し
- [ ] 検索: 複数ファイル検索 / 置換、`Cmd+E` で選択範囲を検索語に、`Cmd+D` (複数カーソルと併せて)
- [ ] 外部でのファイル変更の検知 (再読み込み / 競合警告)
- [ ] Shift+Tab・複数行のインデント / インデント解除
- [ ] 自動インデント
- [ ] `Cmd+Shift+S` 名前を付けて保存
- [ ] 保存の原子化 (一時ファイル + rename)
- [ ] 大きなファイルの上限 / 遅延読み込み
- [ ] `unicode-width` による幅判定の改善 (エディタも `char_cols` を共用)
- [ ] `Cmd+Z` 後の未保存表示の細分化
- [ ] エディタ状態の startup 復元
- [ ] ファイルツリー
- [ ] ファイルドロップ
- [ ] 複数カーソル (`Cmd+クリック` / `Cmd+D`)
- [ ] LSP (診断・補完・定義ジャンプ)

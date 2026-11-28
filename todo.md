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

- [x] サイドバーのグループ名の左に AI エージェント CLI のアイコン (`src/agent_icons.rs`)。PTY のフォアグラウンドプロセスグループ (`tcgetpgrp` → `proc_listpids(PROC_PGRP_ONLY)` → `proc_pidpath` + `sysctl KERN_PROCARGS2`) を約 1 秒ごとにバックグラウンドで取得し、`ui.group_icons` のルール (素の文字列=実行ファイル名 / `args:` / `re:`) で判定。アクティブペイン優先。既定は claude (`claude` / `args:claude-code` / `/claude/versions/`) と antigravity (`agy` / `antigravity`)。`ui.show_group_icons` で ON/OFF。単色 SVG は文字色で着色、他の画像はそのまま。アイコンは `assets/icons/{claude,antigravity}.svg` (自作の簡易マーク。本物に差し替える場合は同名ファイルを置き換える)
  - [ ] 実際の名前の確認: Antigravity CLI はこの環境では `agy` (`~/.local/bin/agy`, v1.5.18) で確認済み。`antigravity` はコマンドとして見つからず (推測の別名として既定ルールに残している)。node 経由・他の配布形態の引数は未確認
  - [ ] `assets/icons/` に本物のアイコン (オーナー提供待ち)。PNG 等のカラー画像を組み込みにする場合は `BUILTIN_ICONS` を拡張 (現状は組み込み = SVG のみ。カラー画像は `icon: パス` で指定できる)
  - [ ] GUI 実機での見た目確認 (16px アイコンの位置・色・ライト/透過、複数ペイン)。ユーザー SVG/画像ファイルは再読込でキャッシュされない (差し替えはアプリ再起動)
  - [ ] Linux でのプロセス検出 (`/proc`)。現状 macOS のみ (他 OS はアイコンなし)

- [x] Claude Code スキル `minimal-terminal-config` (`skills/`、バイナリに埋め込み) と初回起動時のターミナル内インストーラ (`skills/install.sh`、`src/claude_skill.rs`)。`ai.claude_skill.install: ask|always|never`。~/.claude が無ければ何もしない・自作/編集済みは上書きしない・削除を尊重・失敗は警告のみ。`config skill install|uninstall|path|status|decline`、メニュー「Install Claude Code Skill…」。仕様: `docs/user/claude-skill.md`。GUI 実機でのタブ表示の確認は未実施
  - [ ] Linux/Windows の `~/.claude` 以外の場所 (Claude Code の設定場所) は未対応 (macOS 前提で `CLAUDE_CONFIG_DIR` / `~/.claude` のみ)
  - [ ] インストーラのタブがセッション保存に含まれる (次回起動は素のシェルタブとして復元される)。保存対象から外す
  - [ ] スキルの SKILL.md を `config` コマンドの出力 (`config skill show`) からも読めるようにする

## P1
- [x] キーバインド設定 (`keybindings:`。アクション名→キー文字列/リスト、null/[]で無効化、項目単位の警告+既定に戻す、重複キー検出。`src/keymap.rs`、既定は `themes/*.yaml`、一覧は `docs/user/keybindings.md`)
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
- [x] Cmd+1..9 のキー設定 (`select_tab_1`..`select_tab_9`)
- [ ] 256色パレットの上書き
- [ ] `kitty_keyboard` の設定項目化 (kitty keyboard protocol への対応自体は実装済み: `src/terminal.rs` で固定 `true`、Claude Code の Shift+Enter 用 #25。config.yaml から切り替える項目は未実装)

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
- [x] キーバインド(`keybindings:`)のリロード (`keymap::apply`: 自前のバインドだけ外して再登録、メニューのショートカット表示も更新)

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
- [x] また、終了時にいまのターミナルの状態(ウィンドウサイズ、タブグループ、タブの数やサイズ、開いてる数など)を保存して、再起動時に自動で全く同じ状態を再現したい。→ セッション復元として実装 (タブグループ/タブ/分割/cwd/エディタのファイルとカーソル)。ウィンドウサイズ・サイドバー開閉は未対応(上のバックログ参照)


## startup 関連の残課題
- [x] 既定の起動時グループ構成 (グループ「標準」= `~` のターミナル / 「設定」= 左: 設定ディレクトリのターミナル・右: 設定ファイルを内蔵エディタで開く) を `themes/dark.yaml`・`light.yaml` に追加。保存済みセッションが無い時だけ使い、あれば復元優先、ユーザー明示の `startup` は従来どおり復元より優先 (`Config.startup_is_default`)。startup のパスで `$HOME` / `${config_dir}` / `${config_file}` を展開。GUI 実機確認は未実施
- [ ] 既定 startup の GUI 実機確認 (初回起動で2グループ・「標準」選択、設定グループの右ペインで config.yaml が開く、--config 指定時のパス、2回目起動で復元)
- [ ] 起動レイアウトの GUI 目視確認 (ratio の見た目、複数グループ/タブ、コマンド実行)
- [ ] 現在のレイアウトを `startup` として書き出す機能
- [ ] ratio を実サイズ基準で厳密に適用 (現状は window.columns/rows からの見積もり)

## ビルトインエディタ (仕様: `docs/editor-spec.md`)
- [x] 段階1: エディタをペインの一種類に (`Pane` enum、`src/buffer.rs` / `editor.rs` / `prompt.rs`)。新規エディタタブ `Cmd+Shift+E` / 右 `Cmd+Opt+E` / 下 `Cmd+Opt+Shift+E` (メニュー「Editor」)、パス入力ミニプロンプト (~展開・IME・Esc中止・新規ファイル・無題)、表示/移動/選択/入力/Undo-Redo/クリップボード/行番号/現在行/スクロール/折り返し、保存 `Cmd+S` (無題は保存先確認)、UTF-8のみ・LF/CRLF/BOM保持、未保存 `●` 表示、未保存のままペイン/タブ/グループ/アプリを閉じる際の確認ダイアログ、`editor:` 設定と `theme.editor` 配色、docs/user/editor.md (起動時自動生成の対象に追加)
- [ ] 段階1の GUI/IME 実機確認 (描画・IME候補位置・ドラッグ選択端スクロール・折り返し・メニュー・閉じるボタンの確認ダイアログ)
- [x] 段階2-a: シェルから開く `mt-edit` (第2バイナリ `src/bin/mt-edit.rs`、Unixソケット `ipc-<pid>.sock` 0600/親0700、`MINIMAL_TERMINAL_IPC` / `MINIMAL_TERMINAL_PANE`、`PATH` 先頭にアプリ実行ファイルのディレクトリ、呼び出し元ペインの隣に分割 (`editor.open_split`)、`+行`、`--wait`、既に開いていればフォーカス)
- [x] 段階2-a: `$EDITOR` 連携 (`editor.set_editor_env`、`EDITOR`/`VISUAL` = `mt-edit --wait`、`terminal.env` 優先)
- [x] 段階2-a: `startup:` のペイン/タブ定義で `editor: <path>` (`command` と排他、`~` 展開、相対は `terminal.working_directory` 基準)
- [x] mt-edit のエディタ再利用 (案A): 呼び出し元タブで最後にフォーカスしたエディタのバッファを要求ファイルに入れ替え (undo 破棄・パス/監視/言語/タイトル/セッション追従)、同一ファイルが開いていればフォーカス優先、タブにエディタ無しなら従来の分割、複数ファイルは 2 つ目以降を連鎖分割、未保存は「保存して入れ替え/保存せず入れ替え/キャンセル」(キャンセル/保存失敗は mt-edit が終了コード 1)、入れ替えで置き換えたファイルの `--wait` は 0 で終了。従来は常に分割 (`src/openplan.rs`)
- [ ] mt-edit 再利用の GUI 実機確認 (最後にフォーカスしたエディタの選択、未保存ダイアログ、入れ替え後の描画/シンタックス/外部変更検知、`--wait` の入れ替え終了)
- [ ] 段階2-a の実機確認 (実シェルでの PATH/EDITOR、`git commit`、分割表示、`--wait` 中にペインを閉じる、Finder 起動の `.app`、startup の `editor:`)
- [x] 段階2-b: 検索 `Cmd+F` / 置換 (インライン検索バー、`Cmd+Opt+F` 置換、`Cmd+G`/`Cmd+Shift+G`、大文字小文字/正規表現(`$1`)/単語、一致ハイライト・`3/12`・1000+ 上限、置換/すべて置換は undo 1 グループ。`src/search.rs`、仕様 `docs/editor-spec.md`)
- [x] 段階2-b: シンタックスハイライト (tree-sitter 0.27 の増分パース、18 言語、`theme.editor.syntax.<カテゴリ>`、`editor.syntax_highlight` / `syntax_max_bytes` で 1MB 超は自動無効。`src/syntax.rs`)
- [x] シンタックス拡張: Markdown の行内要素 (`emphasis` / `strong` / `code` カテゴリ追加、リンク・画像・取り消し線) とコードフェンスの言語注入 (対応言語のみ)、Dockerfile 対応 (`tree-sitter-containerfile`、バイナリ +約 0.5MB・ビルド時間はほぼ変化なし)
- [ ] シンタックス拡張の GUI 実機確認 (Markdown の強調/コード/リンク/フェンスの色、編集中の落ち・重さ、Dockerfile の色、dark/light)
- [ ] 段階2-b の GUI/IME 実機確認 (検索バーの見た目・IME・ボタン・キーが届くか・ハイライト色・大きなファイルでの体感)
- [ ] 段階2: ファイルのドロップで開く
- [ ] 段階2: 複数カーソル / LSP

## エディタ: 細かい改善 (バックログ)
- [ ] シンタックス: SQL 対応 (`tree-sitter-sequel` はバイナリ +約 13MB のため見送り。軽量な grammar か feature 化を検討)
- [ ] シンタックス: Markdown の inline/フェンスの木の増分化 (現状は編集のたびに全作り直し)・太字/斜体のフォント装飾 (今は色のみ)・フェンス内言語の拡張 (info string の `{.rust}` 形式など)・Dockerfile の `RUN` 内シェルの入れ子ハイライト・HTML 内 CSS/JS の入れ子 (injections)・shebang による言語判定・`.h` の C/C++ 判別
- [ ] シンタックス: Rust の演算子/数値の分類 (上流クエリは数値を `constant.builtin` にし `+` などは無色)、tree-sitter のパースを別スレッドに逃がす・編集直後の再パースが重い大きなファイルの扱い、1MB 超の可視範囲のみのハイライト
- [ ] シンタックス: 追加言語 (PHP / Kotlin / Swift / Lua / Zig など) と、ユーザー定義の拡張子→言語マップ
- [ ] 検索: 編集のたびの全文コピー (巨大バッファで重い) を rope 直接検索に、検索履歴 (↑↓)・検索欄内の範囲選択/コピー、選択範囲内だけの置換、一致数の上限設定、バー幅が狭いときの折り返し
- [ ] 検索: 複数ファイル検索 / 置換、`Cmd+E` で選択範囲を検索語に、`Cmd+D` (複数カーソルと併せて)
- [x] 外部でのファイル変更の検知 (`src/diskwatch.rs`: 約1秒ごと+ウィンドウアクティブ時に確認。未変更は自動再読み込み(カーソル/スクロール維持)、未保存は上部の警告バー(再読み込み=確認つき/自分の変更を保持)、削除・移動は警告(保存で再作成)、自分の保存・同内容のtouchは無視、保存時にディスクが変わっていれば上書き確認)
- [x] Shift+Tab・複数行のインデント / インデント解除 (undo 1 グループ、選択維持、`tab_width` / `insert_spaces` 準拠)
- [ ] 自動インデント
- [x] `Cmd+Shift+S` 名前を付けて保存 (メニュー「Editor」にも。パス入力プロンプト再利用、親ディレクトリ検査・上書き確認、パス/言語判定/監視対象の切り替え)
- [ ] 保存の原子化 (一時ファイル + rename)
- [ ] 大きなファイルの上限 / 遅延読み込み
- [ ] `unicode-width` による幅判定の改善 (エディタも `char_cols` を共用)
- [ ] `Cmd+Z` 後の未保存表示の細分化
- [x] エディタ状態の復元 = セッション復元 (`src/session.rs`、`~/.config/minimal-terminal/state/session.json` 0600・原子的書き込み・`version`、終了時+`session.save_interval_secs` ごと、`session.restore`。`startup:` があればそちらを優先し復元も保存もしない)
- [ ] 段階2-c の GUI 実機確認 (警告/確認バーの見た目と操作、外部エディタでの保存・`git checkout` での自動再読み込み、Shift+Tab/Tab のキー、Cmd+Shift+S、実際の終了→再起動でのレイアウト復元(分割比率・複数グループ/タブ・ターミナル cwd・エディタのカーソル/スクロール))
- [x] `editor.open_split: auto` (既定): 呼び出しペインが左右に並んだ分割の中なら下側に開く。mt-edit / ファイルツリー共通。連鎖も同じ向き (`openplan::split_axis`)
- [x] セッション復元の拡張: ウィンドウサイズ/位置/最大化・フルスクリーン (`session.restore_window`、画面外補正 `session::fit_window`、`startup:` 設定時は復元しない)、サイドバー開閉・ドラッグ幅 (version 1 のまま後方互換)、ターミナル cwd の保存/復元/フォールバックのテスト
- [ ] 上記の GUI 実機確認 (実際のウィンドウ復元・最大化/フルスクリーン・外部ディスプレイを外した状態・`auto` の見た目)
- [ ] セッション復元の見送り: 未保存バッファ(無題を含む)の内容の復元、実行中コマンドの再実行、スクロールバックの復元、複数ウィンドウ/複数インスタンスの協調(現状は最後に書いたものが勝つ)、分割比率を実サイズで厳密に復元(現状は見積もりサイズから)、`session.json` の世代管理
- [ ] 外部変更の見送り: 差分表示(自分の変更 vs ディスク)、macOS の FSEvents 等によるイベント駆動の検知(現状はポーリング)、競合バーを出している間の追加変更の検知、マージ
- [ ] 複数ウィンドウ対応
- [x] ファイルツリー (サイドバー。仕様: `docs/filetree-spec.md`、モデル `src/filetree.rs`。`Groups | Files` 切替・`Cmd+Shift+B`・ルート `filetree.root` (auto=フォーカス中ペインの cwd / 固定パス)・`↻` `⌖` `◎` (更新/ペインに合わせる/Reveal)・ディレクトリ優先の名前順・遅延読み込み・`show_hidden` / `respect_gitignore` (`ignore` クレート) / `max_entries`・キー操作 (矢印/Enter/Esc)・アクティブなエディタのファイル強調・約2秒の mtime ポーリング更新・開く処理を `Workspace::open_files` に共通化 (mt-edit と同じ案A)・セッションに表示モード/展開状態を保存 (version 1 のまま後方互換)・`theme.filetree` 配色・docs/user/filetree.md)
- [x] ファイルツリーのルートを「表示するたび」に再計算 (`filetree.root: auto` のとき。Files 切替 / `Cmd+Shift+B` / 表示のままサイドバーを開く。取得不可は `terminal.working_directory` → HOME。ルート外の展開状態は捨てる。固定パスは不変。`filetree::root_on_show` / `Tree::retarget_root`)
- [x] 巨大ファイルのサイズ警告 (`editor.large_file_warn_bytes` 既定 20 MB・0 で無効。パス入力欄/ファイルツリー/mt-edit は確認ダイアログ、セッション復元と `startup:` は開かずターミナルに置き換え+通知、外部変更の自動リロードは超過時バー通知。mt-edit は サイズ確認 → 未保存確認 の順。`src/largefile.rs`)
- [ ] 巨大ファイル警告とルート追従の GUI 実機確認 (確認ダイアログの見た目/Enter/Esc/クリック、各経路 (パス入力欄・ツリー・mt-edit のキャンセル時の終了コード1と --wait・入れ替え時の連続ダイアログ)、復元/startup のターミナル置き換えと通知、外部変更で巨大化したときのバー、表示のたびにルートが現在のペインの cwd になること・展開状態の保持/破棄)
- [ ] ファイルツリーの GUI 実機確認 (切替/セグメントの見た目、行の選択・ダブルクリック・矢印キー、フォーカスの移動と Esc、Reveal のスクロール、アクティブファイル強調、dark/light/透過時の見た目、数千件ディレクトリの描画・スクロール、2秒ごとの更新、未保存エディタ入れ替え時の確認ダイアログ)
- [ ] ファイルツリーの見送り (バックログ): ファイルの作成/削除/リネーム、ドラッグ移動 (ツリー内/ペインへのドロップ)、複数ファイル検索との連携、ツリー内検索 (名前フィルタ)、複数ルート、ファイルアイコンの拡充、FSEvents によるイベント駆動の更新 (現状はポーリング)、`.gitignore` 変更の自動検知
- [ ] ファイルドロップ
- [ ] 複数カーソル (`Cmd+クリック` / `Cmd+D`)
- [ ] LSP (診断・補完・定義ジャンプ)

## ショートカット整備 (今回見送り・要検討)
- [x] 追加: Cmd+K クリア / Cmd+[ 前のペイン / Cmd+Shift+/ ショートカット一覧 / Cmd+H 隠す / Cmd+M 最小化 / Ctrl+Cmd+F フルスクリーン / Opt+←→・Opt+Backspace・Cmd+←→・Cmd+Backspace をシェルの行編集へ
- [ ] ターミナルのフォントズーム (Cmd+= / Cmd+- / Cmd+0)。font.size の一時上書きの仕組みが必要
- [ ] ターミナル内検索 (Cmd+F)、Cmd+A 全選択、Cmd+↑/↓ でスクロール・プロンプト間ジャンプ
- [ ] Ctrl/Shift+矢印・Home/End 等の xterm 修飾キー付きエスケープ列 (現状は修飾なしと同じ列を送る)
- [ ] キーのコード (複数ストローク `cmd-k cmd-c`) と `keybindings:` のコンテキスト指定 (ターミナル/エディタ別の任意条件)
- [ ] エディタの移動・削除系キー (Cmd+←/→, Opt+Backspace 等) の設定化
- [ ] Cmd+Ctrl+S 等、ほかのアプリと被りやすいキーの再検討、Cmd+N (新規ウィンドウ) は単一ウィンドウのため未対応
- [ ] IME 変換中のアプリ操作ショートカット (Cmd+W 等) の挙動は実機未確認

## AI 向け設定 (docs/ai-config.md)
- [x] 設定構造体 (`src/schema.rs`, serde + schemars) から `config.schema.json` を生成 (リポジトリ直下 + 起動時に設定ディレクトリへ書き出し)。初回 config.yaml / themes に `# yaml-language-server: $schema=...` を付与
- [x] `minimal-terminal config validate / show --resolved / keys / actions / path / schema` (GUI を開かない、`--json` 対応)
- [x] `docs/ai-config.md` (項目表は `config keys --markdown` と同じメタデータから生成)。ずれ防止テスト: `schema::tests::generated_files_are_current` ほか (更新は `UPDATE_GENERATED=1 cargo test generated_files_are_current`)
- 見送り: `config set` / `config get` (値を書き換えるコマンド。コメント保持の YAML 編集が必要)、`config.d/` 方式の上書きファイル、制御用ソケット / MCP サーバー経由の設定変更
- [ ] `config validate` の行・列はキーの位置まで (値の位置・テーマファイル由来の警告は位置なし)
- [ ] `config show` で不正値により既定に戻った項目の `origin` が `config` のままになる (警告は出る)

## テーマ管理 (themes/builtin)
- [ ] `themes/builtin/` から消えた (リポジトリで削除・改名された) 組み込みテーマの掃除: ユーザーが手で置いた物と区別が付かないため現状は削除しない。管理ファイルの印 (先頭の注記) 付きだけ削除する、`builtin/.manifest` に書き出した名前を持つ、`config themes` で「孤立した builtin」を表示する、のいずれかを検討

- [x] ファイルツリー表示中、`filetree.root: auto` ならフォーカス中ペインの cwd 変化 (`cd`) に追従 (2 秒ポーラー `watch_tree` から `refresh_root_on_show` を呼ぶ。cwd はプロセスの cwd 取得なのでシェル側設定 (OSC 7 等) は不要。固定 root は追従しない)
  - [ ] GUI 実機確認: ツリー表示中に `cd` → 約 2 秒以内にルート更新、固定 root では不変、展開状態が新ルート外なら破棄

## 組み込みテーマ追加 (solarized-dark/light, gruvbox-dark/light, dracula, nord, tokyo-night, dark-glass)
- [x] `themes/*.yaml` に追加 (build.rs が自動で埋め込み)。全テーマが `validate_text` でクリーン / 必須キー網羅を単体テストで確認
- [ ] GUI 実機確認 (実装担当は GUI を起動して見た目を確認できなかった): 各テーマで `theme: <name>` → Cmd+Shift+R。ターミナルの ANSI 16 色 (`ls --color`, `htop`)、エディタの構文色・選択・検索ハイライト・現在行、サイドバー/ファイルツリーの可読性
- [ ] dark-glass: 透過 0.6 と blur (再起動後) の見た目。背景画像と併用した時の可読性
- [ ] gruvbox-light の ANSI black/white (0, 7, 8, 15) と、各テーマの editor.selection / search_* (公式値が無く近い色から決めた) の見え方

## ターミナル: 選択時に先頭 1,2 文字が隠れる (Nerd Font アイコン付き ls)
- [x] run 分割を純粋関数 `build_runs` に切り出し、PUA/Nerd Font アイコン・絵文字・ZWJ 等 advance が 1 セルと限らない文字は単独 run にして桁位置へ再アンカー (単体テスト追加)
- [ ] GUI 実機確認 (実装担当は GUI を起動できなかった): eza/lsd のアイコン付き `ls` 出力で、既定色ファイル名の選択/未選択で文字位置が動かないこと・先頭文字が隠れないこと。アイコンが幅広のフォントでアイコンが次セルに重ならないか (必要なら overflow 扱いを検討)。罫線 (`tree` の ├──) が単独 run 化されて崩れないか

## bot: サイドバーから新規セッション追加起動
- [x] 追跡を bot ごとに複数ペイン化 (`bot::PaneTracker`、単体テストあり)。Shift+クリック / 展開一覧の「＋ 新規セッション」で必ず新規起動
- [ ] GUI 実機確認 (実装担当は GUI を起動できなかった): 同じ bot を Shift+クリック / 「＋ 新規セッション」で2つ開く → `claude --name mt-bot-<name>-01` / `-02` で起動。通常クリックで直近に使ったセッションのタブをアクティブにする。サイドバー一覧の ● をクリックしても複製されずアクティブ化のみ、○ はクリックで resume。1つ閉じても ● のまま、両方閉じると ○。bot 削除で追跡が外れる

## bot: 専用グループ (実装済み・実機確認待ち)
- [x] サイドバーから起動した bot を bot ごとの専用グループに入れる (`Group.bot`)。GROUPS 一覧・グループ巡回・セッション保存から除外 (`docs/bot-spec.md` の「専用グループ」)
- [ ] GUI 実機確認 (実装担当は GUI を起動できなかった): BOTS 行クリックで専用グループへ切り替わり GROUPS に出ない / 同じ bot の2つ目はそのグループのタブになる / 最後のタブを閉じるとグループが消える / 通常グループが全部閉じても空のシェルグループが残りクラッシュしない / 再起動で bot グループが復元されない / 保存した `active_group` が通常グループ基準でずれない
- [ ] bot グループ選択中は GROUPS のどの行も選択状態にならない。BOTS 行を選択表示にするか、現在地の表示を足すか決める
- [ ] bot グループ表示中にファイルツリーからエディタを開くと、そのエディタも bot グループのタブになる。通常グループへ逃がすか決める

## bot UX 課題 (1〜4)
課題の元: 既存 bot (mt-dev) の使い勝手の整理。優先度は 1 → 3 → 4 → 2 の順で効く。

### 1. 状態が見えない
- [ ] ●/○ が「サイドバー起動のペインが開いているか」しか表さない。claude の状態 (応答待ち / 作業中 / 停止) を出せるか検討する。候補: PTY の出力有無、フォアグラウンドプロセス (`agent_icons.rs` の仕組み) の流用、claude の hooks (`Notification` / `Stop`) でステータスファイルを書かせる
- [ ] 端末から打った `bot run` が追跡対象外で、動いていても ○ のまま。IPC `term` に bot 名を載せて追跡に加えるか、対象外であることを表示で示すか決める
- [ ] 過去セッションが `--name mt-bot-<name>[-NN]` の一致だけで判定され、`/rename` 済み・`--name` 導入前・手動起動のものが一覧から消える。拾えない旨の表示、または別の手がかり (jsonl 内の cwd・先頭プロンプトなど) の追加を検討する
- [ ] 受け入れ: 行を見るだけで「動いている / 待っている / 閉じている」が区別でき、一覧に出ない過去セッションがある場合にそれが分かる

### 2. 記憶が育ったかどうかが見えない
- [ ] mt-dev の `MEMORY.md` は雛形のまま、`memory/journal/` は空。AGENTS.md の運用 (1行1事実・日付付き・秘密なし) が守られているか確認する手段が無い
- [ ] 展開した一覧などに、MEMORY.md の行数・最終更新・journal の最新日を出す案を検討する
- [ ] `bot context` / `bot list` に、記憶の件数と最終更新を出す案を検討する (アプリ外でも確認できる)
- [ ] 受け入れ: bot ごとに「記憶が最後に更新された日」が一目で分かる

### 3. 設定・役割の編集導線が弱い
- [ ] サイドバーから SOUL.md / MEMORY.md / bot.yaml をエディタペインで開く導線を足す (行の右クリックメニュー、または展開一覧の先頭に項目)。create 時以外に開く手段が無い
- [ ] `bot.yaml` の `claude:` (model / permission_mode / extra_args) を編集した後は新しいセッションから反映される、という説明を `docs/bot-spec.md` と編集時の表示に入れる
- [ ] 受け入れ: パスを探さずに、2クリック以内で SOUL.md を開ける

### 4. 起動まわりの挙動が分かりにくい
- [ ] 通常クリックが「新規起動」か「開いているペインへ切替」かを、押す前に判別できない。ホバーのヒント、または切替時の通知を出す
- [ ] 新規セッションの Shift+クリックが見つけにくい。展開しなくても「＋」を行に出す案を検討する
- [ ] `--continue` 相当がサイドバーから出せない。展開一覧に「前回の続き」を置くか決める
- [ ] 専用グループ導入後、bot グループ選択中の現在地が分かりにくい (上の「専用グループ」節の項目と合わせて決める)
- [ ] 受け入れ: 初めて使う人がクリックの結果を予測でき、2つ目のセッションの開き方を説明なしで見つけられる

## ターミナル: Claude Code で長い出力をスクロールできない
実装済み (原因: ホイール処理が無く、描画も `display_offset` を無視していた): `on_scroll` で小数行を蓄積 → マウスモード時は SGR/X10 で PTY へ、alt screen+`ALTERNATE_SCROLL` は矢印キー、それ以外はスクロールバックを `scroll_display`。描画/選択は `display_offset` 対応、`Shift+PageUp/Down/Home/End` で遡り、入力で最下部へ。未確認: GUI 実機、遡り中の表示、選択ドラッグの端自動スクロール、scrollback 既定値の見直し。
症状: Claude Code (alt screen を使わず通常画面に出力し続ける TUI) で出力が画面を超えると、遡って読めない。
コード調査で分かったこと (`src/terminal.rs`): スクロールバック自体は有効 (`scrolling_history: terminal.scrollback`、既定 10000 行。`Cmd+K` で `scroll_display(Bottom)` / `clear_history`)。一方、**ホイール/トラックパッドのスクロールを処理する箇所が無く** (`on_scroll` / `ScrollWheel` / `display_offset` の参照なし)、スクロールバーも PageUp 等でのスクロール操作も無い。`pageup` は PTY へ `\x1b[5~` を送るだけ。つまり履歴は溜まるが、UI から動かす手段が実装されていない可能性が高い。

### 調査
- [ ] 実機で再現: 素のシェルで `seq 1 500` した後にホイール/トラックパッドで遡れるか。Claude Code 中は遡れるか。両者で差があるか確認する (差が無ければ「ターミナル全般で未実装」、あれば TUI 固有の原因)
- [x] `ScrollWheel` が terminal 要素に届いているか (イベントが親/子に奪われていないか) を確認する
- [ ] Claude Code の描画方式を確認する: alt screen か、通常画面への追記か。通常画面でも、画面を書き換える (カーソル移動・消去で再描画する) 方式だと、履歴に行が溜まらない場合がある。`TermMode::ALT_SCREEN` と `scrolling_history` への積まれ方を見る
- [ ] マウスモード (`MOUSE_REPORT_CLICK` / `SGR_MOUSE` / `ALTERNATE_SCROLL`) を TUI が要求したときの扱いを確認する。要求時はホイールを PTY へ送り、そうでなければ自前でスクロールするのが一般的な挙動

### 改善 (調査結果を受けて)
- [x] ホイール/トラックパッドでスクロールバックを遡る (`scroll_display(Delta)`)。慣性スクロールの小数行を蓄積して扱う
- [x] 遡っている間は alacritty が位置を保つ。キー入力で最下部へ戻る。(未: 遡り中の表示 = スクロールバー/「↓ 最新へ」)
- [x] alt screen でマウスモード無効のとき、ホイールを矢印キーとして PTY へ送る (`ALTERNATE_SCROLL`) か決める
- [x] マウスモード有効のとき、ホイールを PTY へ SGR で転送する (TUI 側のスクロールに任せる)
- [x] キーボード: `Shift+PageUp` / `Shift+PageDown` (と `Cmd+Home/End` 相当) でページ単位に遡る。現状 `pageup` は PTY 行き。TUI が使うキーとの衝突を避けるため修飾キー付きにする
- [ ] 選択とスクロールの両立: 遡った状態でも選択・コピーできる。ドラッグ中に端へ出たら自動スクロール
- [ ] `terminal.scrollback` が Claude Code の長い出力に足りるか確認する (既定 10000 行)。足りなければ既定値の見直し
- [x] 単体テスト: スクロール量の変換 (ピクセル → 行の蓄積、遡り中の出力で位置が保たれること) を純粋関数に切り出して検証する
- [ ] GUI 実機確認: 素のシェルと Claude Code の両方で、長い出力をホイール・キーボード・スクロールバーで遡れる / 末尾へ戻れる / 遡り中に出力が来ても位置が動かない

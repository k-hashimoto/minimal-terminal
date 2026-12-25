# ファイルツリー 仕様

サイドバーに「ファイルツリー」を追加する。サイドバー上部の切替で「グループ一覧」(既定)と「ファイルツリー」を切り替える。実装: `src/ui/filetree.rs`(モデル、GUI 非依存)、`src/workspace.rs`(描画・操作)、`src/ui/openplan.rs` + `Workspace::open_files`(エディタで開く共通ロジック)。

## 1. 表示と切替
- サイドバー最上部に `Groups | Files` のセグメント。クリックで切替(Files にするとツリーへフォーカス)。
- `Cmd+Shift+B` / メニュー「Toggle File Tree」: 閉じていれば開いて Files、Groups 表示中なら Files、Files 表示中なら Groups に戻す。
- サイドバーの幅変更・開閉ボタンは従来どおり(幅は共通)。透過時の背景はサイドバーと同じ。

## 2. ルート
- 設定 `filetree.root`: `auto`(既定)または絶対パス(`~` 展開可、相対は警告して `auto`)。
- `auto` のルート: フォーカス中タブのアクティブなターミナルペインの cwd(アクティブがエディタなら、同タブの最初のターミナル)→ `terminal.working_directory` → HOME → `/`(存在するディレクトリのみ採用)。固定パスが存在しなければ `auto` と同じ順で代替。
- ルートの再決定: 起動時、`⌖`、および `filetree.root` が `auto` のとき **ツリーを表示するたび**(サイドバーで Files に切替 = `set_sidebar_mode`、`Cmd+Shift+B` で出したとき、Files 表示のままサイドバーを開いたとき = `toggle_sidebar`)。表示時は `Workspace::refresh_root_on_show` → 純粋関数 `filetree::root_on_show(current, fixed_cfg, pane_cwd, work_dir, home, is_dir)`: 固定パス設定なら現在のルートのまま(再計算しない)、`auto` なら `resolve_root(None, ...)` で、フォーカス中タブのアクティブなターミナルペイン(エディタなら同タブの最初のターミナル)の「その時点の」cwd(`proc_pidinfo`)→ `terminal.working_directory` → HOME → `/`。ルートが変わるとき `Tree::retarget_root` が展開集合のうちルート配下(`starts_with`、パス要素単位)のものだけ残し、ツリーのキャッシュ・選択は破棄。`⌖`(`tree_sync_root`、`set_root`)と起動時は従来どおり展開集合を変えない。固定パス指定時は `⌖` で固定パスに戻る。設定リロードで固定パスが変われば即反映。
- 表示中に `cd` してもその場では追従しない(次に表示するとき / `⌖`)。`cd` への自動追従(ポーリング等)は今回は実装せず、バックログ (GitHub issue で管理)。
- ツリー上部: ルートのパス(`~` 短縮)、`↻` 手動更新、`⌖` ルート合わせ、`◎` Reveal。

## 3. 表示内容
- ディレクトリ優先、名前順(大文字小文字無視、同名は元の綴り順)。インデント 1 階層 12px。
- ディレクトリは `▸`/`▾`(ディレクトリ色)、ファイルは種別の字形(`‹›` コード / `≡` 文書 / `⚙` 設定 / `▣` 画像 / `▤` アーカイブ等 / `·` その他)を表示。絵文字は使わない。
- アクティブなエディタのファイルは専用色で強調。`◎` Reveal はそのファイルまでの祖先を展開して選択・スクロール(ルート外なら通知)。
- `filetree.show_hidden`(既定 false): ドットファイルを表示。`filetree.respect_gitignore`(既定 true): `.gitignore`/`.ignore`/グローバル ignore/`.git/info/exclude` を `ignore` クレートで適用(git リポジトリ外でも `.gitignore` は有効)。
- `filetree.max_entries`(既定 5000): 1 ディレクトリあたりの表示上限。超過分は末尾に「…他 N 件」。
- 子は展開時に遅延読み込み。読めないディレクトリは行内にエラー表示。シンボリックリンクは辿らず、リンク先がディレクトリなら ディレクトリ扱い。

## 4. 操作
- クリック=選択(`▸/▾` はクリックで展開/折りたたみ)。ファイルのダブルクリック/Enter=エディタで開く。ディレクトリのダブルクリック/Enter=展開/折りたたみ。
- ツリーにフォーカスがある間: `↑↓` 移動、`→` 展開(展開済みなら最初の子へ)、`←` 折りたたみ(畳み済み/ファイルなら親へ)、`Home/End`、`Enter`、`Esc`=ターミナル(アクティブペイン)へフォーカスを戻す。
- 開く動作は mt-edit と同じ(案A): 同一ファイルを開いているエディタがあればフォーカス → 無ければ「現在選択中のグループのアクティブなタブ」で最後にフォーカスしたエディタのバッファを入れ替え(未保存は保存/破棄/キャンセルの確認)→ タブにエディタが無ければアクティブペインの隣に分割(`editor.open_split`)。共通関数 `Workspace::open_files`(IPC の `handle_ipc` も同じ関数)。
- 右クリックメニュー(ファイル行のみ。ディレクトリは対象外): 「フルパスをコピー」(`Workspace::tree_menu_copy_path`) と、見出し「エディタで開く」の下に字下げした「右/下/左/上に開く」。`Workspace::tree_menu_open` → `tree_open_dir(file, Some(SplitAxis))` → `open_files(.., forced, ..)`。`OpenJob.forced` があると最初のファイルは `reuse_target` を使わず(= エディタが既にあっても入れ替えない)、`editor.open_split` を無視してその向きでアクティブペインを分割する(`axis_of`)。既に同じファイルを開いているエディタがあれば従来どおりフォーカスのみ(`Plan::Existing`)。メニューは `Workspace.tree_menu`(ファイルと位置)で保持し、全面バックドロップのクリック/右クリック/ツリーでのキー入力で閉じる。通常クリック/Enter は `forced = None` で挙動不変。設定項目の追加は無い(`config.schema.json` 変更なし)。
- `editor.large_file_warn_bytes` を超えるファイルは開く前に確認ダイアログ(`open_files` 共通。キャンセル時はファイルツリーは通知しない)。詳細は `docs/editor-spec.md` の「巨大ファイルのサイズ警告」。
- 開けないファイル(UTF-8 以外/ディレクトリ等)は既存のエディタの制約に従いステータスバーにエラーを表示。
- 今回やらないこと: 作成/削除/リネーム、ドラッグ移動、複数ファイル検索との連携、ツリー内検索(GitHub issue で管理)。

## 5. 更新
- 約 2 秒ごとに、表示中の展開ディレクトリの mtime を確認し、変化したものだけ再スキャン(Files 表示中のみ)。展開状態・選択・スクロールは維持。消えたディレクトリは展開集合から除く。
- `↻` は表示中の全ディレクトリを再スキャン。`.gitignore` の変更は `↻` で反映。

## 6. セッション(`session.json`)
- `sidebar`(`groups`|`files`)と `filetree_expanded`(展開中ディレクトリの絶対パス配列、上限 500)を保存/復元。
- 展開状態のタブ別保存 (#71): 項目の展開/折りたたみ (`tree_open` / ファイルツリーの展開ディレクトリ = `session::SideState`) は、グループごと (`session::Group.side`) に保持する。BOTS 削除前のセッションにあった `bots_open` / `teams_folded` / `bot_sessions_open` / `bot_side` は読み飛ばす。ワークスペースの実体フィールドは「いまのタブの状態」で、`Workspace::sync_side` が毎フレームの先頭 (サイドバーを組み立てる前) にタブが変わったかを見て、出るタブへ保存・入るタブから読み込む (未保存のタブは既定。起動後の最初のフレームだけ復元済みの状態を保つ)。グループは `uid` で識別するので、改名では引き継がれ、削除では破棄される。スナップショットは現在のタブの分を実体フィールドから書く。省略可能フィールドの追加のみ (`version` は 1 のまま)。
- `version` は 1 のまま。新フィールドは省略可(`#[serde(default)]`)なので、古い `session.json` もそのまま読め、古いビルドも新しいファイルの未知フィールドを無視して読める。サイドバーの開閉・選択行は保存しない。

## 7. 設定とテーマ
- `filetree: { root, show_hidden, respect_gitignore, max_entries }`。既存の合成ルール(埋め込み既定 < テーマ < config.yaml、キー単位)。不正値は項目単位で既定に戻り警告。リロード(自動含む)で即時反映。
- `theme.filetree: { foreground, directory, selection, active_file, muted }`。未指定は埋め込み既定。旧形式テーマ(前景/背景のみ)は前景/背景から導出(`theme.editor` と同じ規則)。

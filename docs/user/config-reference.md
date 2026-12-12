# 設定リファレンス

`config.yaml` (およびテーマファイル) で指定できる全項目です。値が不正な場合は、その項目だけ既定値に戻り stderr に警告が出ます。

- **既定値** は埋め込みの既定 (`themes/dark.yaml` と同じ内容) です。
- **反映** の「即時」はリロード (`Cmd+Shift+R` / ファイル保存) で実行中のウィンドウに反映、「新規」は新しく開くタブ/ペインから、「再起動」は次回起動時です。

## トップレベル

| キー | 型 | 既定値 | 説明 | 反映 |
|---|---|---|---|---|
| `theme` | 文字列 または マップ | (`config.yaml` 初期生成時は `dark.yaml`) | 文字列ならテーマファイルの指定。マップなら配色の直接指定 (下記 `theme` セクション) | 即時 |
| `theme_dirs` | 文字列のリスト | - | テーマ名を探す追加ディレクトリ (上から順、`themes/` より優先)。`~` 展開、相対は config.yaml 基準。存在しないものは警告してスキップ。config.yaml だけが読む。[theme.md](theme.md) 参照 | 即時 |
| `ui` | マップ | - | UI 設定 | 下記 |
| `font` | マップ | - | フォント設定 | 下記 |
| `editor` | マップ | - | 組み込みエディタ設定 ([editor.md](editor.md)) | 下記 |
| `window` | マップ | - | ウィンドウ設定 | 下記 |
| `terminal` | マップ | - | シェル・環境設定 | 下記 |
| `session` | マップ | - | 起動時のセッション復元 ([editor.md](editor.md#起動時の復元-セッション)) | 下記 |
| `ai` | マップ | - | AI エージェント連携 ([claude-skill.md](claude-skill.md)) | 再起動 |
| `filetree` | マップ | - | サイドバーのファイルツリー ([filetree.md](filetree.md)) | 下記 |
| `startup` | マップ | グループ「標準」+「設定」 (テーマ既定。保存済みセッションが無いときだけ使用) | 起動時レイアウト。自分で書くと既定を置き換え、復元より優先。[startup.md](startup.md) 参照 | 再起動 |
| `keybindings` | マップ | [keybindings.md](keybindings.md) の表 | ショートカットの上書き (アクション名 → キー) | 即時 |

## ui

| キー | 型 | 既定値 | 説明 | 反映 |
|---|---|---|---|---|
| `ui.sidebar_width` | 数値 (px) | `200` | グループサイドバーの既定幅。範囲 140–400 (範囲外は警告して 200)。ドラッグで変えた幅は `session.json` に保存され ([editor.md](editor.md#起動時の復元-セッション))、保存されていればこの値より優先される (リロード後も保持。`session.restore: false` のときは保存されないので、その起動中だけ) | 即時 |
| `ui.show_group_icons` | 真偽値 | `true` | グループ一覧の名前の左に、そのグループで動いている AI エージェント CLI (Claude Code / Antigravity CLI など) のアイコンを出す。各ターミナルペインのフォアグラウンドプロセスを約 1 秒ごとにバックグラウンドで調べる (false またはグループ一覧が非表示の間は調べない) | 即時 |
| `ui.tab_layout` | `sidebar` / `titlebar` | `sidebar` | グループの切替の置き場所。`sidebar` = サイドバーの縦並び一覧 (従来)、`titlebar` = タイトルバー行のタブ列 (実験的。詳細は下の `ui.group_tabs` の行と同じ)。`ui.mascot` は `titlebar` が前提。`new_group` / `next_group` / `prev_group` はどちらでも使える。テーマと config.yaml のうち **`tab_layout` か `group_tabs` を書いている一番上の層が勝つ** (組み込みテーマが書く `group_tabs: false` は、config.yaml の設定を上書きしない)。同じファイルに両方あれば `tab_layout` が優先。不正な値は警告して従来の動作に戻る | 即時 |
| `ui.group_tabs` | 真偽値 | `false` | 【非推奨。`ui.tab_layout` を使う。`true` = `titlebar`、`false` = `sidebar`。従来どおり読む】グループの切替をサイドバーからタイトルバー行 (サイドバーボタンの右) のタブ列へ移す。通常グループごとに 1 タブ (エージェントアイコン・承認待ちの色・`+` で新規・ダブルクリック/右クリックでリネーム・× で閉じる。最後の 1 つは閉じられない)。幅を超えたら横スクロール。on の間、サイドバーは Groups 一覧と Groups/Files 切替をやめ、ファイルツリーと BOTS 一覧だけになる。Bot グループにはタブを出さない。ペインのドラッグ&ドロップで、タブへドロップするとそのグループへ移せる (bot グループとの間は不可)。選択したグループのタブは見える位置へ自動でスクロールする。`Cmd+Shift+B` (`toggle_file_tree`) はサイドバーの開閉のみになる (off のときはグループ一覧 → ファイルツリー → …と切り替わる)。`new_group` / `next_group` / `prev_group` はそのまま使える。`false` で従来のサイドバー一覧 | 即時 |
| `ui.show_bot_activity` | 真偽値 | `true` | BOTS の行に作業状況を出す。作業中 = 緑の点が脈動、権限確認待ち = 琥珀色の静止点 (bot 名は `theme.attention` 色)、待機中 = 表示なし。複数セッションは一番忙しいものを行に、各セッション行にも個別に出す。OS の「視差効果を減らす」が有効なら静止。この版以前に開いたセッションには出ない (開き直すと有効)。詳細は [bots.md](bots.md) | 即時 |
| `ui.notify_on_done` | 真偽値 | `true` | Claude Code が処理を終えて入力待ちになったとき、サイドバーのグループ名 / bot 名 (と bot の点・セッション行) を `theme.attention_done` 色にする。そのペインを見る・入力すると消え、今見ているグループには出ない。権限確認待ちが優先。bot は Stop hook、通常グループは画面判定。`false` で通知なし。詳細は [bots.md](bots.md) | 即時 |
| `ui.show_tab_meta` | 真偽値 | `false` | グループ一覧 (と `group_tabs` のタブ) の各行に、そのグループのアクティブなターミナルの git ブランチ名 (`⎇ main`)、シェル以外のフォアグラウンドコマンド名、承認待ち (琥珀色) / 完了 (`theme.attention_done` 色、`ui.notify_on_done` が必要) の点を出す。ブランチは `.git/HEAD` を読むだけで `git` は起動せず、フォアグラウンドコマンドは `show_group_icons` と同じ約 1 秒ごとの検出に相乗りする (どちらもバックグラウンド)。行が狭いと `…` で省略する。点は動かないので「視差効果を減らす」でも変わらない。`false` で従来の表示 | 即時 |
| `ui.show_claude_usage` | 真偽値 | `true` | 下バー右側に Claude Code のプラン使用率を `5h 23%  ·  週 41%` で出す (5 時間枠と週枠。日次の値は無い)。データが無い間・窓が期限切れ・`rate_limits` を返さないプランでは非表示。90% 以上は `theme.attention` の色。取得方法は [claude-usage.md](claude-usage.md) | 即時 |
| `ui.show_clock` | 真偽値 | `true` | 下バー右端に現在時刻 (ローカル時刻の `HH:MM`) を出す。分が変わるたびに更新 | 即時 |
| `ui.mascot` | 真偽値 | `false` | グループタブ列 (`ui.tab_layout: titlebar`、または非推奨の `ui.group_tabs: true` のとき) の右端に小さなドット絵のねこを出す。2〜5 秒に一度まばたき・しっぽ振りをする (動くのは表示中でウィンドウがアクティブなときだけ。「視差効果を減らす」では静止)。ウィンドウが狭い (約 700px 未満) ときはタブを優先して隠れる | 即時 |
| `ui.pane_border` | `normal` / `highlight` | `normal` | 分割したペインの間の区切り線の描き方。`normal`: 既定の細い線。`highlight`: 区切り線を常に灰色のはっきりした線で描く (ポインタを重ねると少し明るい灰色)。ペインが 1 つのタブはどちらも同じ表示。不正な値は警告して `normal` | 即時 |
| `ui.corner_radius` | 数値 (0〜16, px) | `12` | 行・ボタン・メニュー・タブ上端の角丸の半径 (中サイズ。小・大の角丸は 5:7:10 の比で連動し、タブ列の丸い形も同じ値に連動する)。`0` で角のない見た目になる。範囲外は警告して `12` に戻る。ペインの中身 (端末領域) はクリップしないので、端末領域そのものは丸くならない 【変更前の見た目 (`dark` / `solarized-dark` / `solarized-light` の変更前) に戻すには、config.yaml に `corner_radius: 7` / `pane_padding: 1` / `sidebar_padding: 8` / `tab_bar_height: 38` を書く】 | 即時 |
| `ui.pane_padding` | 数値 (0〜24, px) | `6` | 各ペインの中身のまわりの余白。値を増やすとゆったりした見た目になる。余白はペインの内側なので、ペインの最小サイズの制約 (`size_range`) とは矛盾しない (ペインが狭いと文字領域がその分狭くなるだけ)。`ui.pane_border` は区切り線の描き方だけを決める別の設定で、組み合わせて使える。範囲外は警告して `6` に戻る | 即時 |
| `ui.sidebar_padding` | 数値 (0〜24, px) | `12` | サイドバーの内側の余白 (グループ一覧・ファイルツリーのまわり)。範囲外は警告して `12` に戻る | 即時 |
| `ui.tab_bar_height` | 数値 (30〜56, px) | `42` | タブバー (タブが 2 つ以上のとき) の高さ。範囲外は警告して `42` に戻る | 即時 |
| `ui.show_bots` | 真偽値 | `true` | グループ一覧の下に BOTS セクション (実験的。`~/.minimal-terminal/bots` の bot 一覧) を出す。クリックで `bot run <name>` 相当を新規タブで実行。bot が無い間は出ない。詳細は [bots.md](bots.md) | 即時 |
| `ui.group_icons` | リスト | claude (`claude` / 引数 `claude-code` / パス `…/claude/versions/…`) と antigravity (`agy` / `antigravity`) の 2 件 | 検出ルール (上から順、最初に一致したものを採用)。`[]` で無効。不正な項目は警告してその項目だけ無視 | 即時 |

`ui.group_icons` の各項目:

| キー | 内容 |
|---|---|
| `name` | ルール名。`claude` / `antigravity` は組み込み名で、`match` / `icon` を省略するとその組み込みの値になる (`- name: claude` だけで既定どおり) |
| `match` | 文字列のリスト (単体の文字列も可)。どれか 1 つがグループのペインのフォアグラウンドプロセスのどれかに一致すれば該当。素の文字列 = 実行ファイル名 (argv[0] と実体のファイル名) の部分一致 (大文字小文字無視)。`args:文字列` = 引数の部分一致 (`node …/claude-code/cli.js` のような node 経由向け)。`re:正規表現` = コマンドライン全体 (実行ファイルのパス + 引数) への正規表現 |
| `icon` | 組み込み名 (`claude` / `antigravity`)、または画像ファイル (.svg .png .jpg .jpeg .webp .gif) のパス。相対パスはその項目を書いたファイル (config.yaml / テーマ) の場所基準、`~` 可。単色の SVG は文字色 (選択中は通常色、それ以外は淡色) で塗られライト/ダーク/透過に追従する。SVG 以外の画像はそのまま描く |

複数ペインがあるグループは、アクティブなタブのアクティブなペインを最優先に、他のペイン・他のタブの順で最初に一致したものを 1 つ表示します。アイコンの一辺は文字行の高さ (16px) で、グループのどれかにアイコンがあるときだけ全行に同じ幅の欄を確保して名前の位置を揃えます (件数や × はそのまま)。

```yaml
ui:
  group_icons:
    - name: claude                 # 組み込みどおり
    - name: codex
      match: [codex, "re:^aider( |$)"]
      icon: ~/icons/codex.svg
```


## font

| キー | 型 | 既定値 | 説明 | 反映 |
|---|---|---|---|---|
| `font.family` | 文字列 | `Menlo` | フォント名 (空文字は不可) | 即時 |
| `font.fallback` | 文字列のリスト | `[Symbols Nerd Font Mono]` | フォールバックフォント (リストは置換されます) | 即時 |
| `font.size` | 数値 (> 0) | `11.0` | フォントサイズ | 即時 |
| `font.line_height` | 数値 (> 0) | `1.2` | 行の高さ (フォントサイズに対する倍率) | 即時 |

## session

終了時 (と状態が変わったあと一定間隔) にグループ / タブ / ペイン分割 / ターミナルの作業ディレクトリ / エディタのファイルとカーソル位置、サイドバーの開閉・幅、ウィンドウの大きさ・位置を `~/.config/minimal-terminal/state/session.json` に保存し、起動時に復元します。未保存の編集内容は保存しません。詳細は [editor.md](editor.md#起動時の復元-セッション)。

| キー | 型 | 既定値 | 説明 | 反映 |
|---|---|---|---|---|
| `session.restore` | 真偽値 | `true` | `true`: セッションを保存し、起動時に復元する。`false`: 読み書きしない。**自分で `startup` を書いているときは `true` でも復元も保存もしない** (startup が優先。テーマ既定の `startup` は保存済みセッションが無いときだけ使われ、復元を妨げない) | 即時 (復元は起動時のみ。保存の on/off は即時) |
| `session.restore_window` | 真偽値 | `true` | `true`: ウィンドウの大きさ・位置・最大化/フルスクリーンも保存・復元する (画面に収まらない位置は捨てて画面内に収める)。`false`: ウィンドウは `window.columns` / `rows` の大きさで開く (サイドバーの開閉・幅などは `restore` に従い復元)。`restore: false` または自分で `startup` を書いたときは無関係に復元しない | 次の起動から (保存の on/off は即時) |
| `session.resume_claude` | 真偽値 | `true` | `true`: 終了時に Claude Code を実行していたターミナルペインを、復元時に `claude --resume <セッション ID>` を入力した状態で復元する (`restore` が必要。bot のペインは対象外で、`bot run` が作り直す)。`false`: 通常のシェルで復元 | 即時 (復元は起動時のみ) |
| `session.save_interval_secs` | 整数 (1–3600) | `2` | 状態が変わっているとき、最大この秒数ごとに保存する (終了時にも保存)。範囲外は警告して `2` | 即時 |

保存先は `--config` を使っても常に既定の設定ディレクトリです。複数のインスタンスを同時に動かすと、最後に書いたものが勝ちます。

## ai

Claude Code に設定を変更させるスキルの自動インストール ([claude-skill.md](claude-skill.md))。アプリ起動時にだけ参照します。

| キー | 型 | 既定値 | 説明 | 反映 |
|---|---|---|---|---|
| `ai.claude_skill.install` | `ask` \| `always` \| `never` | `ask` | `ask`: `~/.claude` (または `$CLAUDE_CONFIG_DIR`) があり未インストールのとき、初回起動時にターミナルのタブで一度だけ確認する (y / n=7 日後に再確認 / never)。`always`: 確認せず起動時に自動インストール。`never`: 確認も自動インストールもしない。自作・編集済みのディレクトリは上書きせず、削除したスキルは復活させない。手動は `config skill install` またはメニュー | 再起動 |

## filetree

サイドバーのファイルツリー ([filetree.md](filetree.md)) の設定です。

| キー | 型 | 既定値 | 説明 | 反映 |
|---|---|---|---|---|
| `filetree.root` | `auto` または絶対パス | `auto` | ツリーのルート。`auto` は、ファイルツリーを表示するたびに、フォーカス中のターミナルペインのその時点の作業ディレクトリに更新する (取得できなければ `terminal.working_directory`、HOME)。固定パスは表示のたびには変えない。パスは `~` 展開可、相対パスは警告して `auto`。存在しないパスは `auto` と同じ順で代替。リロードで固定パスを変えると即反映 (`auto` に戻した場合は現在のルートのまま `⌖` で合わせる) | 即時 |
| `filetree.show_hidden` | 真偽値 | `false` | ドットファイルを表示する | 即時 |
| `filetree.respect_gitignore` | 真偽値 | `true` | `.gitignore` / `.ignore` / グローバル ignore / `.git/info/exclude` に該当するものを隠す | 即時 |
| `filetree.max_entries` | 整数 (1–1000000) | `5000` | 1 ディレクトリあたりの表示上限。超過分は「…他 N 件」 | 即時 |

## editor

組み込みエディタ ([editor.md](editor.md)) の設定です。

| キー | 型 | 既定値 | 説明 | 反映 |
|---|---|---|---|---|
| `editor.tab_width` | 整数 (1–16) | `2` | タブストップの幅 (桁数)。Tab キーで入る空白の数にも使う | 即時 |
| `editor.insert_spaces` | 真偽値 | `true` | `true`: Tab キーで空白を入力 / `false`: タブ文字を入力 | 即時 |
| `editor.line_numbers` | 真偽値 | `true` | 行番号を表示 | 即時 |
| `editor.wrap` | 真偽値 | `false` | `true`: 長い行を折り返す / `false`: 折り返さず横スクロール | 即時 |
| `editor.font.family` | 文字列 | 未指定 (`font.family`) | エディタのフォント名 (等幅フォント) | 即時 |
| `editor.font.size` | 数値 (> 0) | 未指定 (`font.size`) | エディタのフォントサイズ | 即時 |
| `editor.font.line_height` | 数値 (> 0) | 未指定 (`font.line_height`) | 行の高さ (倍率) | 即時 |
| `editor.open_split` | `auto` / `right` / `down` / `left` / `up` | `auto` | `mt-edit` (とファイルツリー) が新しいエディタペインを分割して開く向き (同じタブにエディタがあれば再利用するので分割しない)。`auto`: 呼び出しペインが左右に並んだ分割 (縦の境界線で区切られたペイン群) の中にあれば呼び出しペインの下に、それ以外は右に開く。`right` / `down` / `left` / `up`: 常にその向き (`left` / `up` はエディタが呼び出しペインの左 / 上に来る) ([editor.md](editor.md#分割の向き-editoropen_split))。不正な値は警告して `auto` | 即時 |
| `editor.syntax_highlight` | 真偽値 | `true` | シンタックスハイライト (拡張子から言語を判定。対応言語は [editor.md](editor.md)) | 即時 |
| `editor.syntax_max_bytes` | 整数 (> 0) | `1048576` | これ (バイト) を超えるバッファはハイライトしない。ステータスバーに通知 | 即時 |
| `editor.large_file_warn_bytes` | 整数 (0–1099511627776) | `20971520` | これ (バイト) を超えるファイルは、エディタで開く前に確認する (パス入力欄・ファイルツリー・`mt-edit`)。セッション復元と `startup:` の `editor:` は確認せず開かない。外部変更の自動再読み込みもしない。`0` で無効。不正値は警告して既定 ([editor.md](editor.md#巨大なファイルを開くとき)) | 即時 |
| `editor.set_editor_env` | 真偽値 | `false` | `true`: ターミナルペインのシェルに `EDITOR` / `VISUAL` = `mt-edit --wait` を設定 (`terminal.env` の明示値が優先) | 新規 |

`mt-edit` 用に、ターミナルペインのシェルには常に `MINIMAL_TERMINAL_IPC` / `MINIMAL_TERMINAL_PANE` が設定され、`PATH` の先頭にアプリ実行ファイルのディレクトリが足されます (`terminal.env` の同名キーより優先)。詳しくは [editor.md](editor.md)。

`editor.font.*` は項目ごとに、未指定ならターミナルの `font` と同じ値を使います。フォールバックフォント (`font.fallback`) は共通です。

## window

| キー | 型 | 既定値 | 説明 | 反映 |
|---|---|---|---|---|
| `window.columns` | 整数 (1–1000) | `129` | 起動時のウィンドウ幅 (桁数) | 再起動 |
| `window.rows` | 整数 (1–1000) | `31` | 起動時のウィンドウ高さ (行数) | 再起動 |
| `window.opacity` | 数値 (0.0–1.0) | `1.0` | 背景の不透明度 (文字は不透明のまま)。1.0 は不透明 | 即時 (1.0 をまたぐ変更は再起動) |
| `window.blur` | 真偽値 | `false` | ウィンドウ背後をぼかす (macOS。`opacity` が 1.0 未満のときのみ有効) | 再起動 |
| `window.titlebar_style` | `transparent` / `hidden` | `transparent` | タイトルバーの見た目 (macOS)。`transparent` = 内容が透明なタイトルバーの下まで伸び、信号機ボタン (閉じる・最小化・拡大) が上端の行の左に出る (従来どおり)。`hidden` = 信号機ボタンを隠し、行の左余白を詰める。上端の行 (サイドバーボタン、`ui.tab_layout: titlebar` ならグループタブ) の位置は変わらず、その空き領域のドラッグでウィンドウを移動できる。ボタンが無いので、最小化・全画面・終了はメニューか `minimize_window` / `toggle_fullscreen` / `quit` のキーで行う。`ui.tab_layout` との組み合わせ: `sidebar` + `hidden` = 行にサイドバーボタンだけ、`titlebar` + `hidden` = サイドバーボタンの右(左端寄り)にグループタブが並ぶ。OS 標準の (透明でない) タイトルバーは、ウィンドウ生成時にしか決められず再起動が要るため選べない。再起動は不要で、保存すると即時に切り替わる。macOS 以外では効果なし。不正な値は警告して `transparent` に戻る | 即時 |
| `window.background_image` | マップ | なし | 背景画像。`opacity` < 1.0 のときに見える | 即時 |
| `window.background_image.path` | 文字列 | - | 画像ファイル。`~` と絶対パスが使える。相対パスは **その値を書いたファイル** (config.yaml またはテーマ) のディレクトリ基準。存在しないファイルは警告して背景なし | 即時 |
| `window.background_image.fit` | `cover` / `contain` / `stretch` / `center` | `cover` | 画像の収め方 | 即時 |
| `window.background_image.opacity` | 数値 (0.0–1.0) | `1.0` | 画像の不透明度 | 即時 |

## terminal

| キー | 型 | 既定値 | 説明 | 反映 |
|---|---|---|---|---|
| `terminal.shell` | 文字列 | 未指定 (環境変数 `$SHELL`) | 起動するシェルのパス | 新規 |
| `terminal.args` | 文字列のリスト | `[]` | シェルに渡す引数 (例: `["-l"]`) | 新規 |
| `terminal.working_directory` | 文字列 | `"~"` (ホーム) | 新しいタブ/ペインの作業ディレクトリ (`terminal.new_tab_cwd: inherit` のタブと分割ペインは、取得できたときだけアクティブ/フォーカス中ペインのディレクトリを優先)。`~` 展開可。存在しないディレクトリは警告してホームを使用 | 新規 |
| `terminal.new_tab_cwd` | `fixed` / `inherit` | `fixed` | 新規タブ (cmd-t) の作業ディレクトリ。`fixed` は `terminal.working_directory`、`inherit` はアクティブペインの作業ディレクトリ (エディタペインがアクティブなら、そのタブの最初のターミナルのもの)。取得できない・存在しないときは `terminal.working_directory` にフォールバック。分割ペインは常にフォーカス中ペインのディレクトリを引き継ぐ。不正な値は警告して `fixed` | 新規 |
| `terminal.scrollback` | 整数 (0–1000000) | `10000` | スクロールバックの行数 | 新規 |
| `terminal.env` | 文字列のマップ | `TERM: xterm-256color`, `COLORTERM: truecolor` | シェルに渡す環境変数。既定のエントリとキー単位でマージされる。値は文字列・数値・真偽値 | 新規 |

## theme (配色)

`theme:` をマップで書く場合の項目です (テーマファイル内では `theme:` セクション、または旧形式としてトップレベルに直接記述)。

| キー | 型 | 既定値 | 説明 | 反映 |
|---|---|---|---|---|
| `theme.mode` | `dark` / `light` / `system` | `dark` | UI コンポーネントの明暗モード。`system` は OS の外観に合わせて初期化される (動的な追従はしない) | 即時 |
| `theme.foreground` | `"#rrggbb"` | `"#d4d4d4"` | 文字色 | 即時 |
| `theme.background` | `"#rrggbb"` | `"#1e1e1e"` | 背景色 | 即時 |
| `theme.ansi.normal` | `"#rrggbb"` のリスト (最大 8) | `["#000000", "#cd3131", "#0dbc79", "#e5e510", "#2472c8", "#bc3fbc", "#11a8cd", "#e5e5e5"]` | ANSI 色 0–7 (黒・赤・緑・黄・青・マゼンタ・シアン・白)。一部だけの指定可 (残りは既定) | 即時 |
| `theme.ansi.bright` | `"#rrggbb"` のリスト (最大 8) | `["#666666", "#f14c4c", "#23d18b", "#f5f543", "#3b8eea", "#d670d6", "#29b8db", "#ffffff"]` | ANSI 色 8–15 (明るい版) | 即時 |
| `theme.usage` | `"#rrggbb"` | `"#56b6c2"` | 下バーの Claude Code 使用率の色 (未指定なら背景の明暗から導出) | 即時 |
| `theme.surface_tint` | `"#rrggbb"` | (未指定) | サイドバー・上部バー・hover / 選択行・境界線・パネルの面を、背景からこの色へ寄せて作る (未指定なら暗い背景は白、明るい背景は黒へ寄せる)。彩度のある色を指定すると、面が灰色にならず色味を保つ (`cyberpunk` は青紫 `#6d74f5`) | 即時 |
| `theme.accent` | `"#rrggbb"` | `"#3b8eea"` | 選択行・選択タブの左線 / 上線とキーボードフォーカスの枠の色 | 即時 |
| `theme.sidebar_text` | `"#rrggbb"` | (未指定) | サイドバー (グループ行・bots 欄・ファイルツリーの見出しなど) の選択中の行の文字色。ターミナル・エディタの文字色 (`foreground`) は変わらない。未指定なら `foreground` (`cyberpunk` は `#e4ebf5`) | 即時 |
| `theme.sidebar_text_dim` | `"#rrggbb"` | (未指定) | サイドバーの非選択の行・件数・メタ情報の文字色。未指定なら `foreground` を背景へ寄せた色 (`cyberpunk` は鋼青 `#93a2c4`) | 即時 |
| `theme.minimized.background` / `theme.minimized.foreground` | `"#rrggbb"` | `"#343434"` / `"#9d9d9d"` (dark) | 畳んだペインのバーの背景色 / 文字色 (未指定なら背景・前景から導出) | 即時 |
| `theme.filetree.foreground` | `"#rrggbb"` | `"#d4d4d4"` | ファイルツリーの文字色 | 即時 |
| `theme.filetree.directory` | `"#rrggbb"` | `"#569cd6"` | ディレクトリ名と `▸/▾` の色 | 即時 |
| `theme.filetree.selection` | `"#rrggbb"` | `"#37373d"` | 選択行の背景色 | 即時 |
| `theme.filetree.active_file` | `"#rrggbb"` | `"#e5c07b"` | アクティブなエディタのファイルの色 | 即時 |
| `theme.filetree.muted` | `"#rrggbb"` | `"#858585"` | アイコン・ルートのパス・「…他 N 件」の色 | 即時 |
| `theme.filetree.git_modified` | `"#rrggbb"` | `"#e2c08d"` (light: `"#9a6700"`) | git で未コミットの変更があるファイルの名前と `M` バッジの色 | 即時 |
| `theme.filetree.git_added` | `"#rrggbb"` | `"#73c991"` (light: `"#1a7f37"`) | git で新規 (未追跡 `U` / ステージ済み `A`) のファイルの名前とバッジの色 | 即時 |
| `theme.editor.line_number` | `"#rrggbb"` | `"#858585"` | エディタの行番号の色 | 即時 |
| `theme.editor.current_line` | `"#rrggbb"` | `"#2a2d2e"` | エディタの現在行の背景色 | 即時 |
| `theme.editor.selection` | `"#rrggbb"` | `"#264f78"` | エディタの選択範囲の背景色 | 即時 |
| `theme.editor.cursor` | `"#rrggbb"` | `"#aeafad"` | エディタのカーソル色 | 即時 |
| `theme.editor.search_match` | `"#rrggbb"` | `"#613214"` | 検索の一致の背景色 | 即時 |
| `theme.editor.search_current` | `"#rrggbb"` | `"#9e6a03"` | 現在の一致の背景色 | 即時 |
| `theme.attention_done` | `"#rrggbb"` | dark `#58a6ff` / light `#0969da` (省略時は背景から導出した青) | Claude Code が処理を終えて入力待ちのグループ名 / BOTS の bot 名の色 ([theme.md](theme.md#完了の色)) | 即時 |
| `theme.attention` | `"#rrggbb"` | dark `#e3b341` / light `#9a6700` (省略時は背景から導出した琥珀色) | Claude Code が権限確認 (許可プロンプト) を待っているグループ名 / BOTS の bot 名の色 ([theme.md](theme.md#承認待ちの色)) | 即時 |
| `theme.editor.syntax.<カテゴリ>` | `"#rrggbb"` | カテゴリごと ([theme.md](theme.md)) | シンタックスハイライトの色。カテゴリ: `keyword` `string` `escape` `comment` `function` `type` `number` `constant` `variable` `property` `operator` `punctuation` `tag` `attribute` `heading` `link` `emphasis` `strong` `code` (計 19 種)。他のレイヤーにも色が無いカテゴリは前景色 | 即時 |

`theme.editor.*` が未指定で、同じレイヤーで `foreground` / `background` だけを指定している場合 (旧形式のテーマなど) は、前景/背景から自動で導出されます。light テーマの既定は `#8c959f` / `#f6f8fa` / `#add6ff` / `#1f2328` (検索は `#fff0a8` / `#ffd04d`) です。`syntax` も同様で、旧形式のテーマでは背景の明るさに応じて組み込みの dark / light パレットが使われます。

`theme.filetree.*` も `theme.editor.*` と同じ規則で、未指定かつ同じレイヤーで前景/背景だけを指定している場合は前景/背景から導出されます (light テーマの既定は `#1f2328` / `#0550ae` / `#e6ebf1` / `#953800` / `#6e7781`)。

色は `#` + 16 進 6 桁で、YAML では引用符で囲んでください (`"#ffffff"`)。

## startup

起動時のみ適用されます (リロードしても既存のグループ/タブは作り直されません)。詳細と例は [startup.md](startup.md) を参照してください。

| キー | 型 | 既定値 | 説明 |
|---|---|---|---|
| `startup.groups` | リスト | なし | グループの一覧 (リスト順 = サイドバーの並び順、最大 20) |
| `groups[].name` | 文字列 | `Group N` | グループ名 (最大 40 文字) |
| `groups[].active` | 真偽値 | 先頭 | 起動時に選択するグループ |
| `groups[].tabs` | リスト | 1 タブ | タブの一覧 (最大 20) |
| `tabs[].title` | 文字列 | 動的タイトル | 固定のタブ名 (最大 40 文字) |
| `tabs[].active` | 真偽値 | 先頭 | グループ内で選択するタブ |
| `tabs[].cwd` | 文字列 | `terminal.working_directory` | 作業ディレクトリ (存在する絶対パス。`~` 可) |
| `tabs[].command` | 文字列 | なし | 単一ペインのタブで自動実行するコマンド |
| `tabs[].editor` | 文字列 (パス) | なし | 単一ペインのタブをエディタペインにして、そのファイルを開く (`command` とは排他。`editor` が優先) |
| `tabs[].layout` | マップ | 単一ペイン | 分割レイアウト (最大 16 ペイン) |
| `layout.split` | `right` / `down` | `right` | `right` = 左右、`down` = 上下 |
| `layout.ratio` | 数値 (0.1–0.9) | `0.5` | 最初の子の割合 (残りは等分) |
| `layout.panes` | リスト | - | ペインまたは入れ子の split |
| `pane.cwd` / `pane.command` / `pane.focus` | 文字列 / 文字列 / 真偽値 | - | ペインごとの作業ディレクトリ / 自動実行コマンド / 起動時フォーカス |
| `pane.editor` | 文字列 (パス) | なし | このペインをエディタにして、そのファイルを開く (`command` とは排他。`editor` が優先) |

## 設定の合成ルール

`埋め込み既定 < テーマファイル < config.yaml に明示したキー` の順にキー単位でマージします。マップは再帰的にマージ、リストは置換、`null` は下位の値を消しません。

## 未知のキー・不正な値

- 未知のキーは警告のみで無視されます。
- 不正な値はその項目だけ既定値に戻り、警告が stderr に出ます。
- YAML の構文エラー (起動時) は全項目が既定値になります。リロード時は直前の設定を維持します。

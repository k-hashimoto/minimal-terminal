# 起動時レイアウト仕様 (`startup:`)

起動時に開くグループ / タブ / ペイン分割 / 自動実行コマンドを YAML で指定する。**ユーザーが明示した** `startup` がある間はセッション復元 (`session.json`) より優先され、復元も保存も行わない (`docs/editor-spec.md` の段階2-c)。埋め込み既定由来の `startup` (下記「既定レイアウトと session の関係」) は逆で、保存済みセッションが無い時だけ使う。ウィンドウの大きさ・位置も同様に復元せず (判断: startup は起動時の見た目を宣言するものなので、前回のウィンドウ状態を混ぜない)、`window.columns/rows` の初期サイズで開く。`startup` が全く無い (不正で捨てられた等) 場合は従来どおり「Group 1」に 1 タブ・1 ペイン。

## スキーマ
```yaml
startup:
  groups:                      # リスト順 = サイドバーの並び順
    - name: Dev                # 省略時 "Group N" (N は 1 始まりの位置)
      active: true             # 起動時に選択するグループ (省略時は先頭)
      tabs:                    # 省略/空なら 1 タブ(通常ペイン)
        - title: editor        # 指定すると固定表示 (OSC タイトルで上書きされない)
          active: true         # グループ内で選択するタブ (省略時は先頭)
          cwd: ~/proj          # 省略時 terminal.working_directory
          command: nvim        # 単一ペインのタブ: そのペインで実行
        - editor: ~/notes/todo.md   # 単一ペインのタブをエディタペインに (command と排他)
        - title: work
          cwd: ~/proj          # layout 内で cwd 未指定のペインに継承
          layout:
            split: right       # right (左右) | down (上下)
            ratio: 0.5         # 最初のペインの割合 (既定 0.5)
            panes:             # ペイン or さらに split (入れ子可)
              - { command: "git status" }
              - split: down
                panes:
                  - { command: "cargo watch -x test" }
                  - { cwd: ~/proj/docs, focus: true }
                  - { editor: ./README.md }
```
- **ペイン** = `{ cwd, command, editor, focus }` (すべて任意)。`focus: true` のペインが起動時のフォーカス (複数なら最初。無ければ最初のペイン)。
- **split** = `{ split, ratio, panes }`。`ratio` は最初の子が占める割合で、残りの子は残りを等分する (例: 3 ペイン ratio 0.4 → 40/30/30)。
- tabs 直下の `command` / `cwd` は単一ペインのタブ用。`layout` と `command` を併記した場合は `command` を無視して警告 (コマンドはペイン側に書く)。
- `title` / `name` は最大 40 文字に切り詰め。

## エディタペイン (`editor: <path>`)
- ペイン定義 (`layout.panes[]`) とタブ定義 (単一ペインのタブ) に `editor: <path>` を書くと、そのペインはターミナルでなく `EditorPane` で起動する (`PaneSpec.editor`)。
- **`command` と排他**: 併記は警告して `editor` を優先、`command` を無視する。タブ直下の `editor` も `command` 同様 `layout` 併記時は無視 (警告)。エディタペインでは `cwd` は使わない。
- **パス規則**: `~` / 先頭の `$HOME`・`${HOME}` / `${config_dir}`・`${config_file}` (使用中の設定ファイル。`--config`・環境変数追従。`config::expand_path_vars`) は設定読み込み時に展開 (`cwd` も同じ)。相対パスは **`terminal.working_directory` (既定 `~`) 基準**で、ペイン生成時 (`prompt::default_base()`) に絶対化する。定義元ファイル (config / テーマ) のディレクトリ基準にはしない (テーマは別ディレクトリから合成されるため、ターミナルのパス規則と揃える)。
- 存在しないパスは新規ファイル (空バッファ)。ディレクトリ・UTF-8 でない場合は `editor::load` が失敗するので、stderr に警告して**ターミナルペインにフォールバック**する (起動を止めない)。
- タブの `title` が未指定なら固定タイトルは付けず、動的タイトル = エディタのファイル名 (未保存は `● ` 付き。1 ペインの単純なタブでも、`layout` のアクティブペインがエディタでも同じ)。
- 起動時のみ適用 (他の `startup` と同じ)。

## 仕様の調整点 (推奨スキーマとの差)
- `active` を groups/tabs の複数に書いた場合は最初のものを採用 (警告)。
- 1 ペインだけの `split` はそのペインに畳む (警告なし)。`panes` が空/不正なら単一ペインで代替 (警告)。
- ratio は画面サイズが未確定の起動時に決める必要があり、`window.columns/rows` から見積もった初期サイズ (px) で与える。起動後に実サイズへ比例追従し、ドラッグで変更できる。ウィンドウ幅/サイドバーによる誤差があり得る (厳密な比率ではない)。

## 自動実行コマンド
- シェルは通常どおり (対話) 起動し、**PTY 起動直後に `command` + 改行を書き込む**。`-c` で置換しないので、コマンド終了後も対話シェルが残る。
- 書き込みは PTY の入力バッファに溜まり、シェルが入力可能になってから読まれる (プロンプト描画前でも取りこぼさない設計)。一部のシェル設定が起動時に入力を破棄する場合は動かない可能性がある。
- **注意: 設定ファイルに書いたコマンドはそのまま実行される。** 信頼できない config.yaml / テーマファイルを読み込まないこと (テーマファイルにも `startup` を書けるため、他人のテーマを使う前に中身を確認する)。

## タブ名
- `title` 指定のタブは固定表示 (シェルの OSC タイトルで変わらない)。未指定は従来どおり動的タイトル (無ければ "新しいタブ")。
- グループ名は従来どおりサイドバーで名前変更できる (起動時の名前が初期値)。

## 読み込みタイミング
- **起動時のみ**。設定リロード (Cmd+Shift+R / ファイル監視) では既存のグループ/タブ/ペインを作り直さない。`startup` が変わっていた場合、実行中の値を維持してステータスバーに「restart required: startup (applies at next launch)」と通知する。

## 既定レイアウトと session の関係
- `themes/dark.yaml` / `light.yaml` (= 埋め込み既定) に `startup` を持つ: グループ「標準」(`active: true`、`cwd: "~"` のターミナル 1 ペイン) → 「設定」(`layout` 左右 2 分割: 左 `cwd: ${config_dir}`、右 `editor: ${config_file}`)。
- `Config.startup_is_default`: 最終的な `startup` が埋め込み既定と**同一**なら true (ユーザーが何も書かない / 生成された themes/dark.yaml をそのまま使う場合)。config.yaml やテーマが異なる `startup` を書けば false (明示)。`startup` キーが merge 後に無ければ埋め込み既定を維持する。
- `session::enabled()` = `session.restore && (startup が無い || startup_is_default)`。
- 起動 (`Workspace::new`): 明示 startup → `build_startup` (復元しない)。それ以外 → まず `restore_session`、保存が無い / 壊れている / `restore: false` で復元できなければ既定 startup (無ければ従来の 1 タブ)。既定 startup で起動した後も保存は有効なので、次回からは復元される。
- 判断: 「由来」を別フィールドで持ち回すのでなく値の同値比較にした (テーマ/設定の merge 経路を変えず、生成済み themes/dark.yaml をコピーしたユーザーも同じ体験になる)。

## テーマとの関係
`startup` は config.yaml でもテーマファイルでも書ける。合成は既存ルールどおり「埋め込み既定 (既定 startup あり) < テーマ < config.yaml」で、キー単位マージ、**リストは置換**。つまり config.yaml に `startup.groups` があればテーマの `groups` は丸ごと置き換わる。

## バリデーション (警告のみで継続)
| 内容 | 挙動 |
|---|---|
| `startup` 不正 / `groups` が無い・空・リストでない・有効な要素なし | 警告して従来の 1 グループ 1 タブ |
| group/tab/pane が mapping でない | その要素をスキップ |
| 未知キー | 警告のみ (無視) |
| `split` が right/down 以外 | 警告して `right` |
| `ratio` が数値でない | 警告して 0.5 |
| `ratio` が 0.1–0.9 の範囲外 | 警告してクランプ |
| `cwd` が存在する絶対パス (`~` 展開可) でない | 警告して既定 (`terminal.working_directory`) |
| `command` と `editor` が同じペイン/タブにある | 警告して `editor` 優先 |
| `editor` が文字列でない | 警告して無視 |
| `editor` のファイルが開けない | stderr に警告してターミナルペイン |
| 上限超過: グループ 20 / グループあたりタブ 20 / タブあたりペイン 16 | 警告して超過分を切り捨て |

## 実装
`src/settings/startup.rs` (パース・検証・木、単体テスト付き) → `Config.startup` → `Workspace::build_startup` (起動時のみ)。`TerminalPane::new(cwd, command)` / `Workspace::startup_editor` (エディタペイン)。

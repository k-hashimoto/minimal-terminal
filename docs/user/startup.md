# 起動時レイアウト (`startup:`)

起動時に開く **グループ / タブ / ペイン分割 / 自動実行コマンド** を YAML で指定できます。`startup` を書かない場合は、テーマ (埋め込み既定) の **既定レイアウト** で起動します (下記)。

> **⚠ 注意: `command` は起動時に自動実行されます。**
> 設定ファイルに書いたコマンドは、確認なしにそのまま実行されます。信頼できる内容だけを書いてください。`startup` は **テーマファイルにも書ける** ため、他人の config.yaml やテーマファイルを使う前に必ず中身を確認してください。

> **自分で `startup` を書いた間** (config.yaml / テーマに明示) は **セッション復元 (`session:`) は行われず、セッションの保存もされません** (startup が優先)。ウィンドウの大きさ・位置も復元せず、`window.columns` / `rows` の大きさで開きます。

## 既定レイアウト

`themes/dark.yaml` / `themes/light.yaml` (= 埋め込み既定) には次の `startup` が入っています。

| グループ | 中身 |
|---|---|
| **標準** (起動時に選択) | `~` のターミナル 1 ペイン |
| **設定** | 左右 2 分割。左: 設定ディレクトリ (既定 `~/.config/minimal-terminal/`) の `cd` 済みターミナル。右: 設定ファイル (既定 `config.yaml`) を内蔵エディタで開く |

- **この既定レイアウトは「保存済みセッションが無いとき」(初回起動など) だけ使われます。** 保存済みセッションがあり `session.restore: true` なら従来どおり復元が優先され、保存も続きます。`session.restore: false` のときは毎回この既定レイアウトで起動します。
- config.yaml やテーマに自分で `startup:` を書くと、リストごと置き換わり (リストは置換)、従来どおり復元より優先されます (復元も保存もしません)。既定と同一内容のものは「既定」として扱います。
- 既定を使いたくない (従来の「Group 1」1 タブ・1 ペインにしたい) ときは、`startup:` に 1 グループだけを書いてください。
- パスの `${config_dir}` / `${config_file}` は `--config` / `MINIMAL_TERMINAL_CONFIG` で指定した設定ファイルの場所に追従します。設定ファイルが存在しない場合、右ペインは空の新規ファイルになります (保存すると作成)。

`startup` は `config.yaml` でもテーマファイルでも書けます。起動時のみ適用され、リロード (`Cmd+Shift+R` / ファイル保存) では既存のグループ/タブ/ペインは作り直されません。変更した場合はステータスバーに「restart required: startup (applies at next launch)」と表示されるので、再起動して反映します。

## スキーマ

```yaml
startup:
  groups:                      # リスト順 = サイドバーの並び順 (最大 20)
    - name: Dev                # 省略時 "Group N"
      active: true             # 起動時に選択するグループ (省略時は先頭)
      tabs:                    # 最大 20。省略/空なら 1 タブ
        - title: editor        # 指定すると固定表示 (シェルのタイトルで上書きされない)
          active: true         # グループ内で選択するタブ (省略時は先頭)
          cwd: ~/proj          # 省略時 terminal.working_directory
          command: nvim        # 単一ペインのタブ: そのペインで実行
        - title: work
          layout:              # 分割レイアウト (最大 16 ペイン)
            split: right       # right (左右) | down (上下)
            ratio: 0.5         # 最初のペインの割合 0.1-0.9 (既定 0.5)
            panes:             # ペイン、またはさらに split (入れ子可)
              - { command: "git status" }
              - split: down
                panes:
                  - { command: "cargo watch -x test" }
                  - { cwd: ~/proj/docs, focus: true }
```

- **ペイン** は `{ cwd, command, editor, focus }` (すべて任意) です。`editor: <path>` を書くとターミナルの代わりに **エディタペイン** でそのファイルを開きます ([エディタペインを開く](#エディタペインを開く-editor) 参照)。`focus: true` のペインが起動時にフォーカスされます (複数あれば最初。無ければ最初のペイン)。
- **split** は `{ split, ratio, panes }` です。`ratio` は最初の子が占める割合で、残りの子は残りを等分します (例: 3 ペインで `ratio: 0.4` → 40% / 30% / 30%)。
- `tabs` 直下の `command` / `cwd` は **単一ペインのタブ用** です。`layout` と `command` を併記すると `command` は無視され警告が出ます (コマンドは各ペインに書いてください)。`layout` の外側 (タブ直下) に書いた `cwd` は、`layout` 内で `cwd` を省略したペインに引き継がれます。
- `name` / `title` は最大 40 文字に切り詰められます。
- `cwd` / `editor` のパスは `~`、先頭の `$HOME` / `${HOME}`、`${config_dir}` / `${config_file}` (使用中の設定ファイル / そのディレクトリ) が展開されます。`cwd` は存在するディレクトリである必要があります (存在しない場合は警告して既定の作業ディレクトリ)。

## 設定例

### 1. 最小: 起動時にコマンドを 1 つ実行

```yaml
startup:
  groups:
    - tabs:
        - command: "echo hello"
```

### 2. 複数グループ

サイドバーに「Dev」「Ops」の 2 グループを作り、起動時は Dev を選択します。

```yaml
startup:
  groups:
    - name: Dev
      active: true
      tabs:
        - title: editor
          cwd: ~/work/app
          command: nvim
        - title: shell
          cwd: ~/work/app
    - name: Ops
      tabs:
        - title: logs
          command: "tail -f /var/log/system.log"
```

### 3. ペイン分割 (左右)

左右 50:50 に分割し、右ペインにフォーカスします。

```yaml
startup:
  groups:
    - name: Work
      tabs:
        - title: split
          cwd: ~/work/app
          layout:
            split: right
            panes:
              - { command: "git status" }
              - { focus: true }
```

### 4. 入れ子の分割 (左 60% + 右を上下に 2 分割)

```yaml
startup:
  groups:
    - name: Dev
      tabs:
        - title: dev
          cwd: ~/work/app
          layout:
            split: right
            ratio: 0.6
            panes:
              - { command: nvim, focus: true }
              - split: down
                panes:
                  - { command: "cargo watch -x test" }
                  - { command: "git log --oneline -20" }
```

### 5. 3 ペインを縦に並べる (ratio で割合指定)

`ratio: 0.5` なら 50% / 25% / 25% になります。

```yaml
startup:
  groups:
    - tabs:
        - title: stack
          layout:
            split: down
            ratio: 0.5
            panes:
              - { command: "htop" }
              - { cwd: ~/work }
              - { cwd: /tmp }
```

### 6. 開発環境をまるごと (複数グループ + 分割 + 自動実行)

```yaml
startup:
  groups:
    - name: App
      active: true
      tabs:
        - title: code
          active: true
          cwd: ~/work/app
          command: nvim
        - title: run
          cwd: ~/work/app
          layout:
            split: right
            ratio: 0.5
            panes:
              - { command: "npm run dev" }
              - split: down
                panes:
                  - { command: "npm test -- --watch" }
                  - { focus: true }
    - name: Docs
      tabs:
        - title: notes
          cwd: ~/notes
    - name: Ops
      tabs:
        - title: server
          command: "ssh myserver"
```

## エディタペインを開く (`editor:`)

ペイン定義とタブ定義に `editor: <path>` を書くと、そのペインはターミナルではなく組み込みエディタ ([editor.md](editor.md)) でファイルを開いた状態で起動します。`layout` 内の `panes` でも使えます。

```yaml
startup:
  groups:
    - name: Dev
      tabs:
        - editor: ~/notes/todo.md            # タブ全体がエディタ (単一ペイン)
        - title: code
          layout:
            split: right
            ratio: 0.6
            panes:
              - { editor: ~/proj/src/main.rs, focus: true }   # 左: エディタ
              - { command: "cargo watch -x test" }             # 右: ターミナル
```

- `editor.large_file_warn_bytes` (既定 20 MB) を超えるファイルは、起動時に確認で止まらないよう **開かずにターミナルペインにします** (ステータスバーに「大きいため開きませんでした: <パス>」、stderr にも警告)。
- **`command` とは排他** です。同じペイン (またはタブ) に両方書くと警告が出て **`editor` が優先、`command` は無視** されます。`cwd` はエディタペインでは使われません (エディタのパスは下記の規則で決まります)。
- `~` は展開されます。**相対パスは `terminal.working_directory` (既定 `~`) 基準** で解決します (定義を書いたファイル (config / テーマ) のディレクトリ基準ではありません)。
- ファイルが存在しなければ新規ファイルとして空のバッファで開きます (保存すると作成)。ディレクトリや UTF-8 でないファイルは開けないため、警告を stderr に出して **代わりにターミナルペインを開きます**。
- `title` を省略したタブは、エディタのファイル名がタブ名になります (未保存なら `● ` 付き。固定の `title` を付けた場合も未保存なら `● ` が付きます)。
- タブ直下の `editor` も `command` と同様、`layout` を併記すると無視され警告が出ます (ペイン側に書いてください)。

## 自動実行コマンドの仕組み

- シェルは通常どおり対話モードで起動し、**PTY 起動直後に `command` と改行を入力として書き込みます**。`-c` でシェルを置き換えるわけではないため、コマンド終了後も対話シェルが残ります。
- 書き込みは入力バッファに溜まり、シェルが入力可能になってから読み取られます。ただしシェルの設定によっては起動時に入力を破棄するものがあり、その場合はコマンドが実行されないことがあります。
- 複数のコマンドを続けたいときは `"cd src && make"` のようにシェルの構文で 1 行にまとめてください。

## タブ名とグループ名

- `title` を指定したタブは固定表示になり、シェルのタイトル変更では変わりません。未指定のタブは動的タイトル (無ければ「Terminal N」) です。
- グループ名はサイドバーでダブルクリックして変更できます (起動時の名前が初期値)。

## テーマとの関係

`startup` はテーマファイルにも書けます。合成は `埋め込み既定 (startup なし) < テーマ < config.yaml` で、**リストは置換** です。`config.yaml` に `startup.groups` があれば、テーマの `groups` は丸ごと置き換わります。

## 検証と警告

問題があっても起動は継続し、stderr に警告が出ます。

| 内容 | 挙動 |
|---|---|
| `startup` が不正 / `groups` が無い・空・リストでない・有効な要素なし | 警告して従来の 1 グループ 1 タブ |
| group / tab / pane が mapping でない | その要素をスキップ |
| 未知のキー | 警告のみ (無視) |
| `split` が right / down 以外 | 警告して `right` |
| `ratio` が数値でない | 警告して 0.5 |
| `ratio` が 0.1–0.9 の範囲外 | 警告してクランプ |
| `cwd` が存在する絶対パス (`~` 可) でない | 警告して既定の作業ディレクトリ |
| `command` と `editor` を同じペイン/タブに併記 | 警告して `editor` を優先 (`command` は無視) |
| `editor` のファイルが開けない (ディレクトリ・UTF-8 でない) | stderr に警告して、代わりにターミナルペイン |
| 上限超過 (グループ 20 / グループあたりタブ 20 / タブあたりペイン 16) | 警告して超過分を切り捨て |
| `active` を複数に書いた | 最初のものを採用 (警告) |
| 1 ペインだけの `split` | そのペインに畳む |

## 補足

- `ratio` は起動時にまだ画面サイズが確定していないため、`window.columns` / `window.rows` から見積もった初期サイズで与えられます。起動後は実際のサイズに比例して追従し、境界をドラッグして変更もできます。ウィンドウ幅やサイドバーの有無で、厳密な比率からずれることがあります。

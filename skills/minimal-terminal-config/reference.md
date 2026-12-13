# minimal-terminal 設定リファレンス(補足)

項目の一覧・型・既定値は `minimal-terminal config keys` が正。ここには表に載らない書き方だけを置く。

## 背景画像

`window.opacity` が 1 未満のときだけ見える。相対パスは「その値を書いたファイル」のディレクトリ基準。画像が無いと警告されて背景なしになる。

```yaml
window:
  opacity: 0.85
  background_image:
    path: ./bg.png
    fit: cover          # cover | contain | stretch | center
    opacity: 0.6
```

## キーバインド

アクション名は `config actions`。既定のキーを上書きするのは書いたアクションだけ。複数割り当ては配列、`null` / `[]` で無効化。アプリ全体のアクションは Cmd を含まないキーはシェルと衝突するため不可(関数キーと Ctrl+Tab/PageUp/PageDown は可)。カーソル移動・行編集・スクロール等 (`terminal_*` / `editor_move_*` / `filetree_*` など) は名前つきキー (left, backspace, pageup …) を Opt/Shift 付き (エディタ・ファイルツリーは修飾なしも可) で指定できる。1 文字キーは Cmd なしでは不可。同じキーの重複割り当ては後者が警告で外れる。

```yaml
keybindings:
  next_tab: ["cmd-shift-]", "ctrl-tab"]
  terminal_clear: null
```

## 起動時レイアウト (`startup:`、再起動で反映)

既定はグループ「標準」と「設定」で、保存済みセッションが無いときだけ使われる。**自分で `startup:` を書くと既定を置き換え、セッション復元より優先される**(復元・保存が止まる)。パスは `~` `$HOME` `${config_dir}` `${config_file}` が使える。`command` は起動時にシェルへ入力・実行されるため、ユーザーが指示したものだけを書く。

```yaml
startup:
  groups:
    - name: Dev
      active: true
      tabs:
        - title: work
          layout:
            split: right        # right = 左右 / down = 上下
            ratio: 0.5
            panes:
              - { cwd: ~/proj, command: "git status", focus: true }
              - { editor: ~/proj/README.md }
```

## テーマを自作する

```sh
minimal-terminal config theme-export dark > ~/.config/minimal-terminal/themes/mine.yaml   # 出力先は config path の themes ディレクトリ
```
テーマファイルは config.yaml と同じ項目をすべて持てる。`theme: mine.yaml` で選ぶ。テーマ名の探索順は `theme_dirs` > `themes/` > `themes/builtin/` > 埋め込み(`config themes` で解決先を確認)。

## 困ったとき

- 効かない → `config validate`(警告)→ `config show --resolved`(origin が `config` で上書きされていないか)→ apply が `restart` ではないか。
- 設定を初期状態に戻したい → 該当キーを config.yaml から消す(既定/テーマに戻る)。
- 全項目の JSON Schema → `minimal-terminal config schema`。

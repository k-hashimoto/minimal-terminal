# Orca 連携 事前調査(段階0)と OrcaClient 設計案

minimal-terminal を将来 Orca のクライアントとして動かすための調査結果。**コードの実装はしていない**(本ドキュメントのみ)。
調査日: 2026-11-28 / Orca 1.4.279 (macOS) / CLI: `$ORCA_CLI_COMMAND`(未設定なら `orca`)

実測は読み取り中心。書き込みは自分で作った一時ターミナル1つ(作成→send→read→close)だけ。Orca 既存の状態は変更していない。

## 1. 接続方式・認証

Orca ランタイムは2系統で待ち受ける。`orca` CLI はそのうち unix ソケットの薄いラッパー。

| 項目 | 内容 |
|---|---|
| メタデータ | `~/Library/Application Support/orca/orca-runtime.json`(`ORCA_USER_DATA_PATH` で場所を変えられる。モード 0600) |
| 中身 | `runtimeId`, `pid`, `transports[]`, `authToken`, `startedAt` |
| unix ソケット | `transports[kind=unix].endpoint`(例 `.../orca/o-<pid>-<id>.sock`、0600)。起動ごとに pid が変わる |
| WebSocket | `ws://0.0.0.0:6768`(ペアリング/モバイル/リモート用。**全インターフェース bind**。E2EE ペアリング前提とみられるが未検証) |
| 認証 | リクエストごとに `authToken` を JSON に載せる。トークンは runtime.json にだけある(環境変数には無い) |
| リモート | `--environment <id>` / `--pairing-code orca://pair?...` / `ORCA_ENVIRONMENT` / `ORCA_PAIRING_CODE`。`orca environment add --pairing-code` で保存 |
| 起動 | `orca status --json` で疎通確認、`orca open` で起動待ち。未起動なら `runtime_unavailable` |

### 1.1 unix ソケットのワイヤ形式(CLI 実装 `out/cli/runtime/connection/transport.js` と実測で確認)

NDJSON(1行1JSON)のリクエスト/レスポンス。

```json
→ {"id":"p1","authToken":"<token>","method":"worktree.ps","params":{}}\n
← {"id":"p1","ok":true,"result":{...},"_meta":{"runtimeId":"..."}}\n
← {"id":"p1","ok":false,"error":{"code":"method_not_found","message":"..."}}\n
```

- `{"_keepalive":...}` フレームが長い呼び出し中に混じる(受信側で読み飛ばす)。
- 応答の `id` は要求と一致する。`_meta.runtimeId` が起動時と変わったら再接続が必要(CLI もそう扱う)。
- 1リクエスト1接続で使える(実測した)。常駐接続の多重化可否は未検証。
- メソッド名は CLI のコマンドとほぼ1対1: `status.get`, `worktree.{list,show,ps,create,set,rm,activate}`, `agent.{list,show,read,launch}`, `terminal.{list,show,read,send,wait,create,split,close,focus,rename}`, `bots.{list,chats,items.list,items.show,items.set,items.comment,work.list}`, `orchestration.{send,check,inbox,ask,reply,gateList,gateResolve,workerList,...}`。
- これらは**非公開 RPC**(CLI のバンドル内で確認しただけ)。Orca の更新で変わりうる。公式の安定面は CLI の `--json`(§7 の判断を参照)。

## 2. 状態取得(読み取り)

すべて `--json`。出力は `{ "id", "ok", "result", "_meta": {"runtimeId"} }` の共通封筒。失敗は `ok:false` と `error.code`。

| 欲しい情報 | コマンド | `result` の要点 |
|---|---|---|
| 疎通・能力 | `orca status --json` | `app.running`, `runtime.state`, `capabilities[]`(396個。`worktree.rows-changed-event.v1` など), `caller.orcaSessionId` |
| ワークスペース/worktree(+エージェント) | `orca worktree ps --json` | `worktrees[]`: `worktreeId`(=`<repoId>::<path>`), `workspaceKind`(`git`/`folder-workspace`), `path`, `branch`, `displayName`, `workspaceStatus`, `linkedPR`, `linkedItems`, `unread`, `bot`/`botHome`, `liveTerminalCount`, `address`, **`agents[]`** |
| 〃 エージェント行 | `worktree ps` の `agents[]` | `orcaSessionId`, `state`(`working`/`done`...), `agentType`, `prompt`, `lastAssistantMessage`, `paneKey`(`<tabId>:<leafId>`), `activity{status,unread,title}`, `updatedAt` |
| worktree のみ | `orca worktree list --json` / `show --worktree <sel>` | `ps` からエージェント情報を除いたもの |
| エージェント一覧 | `orca agent list --json` | `agents[]`: `orcaSessionId`, `kind`(`chat`/`terminal`), `agent`, `state`, `workspace`, `title`, `lastAssistantMessage`, `updatedAt` |
| エージェントの発言 | `orca agent read <orcaSessionId> --json` | 会話履歴/transcript(画面ではない) |
| リポジトリ | `orca repo list --json` | `repos[]` |
| bot | `orca bot list --json` | `bots[]`: `id`, `name`, `agent`, `paused`, `linked[]`, `chats` |
| bot の work | `orca bot work list --bot <name> --json` | `items[]`(= 起動した worker): `dispatchId`, `state`, `workspace`, `pr`, `startedAt` |
| **item** | `orca bot item list --bot <name> [--status needs-you,...] [--all] --json` | `items[]`: `number`, `title`, `doneMeans`, `status`(`planned`/`in_progress`/`waiting`/`needs_you`/`done`/`canceled`), `question`, `wait`, `links[]`(dispatch/PR), `lastEventId`, `updatedAt`。既定は open のみ、50件/ページ(`--cursor`) |
| item 詳細 | `orca bot item show <n> [--after <eventId>] --json` | 活動イベント列。`--after` で差分取得できる |
| メール(エージェント間) | `orca orchestration inbox --json` | 宛先横断のメッセージ。**Run にバインドされたワーカーからは `run_required` で失敗**(今回の実測) |
| ポート | `orca ports --json` | ワークスペースの listen ポート |

選択子: `id:<repoId>::<path>` / `path:<abs>` / `name:` / `branch:` / `identity:` / `folder:<id>` / `active`。**`path:<abs>` で minimal-terminal の cwd から対応ワークスペースを引ける**(段階1の紐付けに使う)。

注意:
- `worktree ps --json` は約 137KB(34 ワークスペース)。`--since 7d` / `--limit` で絞れる。
- bot 系の `--bot` は、bot のチャット内で実行しない限り必須(`invalid_argument: Name the bot with --bot`)。`bot item *` の書き込み系は「bot のチャットから実行」前提で、外部クライアントが書き込むのは想定外の可能性が高い。
- terminal エージェント(CLI 版)は最初にレポートするまで `orcaSessionId` が無い。`paneKey` で `terminal list` と突き合わせる。

## 3. イベント

**CLI には購読コマンドが無い**(`orca ... --watch` 系なし)。実測で分かった手段:

| 手段 | 状況 |
|---|---|
| ポーリング | `worktree ps` / `agent list` / `bot item list` を一定間隔で。確実に使える。§4 の遅延なら 1〜2秒間隔で実用的 |
| ストリーミング購読(RPC) | `agentSession.subscribe`, `agentSession.subscribeStatus`, `terminal.subscribe`(ハンドル必須)等が存在。**unix ソケットでは `method_not_supported: requires a streaming transport`**。WebSocket(6768)経由が前提。プロトコル(暗号化含む)は未調査 |
| Orca プラグイン | `orca plugin` のワーカーが `workspace.created` / `workspace.removed` / `workspace.changed` / `agent.status.changed` を受け取れる(`orca skills get orca-plugin-authoring`)。プラグインから minimal-terminal の unix ソケットへ push する構成が可能(未試作)。`orca plugin dev emit` でテスト発火できる |
| `orca orchestration check --wait` | 自分宛メールのブロッキング待ち。ワーカー/コーディネーター用で、クライアントの状態同期には向かない |
| automations | `orca automations trigger-options --json` で一覧。トリガーは **bot 向けの外部イベントのみ**(slack/github/linear/gmail/calendar。例: `github.pr_pushed`, `ci_failed`, `ci_finished`, `linear.issue_moved`)。**Orca 内部の状態変化(エージェント終了、item 更新)は無い**。時刻トリガー(cron/`--once --by`)もある |
| webhook | `orca webhooks list/show/calls/check --bot <name>`。webhook は「外部から Orca への受信」で、Orca 状態の通知先ではない。URL は Orca の UI からコピーする運用(CLI は URL を出さない) |
| ランタイム capability | `worktree.rows-changed-event.v1`, `runtime.settings-changed-event.v1`, `mobile.relay-host-worktree-deltas.v1` 等。モバイル向けの差分配信とみられ、WebSocket 経由 |

結論: 段階1はポーリング、段階3以降でプラグイン push か WebSocket 購読を検討する。

## 4. 遅延(実測)

同一マシン、Orca 稼働中、各 7〜15 回の中央値。

### 4.1 `orca` CLI(プロセス起動込み)

| 操作 | 中央値 | 範囲 |
|---|---|---|
| `orca --version` (ランタイム非接触) | 81 ms | 80–87 |
| `orca status` | 120 ms | 118–127 |
| `orca terminal list` / `show` / `read` / `read --screen` / `send` | 118–122 ms | 116–130 |
| `orca repo list` | 122 ms | 120–124 |
| `orca orchestration inbox` | 124 ms | 122–127 |
| `orca agent list` / `show` / `read` | 134–138 ms | 127–160 |
| `orca worktree list` / `show` | 139–142 ms | 136–158 |
| `orca automations trigger-options` | 140 ms | 139–156 |
| `orca bot item list` | 143 ms | 142–177 |
| `orca worktree ps`(`--agent-wait` 付きでも同じ) | 144–147 ms | 141–152 |
| `orca automations list` | 152 ms | 147–179 |
| `orca bot work list` | 162 ms | 161–174 |
| `orca terminal create`(1回) | 244 ms | — |

下限 ≈ 80ms は Node(Electron-as-node)の起動コスト。ランタイム処理自体は数 ms。

### 4.2 unix ソケット直叩き(NDJSON、1リクエスト1接続、15回)

| メソッド | 中央値 | 最大 | 応答サイズ |
|---|---|---|---|
| `status.get` | 0.7 ms | 1.6 | 14 KB |
| `terminal.list` | 0.8 ms | 1.4 | 14 KB |
| `bots.list` | 0.3 ms | 8.9 | 2 KB |
| `agent.list` | 2.4 ms | 3.2 | 21 KB |
| `worktree.ps` | 2.6 ms | 12.3 | 91 KB |

→ **CLI 経由は直叩きの約 50〜400 倍遅い**。ポーリングを CLI 経由でやると毎回プロセスを起こすので、段階1の後半で直叩きに寄せる価値がある。

### 4.3 その他

- `terminal wait --for tui-idle` は**通常のシェルでは終わらない**(指定 timeout まで待って `{"code":"timeout"}`)。TUI エージェント(claude/codex)専用。`--for exit` は未実測。
- `terminal send` の応答に `prompt.provider: "unsupported"` が出る(エージェント非検出のシェルでは入力受理のみ確認できる)。

## 5. 端末の読み書き

```sh
orca terminal list [--worktree <sel>] --json           # handle, worktreeId, tabId, leafId, title, preview, writable, lastOutputAt
orca terminal create --worktree active --title X --json # handle を返す
orca terminal send --terminal <h> --text "cmd" --enter --json
orca terminal read --terminal <h> --json                # result.terminal.tail[] (行), nextCursor / latestCursor
orca terminal read --terminal <h> --cursor <n> --limit 1000 --json   # 差分取得
orca terminal read --terminal <h> --screen --json       # tail に加え tailRows(描画済み画面)
orca terminal wait --terminal <h> --for exit|tui-idle --timeout-ms N --json
orca terminal close --terminal <h> --json
```

- 実測(一時ターミナル): `echo` を送って `tail` に入力行と出力行が返った。`source:"stream"`(蓄積出力)。`--screen` は描画画面。
- ハンドル `term_<uuid>` は**ランタイム起動ごとに変わる**。再起動後は `terminal list` で引き直す(`terminal_handle_stale`)。`title` は不安定なので照合に使わない。`worktree ps` の `agents[].paneKey` と `terminal list` の `tabId:leafId` で結ぶ。
- 他エージェントへの指示は `terminal send` ではなく `orchestration send`(メール)を使う、が Orca の規約。

## 6. Needs you(item の ask)への回答

- item は **bot ごとの案件**で、`status: needs_you` のとき `question`(`--ask` で付いた質問と選択肢)を持つ。一覧は `orca bot item list --bot <name> --status needs-you --json` で **bot ごと**。全 bot 横断の一覧コマンドは見つからなかった(`bot list` → 各 bot で `item list` を回す)。
- bot(エージェント)が立てる: `orca bot item set <n> --status needs-you --comment "文脈" --ask "質問" --option A --option B --recommended 2`。
- **回答するのは人間(owner)で、Orca の UI のクイック返信かコメント**。回答すると bot のメールに届き item が `in_progress` に戻る。`bot item *` は「bot 側」の CLI で、**owner として回答する公開 CLI は見つからなかった**。
- 回答の代替候補(いずれも未検証、書き込みになるため今回は実行していない):
  1. `orca orchestration send --to bot:<name> --item <n> --type ... --body ...` — item を持つチャットに届く。bot の次ターンの入力になるので、実質「回答」として機能する見込み。ただし item の `question` 状態が UI の回答として閉じるかは不明。
  2. `bots.items.comment` RPC を直叩き(owner 権限で通るか不明)。
  3. ワーカーの ask: `orca orchestration ask`(ワーカー→コーディネーター)に対する `orca orchestration reply --id <msgId> --body ...`。これは確実に公開 CLI。
- 未解決: 「owner として item の question に答える」正式な手段。段階2で Orca 側(ドキュメント/ issue)に確認する。

## 7. 制約・未解決点

1. **イベント購読が無い**(CLI)。unix ソケットは非ストリーミング。WebSocket 購読は未調査。
2. **非公開 RPC に依存するリスク**。CLI の `--json` は比較的安定だが、直叩きはバージョン依存。`status.capabilities[]` と `appVersion` で互換確認し、失敗時は CLI にフォールバックする設計にする。
3. `worktree ps` が大きい(137KB)。差分取得は無い → `--since` と間引き。
4. WebSocket が `0.0.0.0:6768` で待受している。本クライアントは使わないが、ユーザーに伝える価値あり。
5. 認証トークンは runtime.json(0600)にあり、起動ごとに変わりうる。クライアントは**毎回読み直す**。トークンをログ/設定/session ファイルに書かない。
6. owner としての Needs you 回答手段が不明(§6)。
7. `orchestration inbox` はワーカー(Run 未バインド)からは使えない。クライアントは自分のメールボックスを持たない前提にする。
8. リモート Orca(`--environment`)では `worktree current` が使えず、ハンドルはサーバー単位。段階1は **local のみ**。
9. ワークスペース未登録ディレクトリ(Orca 管理外)では `path:` 解決が失敗する → 「Orca 外」として扱う。
10. 実装前に要確認: unix ソケットでの常駐接続・同時多重化、`terminal.read` のカーソル差分の直叩き動作。

## 8. 現状コード(minimal-terminal)

| 領域 | 現状 |
|---|---|
| IPC `src/pane/ipc.rs` / `src/pane/ipc_proto.rs` | `mt-edit` 用の unix ソケットサーバー(`$XDG_RUNTIME_DIR/minimal-terminal/ipc-<pid>.sock` か `~/.config/minimal-terminal/run/`、dir 0700 / socket 0600)。1行JSON、サイズ制限、検証済みリクエストだけを `smol::channel` で GUI に渡す。`ipc::shell_env` が各ペインのシェルに環境変数を渡す |
| `src/workspace.rs` | `Workspace { groups: Vec<Group>, cur, sidebar, sidebar_mode, ... }`、`Group { name, tabs, active_tab }`。`watch_ipc`(IPC 受信ループ)、`watch_agents`(1秒ごとに前景プロセスを背景スレッドで走査)、`watch_files`、`watch_session` が `cx.spawn_in` の常駐タスク |
| サイドバー | グループ一覧。`group_agent()` が前景プロセスから `agent_icons::pick` でアイコンを選び、`group_icon_slot` で行に描く(`ui.show_group_icons` / `ui.group_icons`) |
| `src/ui/agent_icons.rs` | `IconRule`(Matcher + Icon)。プロセス情報ベースのエージェント検出。Orca 情報は使っていない |
| 非同期 | `smol` + gpui の `cx.spawn_in` / `background_executor`。HTTP/tokio は無い |
| 設定 | `src/settings/schema.rs` が設定項目の唯一の定義(項目追加時は `config.schema.json` と `docs/ai-config.md` を再生成) |

つまり「バックグラウンドでポーリングして `cx.notify()`」という形は `watch_agents` が既に持っており、OrcaClient はそれと同じ型で足せる。

## 9. OrcaClient 設計案(Rust)

### 9.1 層

```
src/orca/
  mod.rs        公開型 + OrcaHandle(GUI 側が持つ)
  transport.rs  Transport trait: call(method, params) -> Result<Value>
                  - SocketTransport: runtime.json を読み、unix ソケット NDJSON(既定)
                  - CliTransport:    `orca <args> --json` を子プロセス実行(フォールバック)
  model.rs      serde 型: Workspace, AgentRow, Terminal, BotItem, ...(#[serde(default)] / 未知フィールド許容)
  poller.rs     背景スレッド: 定期取得 → 差分検出 → channel で GUI に通知
  link.rs       ペイン cwd → Orca ワークスペース(`worktree.show` path: 解決 / ps 結果の path 照合)
```

- 依存は追加しない(`std::os::unix::net::UnixStream` + `serde_json`、プロセス起動は `std::process`)。既に `ipc.rs` が同じ方針。
- GUI スレッドでブロックしない。`ipc.rs` と同様、背景スレッド → `smol::channel` → `cx.spawn_in` で `Workspace` に渡す。
- 失敗は黙って縮退する: Orca が無い/落ちた/バージョン不一致なら `OrcaState::Unavailable` を返し、UI は何も出さない(機能は純粋に追加)。
- `config.yaml` に `orca.enabled`(既定 false)、`orca.poll_ms`、`orca.cli`(既定は `$ORCA_CLI_COMMAND` → `orca`)を追加(`src/settings/schema.rs` 経由)。

### 9.2 型(スケッチ)

```rust
pub enum OrcaState { Unavailable(String), Ready(Snapshot) }
pub struct Snapshot { pub workspaces: Vec<OrcaWorkspace>, pub items: Vec<BotItem>, pub at: Instant }
pub struct OrcaWorkspace { pub id: String, pub path: PathBuf, pub name: String, pub status: String,
                           pub agents: Vec<OrcaAgent>, pub pr: Option<u32>, pub unread: bool }
pub struct OrcaAgent { pub session_id: Option<String>, pub kind: AgentKind, pub agent_type: String,
                       pub state: AgentState /* Working|Done|Idle|Unknown */, pub last_message: Option<String> }
pub struct BotItem { pub number: u32, pub bot: String, pub title: String, pub status: ItemStatus,
                     pub question: Option<Question> }
pub trait Transport: Send { fn call(&mut self, method: &str, params: serde_json::Value) -> Result<serde_json::Value, OrcaError>; }
```

- 未知の `state`/`status` は `Unknown(String)` に落とし、パース失敗で全体を捨てない。
- 互換確認: 起動時に `status.get` の `appVersion` と `capabilities` を見る。必須 capability が無ければ該当機能だけ無効化。

### 9.3 UI への反映(最小)

- サイドバーのグループ行: `group_agent()`(プロセス由来)に加え、Orca の `agents[].state` で**状態ドット**(working / done・unread / needs-you)を重ねる。アイコン決定ロジックは変えない。
- Needs you 件数をステータスバーに出す(段階2)。

## 10. 段階計画

| 段階 | 内容 | 完了条件 | リスク |
|---|---|---|---|
| 0(本PR) | 調査とドキュメント | 本書 | — |
| 1 | **読み取り専用**。`orca/` 層(CliTransport + SocketTransport、モデル、poller)、`orca.enabled` 設定、ペイン cwd → ワークスペース紐付け、サイドバーに agent 状態ドット | Orca 起動中のみ表示、停止/未導入でも従来通り動く。ユニットテスト(モデルのパース、縮退) | 非公開 RPC のスキーマ変動 |
| 2 | **Needs you**: item 一覧(bot ごと)をステータスバー/パネルに表示、選択肢の表示。回答は §6 の検証結果次第(未確定なら「Orca で開く」導線のみ) | 件数が正しく出る | owner 回答手段が未確定 |
| 3 | **端末連携**: Orca 管理下ターミナルの `read`(カーソル差分)を閲覧ペインとして表示、`send` で入力。ハンドル再解決(stale) | 表示が遅延 < 300ms(直叩き前提) | ハンドルの寿命、二重入力 |
| 4 | **イベント化**: Orca プラグインで `workspace.*` / `agent.status.changed` を minimal-terminal の unix ソケットに push、またはストリーミング購読。ポーリング間隔を延ばす | ポーリング無しで状態が更新される | プラグイン配布・承認、WebSocket 認証 |
| 5 | **操作**: worktree/エージェントの起動(`worktree create --agent`, `agent launch`)、item へのコメント | ユーザー確認つきで実行 | 破壊的操作は必ず確認ダイアログ |

原則:
- 各段階は機能フラグ(`orca.*`)の裏に置き、Orca が無い環境で挙動を変えない。
- 書き込み系(段階3以降)は「自分が作った対象だけ」を既定にし、削除/終了系は実装しない。
- 段階1の着手前に、§7 の 10(ソケット多重化、カーソル差分)を小さな検証で潰す。

## 付録: 再現コマンド

```sh
orca status --json
orca worktree ps --json --since 7d
orca agent list --json
orca bot list --json
orca bot item list --bot <name> [--status needs-you] --json
orca bot work list --bot <name> --json
orca automations trigger-options --json
orca skills get orca-cli            # 公式のCLIガイド
orca agent-context --json           # 全コマンドのスキーマ(約 430KB)
```

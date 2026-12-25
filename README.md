# linux-auto-update-template

Ubuntu / Kubuntu 系 Linux 向けの **ユーザー層・システム層 日次自動更新（Rust std-only）**、**APT unattended-upgrades 設定**、**systemd ユニット／タイマー**、および **Git リポジトリ fast-forward 自動同期（`agent-pull`）** のサニタイズ済みテンプレートリポジトリです。

## 構成

```text
.
├── AGENTS.md                            # コントリビュータ / AI エージェント向けガイドライン
├── apt/
│   └── 99-auto-updates.conf             # /etc/apt/apt.conf.d/99-auto-updates.conf
├── config/
│   ├── auto-close-snaps.example         # Snap 更新時に一時停止を許可するアプリ一覧
│   └── repos.list.example               # auto-update-user / agent-pull 対象のローカルリポジトリ一覧
├── scripts/
│   ├── auto-update-user.rs              # ユーザー層自動更新（rustup / pnpm / pipx / uv / gh / flatpak --user / cargo-update / npm -g / git pull）
│   ├── auto-update-system.rs            # システム層自動更新（apt / snap + allowlist close / flatpak --system / fwupd refresh）
│   └── agent-pull.sh                    # fast-forward 専用 Git 自動同期（未コミット変更がある場合はスキップ）
├── systemd/
│   ├── user/
│   │   ├── auto-update-user.service
│   │   └── auto-update-user.timer       # 毎日 02:45 + 最大 15 分ジッター
│   └── system/
│       ├── auto-update-system.service
│       └── auto-update-system.timer     # 毎日 02:10 + 最大 20 分ジッター
└── .github/workflows/ci.yml             # Rust 構文・フォーマット・警告チェック + secret-gates
```

## 設計方針

- **依存ゼロ Rust（std-only）**: `auto-update-user.rs` / `auto-update-system.rs` は外部クレート不要。`rust-script` または `rustc -O` でそのまま実行・ビルドできます。
- **フェイルセーフ**:
  - ロックファイル（`user.lock` / `/run/lock/auto-update-system.lock`）で多重起動を防止。
  - Git 自動更新は `git status --porcelain` が空のときのみ `git pull --ff-only` を実行し、作業中ブランチを破壊しません。
  - `fwupdmgr` はメタデータ更新と通知ログ記録のみ行い、再起動を伴うファームウェア適用は自動実行しません。
  - `auto-update-system.rs` の Snap 自動クローズは `AUTO_UPDATE_SNAP_ALLOWLIST`（既定: `/etc/auto-update/auto-close-snaps`）に明記されたアプリのみ対象です。
  - 各 systemd サービスユニットの `[Unit]` に `OnFailure=` 失敗通知フック（オプトイン）を用意しており、通知用テンプレートユニットと組み合わせて異常終了を検知できます。
- **シークレット非保持**: トークンや個人パスはコードに含めず、環境変数とローカル設定ファイルで注入します。

## 環境変数

| 変数 | 対象 | 既定値 | 説明 |
| --- | --- | --- | --- |
| `AUTO_UPDATE_DIR` | `auto-update-user.rs` | `~/.local/share/auto-update` | ログ・ロック・ステータス出力先 |
| `AUTO_UPDATE_REPOS_FILE` | `auto-update-user.rs` | `~/.config/auto-update/repos.list` | fast-forward 対象リポジトリ一覧 |
| `AUTO_UPDATE_NPM_EXCLUDE_PREFIX` | `auto-update-user.rs` | なし | `npm outdated -g` 自動更新から除外するパッケージ接頭辞 |
| `AUTO_UPDATE_TZ_OFFSET_SECS` | `auto-update-user.rs` / `auto-update-system.rs` | `0`（UTC） | ログタイムスタンプの UTC オフセット秒（例: JST は `32400`） |
| `AUTO_UPDATE_USER` | `auto-update-system.rs` | なし | Snap 一時停止時に `systemctl --user` を実行するデスクトップユーザー名 |
| `AUTO_UPDATE_SNAP_ALLOWLIST` | `auto-update-system.rs` | `/etc/auto-update/auto-close-snaps` | Snap 更新時に一時停止を許可するアプリ一覧ファイル |
| `AGENT_PULL_REPOS_FILE` | `agent-pull.sh` | `~/.config/auto-update/repos.list` | `agent-pull.sh` が同期するローカルリポジトリ一覧 |
| `AGENT_PULL_NTFY` | `agent-pull.sh` | なし | 更新検知時に通知する `ntfy.sh` トピック名（空なら無効） |

## セットアップ

### 1. ユーザー層（`auto-update-user` / `agent-pull`）

```bash
mkdir -p ~/.local/share/auto-update ~/.local/share/agent-pull ~/.config/auto-update ~/.config/systemd/user
cp scripts/auto-update-user.rs ~/.local/share/auto-update/
cp scripts/agent-pull.sh ~/.local/share/agent-pull/pull.sh
chmod +x ~/.local/share/auto-update/auto-update-user.rs ~/.local/share/agent-pull/pull.sh
cp config/repos.list.example ~/.config/auto-update/repos.list
cp systemd/user/auto-update-user.{service,timer} ~/.config/systemd/user/

# 読み取り専用チェック
rust-script ~/.local/share/auto-update/auto-update-user.rs --check

# Git fast-forward 同期の手動実行（任意で cron / systemd user timer に登録）
~/.local/share/agent-pull/pull.sh

# タイマー有効化
systemctl --user daemon-reload
systemctl --user enable --now auto-update-user.timer
```

### 2. システム層（`auto-update-system` / APT）

```bash
tmpdir="$(mktemp -d)"
rustc --edition 2021 -O scripts/auto-update-system.rs -o "$tmpdir/auto-update-system"
sudo install -m 0755 "$tmpdir/auto-update-system" /usr/local/sbin/auto-update-system
rm -rf "$tmpdir"
sudo install -m 0644 apt/99-auto-updates.conf /etc/apt/apt.conf.d/99-auto-updates.conf
sudo install -m 0644 systemd/system/auto-update-system.{service,timer} /etc/systemd/system/

# 任意: Snap 自動クローズ対象とデスクトップユーザーを指定
sudo mkdir -p /etc/auto-update
sudo cp config/auto-close-snaps.example /etc/auto-update/auto-close-snaps
# 必要なら systemd drop-in で AUTO_UPDATE_USER=<your-user> や AUTO_UPDATE_TZ_OFFSET_SECS=32400 を設定

sudo systemctl daemon-reload
sudo systemctl enable --now auto-update-system.timer
```

### 3. 失敗通知（`OnFailure=`）の設定（任意）

`auto-update-system.service` と `auto-update-user.service` の `[Unit]` には、サービスが失敗した際に通知ユニットを起動するための `OnFailure=systemd-failure-notify@%n.service` がコメントアウト状態で含まれています（通知ユニット未作成環境でのエラーを防ぐため、既定では無効です）。

1. 通知用テンプレートユニットを配置します（例: システム層は `/etc/systemd/system/systemd-failure-notify@.service`、ユーザー層は `~/.config/systemd/user/systemd-failure-notify@.service`）。

```ini
[Unit]
Description=Failure notification for %i

[Service]
Type=oneshot
# 例: 任意の通知スクリプトへ失敗ユニット名 (%i) を渡す
ExecStart=/usr/local/bin/notify-systemd-failure %i
```

2. サービス側の `OnFailure=` コメントを外すか、drop-in で有効化して `daemon-reload` を実行します。

```bash
# システム層（drop-in で有効化する場合）
sudo systemctl edit auto-update-system.service
# [Unit]
# OnFailure=systemd-failure-notify@%n.service
sudo systemctl daemon-reload

# ユーザー層（drop-in で有効化する場合）
systemctl --user edit auto-update-user.service
# [Unit]
# OnFailure=systemd-failure-notify@%n.service
systemctl --user daemon-reload
```

## ローカル検証

```bash
rustfmt --check --edition 2021 scripts/auto-update-user.rs scripts/auto-update-system.rs
tmpdir="$(mktemp -d)"
rustc --edition 2021 --crate-type bin -D warnings scripts/auto-update-user.rs -o "$tmpdir/auto-update-user"
rustc --edition 2021 --crate-type bin -D warnings scripts/auto-update-system.rs -o "$tmpdir/auto-update-system"
rm -rf "$tmpdir"
bash -n scripts/agent-pull.sh
```

## ライセンス

[GNU Affero General Public License v3.0 or later (AGPL-3.0-or-later)](LICENSE)

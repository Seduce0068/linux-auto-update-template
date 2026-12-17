# linux-auto-update-template

Ubuntu / Kubuntu 系 Linux 向けの **ユーザー層・システム層 日次自動更新（Rust std-only）**、**APT unattended-upgrades 設定**、**systemd ユニット／タイマー**、および **Git リポジトリ fast-forward 自動同期（`agent-pull`）** のサニタイズ済みテンプレートリポジトリです。

## 構成

```text
.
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
└── .github/workflows/ci.yml             # Rust 構文・警告チェック + secret-gates
```

## 設計方針

- **依存ゼロ Rust（std-only）**: `auto-update-user.rs` / `auto-update-system.rs` は外部クレート不要。`rust-script` または `rustc -O` でそのまま実行・ビルドできます。
- **フェイルセーフ**:
  - ロックファイル（`user.lock` / `/run/lock/auto-update-system.lock`）で多重起動を防止。
  - Git 自動更新は `git status --porcelain` が空のときのみ `git pull --ff-only` を実行し、作業中ブランチを破壊しません。
  - `fwupdmgr` はメタデータ更新と通知ログ記録のみ行い、再起動を伴うファームウェア適用は自動実行しません。
  - `auto-update-system.rs` の Snap 自動クローズは `AUTO_UPDATE_SNAP_ALLOWLIST`（既定: `/etc/auto-update/auto-close-snaps`）に明記されたアプリのみ対象です。
- **シークレット非保持**: トークンや個人パスはコードに含めず、環境変数（`AUTO_UPDATE_DIR`, `AUTO_UPDATE_REPOS_FILE`, `AUTO_UPDATE_USER`, `AUTO_UPDATE_SNAP_ALLOWLIST`, `AGENT_PULL_REPOS_FILE`, `AGENT_PULL_NTFY`）で注入します。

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

# タイマー有効化
systemctl --user daemon-reload
systemctl --user enable --now auto-update-user.timer
```

### 2. システム層（`auto-update-system` / APT）

```bash
rustc --edition 2021 -O scripts/auto-update-system.rs -o /tmp/auto-update-system
sudo install -m 0755 /tmp/auto-update-system /usr/local/sbin/auto-update-system
sudo install -m 0644 apt/99-auto-updates.conf /etc/apt/apt.conf.d/99-auto-updates.conf
sudo install -m 0644 systemd/system/auto-update-system.{service,timer} /etc/systemd/system/

# 任意: Snap 自動クローズ対象とデスクトップユーザーを指定
sudo mkdir -p /etc/auto-update
sudo cp config/auto-close-snaps.example /etc/auto-update/auto-close-snaps
# 必要なら systemd drop-in で AUTO_UPDATE_USER=<your-user> を設定

sudo systemctl daemon-reload
sudo systemctl enable --now auto-update-system.timer
```

## ライセンス

[GNU Affero General Public License v3.0 or later (AGPL-3.0-or-later)](LICENSE)

# AGENTS.md

Guidelines for AI coding agents and contributors working in `linux-auto-update-template`.

## Repository Purpose

Sanitized public template for Ubuntu/Kubuntu Linux daily user-scope and system-scope auto-updates (Rust std-only scripts), APT unattended-upgrades configuration, systemd units/timers, and fast-forward-only Git repository sync (`agent-pull.sh`).

## Tier 0 Sanitization Rules (Mandatory)

This is a **public template repository**. Never commit:

- Personal usernames, home directory paths (e.g., `/home/<real-user>`), hostnames, or private domains
- Personal repository paths, ntfy topics, API keys, tokens, or secrets
- Machine-specific tool lists that are not guarded by `command_exists` or externalized via env/config files

All machine-specific values must be injected via environment variables or local config files under `~/.config/auto-update/` or `/etc/auto-update/`.

## Upstream Drift Prevention

When syncing fixes from private configs (e.g., `home-config/auto-update` or `home-config/agent-pull`):

- Preserve env-var parameterization (`AUTO_UPDATE_DIR`, `AUTO_UPDATE_REPOS_FILE`, `AUTO_UPDATE_USER`, `AUTO_UPDATE_SNAP_ALLOWLIST`, `AUTO_UPDATE_TZ_OFFSET_SECS`, `AUTO_UPDATE_NPM_EXCLUDE_PREFIX`, `AGENT_PULL_REPOS_FILE`, `AGENT_PULL_NTFY`).
- Keep `scripts/auto-update-*.rs` strictly Rust std-only (`--edition 2021`, zero external crates).
- Update `README.md` whenever environment variables, config files, or systemd units change.

## Verification Before Opening a PR

Run all checks locally before committing:

```bash
rustfmt --check --edition 2021 scripts/auto-update-user.rs scripts/auto-update-system.rs
tmpdir="$(mktemp -d)"
rustc --edition 2021 --crate-type bin -D warnings scripts/auto-update-user.rs -o "$tmpdir/auto-update-user"
rustc --edition 2021 --crate-type bin -D warnings scripts/auto-update-system.rs -o "$tmpdir/auto-update-system"
rm -rf "$tmpdir"
bash -n scripts/agent-pull.sh
betterleaks dir .
```

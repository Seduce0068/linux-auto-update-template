#!/usr/bin/env rust-script
//! User-scope auto-updater for developer runtimes, package managers, and clean git repos.
//! std-only; never prints secret values. Run with --check for read-only status.
//! ```cargo
//! [package]
//! edition = "2021"
//! ```

#![forbid(unsafe_code)]
#![deny(warnings)]

use std::env;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

const LOG_NAME: &str = "user.log";

fn home() -> PathBuf {
    env::var_os("HOME").map(PathBuf::from).unwrap_or_default()
}

fn base_dir() -> PathBuf {
    env::var_os("AUTO_UPDATE_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".local/share/auto-update"))
}

fn repos_file() -> PathBuf {
    env::var_os("AUTO_UPDATE_REPOS_FILE")
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".config/auto-update/repos.list"))
}

fn tz_offset_secs() -> i64 {
    env::var("AUTO_UPDATE_TZ_OFFSET_SECS")
        .ok()
        .and_then(|v| v.parse::<i64>().ok())
        .unwrap_or(0)
}

fn stamp() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let offset = tz_offset_secs();
    let local = secs + offset;
    let days = local.div_euclid(86_400);
    let rem = local.rem_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    let sign = if offset >= 0 { '+' } else { '-' };
    let abs_off = offset.abs();
    format!(
        "{year:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}{sign}{:02}:{:02}",
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60,
        abs_off / 3600,
        (abs_off % 3600) / 60,
    )
}

fn log(path: &Path, msg: &str) {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(meta) = fs::metadata(path) {
        if meta.len() > 5 * 1024 * 1024 {
            let rotated = path.with_extension("log.1");
            let _ = fs::rename(path, rotated);
        }
    }
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "[{}] {msg}", stamp());
    }
}

fn command_exists(program: &str) -> bool {
    Command::new("sh")
        .args(["-c", "command -v \"$1\" >/dev/null 2>&1", "--", program])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

fn capture(program: &str, args: &[&str], timeout_secs: u32) -> Option<String> {
    let mut cmd = Command::new("timeout");
    cmd.arg(timeout_secs.to_string()).arg(program).args(args);
    let out = cmd.stdin(Stdio::null()).output().ok()?;
    if !out.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

// npm outdated returns exit 1 when updates exist even though stdout is valid JSON.
fn capture_with_codes(
    program: &str,
    args: &[&str],
    timeout_secs: u32,
    ok_codes: &[i32],
) -> Option<String> {
    let mut cmd = Command::new("timeout");
    cmd.arg(timeout_secs.to_string()).arg(program).args(args);
    let out = cmd.stdin(Stdio::null()).output().ok()?;
    let code = out.status.code()?;
    if !ok_codes.contains(&code) {
        return None;
    }
    Some(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn run_step(log_path: &Path, name: &str, program: &str, args: &[&str], timeout_secs: u32) -> bool {
    if !command_exists(program) {
        log(log_path, &format!("SKIP {name}: {program} not installed"));
        return true;
    }
    log(
        log_path,
        &format!("START {name}: {program} {}", args.join(" ")),
    );
    let mut cmd = Command::new("timeout");
    cmd.arg(timeout_secs.to_string()).arg(program).args(args);
    match cmd.stdin(Stdio::null()).output() {
        Ok(out) => {
            let stdout = String::from_utf8_lossy(&out.stdout);
            let stderr = String::from_utf8_lossy(&out.stderr);
            let tail: String = format!("{stdout}\n{stderr}")
                .lines()
                .rev()
                .take(30)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect::<Vec<_>>()
                .join("\n");
            if !tail.trim().is_empty() {
                log(log_path, &format!("OUTPUT {name}:\n{tail}"));
            }
            let ok = out.status.success();
            log(
                log_path,
                &format!("END {name}: {}", if ok { "OK" } else { "FAIL" }),
            );
            ok
        }
        Err(err) => {
            log(log_path, &format!("END {name}: EXEC_ERROR {err}"));
            false
        }
    }
}

fn check(log_path: &Path) -> i32 {
    println!("AUTO_UPDATE_USER_CHECK {}", stamp());
    for (label, cmd, args) in [
        ("rustc", "rustc", vec!["--version"]),
        ("cargo", "cargo", vec!["--version"]),
        ("npm", "npm", vec!["--version"]),
        ("pnpm", "pnpm", vec!["--version"]),
        ("pipx", "pipx", vec!["--version"]),
        ("uv", "uv", vec!["--version"]),
        ("gh", "gh", vec!["--version"]),
    ] {
        let args_ref: Vec<&str> = args.iter().map(|s| s.as_ref()).collect();
        match capture(cmd, &args_ref, 30) {
            Some(v) => println!("{label}: {}", v.lines().next().unwrap_or("")),
            None => println!("{label}: unavailable"),
        }
    }
    let out = capture(
        "sh",
        &[
            "-c",
            "npm outdated -g --json 2>/dev/null | jq 'keys | length'",
        ],
        180,
    );
    println!(
        "npm_outdated_global: {}",
        out.unwrap_or_else(|| "unknown".to_string())
    );
    let _ = log_path;
    0
}

fn load_repos() -> Vec<PathBuf> {
    let Ok(contents) = fs::read_to_string(repos_file()) else {
        return Vec::new();
    };
    let home_str = home().display().to_string();
    contents
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(|line| {
            let expanded = if let Some(rest) = line.strip_prefix("~/") {
                format!("{home_str}/{rest}")
            } else {
                line.replace("$HOME", &home_str)
            };
            PathBuf::from(expanded)
        })
        .collect()
}

fn git_clean_update(log_path: &Path, repo: &Path) -> bool {
    let rp = repo.display().to_string();
    if !repo.join(".git").exists() {
        return true;
    }
    let status = capture("git", &["-C", &rp, "status", "--porcelain"], 30).unwrap_or_default();
    if !status.trim().is_empty() {
        log(log_path, &format!("SKIP git pull {rp}: dirty worktree"));
        return true;
    }
    let ok = run_step(
        log_path,
        &format!("git-pull {rp}"),
        "git",
        &["-C", &rp, "pull", "--ff-only"],
        300,
    );
    if !ok {
        log(
            log_path,
            &format!(
                "WARN git-pull failed {rp}: diverged branches or unreachable remote; resolve manually"
            ),
        );
    }
    ok
}

fn npm_global_latest(log_path: &Path, failures: &mut Vec<String>) {
    if !command_exists("npm") || !command_exists("jq") {
        log(log_path, "SKIP npm-global-latest: npm or jq not installed");
        return;
    }
    let json = match capture_with_codes("npm", &["outdated", "-g", "--json"], 300, &[0, 1]) {
        Some(v) => v,
        None => {
            log(log_path, "npm outdated failed; skipping bulk npm update");
            failures.push("npm-outdated".to_string());
            return;
        }
    };
    let exclude_prefix = env::var("AUTO_UPDATE_NPM_EXCLUDE_PREFIX").unwrap_or_default();
    let jq_filter = if exclude_prefix.is_empty() {
        "to_entries[] | .key + \"\\t\" + .value.latest".to_string()
    } else {
        format!(
            "to_entries[] | select(.key | startswith($prefix) | not) | .key + \"\\t\" + .value.latest"
        )
    };
    let mut jq_cmd = Command::new("jq");
    jq_cmd.arg("-r");
    if !exclude_prefix.is_empty() {
        jq_cmd.args(["--arg", "prefix", &exclude_prefix]);
    }
    jq_cmd
        .arg(&jq_filter)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());

    let mut child = match jq_cmd.spawn() {
        Ok(c) => c,
        Err(_) => {
            failures.push("npm-jq".to_string());
            return;
        }
    };
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(json.as_bytes());
        let _ = stdin.flush();
    }
    let list = match child.wait_with_output() {
        Ok(out) if out.status.success() => String::from_utf8_lossy(&out.stdout).to_string(),
        _ => {
            failures.push("npm-jq".to_string());
            return;
        }
    };
    let packages: Vec<String> = list
        .lines()
        .filter_map(|line| {
            let mut parts = line.split('\t');
            let name = parts.next()?.trim();
            let latest = parts.next()?.trim();
            if name.is_empty() || latest.is_empty() {
                None
            } else {
                Some(format!("{name}@{latest}"))
            }
        })
        .collect();
    log(
        log_path,
        &format!("npm global latest packages: {}", packages.len()),
    );
    for chunk in packages.chunks(25) {
        let mut args: Vec<String> = vec![
            "install".to_string(),
            "-g".to_string(),
            "--no-audit".to_string(),
            "--no-fund".to_string(),
        ];
        args.extend(chunk.iter().cloned());
        let refs: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
        if !run_step(log_path, "npm-global-latest", "npm", &refs, 3600) {
            failures.push("npm-global-latest".to_string());
        }
    }
}

// Worst case of the fixed phases: cargo-update bootstrap 3600 s, the 13_200 s
// of per-step timeouts and npm 3600 s. Git pulls add 330 s per repository.
const FIXED_PHASE_TIMEOUT_SECS: u64 = 20_400;

// A lock without a readable PID is trusted for twice the fixed worst case.
const UNKNOWN_PID_STALE_SECS: u64 = 2 * FIXED_PHASE_TIMEOUT_SECS;

fn parse_lock_pid(contents: &str) -> Option<u32> {
    contents
        .lines()
        .next()?
        .trim()
        .parse()
        .ok()
        .filter(|pid| *pid > 0)
}

// Some(true): alive, Some(false): gone, None: /proc is unavailable.
// A recycled PID only makes the lock look busy, never stale, so it cannot
// cause two concurrent runs.
fn pid_alive(pid: u32) -> Option<bool> {
    let proc_dir = Path::new("/proc");
    if !proc_dir.is_dir() {
        return None;
    }
    Some(proc_dir.join(pid.to_string()).exists())
}

// A live PID wins over age: a long run may legitimately hold the lock for
// hours. Without a usable PID the age decides.
fn lock_is_stale(pid: Option<u32>, age_secs: u64, alive: Option<bool>) -> bool {
    match (pid, alive) {
        (Some(_), Some(true)) => false,
        (Some(_), Some(false)) => true,
        _ => age_secs >= UNKNOWN_PID_STALE_SECS,
    }
}

fn lock_state(lock_path: &Path) -> (String, Option<SystemTime>) {
    let modified = fs::metadata(lock_path)
        .ok()
        .and_then(|meta| meta.modified().ok());
    let contents = fs::read_to_string(lock_path).unwrap_or_default();
    (contents, modified)
}

fn try_create_lock(lock_path: &Path) -> std::io::Result<()> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(lock_path)?;
    let _ = writeln!(file, "{}", std::process::id());
    Ok(())
}

// Try `create_new` first and break the lock at most once, only when its PID is
// dead or its age exceeds the worst-case run time.
fn acquire_lock(lock_path: &Path, log_path: &Path) -> bool {
    match try_create_lock(lock_path) {
        Ok(()) => return true,
        Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(err) => {
            log(log_path, &format!("cannot acquire lock: {err}"));
            return false;
        }
    }
    let (contents, modified) = lock_state(lock_path);
    let pid = parse_lock_pid(&contents);
    let age_secs = modified
        .and_then(|time| SystemTime::now().duration_since(time).ok())
        .map(|age| age.as_secs())
        .unwrap_or(u64::MAX);
    if !lock_is_stale(pid, age_secs, pid.and_then(pid_alive)) {
        eprintln!("auto-update-user already running or lock is fresh");
        return false;
    }
    // Keep a lock that was replaced after the staleness check.
    if lock_state(lock_path) == (contents, modified) {
        let _ = fs::remove_file(lock_path);
    }
    match try_create_lock(lock_path) {
        Ok(()) => true,
        Err(err) => {
            log(
                log_path,
                &format!("cannot acquire lock after stale-lock cleanup: {err}"),
            );
            false
        }
    }
}

fn main() -> ExitCode {
    let check_mode = env::args()
        .skip(1)
        .any(|a| a == "--check" || a == "--dry-run");
    let dir = base_dir();
    let log_path = dir.join(LOG_NAME);
    let _ = fs::create_dir_all(&dir);
    if check_mode {
        return ExitCode::from(check(&log_path) as u8);
    }

    let lock_path = dir.join("user.lock");
    if !acquire_lock(&lock_path, &log_path) {
        return ExitCode::FAILURE;
    }

    log(&log_path, "==== AUTO UPDATE USER START ====");
    let mut failures: Vec<String> = Vec::new();

    if command_exists("cargo") && capture("cargo", &["install-update", "--version"], 30).is_none() {
        log(
            &log_path,
            "WARN cargo-install-update missing; bootstrapping with: cargo install cargo-update --locked",
        );
        if !run_step(
            &log_path,
            "cargo-install-update-bootstrap",
            "cargo",
            &["install", "cargo-update", "--locked"],
            3600,
        ) {
            failures.push("cargo-install-update-bootstrap".to_string());
        }
    }

    let steps: &[(&str, &str, &[&str], u32)] = &[
        ("rustup-self", "rustup", &["self", "update"], 600),
        ("rustup-stable", "rustup", &["update", "stable"], 1800),
        ("pnpm", "pnpm", &["self-update", "-y"], 900),
        ("pipx", "pipx", &["upgrade-all"], 1800),
        ("uv-tools", "uv", &["tool", "upgrade", "--all"], 1800),
        (
            "gh-extensions",
            "gh",
            &["extension", "upgrade", "--all"],
            900,
        ),
        (
            "flatpak-user",
            "flatpak",
            &["update", "--user", "-y", "--noninteractive"],
            1800,
        ),
        (
            "cargo-install-update",
            "cargo",
            &["install-update", "-a"],
            3600,
        ),
    ];
    for (name, program, args, timeout) in steps {
        if !run_step(&log_path, name, program, args, *timeout) {
            failures.push((*name).to_string());
        }
    }

    npm_global_latest(&log_path, &mut failures);

    for repo in load_repos() {
        if !git_clean_update(&log_path, &repo) {
            failures.push(format!("git-pull:{}", repo.display()));
        }
    }

    let status = dir.join("user.status");
    let text = format!(
        "time={}\nfailures={}\n{}\n",
        stamp(),
        failures.len(),
        if failures.is_empty() {
            "OK".to_string()
        } else {
            failures.join(",")
        }
    );
    let _ = fs::write(&status, text);
    log(
        &log_path,
        &format!(
            "==== AUTO UPDATE USER END: failures={} ====",
            failures.len()
        ),
    );
    let _ = fs::remove_file(&lock_path);
    if failures.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_lock_pid_accepts_first_line_only() {
        assert_eq!(parse_lock_pid("1234\n"), Some(1234));
        assert_eq!(parse_lock_pid(" 42 \nignored"), Some(42));
    }

    #[test]
    fn parse_lock_pid_rejects_invalid_values() {
        assert_eq!(parse_lock_pid(""), None);
        assert_eq!(parse_lock_pid("not-a-pid"), None);
        assert_eq!(parse_lock_pid("0"), None);
        assert_eq!(parse_lock_pid("-1"), None);
    }

    #[test]
    fn live_pid_is_never_stale() {
        assert!(!lock_is_stale(Some(1234), u64::MAX, Some(true)));
    }

    #[test]
    fn dead_pid_is_stale_even_when_recent() {
        assert!(lock_is_stale(Some(1234), 0, Some(false)));
    }

    #[test]
    fn unknown_pid_uses_age_threshold() {
        assert!(!lock_is_stale(None, UNKNOWN_PID_STALE_SECS - 1, None));
        assert!(lock_is_stale(None, UNKNOWN_PID_STALE_SECS, None));
    }

    #[test]
    fn missing_proc_falls_back_to_age_threshold() {
        assert!(!lock_is_stale(Some(1234), 60, None));
        assert!(lock_is_stale(Some(1234), UNKNOWN_PID_STALE_SECS, None));
    }
}

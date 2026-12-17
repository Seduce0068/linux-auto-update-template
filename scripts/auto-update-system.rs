#!/usr/bin/env rust-script
//! System-scope auto-updater (APT / Snap / Flatpak system / fwupd refresh).
//! Install as /usr/local/sbin/auto-update-system and run from systemd.
//! std-only; firmware updates are refreshed/reported but not auto-applied.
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

const LOG_PATH: &str = "/var/log/auto-update-system.log";
const LOCK_PATH: &str = "/run/lock/auto-update-system.lock";
const DEFAULT_SNAP_ALLOWLIST: &str = "/etc/auto-update/auto-close-snaps";

fn snap_allowlist_path() -> PathBuf {
    env::var_os("AUTO_UPDATE_SNAP_ALLOWLIST")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(DEFAULT_SNAP_ALLOWLIST))
}

fn target_desktop_user() -> Option<String> {
    env::var("AUTO_UPDATE_USER")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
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

fn log(msg: &str) {
    let path = Path::new(LOG_PATH);
    if let Ok(meta) = fs::metadata(path) {
        if meta.len() > 5 * 1024 * 1024 {
            let _ = fs::rename(path, "/var/log/auto-update-system.log.1");
        }
    }
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "[{}] {msg}", stamp());
    }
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

fn run_step(name: &str, program: &str, args: &[&str], timeout_secs: u32) -> bool {
    log(&format!("START {name}: {program} {}", args.join(" ")));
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
                log(&format!("OUTPUT {name}:\n{tail}"));
            }
            let ok = out.status.success();
            log(&format!("END {name}: {}", if ok { "OK" } else { "FAIL" }));
            ok
        }
        Err(err) => {
            log(&format!("END {name}: EXEC_ERROR {err}"));
            false
        }
    }
}

fn run_step_captured(
    name: &str,
    program: &str,
    args: &[&str],
    timeout_secs: u32,
) -> (bool, String) {
    log(&format!("START {name}: {program} {}", args.join(" ")));
    let mut cmd = Command::new("timeout");
    cmd.arg(timeout_secs.to_string())
        .arg(program)
        .args(args)
        .stdin(Stdio::null());
    match cmd.output() {
        Ok(out) => {
            let stdout = String::from_utf8_lossy(&out.stdout);
            let stderr = String::from_utf8_lossy(&out.stderr);
            let combined = format!("{stdout}\n{stderr}");
            let tail: String = combined
                .lines()
                .rev()
                .take(30)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect::<Vec<_>>()
                .join("\n");
            if !tail.trim().is_empty() {
                log(&format!("OUTPUT {name}:\n{tail}"));
            }
            let ok = out.status.success();
            log(&format!("END {name}: {}", if ok { "OK" } else { "FAIL" }));
            (ok, combined)
        }
        Err(err) => {
            log(&format!("END {name}: EXEC_ERROR {err}"));
            (false, err.to_string())
        }
    }
}

fn parse_snap_allowlist(contents: &str) -> Vec<String> {
    contents
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(str::to_string)
        .collect()
}

fn snap_allowlist() -> Vec<String> {
    fs::read_to_string(snap_allowlist_path())
        .map(|contents| parse_snap_allowlist(&contents))
        .unwrap_or_default()
}

fn user_uid() -> Option<u32> {
    let user = target_desktop_user()?;
    let out = Command::new("id").arg("-u").arg(&user).output().ok()?;
    if !out.status.success() {
        return None;
    }
    String::from_utf8_lossy(&out.stdout).trim().parse().ok()
}

fn with_user_session(cmd: &mut Command) -> bool {
    let Some(uid) = user_uid() else {
        return false;
    };
    let runtime = format!("/run/user/{uid}");
    if !Path::new(&runtime).exists() {
        return false;
    }
    cmd.env("XDG_RUNTIME_DIR", &runtime).env(
        "DBUS_SESSION_BUS_ADDRESS",
        format!("unix:path={runtime}/bus"),
    );
    true
}

fn snap_scopes(name: &str) -> Vec<String> {
    let pattern = format!("snap.{name}.*.scope");
    let mut cmd = Command::new("systemctl");
    cmd.args([
        "--user",
        "list-units",
        "--type=scope",
        "--all",
        "--no-legend",
        "--plain",
        "--no-pager",
        &pattern,
    ]);
    if !with_user_session(&mut cmd) {
        return Vec::new();
    }
    let Ok(out) = cmd.output() else {
        return Vec::new();
    };
    if !out.status.success() {
        return Vec::new();
    }
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let unit = fields.next()?;
            let load = fields.next()?;
            let active = fields.next()?;
            if unit.ends_with(".scope") && load == "loaded" && active == "active" {
                Some(unit.to_string())
            } else {
                None
            }
        })
        .collect()
}

fn close_snap_apps(name: &str) -> bool {
    let scopes = snap_scopes(name);
    if scopes.is_empty() {
        return true;
    }
    let mut ok = true;
    for unit in scopes {
        let mut cmd = Command::new("systemctl");
        cmd.args(["--user", "stop", &unit]);
        if !with_user_session(&mut cmd) {
            return false;
        }
        match cmd.output() {
            Ok(out) if out.status.success() => {
                log(&format!("SNAP_CLOSE ok: {unit}"));
            }
            Ok(out) => {
                log(&format!(
                    "SNAP_CLOSE fail: {unit}: {}",
                    String::from_utf8_lossy(&out.stderr).trim()
                ));
                ok = false;
            }
            Err(err) => {
                log(&format!("SNAP_CLOSE exec_error: {unit}: {err}"));
                ok = false;
            }
        }
    }
    ok
}

fn snap_failure_is_running_apps(output: &str) -> bool {
    let combined = output.to_lowercase();
    combined.contains("has running apps") || combined.contains("is in use")
}

fn check() -> i32 {
    println!("AUTO_UPDATE_SYSTEM_CHECK {}", stamp());
    let upgradable = capture(
        "sh",
        &[
            "-c",
            "apt list --upgradable 2>/dev/null | tail -n +2 | wc -l",
        ],
        120,
    )
    .unwrap_or_else(|| "unknown".to_string());
    println!("apt_upgradable: {upgradable}");
    let snap =
        capture("snap", &["refresh", "--list"], 120).unwrap_or_else(|| "unknown".to_string());
    println!(
        "snap_refresh_list: {}",
        snap.lines().take(10).collect::<Vec<_>>().join(" | ")
    );
    let fw = capture(
        "sh",
        &[
            "-c",
            "fwupdmgr get-updates 2>/dev/null | tail -n +1 | head -n 20",
        ],
        180,
    )
    .unwrap_or_else(|| "unknown".to_string());
    println!("fwupd_updates:\n{fw}");
    0
}

fn main() -> ExitCode {
    if env::args()
        .skip(1)
        .any(|a| a == "--check" || a == "--dry-run")
    {
        return ExitCode::from(check() as u8);
    }
    if effective_uid() != 0 {
        eprintln!("auto-update-system must run as root");
        return ExitCode::FAILURE;
    }

    if Path::new(LOCK_PATH).exists() {
        eprintln!("auto-update-system already running or stale lock present: {LOCK_PATH}");
        return ExitCode::FAILURE;
    }
    if let Err(err) = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(LOCK_PATH)
    {
        eprintln!("cannot acquire lock: {err}");
        return ExitCode::FAILURE;
    }

    log("==== AUTO UPDATE SYSTEM START ====");
    let mut failures: Vec<String> = Vec::new();

    if !run_step(
        "apt-update",
        "apt-get",
        &["-o", "Acquire::ForceIPv4=true", "update"],
        1800,
    ) {
        failures.push("apt-update".to_string());
    }
    if !run_step(
        "apt-dist-upgrade",
        "env",
        &[
            "DEBIAN_FRONTEND=noninteractive",
            "apt-get",
            "-o",
            "Acquire::ForceIPv4=true",
            "-y",
            "-o",
            "Dpkg::Options::=--force-confdef",
            "-o",
            "Dpkg::Options::=--force-confold",
            "dist-upgrade",
        ],
        7200,
    ) {
        failures.push("apt-dist-upgrade".to_string());
    }
    if !run_step("apt-clean", "apt-get", &["-y", "autoclean"], 600) {
        failures.push("apt-clean".to_string());
    }
    let (snap_ok, snap_output) = run_step_captured("snap-refresh", "snap", &["refresh"], 3600);
    if !snap_ok {
        let retry = if snap_failure_is_running_apps(&snap_output) {
            let allowed = snap_allowlist();
            if allowed.is_empty() {
                log(&format!(
                    "SNAP_RETRY skipped: no allowlist in {}",
                    snap_allowlist_path().display()
                ));
                false
            } else {
                let mut all_closed = true;
                for name in &allowed {
                    if !close_snap_apps(name) {
                        all_closed = false;
                    }
                }
                if all_closed {
                    run_step("snap-refresh-retry", "snap", &["refresh"], 3600)
                } else {
                    log("SNAP_RETRY skipped: one or more snap app closures failed");
                    false
                }
            }
        } else {
            false
        };
        if !retry {
            failures.push("snap-refresh".to_string());
        }
    }
    if !run_step(
        "flatpak-system-update",
        "flatpak",
        &["update", "--system", "-y", "--noninteractive"],
        3600,
    ) {
        failures.push("flatpak-system-update".to_string());
    }
    if !run_step("fwupd-refresh", "fwupdmgr", &["refresh", "--force"], 1200) {
        failures.push("fwupd-refresh".to_string());
    }
    // Firmware application is intentionally manual: it may require reboot or be irreversible.
    let updates = capture(
        "sh",
        &["-c", "fwupdmgr get-updates 2>/dev/null | head -n 20"],
        180,
    )
    .unwrap_or_default();
    if !updates.trim().is_empty() {
        log(&format!(
            "FIRMWARE_UPDATES_AVAILABLE (manual apply):\n{updates}"
        ));
    }

    let reboot = PathBuf::from("/var/run/reboot-required");
    if reboot.exists() {
        log("REBOOT_REQUIRED: a pending kernel or critical library update needs a reboot");
    }

    let status = PathBuf::from("/var/lib/auto-update-system.status");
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
    log(&format!(
        "==== AUTO UPDATE SYSTEM END: failures={} ====",
        failures.len()
    ));
    let _ = fs::remove_file(LOCK_PATH);
    if failures.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn effective_uid() -> u32 {
    // std has no geteuid; reading /proc/self/status is safe and portable on Linux.
    let text = fs::read_to_string("/proc/self/status").unwrap_or_default();
    for line in text.lines() {
        if let Some(value) = line.strip_prefix("Uid:") {
            if let Some(effective) = value.split_whitespace().nth(1) {
                return effective.parse::<u32>().unwrap_or(1);
            }
        }
    }
    1
}

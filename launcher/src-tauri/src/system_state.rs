//! Persistent reboot-required tracking that auto-clears after a real Windows reboot
//! and cross-checks live OS pagefile state (`PagingFiles` vs `ExistingPageFiles` /
//! `GlobalMemoryStatusEx`).

use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

const BOOT_TIME_DRIFT_TOLERANCE_SECS: u64 = 120;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RebootState {
    pub reasons: Vec<String>,
    pub boot_time_utc: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RebootStatus {
    pub required: bool,
    pub reasons: Vec<String>,
    pub cleared_after_reboot: bool,
}

pub fn state_file_path() -> Option<PathBuf> {
    let local = std::env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty())?;
    Some(
        PathBuf::from(local)
            .join("DukkanGames")
            .join("Port")
            .join("system-state.json"),
    )
}

pub fn load_at(path: &Path) -> Option<RebootState> {
    let text = fs::read_to_string(path).ok()?;
    serde_json::from_str(&text).ok()
}

pub fn save_at(path: &Path, state: &RebootState) -> Result<()> {
    let parent = path
        .parent()
        .context("system-state.json path has no parent directory")?;
    fs::create_dir_all(parent)
        .with_context(|| format!("Failed to create {}", parent.display()))?;
    let json = serde_json::to_vec_pretty(state).context("Failed to serialize RebootState")?;
    let tmp_path = parent.join(format!(
        ".system-state.{}.tmp",
        std::process::id()
    ));
    {
        let mut file = fs::File::create(&tmp_path)
            .with_context(|| format!("Failed to create {}", tmp_path.display()))?;
        file.write_all(&json)
            .with_context(|| format!("Failed to write {}", tmp_path.display()))?;
        file.sync_all().ok();
    }
    if path.exists() {
        let _ = fs::remove_file(path);
    }
    fs::rename(&tmp_path, path).with_context(|| {
        format!(
            "Failed to move {} to {}",
            tmp_path.display(),
            path.display()
        )
    })?;
    Ok(())
}

/// Computes the Windows boot Unix timestamp in seconds (`now_unix - GetTickCount64() / 1000`).
/// Returns `0` on non-Windows platforms.
#[cfg(windows)]
pub fn current_boot_time_utc() -> u64 {
    use windows::Win32::System::SystemInformation::GetTickCount64;
    let now_unix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    // SAFETY: GetTickCount64 takes no arguments and cannot fail.
    let uptime_secs = unsafe { GetTickCount64() } / 1000;
    now_unix.saturating_sub(uptime_secs)
}

#[cfg(not(windows))]
pub fn current_boot_time_utc() -> u64 {
    0
}

fn push_unique(out: &mut Vec<String>, reason: &str) {
    let trimmed = reason.trim();
    if trimmed.is_empty() {
        return;
    }
    if !out.iter().any(|existing| existing == trimmed) {
        out.push(trimmed.to_owned());
    }
}

/// Records reboot reasons for the current boot, deduplicating and merging with any
/// reasons already persisted during the same boot session.
pub fn record_reboot_reasons_at(
    path: &Path,
    reasons: &[&str],
    current_boot_utc: u64,
) -> Result<RebootState> {
    let mut merged: Vec<String> = Vec::new();
    if let Some(existing) = load_at(path) {
        if existing.boot_time_utc >= current_boot_utc.saturating_sub(BOOT_TIME_DRIFT_TOLERANCE_SECS)
        {
            for r in existing.reasons {
                push_unique(&mut merged, &r);
            }
        }
    }
    for r in reasons {
        push_unique(&mut merged, r);
    }
    let state = RebootState {
        reasons: merged,
        boot_time_utc: current_boot_utc,
    };
    save_at(path, &state)?;
    Ok(state)
}

pub fn record_reboot_reasons(reasons: &[&str]) -> Result<RebootState> {
    let path = state_file_path().context("LOCALAPPDATA is not set")?;
    record_reboot_reasons_at(&path, reasons, current_boot_time_utc())
}

/// Evaluates whether a Windows reboot is currently required by combining persisted
/// same-boot reasons with live OS mismatch detections. Persisted reasons from a prior
/// boot (`boot_time_utc < current_boot_utc - 120s`) are automatically cleared.
pub fn evaluate_reboot_required(
    persisted: Option<RebootState>,
    current_boot_utc: u64,
    live_pagefile_mismatch: bool,
    live_hags_mismatch: bool,
) -> RebootStatus {
    let mut reasons: Vec<String> = Vec::new();
    let mut cleared_after_reboot = false;

    if let Some(state) = persisted {
        let is_stale_boot =
            state.boot_time_utc < current_boot_utc.saturating_sub(BOOT_TIME_DRIFT_TOLERANCE_SECS);
        if is_stale_boot {
            if !state.reasons.is_empty() {
                cleared_after_reboot = true;
            }
        } else {
            for r in state.reasons {
                push_unique(&mut reasons, &r);
            }
        }
    }

    if live_pagefile_mismatch {
        push_unique(&mut reasons, "pagefile");
    }
    if live_hags_mismatch {
        push_unique(&mut reasons, "hags");
    }

    RebootStatus {
        required: !reasons.is_empty(),
        reasons,
        cleared_after_reboot,
    }
}

#[cfg(windows)]
fn reg_query_value(key: &str, name: &str) -> Option<String> {
    let out = crate::process::command("reg")
        .args(["query", key, "/v", name])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    for line in text.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix(name) {
            if rest.starts_with(char::is_whitespace) {
                let mut parts = rest.split_whitespace();
                let _reg_type = parts.next()?;
                let val_start = rest.find(_reg_type)? + _reg_type.len();
                return Some(rest[val_start..].trim().to_owned());
            }
        }
    }
    None
}

#[cfg(windows)]
fn parse_custom_paging_entries(paging_files: &str) -> Vec<(String, u64, u64)> {
    let mut out = Vec::new();
    for part in paging_files.split("\\0") {
        let entry = part.trim();
        if entry.is_empty() {
            continue;
        }
        let mut tokens = entry.split_whitespace();
        let Some(path) = tokens.next() else {
            continue;
        };
        if path.starts_with('?') {
            continue;
        }
        let drive = match path.get(..2) {
            Some(d) if d.as_bytes()[0].is_ascii_alphabetic() && d.as_bytes()[1] == b':' => {
                d.to_ascii_lowercase()
            }
            _ => continue,
        };
        let init_mb = tokens
            .next()
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(0);
        let max_mb = tokens
            .next()
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(0);
        if init_mb > 0 || max_mb > 0 {
            out.push((drive, init_mb, max_mb));
        }
    }
    out
}

#[cfg(windows)]
fn query_memory_status() -> Option<(u64, u64)> {
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut status = MEMORYSTATUSEX {
        dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // SAFETY: `dwLength` is initialized to the struct size and `status` is valid stack memory.
    unsafe { GlobalMemoryStatusEx(&mut status) }.ok()?;
    Some((status.ullTotalPhys, status.ullTotalPageFile))
}

#[cfg(windows)]
fn detect_live_pagefile_mismatch() -> bool {
    const MEMORY_KEY: &str =
        r"HKLM\SYSTEM\CurrentControlSet\Control\Session Manager\Memory Management";
    let Some(paging) = reg_query_value(MEMORY_KEY, "PagingFiles") else {
        return false;
    };
    let custom = parse_custom_paging_entries(&paging);
    if custom.is_empty() {
        return false;
    }
    let existing_lower = reg_query_value(MEMORY_KEY, "ExistingPageFiles")
        .unwrap_or_default()
        .to_ascii_lowercase();

    for (drive, _, _) in &custom {
        let needle = format!("{drive}\\pagefile.sys");
        if !existing_lower.contains(&needle) {
            return true;
        }
    }

    let total_init_mb: u64 = custom.iter().map(|(_, init, _)| *init).sum();
    if total_init_mb > 0 {
        if let Some((total_phys, total_commit)) = query_memory_status() {
            // Allow 10% overhead tolerance for Windows rounding/kernel reservations.
            let expected_min_commit = total_phys.saturating_add(
                total_init_mb.saturating_mul(1024 * 1024).saturating_mul(9) / 10,
            );
            if total_commit < expected_min_commit {
                return true;
            }
        }
    }
    false
}

#[cfg(not(windows))]
fn detect_live_pagefile_mismatch() -> bool {
    false
}

/// Loads `system-state.json`, clears it on disk if a real reboot occurred, checks live
/// pagefile mismatch against `PagingFiles` / `ExistingPageFiles` / `GlobalMemoryStatusEx`,
/// and returns the resulting [`RebootStatus`].
pub fn current_reboot_status() -> RebootStatus {
    let path = state_file_path();
    let persisted = path.as_deref().and_then(load_at);
    let boot_utc = current_boot_time_utc();
    let live_pagefile_mismatch = detect_live_pagefile_mismatch();
    let status = evaluate_reboot_required(persisted, boot_utc, live_pagefile_mismatch, false);
    if status.cleared_after_reboot {
        if let Some(p) = path {
            let _ = fs::remove_file(p);
        }
    }
    status
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn persist_and_reload_deduplicates_reasons() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("DukkanGames").join("Port").join("system-state.json");

        let saved = record_reboot_reasons_at(&path, &["pagefile", "hags", "pagefile"], 1_700_000_000)
            .unwrap();
        assert_eq!(saved.boot_time_utc, 1_700_000_000);
        assert_eq!(saved.reasons, vec!["pagefile", "hags"]);

        let loaded = load_at(&path).unwrap();
        assert_eq!(loaded, saved);

        // Same boot merges instead of wiping earlier reasons.
        let merged = record_reboot_reasons_at(&path, &["hags", "vcredist"], 1_700_000_030).unwrap();
        assert_eq!(merged.reasons, vec!["pagefile", "hags", "vcredist"]);

        let raw = fs::read_to_string(&path).unwrap();
        assert!(raw.contains("\"bootTimeUtc\""));
        assert!(raw.contains("\"reasons\""));
    }

    #[test]
    fn auto_clears_when_boot_time_advances_past_120s() {
        let persisted = Some(RebootState {
            reasons: vec!["pagefile".into(), "hags".into()],
            boot_time_utc: 1_700_000_000,
        });
        let status = evaluate_reboot_required(persisted, 1_700_000_121, false, false);
        assert!(!status.required);
        assert!(status.reasons.is_empty());
        assert!(status.cleared_after_reboot);
    }

    #[test]
    fn keeps_pending_when_same_boot_within_120s() {
        let persisted = Some(RebootState {
            reasons: vec!["hags".into()],
            boot_time_utc: 1_700_000_000,
        });
        let status = evaluate_reboot_required(persisted, 1_700_000_120, false, false);
        assert!(status.required);
        assert_eq!(status.reasons, vec!["hags"]);
        assert!(!status.cleared_after_reboot);
    }

    #[test]
    fn live_mismatch_triggers_even_without_persisted_file() {
        let status = evaluate_reboot_required(None, 1_700_000_500, true, false);
        assert!(status.required);
        assert_eq!(status.reasons, vec!["pagefile"]);
        assert!(!status.cleared_after_reboot);

        let both = evaluate_reboot_required(None, 1_700_000_500, true, true);
        assert!(both.required);
        assert_eq!(both.reasons, vec!["pagefile", "hags"]);
    }
}

//! PC Setup: checks of the PC that the usual crashes and slowdowns come from
//! (pagefile, NVIDIA shader heap profile, GPU choice, hardware scheduling,
//! driver, game files, remappers and overlays, RAM and disk), each with its
//! fix where one can be applied from here, and the import of saves from a
//! LarpCity install.
//!
//! The graphics preset by VRAM is decided here ([`recommended_preset`]) but
//! applied by the frontend, which owns the launcher config and settings.ini.

use std::{
    fs,
    path::{Path, PathBuf},
    time::SystemTime,
};

use anyhow::{Context, Result, bail};
use serde::Serialize;

use crate::{
    config::Config,
    process::{command, encode_ps_utf16le_base64},
};

include!(concat!(env!("OUT_DIR"), "/shipped_shaders.rs"));

pub(crate) const SHADOW_OD: &str = "nvidia-od/191ecaed66eea3b1.compute.dxil";

macro_rules! promoted_sidecars {
    (@file $name:expr) => {
        ($name, include_bytes!(concat!("../../../shaders/replace/", $name)))
    };
    ($($stem:literal),+ $(,)?) => {
        &[$(
            promoted_sidecars!(@file concat!($stem, ".cbvs")),
            promoted_sidecars!(@file concat!($stem, ".srvs")),
            promoted_sidecars!(@file concat!($stem, ".tsrvs")),
            promoted_sidecars!(@file concat!($stem, ".tuavs")),
        )+]
    };
}

const PROMOTED_SIDECARS: &[(&str, &[u8])] = promoted_sidecars!(
    "2dc364df5d3278b8.compute",
    "34fb51b8a0312e82.compute",
    "940c2635dc1312f4.compute",
    "f0c91b4d2578f5bf.compute",
);

fn unlinked_metadata(path: &Path) -> Option<fs::Metadata> {
    let meta = fs::symlink_metadata(path).ok()?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return None;
        }
    }
    (!meta.is_symlink()).then_some(meta)
}

fn restore_promoted_sidecars(dir: &Path) {
    use std::io::{ErrorKind, Write};

    if !unlinked_metadata(dir).is_some_and(|m| m.is_dir()) {
        return;
    }
    for &(name, bytes) in PROMOTED_SIDECARS {
        let dest = dir.join(name);
        if RELEASE_SHADERS.binary_search(&name).is_err()
            || !fs::symlink_metadata(&dest).is_err_and(|e| e.kind() == ErrorKind::NotFound)
            || !unlinked_metadata(&dest.with_extension("dxil")).is_some_and(|m| m.is_file())
        {
            continue;
        }
        if let Ok(mut file) = tempfile::NamedTempFile::new_in(dir)
            && file.write_all(bytes).is_ok()
        {
            let _ = file.persist_noclobber(dest);
        }
    }
}

pub(crate) fn repair_bundled_promoted_sidecars(config: &Config, root: &Path) {
    let bundled = root.join("shader-replace");
    if config.paths.shader_replace.as_os_str().is_empty() || config.paths.shader_replace == bundled {
        restore_promoted_sidecars(&bundled);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Status {
    Ok,
    Warn,
    Bad,
    Info,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Check {
    pub id: &'static str,
    pub title: &'static str,
    pub status: Status,
    pub detail: String,
    /// Label of the button that fixes it, when it can be fixed from here.
    pub fix: Option<&'static str>,
    /// The fix asks for administrator rights (one UAC prompt).
    pub admin: bool,
    /// The fix takes effect after a restart of Windows.
    pub reboot: bool,
}

impl Check {
    fn new(id: &'static str, title: &'static str, status: Status, detail: impl Into<String>) -> Self {
        Self { id, title, status, detail: detail.into(), fix: None, admin: false, reboot: false }
    }
    fn fix(mut self, label: &'static str, admin: bool, reboot: bool) -> Self {
        if self.status != Status::Ok {
            self.fix = Some(label);
            self.admin = admin;
            self.reboot = reboot;
        }
        self
    }
}

/// Hardware tier for automatic optimization across NVIDIA RTX generations.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum GpuTier {
    Rtx50,
    Rtx40,
    Rtx2030,
    Fallback,
}

/// Complete recommended launch + graphics profile for detected hardware.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HardwareProfile {
    pub tier: GpuTier,
    pub is_rtx: bool,
    pub supports_mfg_selector: bool,
    pub console: &'static str,
    pub texture: &'static str,
    pub upscaler: &'static str,
    pub upscaler_mode: &'static str,
    pub dlss_preset: &'static str,
    pub dlss_int8: &'static str,
    pub frame_generation: &'static str,
    pub frame_generator: &'static str,
    pub use_mfg_unlocker: bool,
    pub reflex: &'static str,
    pub draw_scale: &'static str,
    pub crowd_density: &'static str,
    pub traffic_density: &'static str,
    pub frame_rate: &'static str,
    pub motion_blur: &'static str,
    pub subrender_workers: u8,
    pub async_compute: bool,
    pub allow_tearing: bool,
    pub vsync: bool,
    pub rain_fix: bool,
    pub upscaler_sharpening: &'static str,
    pub upscaler_sharpener: &'static str,
}

/// Classifies GPU model names across consumer & workstation NVIDIA RTX families.
pub fn classify_gpu_tier(gpu: &str) -> GpuTier {
    let lower = gpu.to_ascii_lowercase();
    let is_50 = [
        "rtx 50",
        "rtx50",
        "blackwell",
        "rtx pro 6000",
        "rtx pro 5000",
        "rtx pro 4500",
        "rtx pro 4000",
        "rtx pro 2000",
    ]
    .iter()
    .any(|needle| lower.contains(needle));
    if is_50 {
        return GpuTier::Rtx50;
    }
    let is_40 = [
        "rtx 40",
        "rtx40",
        " ada",
        "l40",
        "rtx 6000 ada",
        "rtx 5000 ada",
        "rtx 4000 ada",
        "rtx 3500 ada",
        "rtx 2000 ada",
    ]
    .iter()
    .any(|needle| lower.contains(needle));
    if is_40 {
        return GpuTier::Rtx40;
    }
    if lower.contains("rtx") {
        return GpuTier::Rtx2030;
    }
    GpuTier::Fallback
}

/// Builds DukkanGames Port defaults across all 4 GPU tiers × 3 tune modes (`auto`, `dukkan-special`, `quality`):
/// - `< 11 GB` VRAM -> `series-s`, `>= 11 GB` -> `series-x`
/// - Shared baseline: `texture = "default"` (Full), `motion_blur = "off"`, `subrender_workers = 0` (Auto),
///   `async_compute = true`, `allow_tearing = true`, `vsync = false`, `rain_fix = true`,
///   `upscaler_sharpening = "0.2"`, `upscaler_sharpener = "default"` (RCAS)
/// - `dukkan-special` (and legacy `smooth` alias): pure-CPU anti-stutter tuning (`draw_scale = "90%"`,
///   `crowd_density = "75%"`, `traffic_density = "75%"`, `frame_rate = "30"`, `upscaler_mode = "performance"`)
/// - RTX 20/30 -> Preset `L`, `l-int8`/`l-perf`, Intel XeSS `2x`, `use_mfg_unlocker = false`
/// - RTX 40 -> Preset `L`, native FP8 (`off`), DLSS `2x`/`3x` + `use_mfg_unlocker = true`
/// - RTX 50 -> Preset `L`, native FP8/FP4 (`off`), DLSS `2x`/`3x`/`4x` + `use_mfg_unlocker = true`
/// - Fallback (AMD/Intel/other) -> FSR (`balanced`/`performance`/`quality`), `xess`/`fsr` FG (`off`/`2x`)
pub fn recommend_hardware_profile(gpu: &str, vram_gb: f64, mode: &str) -> HardwareProfile {
    let tier = classify_gpu_tier(gpu);
    let console = if vram_gb >= 11.0 { "series-x" } else { "series-s" };
    let normalized_mode = match mode.trim().to_ascii_lowercase().as_str() {
        "dukkan-special" | "dukkan_special" | "smooth" => "dukkan-special",
        "quality" => "quality",
        _ => "auto",
    };
    let is_dukkan_special = normalized_mode == "dukkan-special";
    let is_quality = normalized_mode == "quality";
    let draw_scale = if is_dukkan_special { "90%" } else { "125%" };
    let crowd_density = if is_dukkan_special { "75%" } else { "default" };
    let traffic_density = if is_dukkan_special { "75%" } else { "default" };
    let frame_rate = if is_dukkan_special { "30" } else { "default" };

    let (
        is_rtx,
        supports_mfg_selector,
        upscaler,
        upscaler_mode,
        dlss_preset,
        dlss_int8,
        frame_generation,
        frame_generator,
        use_mfg_unlocker,
        reflex,
    ) = match tier {
        GpuTier::Rtx50 => (
            true,
            true,
            "dlss",
            if is_dukkan_special {
                "performance"
            } else if is_quality {
                "quality"
            } else {
                "balanced"
            },
            "L",
            "off",
            if is_dukkan_special {
                "4x"
            } else if is_quality {
                "2x"
            } else {
                "3x"
            },
            "dlss",
            true,
            "on",
        ),
        GpuTier::Rtx40 => (
            true,
            true,
            "dlss",
            if is_dukkan_special {
                "performance"
            } else if is_quality {
                "quality"
            } else {
                "balanced"
            },
            "L",
            "off",
            if is_dukkan_special { "3x" } else { "2x" },
            "dlss",
            true,
            "on",
        ),
        GpuTier::Rtx2030 => (
            true,
            false,
            "dlss",
            if is_dukkan_special {
                "performance"
            } else if is_quality {
                "quality"
            } else {
                "balanced"
            },
            "L",
            if is_dukkan_special { "l-perf" } else { "l-int8" },
            "2x",
            "xess",
            false,
            "on",
        ),
        GpuTier::Fallback => (
            false,
            false,
            "fsr",
            if is_dukkan_special {
                "performance"
            } else if is_quality {
                "quality"
            } else {
                "balanced"
            },
            "default",
            "off",
            if is_dukkan_special { "2x" } else { "off" },
            "fsr",
            false,
            "off",
        ),
    };

    HardwareProfile {
        tier,
        is_rtx,
        supports_mfg_selector,
        console,
        texture: "default",
        upscaler,
        upscaler_mode,
        dlss_preset,
        dlss_int8,
        frame_generation,
        frame_generator,
        use_mfg_unlocker,
        reflex,
        draw_scale,
        crowd_density,
        traffic_density,
        frame_rate,
        motion_blur: "off",
        subrender_workers: 0,
        async_compute: true,
        allow_tearing: true,
        vsync: false,
        rain_fix: true,
        upscaler_sharpening: "0.2",
        upscaler_sharpener: "default",
    }
}

/// Recommended console profile and texture detail for a card with
/// `vram_gb` GB: Series S up to 10.9 GB, Series X from 11 GB upward,
/// keeping Texture Detail at Full (`default`) unless changed manually.
pub fn recommended_preset(vram_gb: f64) -> Option<(&'static str, &'static str)> {
    if vram_gb <= 0.0 {
        None
    } else if vram_gb < 11.0 {
        Some(("series-s", "default"))
    } else {
        Some(("series-x", "default"))
    }
}

// ---------------------------------------------------------------------------
// Small Windows readers, through the tools every Windows has (reg, tasklist).
// ---------------------------------------------------------------------------

fn run(program: &str, args: &[&str]) -> Option<String> {
    let out = command(program).args(args).output().ok()?;
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The data of value `name` under `key` as `reg query` prints it.
fn reg_value(key: &str, name: &str) -> Option<String> {
    let text = run("reg.exe", &["query", key, "/v", name])?;
    parse_reg_value(&text, name)
}

fn parse_reg_value(text: &str, name: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let line = line.trim();
        let rest = if line.len() >= name.len()
            && line.is_char_boundary(name.len())
            && line[..name.len()].eq_ignore_ascii_case(name)
        {
            &line[name.len()..]
        } else {
            return None;
        };
        if !rest.chars().next().is_some_and(char::is_whitespace) {
            return None;
        }
        let rest = rest.trim_start();
        let (_kind, data) = rest.split_once(char::is_whitespace)?;
        Some(data.trim().to_owned())
    })
}

fn dword(data: &str) -> Option<u32> {
    let trimmed = data.trim();
    let hex = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
        .unwrap_or(trimmed);
    u32::from_str_radix(hex, 16).ok()
}

/// Lower-case image names of the running processes.
fn processes() -> Vec<String> {
    run("tasklist.exe", &["/FO", "CSV", "/NH"])
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.trim().strip_prefix('"')?.split('"').next().map(str::to_ascii_lowercase))
        .collect()
}

fn ps_single_quote(text: &str) -> String {
    format!(
        "'{}'",
        text.replace('\'', "''")
            .replace(['\u{2018}', '\u{2019}', '\u{201A}', '\u{201B}'], "''")
    )
}

pub(crate) fn elevated_wrapper_ps_script(encoded_inner: &str) -> String {
    format!(
        "$ErrorActionPreference = 'Stop'; try {{ $p = Start-Process -FilePath \"$env:SystemRoot\\System32\\WindowsPowerShell\\v1.0\\powershell.exe\" -Verb RunAs -WindowStyle Hidden -Wait -PassThru -ArgumentList @('-NoProfile','-NonInteractive','-EncodedCommand','{encoded_inner}'); if ($null -eq $p) {{ exit 1 }}; exit $p.ExitCode }} catch {{ exit 1 }}"
    )
}

/// Runs `script` in an elevated PowerShell (one UAC prompt) and waits for it.
fn elevated_powershell(script: &str) -> Result<()> {
    let inner = format!("$ErrorActionPreference = 'Stop'; {script}");
    let encoded_inner = encode_ps_utf16le_base64(&inner);
    let outer = elevated_wrapper_ps_script(&encoded_inner);
    let encoded_outer = encode_ps_utf16le_base64(&outer);
    let status = command("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-EncodedCommand", &encoded_outer])
        .status()
        .context("Starting PowerShell")?;
    if !status.success() {
        bail!("The change was not made (administrator approval canceled or failed).");
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Hardware facts
// ---------------------------------------------------------------------------

#[derive(Debug, Default)]
struct Facts {
    gpu: String,
    vendor: u32,
    vram_gb: f64,
    /// NVIDIA's driver version (e.g. 572.16), from the user-mode driver version.
    nvidia_driver: Option<(u32, u32)>,
    /// Hardware (non-software) adapters.
    adapters: usize,
    ram_gb: f64,
}

#[cfg(windows)]
fn facts() -> Facts {
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let gpu_info = crate::hardware::detect_gpu_driver();
    let mut facts = Facts {
        gpu: gpu_info.gpu,
        vendor: gpu_info.vendor,
        vram_gb: gpu_info.vram_bytes as f64 / (1u64 << 30) as f64,
        nvidia_driver: gpu_info.nvidia_driver,
        adapters: gpu_info.adapters,
        ram_gb: 0.0,
    };
    unsafe {
        let mut memory = MEMORYSTATUSEX {
            dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        if GlobalMemoryStatusEx(&mut memory).is_ok() {
            facts.ram_gb = memory.ullTotalPhys as f64 / (1u64 << 30) as f64;
        }
    }
    facts
}

#[cfg(not(windows))]
fn facts() -> Facts {
    Facts::default()
}

/// NVIDIA's version from the user-mode driver version `a.b.c.d` (e.g.
/// 32.0.15.7216 → 572.16): the last digit of `c` and the four of `d`.
#[cfg(test)]
fn nvidia_version(umd: u64) -> (u32, u32) {
    crate::hardware::nvidia_version(umd)
}

/// The oldest NVIDIA driver the Setup tab is happy with.
const MIN_NVIDIA_DRIVER: (u32, u32) = (572, 16);

// ---------------------------------------------------------------------------
// Checks
// ---------------------------------------------------------------------------

const MEMORY_KEY: &str = r"HKLM\SYSTEM\CurrentControlSet\Control\Session Manager\Memory Management";
const GRAPHICS_KEY: &str = r"HKLM\SYSTEM\CurrentControlSet\Control\GraphicsDrivers";
const GPU_PREFS_KEY: &str = r"HKCU\Software\Microsoft\DirectX\UserGpuPreferences";

/// How the pagefile is set, from the `PagingFiles` value.
#[derive(Debug, PartialEq)]
enum Pagefile {
    None,
    /// System managed (on some drive, or on all of them).
    Managed,
    /// Fixed sizes: the largest maximum in MB.
    Custom(u64),
}

fn parse_pagefile(data: &str) -> Pagefile {
    let entries: Vec<&str> = data.split("\\0").map(str::trim).filter(|e| !e.is_empty()).collect();
    if entries.is_empty() {
        return Pagefile::None;
    }
    let mut largest = 0;
    for entry in entries {
        let parts: Vec<&str> = entry.split_whitespace().collect();
        let sizes: Vec<u64> = parts.iter().skip(1).filter_map(|p| p.parse().ok()).collect();
        if entry.starts_with('?') || sizes.is_empty() || sizes.iter().all(|&s| s == 0) {
            return Pagefile::Managed;
        }
        largest = largest.max(*sizes.last().unwrap_or(&0));
    }
    Pagefile::Custom(largest)
}

fn extract_drive(entry: &str) -> Option<String> {
    let trimmed = entry.trim().trim_start_matches(r"\??\");
    let bytes = trimmed.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        Some(format!("{}:", (bytes[0] as char).to_ascii_uppercase()))
    } else {
        None
    }
}

/// Drives that have a system-managed pagefile according to `PagingFiles` (and
/// `ExistingPageFiles` when `PagingFiles` uses `?:\pagefile.sys`), falling back
/// to `sys_drive` when no explicit drive letter is present (#236).
fn managed_pagefile_drives(paging_files: &str, existing: Option<&str>, sys_drive: &str) -> Vec<String> {
    let mut drives = Vec::new();
    let mut saw_auto = false;
    for entry in paging_files.split("\\0").map(str::trim).filter(|e| !e.is_empty()) {
        let parts: Vec<&str> = entry.split_whitespace().collect();
        let sizes: Vec<u64> = parts.iter().skip(1).filter_map(|p| p.parse().ok()).collect();
        let is_managed = entry.starts_with('?') || sizes.is_empty() || sizes.iter().all(|&s| s == 0);
        if !is_managed {
            continue;
        }
        if entry.starts_with('?') {
            saw_auto = true;
        } else if let Some(d) = extract_drive(entry)
            && !drives.contains(&d)
        {
            drives.push(d);
        }
    }
    if saw_auto
        && let Some(existing) = existing
    {
        for entry in existing.split("\\0").map(str::trim).filter(|e| !e.is_empty()) {
            if let Some(d) = extract_drive(entry)
                && !drives.contains(&d)
            {
                drives.push(d);
            }
        }
    }
    if drives.is_empty() {
        drives.push(extract_drive(sys_drive).unwrap_or_else(|| "C:".to_owned()));
    }
    drives
}

fn check_pagefile(facts: &Facts) -> Check {
    let title = "Windows pagefile";
    let raw = reg_value(MEMORY_KEY, "PagingFiles");
    let state = raw.as_deref().map(parse_pagefile);
    let ram_mb = (facts.ram_gb.max(0.0) * 1024.0) as u64;
    let min_commit_mb: u64 = 36 * 1024;
    let wanted_mb = min_commit_mb.saturating_sub(ram_mb).max(16 * 1024);
    let sys_drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
    match state {
        Some(Pagefile::Managed) => {
            let existing = reg_value(MEMORY_KEY, "ExistingPageFiles");
            let drives = managed_pagefile_drives(raw.as_deref().unwrap_or(""), existing.as_deref(), &sys_drive);
            let best = drives
                .iter()
                .filter_map(|d| free_gb(Path::new(&format!("{d}\\"))).map(|free| (d.as_str(), free)))
                .max_by(|a, b| a.1.total_cmp(&b.1));
            if let Some((drive, free)) = best
                && free < 20.0
            {
                Check::new(
                    "pagefile",
                    title,
                    Status::Warn,
                    format!(
                        "System managed, but only {free:.1} GB free on {drive} — Windows needs ~20 GB free to grow the pagefile or the game can crash with os error 1455."
                    ),
                )
            } else {
                Check::new("pagefile", title, Status::Ok, "System managed: Windows grows it when the game needs more memory.")
            }
        }
        Some(Pagefile::Custom(mb)) if mb >= wanted_mb => {
            Check::new("pagefile", title, Status::Ok, format!("Custom, up to {} GB.", mb / 1024))
        }
        Some(Pagefile::Custom(mb)) => Check::new(
            "pagefile",
            title,
            Status::Bad,
            format!(
                "Custom and small (up to {} GB; commit limit ~{} GB). The game and shader compiler can crash with os error 1455 / 0xC0000409 when commit runs out.",
                mb / 1024,
                (ram_mb + mb) / 1024
            ),
        )
        .fix("Set to System Managed", true, true),
        Some(Pagefile::None) => Check::new("pagefile", title, Status::Bad, "Turned off. The game needs one: crashes with os error 1455 are likely.")
            .fix("Set to System Managed", true, true),
        None => Check::new("pagefile", title, Status::Info, "Could not be read."),
    }
}

fn check_gpu(facts: &Facts) -> Check {
    let title = "Graphics card";
    if facts.gpu.is_empty() {
        return Check::new("gpu", title, Status::Info, "Could not be read.");
    }
    let vram = format!("{} · {:.0} GB VRAM", facts.gpu, facts.vram_gb);
    match facts.vendor {
        0x10de => Check::new("gpu", title, Status::Ok, vram),
        0x1002 => Check::new(
            "gpu",
            title,
            Status::Info,
            format!("{vram} · AMD Radeon (Experimental)"),
        ),
        _ => Check::new("gpu", title, Status::Warn, vram),
    }
}

fn check_driver(facts: &Facts) -> Option<Check> {
    let (major, minor) = facts.nvidia_driver?;
    let title = "NVIDIA driver";
    let detail = format!("Version {major}.{minor:02}.");
    Some(if (major, minor) < MIN_NVIDIA_DRIVER {
        Check::new(
            "driver",
            title,
            Status::Warn,
            format!(
                "{detail} Older than {}.{:02}: update for DLSS 4 / Frame Generation and fewer driver resets.",
                MIN_NVIDIA_DRIVER.0, MIN_NVIDIA_DRIVER.1
            ),
        )
        .fix("Get the latest driver", false, false)
    } else if classify_gpu_tier(&facts.gpu) == GpuTier::Rtx2030 && major < 580 {
        Check::new(
            "driver",
            title,
            Status::Info,
            format!(
                "{detail} NVIDIA R580+ (580.00 or newer) is recommended for smoother INT8 DLSS on RTX 20/30."
            ),
        )
    } else {
        Check::new("driver", title, Status::Ok, detail)
    })
}

fn check_preset(facts: &Facts, console: &str, texture: &str) -> Option<Check> {
    let (want_console, want_texture) = recommended_preset(facts.vram_gb)?;
    let title = "Settings for your VRAM";
    let ok = console == want_console && (want_texture == "default" || texture == want_texture);
    let wanted = if want_texture == "default" {
        if want_console == "series-x" {
            "Series X".to_owned()
        } else {
            "Series S".to_owned()
        }
    } else {
        "Series S and Texture Detail −2 levels (fixes textures staying black or blurry on 6 GB cards)".to_owned()
    };
    Some(if ok {
        Check::new("preset", title, Status::Ok, format!("Matches the recommendation for {:.0} GB: {wanted}.", facts.vram_gb))
    } else {
        Check::new("preset", title, Status::Warn, format!("Recommended for {:.0} GB: {wanted}.", facts.vram_gb))
            .fix("Apply recommended", false, false)
    })
}

fn check_nvprofile(facts: &Facts, exe: &Path, root: &Path) -> Option<Check> {
    if facts.vendor != 0x10de || !exe.is_file() {
        return None;
    }
    let title = "NVIDIA shader cache profile";
    let code = command(exe).current_dir(root).arg("nvprofile").status().ok()?.code();
    Some(match code {
        Some(0) => Check::new("nvprofile", title, Status::Ok, "The driver's shader heap is raised for DukkanGamesEngine.exe (fewer 0x887A0005 device resets)."),
        Some(2) => Check::new("nvprofile", title, Status::Warn, "The driver's shader heap is at its default 512 MB: 8 GB cards can hit 0x887A0005 device resets.")
            .fix("Apply NVIDIA profile", true, false),
        _ => Check::new("nvprofile", title, Status::Info, "Could not be checked."),
    })
}

fn gpu_pref_value(exe: &Path) -> Option<String> {
    reg_value(GPU_PREFS_KEY, &exe.to_string_lossy())
}

fn check_gpu_preference(facts: &Facts, exe: &Path) -> Option<Check> {
    if facts.adapters < 2 || !exe.is_file() {
        return None;
    }
    let title = "GPU used by DukkanGamesEngine.exe";
    Some(if gpu_pref_value(exe).is_some_and(|v| v.contains("GpuPreference=2")) {
        Check::new("gpupref", title, Status::Ok, "Set to High performance.")
    } else {
        Check::new(
            "gpupref",
            title,
            Status::Warn,
            "This PC has more than one GPU. Windows may run the game on the integrated one (very slow, or 0xC0000409 crashes).",
        )
        .fix("Use High performance GPU", false, false)
    })
}

fn check_hags(facts: &Facts) -> Option<Check> {
    if facts.vendor != 0x10de {
        return None;
    }
    let title = "Hardware-accelerated GPU scheduling";
    let mode = reg_value(GRAPHICS_KEY, "HwSchMode").and_then(|d| dword(&d));
    Some(match mode {
        Some(2) => Check::new("hags", title, Status::Ok, "On (needed for DLSS Frame Generation)."),
        _ => Check::new("hags", title, Status::Warn, "Off: DLSS Frame Generation cannot run without it.").fix("Turn on", true, true),
    })
}

/// Files of the game dump whose absence the title asserts on.
const GAME_FILES: &[(&str, &str)] = &[
    ("appdata0.rpf", "appdata0.rpf next to game_scarlett_master.exe"),
    (r"data\ttdb\graphics\ttdb_graphics.ttpf", r"data\ttdb\graphics\ttdb_graphics.ttpf"),
];

fn check_game_files(game_dir: &Path) -> Check {
    let title = "Game files";
    if game_dir.as_os_str().is_empty() {
        return Check::new("gamefiles", title, Status::Info, "Choose the game folder in Settings → Game & Paths first.");
    }
    let missing: Vec<&str> = GAME_FILES.iter().filter(|(p, _)| !game_dir.join(p).is_file()).map(|(_, l)| *l).collect();
    if missing.is_empty() {
        Check::new("gamefiles", title, Status::Ok, "The files the game checks at start are there.")
    } else {
        Check::new("gamefiles", title, Status::Bad, format!("Missing: {}. Re-copy your game dump.", missing.join(", ")))
    }
}

/// Summary of files inside `shader-replace/` compared against DukkanGames Port's shipped list.
#[derive(Debug, Default)]
pub struct ShaderPackAudit {
    pub shipped_files: usize,
    pub missing: std::collections::BTreeSet<&'static str>,
    pub foreign_files: Vec<PathBuf>,
    pub foreign_dxil: usize,
    pub has_victory_marker: bool,
    pub is_source_tree: bool,
}

/// Resolves the active `shader-replace` directory the same way `process.rs` does.
pub fn resolve_shader_replace_dir(config: &Config, root: &Path) -> Option<PathBuf> {
    if !config.paths.shader_replace.as_os_str().is_empty() {
        return config.paths.shader_replace.is_dir().then(|| config.paths.shader_replace.clone());
    }
    let source_shaders = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shaders/replace");
    [root.join("shader-replace"), source_shaders]
        .into_iter()
        .find(|p| p.is_dir())
}

pub(crate) fn shader_extension(name: &str) -> Option<&str> {
    let mut parts = name.split('.');
    let hash = parts.next()?;
    if hash.len() != 16
        || !hash.bytes().all(|b| b.is_ascii_hexdigit())
        || !matches!(parts.next()?, "compute" | "pixel" | "vertex" | "mesh")
    {
        return None;
    }
    let ext = parts.next()?;
    parts.next().is_none().then_some(ext)
}

pub(crate) fn release_shader_name(name: &str) -> bool {
    matches!(
        shader_extension(name),
        Some("dxil" | "views" | "interface" | "cbvs" | "srvs" | "tsrvs" | "tuavs")
    )
}

/// Audits `dir` for foreign shader-pack files (e.g. Victory/ReVictory or LarpCity packs
/// mixed into DukkanGames Port's `shader-replace/`).
pub fn audit_shader_replace(dir: &Path) -> ShaderPackAudit {
    let mut audit = ShaderPackAudit::default();
    let Ok(entries) = fs::read_dir(dir) else {
        return audit;
    };
    let files: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file())
        .collect();
    // Dev checkouts pointing directly at `shaders/replace` contain `.hlsl` sources.
    if files.iter().any(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("hlsl"))) {
        audit.is_source_tree = true;
        audit.shipped_files = files.len();
        return audit;
    }
    audit.missing.extend(RELEASE_SHADERS.iter().copied());
    for path in files {
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let lower = name.to_ascii_lowercase();
        if SHIPPED_SHADERS.binary_search(&lower.as_str()).is_ok() {
            audit.shipped_files += 1;
            audit.missing.remove(name);
        } else if lower == ".shader-pack-version" || release_shader_name(&lower) {
            if lower == ".shader-pack-version" {
                audit.has_victory_marker = true;
            }
            if lower.ends_with(".dxil") {
                audit.foreign_dxil += 1;
            }
            audit.foreign_files.push(path);
        }
    }
    audit.foreign_files.sort();
    audit
}

pub(crate) fn check_shader_replace(config: &Config, root: &Path) -> Check {
    let title = "Shader replacements";
    let custom_unset = config.paths.shader_replace.as_os_str().is_empty();
    if custom_unset {
        restore_promoted_sidecars(&root.join("shader-replace"));
    }
    let Some(dir) = resolve_shader_replace_dir(config, root) else {
        return Check::new(
            "shaders",
            title,
            Status::Bad,
            "Missing shader-replace folder next to DukkanGamesEngine.exe. Reinstall DukkanGames Port via DukkanGamesLauncher.exe or extract the full dukkangames-port-win64.zip archive into one folder.",
        );
    };
    let audit = audit_shader_replace(&dir);
    if !audit.foreign_files.is_empty() {
        let n = audit.foreign_files.len();
        let detail = if audit.has_victory_marker {
            format!(
                "Found {n} foreign file(s) in shader-replace (Victory / ReVictory shader pack detected via .shader-pack-version). Foreign shader packs use a different layout and cause missing pipelines / a black 3D world."
            )
        } else if audit.foreign_dxil > 0 {
            format!(
                "Found {n} unrecognized file(s) in shader-replace ({} foreign .dxil). Mixing shader packs from other forks (Victory, LarpCity, etc.) causes missing pipelines and a black 3D world.",
                audit.foreign_dxil
            )
        } else {
            format!(
                "Found {n} unrecognized extra file(s) in shader-replace. Clean them so only DukkanGames Port's shipped shaders remain."
            )
        };
        let status = if audit.has_victory_marker || audit.foreign_dxil > 0 {
            Status::Bad
        } else {
            Status::Warn
        };
        return Check::new("shaders", title, status, detail).fix("Remove foreign shaders", false, false);
    }
    if audit.shipped_files == 0 && !audit.is_source_tree {
        return Check::new(
            "shaders",
            title,
            Status::Bad,
            "The shader-replace folder has no DukkanGames Port shader files. Reinstall via DukkanGamesLauncher.exe or re-extract shader-replace from dukkangames-port-win64.zip.",
        );
    }
    if custom_unset && !audit.is_source_tree && !audit.missing.is_empty() {
        let missing = audit.missing.len();
        let names = audit.missing.into_iter().collect::<Vec<_>>().join(", ");
        let mut detail = format!(
            "Incomplete bundled shader pack ({missing} missing). Restore shader-replace from the matching DukkanGames Port release. Missing files: {names}"
        );
        if let Some(orphan) = RELEASE_SHADERS.iter().find(|name| {
            !name.ends_with(".dxil")
                && dir.join(name).is_file()
                && !dir.join(name).with_extension("dxil").is_file()
        }) {
            detail.push_str(&format!(" Orphaned sidecar {orphan}."));
        }
        return Check::new("shaders", title, Status::Warn, detail);
    }
    if custom_unset && !audit.is_source_tree {
        let od_path = dir.join(SHADOW_OD);
        let od_ok = fs::metadata(&od_path)
            .ok()
            .is_some_and(|meta| meta.is_file() && meta.len() > 0);
        if !od_ok {
            return Check::new(
                "shaders",
                title,
                Status::Bad,
                format!("Missing or empty bundled {SHADOW_OD}. Restore shader-replace from the matching release."),
            );
        }
        if let Some(retired) = SHIPPED_SHADERS.iter().find(|name| {
            RELEASE_SHADERS.binary_search(name).is_err() && dir.join(name).is_file()
        }) {
            return Check::new(
                "shaders",
                title,
                Status::Warn,
                format!("Retired shader file {retired} found. Restore shader-replace from the matching release."),
            );
        }
    }
    Check::new(
        "shaders",
        title,
        Status::Ok,
        format!("Clean ({} DukkanGames Port shader files, no foreign shader packs).", audit.shipped_files),
    )
}

/// Programs that remap controllers (and can swap or double buttons) and
/// overlays that hook the game's presentation.
const REMAPPERS: &[(&str, &str)] = &[
    ("ds4windows.exe", "DS4Windows"),
    ("dsx.exe", "DSX"),
    ("rewasd.exe", "reWASD"),
    ("rewasdengine.exe", "reWASD"),
    ("x360ce.exe", "x360ce"),
    ("joytokey.exe", "JoyToKey"),
    ("antimicrox.exe", "AntiMicroX"),
];
const OVERLAYS: &[(&str, &str)] = &[("rtss.exe", "RivaTuner Statistics Server"), ("msiafterburner.exe", "MSI Afterburner")];

fn running(list: &[(&str, &'static str)], procs: &[String]) -> Vec<&'static str> {
    let mut found: Vec<&'static str> = list.iter().filter(|(exe, _)| procs.iter().any(|p| p == exe)).map(|(_, n)| *n).collect();
    found.dedup();
    found
}

fn check_controllers(procs: &[String]) -> Check {
    let title = "Controller remappers";
    let found = running(REMAPPERS, procs);
    if found.is_empty() {
        Check::new(
            "remappers",
            title,
            Status::Ok,
            "None running. If buttons still feel swapped, turn off Steam Input for DukkanGames Port (when added to Steam) and the controller's own remap app (e.g. SCUF).",
        )
    } else {
        Check::new(
            "remappers",
            title,
            Status::Warn,
            format!(
                "{} running: it can swap triggers and bumpers or send each button twice. Close it while playing (DukkanGames Port reads Xbox, PlayStation and most pads directly).",
                found.join(", ")
            ),
        )
    }
}

fn check_overlays(procs: &[String]) -> Option<Check> {
    let found = running(OVERLAYS, procs);
    (!found.is_empty()).then(|| {
        Check::new(
            "overlays",
            "Overlays",
            Status::Warn,
            format!("{} running: its overlay can crash Frame Generation or cost frames. Close it if you have problems.", found.join(", ")),
        )
    })
}

#[cfg(windows)]
pub fn free_bytes(path: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetDiskFreeSpaceExW(
            lp_directory_name: *const u16,
            lp_free_bytes_available_to_caller: *mut u64,
            lp_total_number_of_bytes: *mut u64,
            lp_total_number_of_free_bytes: *mut u64,
        ) -> i32;
    }

    let probe = path
        .ancestors()
        .find(|p| p.exists())
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(path);
    if probe.as_os_str().is_empty() {
        return None;
    }
    let wide: Vec<u16> = probe.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut free_avail: u64 = 0;
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            wide.as_ptr(),
            &mut free_avail,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    (ok != 0).then_some(free_avail)
}

#[cfg(not(windows))]
pub fn free_bytes(_path: &Path) -> Option<u64> {
    None
}

fn free_gb(path: &Path) -> Option<f64> {
    free_bytes(path).map(|bytes| bytes as f64 / (1u64 << 30) as f64)
}

/// Returns a short display label for the drive/root containing `path` (e.g. `C:`).
pub fn drive_label(path: &Path) -> String {
    let probe = path
        .ancestors()
        .find(|p| p.exists())
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(path);
    let raw = probe.to_string_lossy();
    let bytes = raw.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return format!("{}:", (bytes[0] as char).to_ascii_uppercase());
    }
    if let Some(root) = probe.components().next() {
        let s = root.as_os_str().to_string_lossy();
        if !s.is_empty() {
            return s.into_owned();
        }
    }
    "/".to_owned()
}

/// Sums file sizes under `dir` recursively, stopping once `total >= cap`.
pub fn dir_size_bytes_capped(dir: &Path, cap: u64) -> u64 {
    if cap == 0 || !dir.is_dir() {
        return 0;
    }
    let mut total: u64 = 0;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(cur) = stack.pop() {
        let Ok(entries) = fs::read_dir(&cur) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_symlink() {
                continue;
            }
            if ft.is_dir() {
                stack.push(entry.path());
            } else if ft.is_file() {
                if let Ok(meta) = entry.metadata() {
                    total = total.saturating_add(meta.len());
                    if total >= cap {
                        return total;
                    }
                }
            }
        }
    }
    total
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DriveSpaceRequirement {
    pub drive: String,
    pub required_bytes: u64,
    pub free_bytes: Option<u64>,
    pub shortfall_bytes: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SpacePreflight {
    pub drives: Vec<DriveSpaceRequirement>,
    pub ok: bool,
}

/// Aggregates required bytes per drive and reports any shortfalls against available free space.
pub fn assess_space_requirements(entries: &[(&Path, u64)]) -> SpacePreflight {
    let mut drives: Vec<DriveSpaceRequirement> = Vec::new();
    for &(path, bytes) in entries {
        if bytes == 0 || path.as_os_str().is_empty() {
            continue;
        }
        let label = drive_label(path);
        if let Some(existing) = drives.iter_mut().find(|d| d.drive == label) {
            existing.required_bytes = existing.required_bytes.saturating_add(bytes);
            if existing.free_bytes.is_none() {
                existing.free_bytes = free_bytes(path);
            }
        } else {
            drives.push(DriveSpaceRequirement {
                drive: label,
                required_bytes: bytes,
                free_bytes: free_bytes(path),
                shortfall_bytes: 0,
            });
        }
    }
    let mut ok = true;
    for drive in &mut drives {
        if let Some(free) = drive.free_bytes {
            drive.shortfall_bytes = drive.required_bytes.saturating_sub(free);
            if drive.shortfall_bytes > 0 {
                ok = false;
            }
        }
    }
    SpacePreflight { drives, ok }
}

fn check_memory(facts: &Facts, cache_dir: &Path) -> Check {
    let title = "Memory and disk";
    let mut notes = Vec::new();
    let mut status = Status::Ok;
    if facts.ram_gb > 0.0 {
        if facts.ram_gb < 15.0 {
            status = Status::Warn;
            notes.push(format!("{:.0} GB RAM: 16 GB or more is needed; keep the pagefile System Managed and close other apps.", facts.ram_gb));
        } else {
            notes.push(format!("{:.0} GB RAM.", facts.ram_gb));
        }
    }
    if let Some(free) = (!cache_dir.as_os_str().is_empty()).then(|| free_gb(cache_dir)).flatten() {
        if free < 20.0 {
            status = Status::Warn;
            notes.push(format!("Only {free:.0} GB free on the shader cache drive: keep at least 20 GB free."));
        } else {
            notes.push(format!("{free:.0} GB free on the shader cache drive."));
        }
    }
    Check::new("memory", title, status, notes.join(" "))
}

/// Every check, for the launcher's config and the settings it read.
pub fn run_checks(config: &Config, root: &Path, console: &str, texture: &str) -> Vec<Check> {
    let facts = facts();
    let procs = processes();
    let exe = &config.paths.larp_exe;
    let mut checks = vec![check_gpu(&facts)];
    checks.extend(check_driver(&facts));
    checks.extend(check_preset(&facts, console, texture));
    checks.push(check_pagefile(&facts));
    if let Some(reason) = crate::cpu::incompatibility(exe) {
        checks.push(Check::new("cpu", "CPU", Status::Bad, reason));
    } else {
        checks.extend(check_nvprofile(&facts, exe, root));
    }
    checks.extend(check_gpu_preference(&facts, exe));
    checks.extend(check_hags(&facts));
    checks.push(check_game_files(&config.paths.game_dir));
    checks.push(check_shader_replace(config, root));
    checks.push(check_controllers(&procs));
    checks.extend(check_overlays(&procs));
    checks.push(check_memory(&facts, &config.paths.cache_dir));
    checks
}

fn validated_system_drive() -> Result<String> {
    let raw_drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
    let drive = raw_drive.trim();
    anyhow::ensure!(
        drive.len() == 2
            && drive.as_bytes()[0].is_ascii_alphabetic()
            && drive.as_bytes()[1] == b':',
        "Unexpected SystemDrive value"
    );
    Ok(drive.to_owned())
}

fn pagefile_ps_snippet(drive: &str) -> String {
    format!(
        "Set-ItemProperty -Path 'HKLM:\\SYSTEM\\CurrentControlSet\\Control\\Session Manager\\Memory Management' -Name PagingFiles -Type MultiString -Value @('{drive}\\pagefile.sys 0 0')"
    )
}

fn hags_ps_snippet() -> &'static str {
    // Use reg.exe add (never New-Item -Force on an existing registry key, which deletes and
    // recreates the entire GraphicsDrivers subtree and fails on protected/open subkeys).
    "& \"$env:SystemRoot\\System32\\reg.exe\" add \"HKLM\\SYSTEM\\CurrentControlSet\\Control\\GraphicsDrivers\" /v HwSchMode /t REG_DWORD /d 2 /f | Out-Null; if ($LASTEXITCODE -ne 0) { throw \"Failed to write HwSchMode (exit $LASTEXITCODE)\" }"
}

fn verify_hags_applied() -> Result<()> {
    if reg_value(GRAPHICS_KEY, "HwSchMode").and_then(|d| dword(&d)) == Some(2) {
        Ok(())
    } else {
        bail!("Hardware-accelerated GPU scheduling did not update.")
    }
}

fn verify_pagefile_applied() -> Result<()> {
    if reg_value(MEMORY_KEY, "PagingFiles")
        .as_deref()
        .map(parse_pagefile)
        == Some(Pagefile::Managed)
    {
        Ok(())
    } else {
        bail!("Windows pagefile setting did not update.")
    }
}

fn nvprofile_ps_snippet(exe: &Path, root: &Path) -> String {
    format!(
        "$nv = Start-Process -FilePath {} -ArgumentList 'nvprofile' -WorkingDirectory {} -WindowStyle Hidden -Wait -PassThru; if ($null -eq $nv -or ($nv.ExitCode -ne 0 -and $nv.ExitCode -ne 3)) {{ throw 'nvprofile failed' }}",
        ps_single_quote(&exe.to_string_lossy()),
        ps_single_quote(&root.to_string_lossy()),
    )
}

fn verify_nvprofile_applied(exe: &Path, root: &Path) -> Result<()> {
    let code = command(exe)
        .current_dir(root)
        .arg("nvprofile")
        .status()
        .ok()
        .and_then(|s| s.code());
    match code {
        Some(0) | Some(3) => Ok(()),
        Some(2) => bail!("NVIDIA shader cache profile could not be saved. Approve the Administrator (UAC) prompt and retry."),
        _ => bail!("NVIDIA shader cache profile did not persist. Check that your NVIDIA driver is active and retry."),
    }
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchFixFailure {
    pub id: String,
    pub error: String,
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchFixReport {
    pub applied: Vec<String>,
    pub messages: std::collections::BTreeMap<String, String>,
    pub failed: Vec<BatchFixFailure>,
    pub reboot_needed: bool,
}

/// Applies multiple PC Setup fixes together, collapsing all requested administrator actions
/// (`pagefile`, `hags`, `nvprofile`) into a single UAC elevation prompt and verifying each result.
pub fn apply_batch(ids: &[String], config: &Config, root: &Path) -> BatchFixReport {
    let mut report = BatchFixReport::default();
    let mut seen = std::collections::BTreeSet::new();
    let unique: Vec<String> = ids
        .iter()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty() && seen.insert(s.clone()))
        .collect();

    let mut admin_steps: Vec<(String, String)> = Vec::new();
    for id in unique {
        match id.as_str() {
            "gpupref" | "shaders" => match apply(&id, config, root) {
                Ok(msg) => {
                    report.messages.insert(id.clone(), msg);
                    report.applied.push(id);
                }
                Err(err) => report.failed.push(BatchFixFailure {
                    id,
                    error: format!("{err:#}"),
                }),
            },
            "pagefile" => match validated_system_drive() {
                Ok(drive) => admin_steps.push((id, pagefile_ps_snippet(&drive))),
                Err(err) => report.failed.push(BatchFixFailure {
                    id,
                    error: format!("{err:#}"),
                }),
            },
            "hags" => admin_steps.push((id, hags_ps_snippet().to_owned())),
            "nvprofile" => {
                let exe = &config.paths.larp_exe;
                if let Some(reason) = crate::cpu::incompatibility(exe) {
                    report.failed.push(BatchFixFailure { id, error: reason });
                } else {
                    admin_steps.push((id, nvprofile_ps_snippet(exe, root)));
                }
            }
            _ => report.failed.push(BatchFixFailure {
                id: id.clone(),
                error: format!("Nothing to apply for {id}"),
            }),
        }
    }

    if !admin_steps.is_empty() {
        if admin_steps.len() == 1 {
            let (id, _) = admin_steps.into_iter().next().unwrap();
            match apply(&id, config, root) {
                Ok(msg) => {
                    if id == "pagefile" || id == "hags" {
                        report.reboot_needed = true;
                    }
                    report.messages.insert(id.clone(), msg);
                    report.applied.push(id);
                }
                Err(err) => report.failed.push(BatchFixFailure {
                    id,
                    error: format!("{err:#}"),
                }),
            }
        } else {
            let combined = admin_steps
                .iter()
                .map(|(_, snippet)| format!("try {{ {snippet} }} catch {{ $script:hadError = 1 }}"))
                .collect::<Vec<_>>()
                .join("; ");
            let combined_script = format!("$script:hadError = 0; {combined}; exit $script:hadError");
            let exec_err = elevated_powershell(&combined_script).err();
            let exe = &config.paths.larp_exe;
            let mut admin_outcomes: Vec<(String, Result<(&'static str, bool)>)> = Vec::with_capacity(admin_steps.len());
            for (id, _) in admin_steps {
                let outcome = match id.as_str() {
                    "pagefile" => verify_pagefile_applied()
                        .map(|()| ("Pagefile set to System Managed. Restart Windows to apply it.", true)),
                    "hags" => verify_hags_applied()
                        .map(|()| ("Hardware-accelerated GPU scheduling turned on. Restart Windows to apply it.", true)),
                    "nvprofile" => verify_nvprofile_applied(exe, root)
                        .map(|()| ("NVIDIA shader cache profile applied.", false)),
                    _ => continue,
                };
                admin_outcomes.push((id, outcome));
            }
            let any_admin_applied = admin_outcomes.iter().any(|(_, res)| res.is_ok());
            for (id, outcome) in admin_outcomes {
                match outcome {
                    Ok((msg, reboot)) => {
                        if reboot {
                            report.reboot_needed = true;
                        }
                        report.messages.insert(id.clone(), msg.into());
                        report.applied.push(id);
                    }
                    Err(err) => {
                        let error_msg = if !any_admin_applied {
                            exec_err
                                .as_ref()
                                .map(|e| format!("{e:#}"))
                                .unwrap_or_else(|| format!("{err:#}"))
                        } else {
                            format!("{err:#}")
                        };
                        report.failed.push(BatchFixFailure { id, error: error_msg });
                    }
                }
            }
        }
    }

    report
}

/// Applies the system fix of check `id` (the preset is the frontend's).
pub fn apply(id: &str, config: &Config, root: &Path) -> Result<String> {
    let exe = &config.paths.larp_exe;
    match id {
        "pagefile" => {
            let drive = validated_system_drive()?;
            elevated_powershell(&pagefile_ps_snippet(&drive))?;
            verify_pagefile_applied()?;
            Ok("Pagefile set to System Managed. Restart Windows to apply it.".into())
        }
        "hags" => {
            elevated_powershell(hags_ps_snippet())?;
            verify_hags_applied()?;
            Ok("Hardware-accelerated GPU scheduling turned on. Restart Windows to apply it.".into())
        }
        "nvprofile" => {
            if let Some(reason) = crate::cpu::incompatibility(exe) {
                bail!(reason);
            }
            if !crate::process::run_nvprofile_elevated(exe, root) {
                bail!("The NVIDIA profile was not applied (administrator approval canceled or failed).")
            }
            verify_nvprofile_applied(exe, root)?;
            Ok("NVIDIA shader cache profile applied.".into())
        }
        "gpupref" => {
            let status = command("reg.exe")
                .args(["add", GPU_PREFS_KEY, "/v", &exe.to_string_lossy(), "/t", "REG_SZ", "/d", "GpuPreference=2;", "/f"])
                .status()?;
            if !status.success() {
                bail!("Windows refused the GPU preference.");
            }
            Ok("DukkanGamesEngine.exe now runs on the High performance GPU.".into())
        }
        "shaders" => {
            let dir = resolve_shader_replace_dir(config, root)
                .context("Could not find the shader-replace folder to clean.")?;
            let audit = audit_shader_replace(&dir);
            let mut removed = 0usize;
            for file in &audit.foreign_files {
                fs::remove_file(file)
                    .with_context(|| format!("Removing foreign shader file {}", file.display()))?;
                removed += 1;
            }
            if removed == 0 {
                Ok("shader-replace is already clean.".into())
            } else {
                Ok(format!(
                    "Removed {removed} foreign file(s) from shader-replace. Run Prepare Shaders once if needed."
                ))
            }
        }
        other => bail!("Nothing to apply for {other}"),
    }
}

// ---------------------------------------------------------------------------
// Saves from LarpCity
// ---------------------------------------------------------------------------

const TITLE: &str = "7952987A";

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveSource {
    /// The `data` folder holding `7952987A\saves`.
    pub data_dir: PathBuf,
    pub label: String,
    /// Story save slots (`SARC*`).
    pub slots: usize,
    /// Newest save, seconds since 1970.
    pub newest: u64,
}

/// Returns true when `<data_dir>/7952987A/saves` contains at least one save file.
pub fn has_saved_game_data(data_dir: &Path) -> bool {
    if data_dir.as_os_str().is_empty() {
        return false;
    }
    let saves = data_dir.join(TITLE).join("saves");
    if !saves.is_dir() {
        return false;
    }
    let mut stack = vec![saves];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_file() {
                return true;
            }
            if ft.is_dir() {
                stack.push(entry.path());
            }
        }
    }
    false
}

fn unique_backup_dir(title: &Path, stamp: u128) -> PathBuf {
    let base = title.join(format!("saves-backup-{stamp}"));
    if !base.exists() {
        return base;
    }
    for n in 1u32..10_000 {
        let candidate = title.join(format!("saves-backup-{stamp}-{n}"));
        if !candidate.exists() {
            return candidate;
        }
    }
    title.join(format!("saves-backup-{stamp}-{}", std::process::id()))
}

fn story_slots(saves: &Path) -> (usize, u64) {
    let mut slots = 0;
    let mut newest = 0;
    let Ok(profiles) = fs::read_dir(saves) else { return (0, 0) };
    for profile in profiles.flatten() {
        let Ok(titles) = fs::read_dir(profile.path()) else { continue };
        for title in titles.flatten() {
            let Ok(items) = fs::read_dir(title.path()) else { continue };
            for item in items.flatten() {
                if item.file_name().to_string_lossy().starts_with("SARC") {
                    slots += 1;
                    let time = item
                        .metadata()
                        .and_then(|m| m.modified())
                        .ok()
                        .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
                        .map_or(0, |d| d.as_secs());
                    newest = newest.max(time);
                }
            }
        }
    }
    (slots, newest)
}

/// LarpCity's data folders: `%LOCALAPPDATA%\larp\data`, `%APPDATA%\com.dukkangames.port\data`,
/// `%LOCALAPPDATA%\DukkanGames\Port\data`, sibling folders under `<install_root>`, the folders
/// previous launchers keep beside `larp.exe` under `%LOCALAPPDATA%` (two levels), and `extra`.
/// DukkanGames Port's own `current` is left out.
pub fn find_saves(current: &Path, extra: Option<&Path>) -> Vec<SaveSource> {
    let app_data = std::env::var_os("APPDATA").map(PathBuf::from);
    let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    find_saves_in(current, extra, app_data.as_deref(), local.as_deref())
}

fn find_saves_in(
    current: &Path,
    extra: Option<&Path>,
    app_data: Option<&Path>,
    local: Option<&Path>,
) -> Vec<SaveSource> {
    let mut candidates: Vec<(PathBuf, String)> = Vec::new();
    if let Some(app_data) = app_data {
        candidates.push((
            app_data.join("com.dukkangames.port").join("data"),
            "DukkanGames Port profile (Roaming)".into(),
        ));
    }
    if let Some(local) = local {
        candidates.push((
            local.join("DukkanGames").join("Port").join("data"),
            "DukkanGames Port profile (Local)".into(),
        ));
        candidates.push((
            local.join("com.dukkangames.port").join("data"),
            "DukkanGames Port profile".into(),
        ));
        candidates.push((local.join("larp").join("data"), "Legacy saves (AppData)".into()));
        for entry in fs::read_dir(&local).into_iter().flatten().flatten() {
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            if !(name.contains("larp") || name.contains("americas") || name.contains("gta") || name.contains("dukkan")) {
                continue;
            }
            candidates.push((entry.path().join("data"), entry.file_name().to_string_lossy().into_owned()));
            for sub in fs::read_dir(entry.path()).into_iter().flatten().flatten() {
                candidates.push((sub.path().join("data"), entry.file_name().to_string_lossy().into_owned()));
                for deeper in fs::read_dir(sub.path()).into_iter().flatten().flatten() {
                    candidates.push((deeper.path().join("data"), entry.file_name().to_string_lossy().into_owned()));
                }
            }
        }
    }
    if let Some(install_root) = current.parent() {
        candidates.push((install_root.join("data"), "Port install folder".into()));
        if let Some(gta_root) = install_root.parent() {
            candidates.push((gta_root.join("Game Files").join("data"), "Game Files folder".into()));
            for sibling in fs::read_dir(gta_root).into_iter().flatten().flatten() {
                let name = sibling.file_name().to_string_lossy().to_ascii_lowercase();
                if name.contains("port") || name.contains("dukkan") || name.contains("vodka") || name.contains("larp") || name.contains("game") {
                    candidates.push((
                        sibling.path().join("data"),
                        sibling.file_name().to_string_lossy().into_owned(),
                    ));
                }
            }
        }
    }
    if let Some(extra) = extra {
        let label = "Chosen folder".to_owned();
        candidates.push((extra.to_owned(), label.clone()));
        candidates.push((extra.join("data"), label));
    }
    let current = fs::canonicalize(current).unwrap_or_else(|_| current.to_owned());
    let mut found: Vec<SaveSource> = Vec::new();
    for (dir, label) in candidates {
        let saves = dir.join(TITLE).join("saves");
        if !saves.is_dir() {
            continue;
        }
        let canonical = fs::canonicalize(&dir).unwrap_or_else(|_| dir.clone());
        if canonical == current || found.iter().any(|f| fs::canonicalize(&f.data_dir).ok().as_ref() == Some(&canonical)) {
            continue;
        }
        let (slots, newest) = story_slots(&saves);
        if slots > 0 {
            found.push(SaveSource { data_dir: dir, label, slots, newest });
        }
    }
    found.sort_by(|a, b| b.newest.cmp(&a.newest));
    found
}

fn copy_tree(from: &Path, to: &Path) -> Result<u64> {
    fs::create_dir_all(to)?;
    let mut copied = 0;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copied += copy_tree(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), &target)?;
            copied += 1;
        }
    }
    Ok(copied)
}

/// Copies the saves of `source` (a `data` folder) into DukkanGames Port's `data_dir`,
/// after moving existing saves to `saves-backup-<time>` beside them safely via staging.
pub fn import_saves(source: &Path, data_dir: &Path) -> Result<String> {
    let canon_source = fs::canonicalize(source).unwrap_or_else(|_| source.to_owned());
    let canon_dest = fs::canonicalize(data_dir).unwrap_or_else(|_| data_dir.to_owned());
    anyhow::ensure!(
        canon_source != canon_dest,
        "Choose a different folder than DukkanGames Port's own data directory"
    );
    let from = source.join(TITLE).join("saves");
    if !from.is_dir() {
        bail!("No saves in {}", source.display());
    }
    let title = data_dir.join(TITLE);
    fs::create_dir_all(&title)?;
    let to = title.join("saves");
    let stamp = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    let staged = title.join(format!("saves-staging-{stamp}"));
    if staged.exists() {
        let _ = fs::remove_dir_all(&staged);
    }
    let copied = match copy_tree(&from, &staged) {
        Ok(n) => n,
        Err(err) => {
            let _ = fs::remove_dir_all(&staged);
            return Err(err).context("Copying the saves");
        }
    };
    let mut note = String::new();
    let mut backup_path: Option<PathBuf> = None;
    if to.exists() {
        let backup = unique_backup_dir(&title, stamp);
        if let Err(err) = fs::rename(&to, &backup) {
            let _ = fs::remove_dir_all(&staged);
            return Err(err).with_context(|| format!("Backing up {}", to.display()));
        }
        note = format!(" Your previous DukkanGames Port saves were kept in {}.", backup.display());
        backup_path = Some(backup);
    }
    if let Err(err) = fs::rename(&staged, &to) {
        let _ = fs::remove_dir_all(&staged);
        if let Some(backup) = backup_path {
            let _ = fs::rename(backup, &to);
        }
        return Err(err).context("Installing imported saves");
    }
    Ok(format!("Imported {copied} save files.{note}"))
}

fn collect_zip_save_entries(root: &Path, dir: &Path, out: &mut Vec<(String, PathBuf)>) -> Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if entry.file_type()?.is_dir() {
            collect_zip_save_entries(root, &path, out)?;
        } else if entry.file_type()?.is_file() {
            let rel = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            out.push((format!("saves/{rel}"), path));
        }
    }
    Ok(())
}

fn write_saves_zip_file(saves_dir: &Path, dest_zip: &Path) -> Result<usize> {
    let mut files = Vec::new();
    collect_zip_save_entries(saves_dir, saves_dir, &mut files)?;
    if files.is_empty() {
        bail!("No saved game files were found to back up.");
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));

    let parent = dest_zip
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;
    let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
    {
        let mut writer = zip::ZipWriter::new(&mut tmp);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        for (arc_name, src_path) in &files {
            writer.start_file(arc_name, options)?;
            let mut src = fs::File::open(src_path)?;
            std::io::copy(&mut src, &mut writer)?;
        }
        writer.finish()?;
    }
    tmp.as_file().sync_all()?;
    tmp.persist(dest_zip)
        .map_err(|e| e.error)
        .with_context(|| format!("Saving backup archive to {}", dest_zip.display()))?;
    Ok(files.len())
}

fn retain_recent_auto_backups(dir: &Path, keep: usize) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut autos: Vec<(u128, String, PathBuf)> = entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            if !(name.starts_with("pre-update-") && name.ends_with(".zip")) {
                return None;
            }
            let meta = entry.metadata().ok()?;
            if !meta.is_file() {
                return None;
            }
            let modified = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_nanos());
            Some((modified, name, entry.path()))
        })
        .collect();
    if autos.len() <= keep {
        return;
    }
    autos.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    for (_, _, old_path) in autos.into_iter().skip(keep) {
        let _ = fs::remove_file(old_path);
    }
}

fn default_pre_update_backup_mirror() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .map(|base| base.join("DukkanGames").join("Port").join("save-backups"))
}

fn unique_auto_backup_zip_path(dir: &Path, version_tag: &str, stamp: u128) -> PathBuf {
    let clean_ver: String = version_tag
        .trim()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '-'
            }
        })
        .take(32)
        .collect();
    let ver = if clean_ver.is_empty() { "update" } else { clean_ver.as_str() };
    let first = dir.join(format!("pre-update-v{ver}-{stamp}.zip"));
    if !first.exists() {
        return first;
    }
    for n in 1u32..10_000 {
        let candidate = dir.join(format!("pre-update-v{ver}-{stamp}-{n}.zip"));
        if !candidate.exists() {
            return candidate;
        }
    }
    dir.join(format!("pre-update-v{ver}-{stamp}-{}.zip", std::process::id()))
}

pub fn backup_saves_before_update_with_mirror(
    version: &str,
    candidate_dirs: &[PathBuf],
    mirror_root: Option<&Path>,
) -> Result<Vec<PathBuf>> {
    let mut seen: Vec<PathBuf> = Vec::new();
    let mut created: Vec<PathBuf> = Vec::new();
    let stamp = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());

    for raw in candidate_dirs {
        if raw.as_os_str().is_empty() || !has_saved_game_data(raw) {
            continue;
        }
        let canon = fs::canonicalize(raw).unwrap_or_else(|_| raw.clone());
        if seen.iter().any(|existing| existing == &canon) {
            continue;
        }
        seen.push(canon);

        let saves_dir = raw.join(TITLE).join("saves");
        let local_backup_dir = raw.join(TITLE).join("save-backups");
        let local_zip = unique_auto_backup_zip_path(&local_backup_dir, version, stamp);
        let count = write_saves_zip_file(&saves_dir, &local_zip)?;
        if count == 0 {
            continue;
        }
        retain_recent_auto_backups(&local_backup_dir, 5);
        created.push(local_zip.clone());

        if let Some(mirror_dir) = mirror_root {
            let mirror_canon = fs::canonicalize(mirror_dir).ok();
            let local_canon = fs::canonicalize(&local_backup_dir).ok();
            if mirror_canon.is_none() || mirror_canon != local_canon {
                let mirror_zip = unique_auto_backup_zip_path(mirror_dir, version, stamp);
                fs::create_dir_all(mirror_dir)?;
                let tmp = tempfile::NamedTempFile::new_in(mirror_dir)?;
                let mut src = fs::File::open(&local_zip)?;
                let mut dst = tmp;
                std::io::copy(&mut src, &mut dst)?;
                dst.as_file().sync_all()?;
                dst.persist(&mirror_zip)
                    .map_err(|e| e.error)
                    .with_context(|| format!("Writing mirror save backup {}", mirror_zip.display()))?;
                retain_recent_auto_backups(mirror_dir, 5);
                created.push(mirror_zip);
            }
        }
    }
    Ok(created)
}

/// Snapshot any active saves in `candidate_dirs` before updating DukkanGames Port, writing a
/// verified archive beside the saves and a mirror copy in `%LOCALAPPDATA%\DukkanGames\Port\save-backups`.
pub fn backup_saves_before_update(version: &str, candidate_dirs: &[PathBuf]) -> Result<Vec<PathBuf>> {
    let mirror = default_pre_update_backup_mirror();
    backup_saves_before_update_with_mirror(version, candidate_dirs, mirror.as_deref())
}

/// Packages `<data_dir>/<TITLE>/saves` into a compressed `.zip` backup written atomically.
pub fn backup_saves_zip(data_dir: &Path, dest_zip: &Path) -> Result<String> {
    let saves_dir = data_dir.join(TITLE).join("saves");
    if !saves_dir.is_dir() {
        bail!("No saved game files were found to back up.");
    }
    let count = write_saves_zip_file(&saves_dir, dest_zip)?;
    Ok(format!(
        "Backed up {} save files to {}.",
        count,
        dest_zip.display()
    ))
}

/// Validates and restores a DukkanGames Port saves `.zip` archive into `<data_dir>/<TITLE>/saves`,
/// preserving existing saves as `saves-backup-<timestamp>`.
pub fn restore_saves_zip(src_zip: &Path, data_dir: &Path) -> Result<String> {
    use std::io::Read;

    const MAX_RESTORE_FILES: usize = 5000;
    const MAX_RESTORE_BYTES: u64 = 256 * 1024 * 1024;

    let file = fs::File::open(src_zip)
        .with_context(|| format!("Opening backup archive {}", src_zip.display()))?;
    let mut archive = zip::ZipArchive::new(file)
        .with_context(|| format!("Reading ZIP archive {}", src_zip.display()))?;

    let title = data_dir.join(TITLE);
    fs::create_dir_all(&title)?;
    let stamp = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    let staged = title.join(format!("saves-staging-{stamp}"));
    if staged.exists() {
        let _ = fs::remove_dir_all(&staged);
    }
    fs::create_dir_all(&staged)?;

    let mut restored_files = 0usize;
    let mut total_bytes = 0u64;
    let extract_res = (|| -> Result<()> {
        for i in 0..archive.len() {
            let mut entry = archive.by_index(i)?;
            if entry.is_dir() {
                continue;
            }
            let Some(enclosed) = entry.enclosed_name().map(|p| p.to_path_buf()) else {
                bail!("Save backup contains an invalid path");
            };
            let rel = match enclosed.strip_prefix("saves") {
                Ok(stripped) if !stripped.as_os_str().is_empty() => stripped.to_path_buf(),
                _ => enclosed,
            };
            if rel.as_os_str().is_empty() {
                continue;
            }
            restored_files += 1;
            anyhow::ensure!(
                restored_files <= MAX_RESTORE_FILES,
                "Save backup contains too many files"
            );
            total_bytes = total_bytes.saturating_add(entry.size());
            anyhow::ensure!(
                total_bytes <= MAX_RESTORE_BYTES,
                "Save backup exceeds 256 MB uncompressed safety limit"
            );

            let out_path = staged.join(&rel);
            if let Some(p) = out_path.parent() {
                fs::create_dir_all(p)?;
            }
            let mut out = fs::File::create(&out_path)?;
            let mut limited = (&mut entry).take(MAX_RESTORE_BYTES + 1);
            let written = std::io::copy(&mut limited, &mut out)?;
            anyhow::ensure!(
                written <= MAX_RESTORE_BYTES,
                "Save backup entry exceeded size guard"
            );
        }
        anyhow::ensure!(restored_files > 0, "No save files were found inside that ZIP.");
        Ok(())
    })();

    if let Err(err) = extract_res {
        let _ = fs::remove_dir_all(&staged);
        return Err(err);
    }

    let to = title.join("saves");
    let mut note = String::new();
    let mut backup_path: Option<PathBuf> = None;
    if to.exists() {
        let backup = unique_backup_dir(&title, stamp);
        if let Err(err) = fs::rename(&to, &backup) {
            let _ = fs::remove_dir_all(&staged);
            return Err(err).with_context(|| format!("Backing up {}", to.display()));
        }
        note = format!(" Previous saves were kept in {}.", backup.display());
        backup_path = Some(backup);
    }
    if let Err(err) = fs::rename(&staged, &to) {
        let _ = fs::remove_dir_all(&staged);
        if let Some(backup) = backup_path {
            let _ = fs::rename(backup, &to);
        }
        return Err(err).context("Installing restored saves");
    }
    Ok(format!("Restored {restored_files} save files.{note}"))
}

/// Returns `%LOCALAPPDATA%\DukkanGames\Port\data` when `LOCALAPPDATA` is set.
pub fn persistent_appdata_data_dir() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .map(|base| base.join("DukkanGames").join("Port").join("data"))
}

/// Returns `%LOCALAPPDATA%\DukkanGames\Port\SavesVault\latest` when `LOCALAPPDATA` is set.
pub fn default_saves_vault_dir() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .map(|base| {
            base.join("DukkanGames")
                .join("Port")
                .join("SavesVault")
                .join("latest")
        })
}

fn saves_vault_disabled() -> bool {
    std::env::var_os("LARP_DISABLE_SAVES_VAULT")
        .is_some_and(|v| !v.is_empty() && v != "0" && !v.eq_ignore_ascii_case("false"))
}

fn parse_save_version(name: &str) -> Option<u64> {
    let rest = name.strip_prefix('v').or_else(|| name.strip_prefix('V'))?;
    if rest.is_empty() || !rest.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    rest.parse::<u64>().ok()
}

fn is_sarc_slot_name(name: &str) -> bool {
    name.starts_with("SARC")
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
struct SaveProgressionScore {
    sarc_slots: usize,
    max_version: u64,
    total_files: usize,
    total_bytes: u64,
    has_xgamesave_manifest: bool,
}

fn is_xgamesave_manifest_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.contains("xgamesave") && lower.ends_with(".manifest")
        || lower == "xgamesave"
        || lower == "manifest.xml"
        || lower == "containers.index"
}

fn score_saves_tree(saves_dir: &Path) -> SaveProgressionScore {
    if !saves_dir.is_dir() {
        return SaveProgressionScore::default();
    }
    let mut score = SaveProgressionScore::default();
    let mut sarc_names = std::collections::HashSet::new();
    let mut stack = vec![saves_dir.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_symlink() {
                continue;
            }
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if ft.is_dir() {
                if is_sarc_slot_name(&name) {
                    sarc_names.insert(name);
                }
                stack.push(path);
            } else if ft.is_file() {
                score.total_files += 1;
                if let Ok(meta) = entry.metadata() {
                    score.total_bytes = score.total_bytes.saturating_add(meta.len());
                }
                if is_xgamesave_manifest_name(&name) {
                    score.has_xgamesave_manifest = true;
                }
                if let Some(ver) = parse_save_version(&name) {
                    score.max_version = score.max_version.max(ver);
                }
                if let Some(parent_name) = path
                    .parent()
                    .and_then(|p| p.file_name())
                    .and_then(|n| n.to_str())
                {
                    if is_sarc_slot_name(parent_name) {
                        sarc_names.insert(parent_name.to_owned());
                    }
                }
            }
        }
    }
    score.sarc_slots = sarc_names.len();
    score
}

fn atomic_copy_file(src: &Path, dst: &Path) -> Result<()> {
    let parent = dst
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;
    let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
    let mut input = fs::File::open(src)?;
    std::io::copy(&mut input, &mut tmp)?;
    tmp.as_file().sync_all()?;
    tmp.persist(dst)
        .map_err(|e| e.error)
        .with_context(|| format!("Atomically updating {}", dst.display()))?;
    Ok(())
}

fn highest_sarc_version_in_dir(dir: &Path) -> Option<u64> {
    let Ok(entries) = fs::read_dir(dir) else {
        return None;
    };
    entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            parse_save_version(&name)
        })
        .max()
}

fn collect_relative_files(root: &Path, dir: &Path, out: &mut Vec<(PathBuf, PathBuf)>) -> Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let ft = entry.file_type()?;
        if ft.is_symlink() {
            continue;
        }
        let path = entry.path();
        if ft.is_dir() {
            collect_relative_files(root, &path, out)?;
        } else if ft.is_file() {
            let rel = path.strip_prefix(root).unwrap_or(&path).to_path_buf();
            out.push((rel, path));
        }
    }
    Ok(())
}

/// Additively and atomically syncs `<data_dir>/<TITLE>/saves` into `vault_dir`, never
/// overwriting a higher-progression `SARC*` `v<N>` save already stored in `vault_dir`.
pub fn sync_saves_to_vault_with(data_dir: &Path, vault_dir: &Path) -> Result<usize> {
    let src_saves = data_dir.join(TITLE).join("saves");
    if !src_saves.is_dir() {
        return Ok(0);
    }
    fs::create_dir_all(vault_dir)?;
    let mut files = Vec::new();
    collect_relative_files(&src_saves, &src_saves, &mut files)?;
    let mut synced = 0usize;

    for (rel, src_path) in files {
        let dst_path = vault_dir.join(&rel);
        let file_name = rel
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        let parent_is_sarc = rel
            .parent()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            .is_some_and(is_sarc_slot_name);

        if parent_is_sarc {
            if let Some(src_ver) = parse_save_version(file_name) {
                if let Some(dst_parent) = dst_path.parent() {
                    if let Some(vault_max_ver) = highest_sarc_version_in_dir(dst_parent) {
                        if src_ver < vault_max_ver {
                            continue;
                        }
                    }
                }
            }
        }

        let should_copy = match (fs::metadata(&src_path), fs::metadata(&dst_path)) {
            (Ok(src_meta), Ok(dst_meta)) => {
                let src_bytes = fs::read(&src_path)?;
                let dst_bytes = fs::read(&dst_path)?;
                if src_bytes == dst_bytes {
                    false
                } else {
                    let src_mtime = src_meta.modified().ok();
                    let dst_mtime = dst_meta.modified().ok();
                    match (src_mtime, dst_mtime) {
                        (Some(sm), Some(dm)) if sm < dm && parent_is_sarc => false,
                        _ => true,
                    }
                }
            }
            (Ok(_), Err(_)) => true,
            _ => false,
        };

        if should_copy {
            atomic_copy_file(&src_path, &dst_path)?;
            synced += 1;
        }
    }
    Ok(synced)
}

/// Recovers saves from `vault_dir` into `<data_dir>/<TITLE>/saves` when `vault_dir` holds a
/// higher-progression save tree (or when `data_dir` has no saves), backing up displaced files
/// to `saves-backup-<stamp>`.
pub fn auto_recover_saves_from_vault_with(
    data_dir: &Path,
    vault_dir: &Path,
) -> Result<Option<usize>> {
    if !vault_dir.is_dir() {
        return Ok(None);
    }
    let vault_score = score_saves_tree(vault_dir);
    if vault_score.total_files == 0 {
        return Ok(None);
    }
    let title = data_dir.join(TITLE);
    let live_saves = title.join("saves");
    let live_score = score_saves_tree(&live_saves);

    let vault_is_better = live_score.total_files == 0
        || (vault_score.sarc_slots, vault_score.max_version, vault_score.has_xgamesave_manifest, vault_score.total_files, vault_score.total_bytes)
            > (live_score.sarc_slots, live_score.max_version, live_score.has_xgamesave_manifest, live_score.total_files, live_score.total_bytes);

    if !vault_is_better {
        return Ok(None);
    }

    fs::create_dir_all(&title)?;
    let stamp = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    let staged = title.join(format!("saves-staging-{stamp}"));
    if staged.exists() {
        let _ = fs::remove_dir_all(&staged);
    }
    let copied = match copy_tree(vault_dir, &staged) {
        Ok(n) => n as usize,
        Err(err) => {
            let _ = fs::remove_dir_all(&staged);
            return Err(err).context("Staging saves from vault");
        }
    };
    let mut backup_path: Option<PathBuf> = None;
    if live_saves.exists() {
        let backup = unique_backup_dir(&title, stamp);
        if let Err(err) = fs::rename(&live_saves, &backup) {
            let _ = fs::remove_dir_all(&staged);
            return Err(err).with_context(|| format!("Backing up {}", live_saves.display()));
        }
        backup_path = Some(backup);
    }
    if let Err(err) = fs::rename(&staged, &live_saves) {
        let _ = fs::remove_dir_all(&staged);
        if let Some(backup) = backup_path {
            let _ = fs::rename(backup, &live_saves);
        }
        return Err(err).context("Installing recovered saves from vault");
    }
    Ok(Some(copied))
}

/// Syncs saves from `data_dir` (or `LARP_DATA_DIR` override) to the persistent LocalAppData vault.
pub fn sync_saves_to_vault(data_dir: &Path) -> Result<usize> {
    if saves_vault_disabled() {
        return Ok(0);
    }
    let effective_data = std::env::var_os("LARP_DATA_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| data_dir.to_path_buf());
    let Some(vault_dir) = default_saves_vault_dir() else {
        return Ok(0);
    };
    sync_saves_to_vault_with(&effective_data, &vault_dir)
}

/// Recovers higher-progression saves from the persistent LocalAppData vault into `data_dir`
/// (or `LARP_DATA_DIR` override) when appropriate.
pub fn auto_recover_saves_from_vault(data_dir: &Path) -> Result<Option<usize>> {
    if saves_vault_disabled() {
        return Ok(None);
    }
    let effective_data = std::env::var_os("LARP_DATA_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| data_dir.to_path_buf());
    let Some(vault_dir) = default_saves_vault_dir() else {
        return Ok(None);
    };
    auto_recover_saves_from_vault_with(&effective_data, &vault_dir)
}

const GAME_SEARCH_DRIVE_SUBDIRS: &[&str] = &[
    "GTA 6",
    "GTA VI",
    "Grand Theft Auto VI",
    "Games",
    "DukkanGames",
    "Dukkan",
    "Game Files",
];

const GAME_SEARCH_USER_SUBDIRS: &[&str] = &[
    "Desktop",
    "Downloads",
    "Documents",
    "Saved Games",
    "Games",
];

const GAME_SEARCH_FIXED_USER_SUBDIRS: &[&str] = &["Desktop", "Downloads", "Documents"];

fn check_game_dir_candidate(dir: &Path, fallback: &mut Option<PathBuf>) -> Option<PathBuf> {
    if !dir.join(crate::config::GAME_EXE).is_file() {
        return None;
    }
    if dir.join("appdata0.rpf").is_file() {
        return Some(dir.to_path_buf());
    }
    if fallback.is_none() {
        *fallback = Some(dir.to_path_buf());
    }
    None
}

fn scan_dir_for_game(dir: &Path, depth: u8, fallback: &mut Option<PathBuf>) -> Option<PathBuf> {
    if !unlinked_metadata(dir).is_some_and(|m| m.is_dir()) {
        return None;
    }
    if let Some(found) = check_game_dir_candidate(dir, fallback) {
        return Some(found);
    }
    if depth == 0 {
        return None;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return None;
    };
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if !file_type.is_dir() || file_type.is_symlink() {
            continue;
        }
        if let Some(found) = scan_dir_for_game(&entry.path(), depth - 1, fallback) {
            return Some(found);
        }
    }
    None
}

#[cfg(windows)]
fn fixed_local_drives() -> Vec<PathBuf> {
    use windows::Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives};
    use windows::core::PCWSTR;
    const DRIVE_FIXED: u32 = 3;
    let mask = unsafe { GetLogicalDrives() };
    let mut drives = Vec::new();
    for idx in 0..26u8 {
        if (mask & (1u32 << idx)) == 0 {
            continue;
        }
        let letter = (b'A' + idx) as char;
        let root = format!("{letter}:\\");
        let wide: Vec<u16> = root.encode_utf16().chain(std::iter::once(0)).collect();
        if unsafe { GetDriveTypeW(PCWSTR(wide.as_ptr())) } == DRIVE_FIXED {
            drives.push(PathBuf::from(root));
        }
    }
    drives
}

#[cfg(not(windows))]
fn fixed_local_drives() -> Vec<PathBuf> {
    Vec::new()
}

/// Automatically locates a directory containing `game_scarlett_master.exe` using
/// explicit candidate roots, preferring folders that also contain `appdata0.rpf`.
pub fn auto_find_game_dir_with_roots(
    remembered: Option<&Path>,
    base: Option<&Path>,
    exe_dir: Option<&Path>,
    user_profile: Option<&Path>,
    fixed_drive_roots: &[PathBuf],
) -> Option<PathBuf> {
    let mut fallback: Option<PathBuf> = None;

    if let Some(dir) = remembered.filter(|p| !p.as_os_str().is_empty())
        && let Some(found) = check_game_dir_candidate(dir, &mut fallback)
    {
        return Some(found);
    }

    for origin in [base, exe_dir].into_iter().flatten() {
        let game_files = origin.join("Game Files");
        let parent = origin.parent();
        let parent_game_files = parent.map(|p| p.join("Game Files"));
        for candidate in [
            Some(origin),
            Some(game_files.as_path()),
            parent,
            parent_game_files.as_deref(),
        ]
        .into_iter()
        .flatten()
        {
            if let Some(found) = check_game_dir_candidate(candidate, &mut fallback) {
                return Some(found);
            }
        }
    }

    if let Some(profile) = user_profile.filter(|p| !p.as_os_str().is_empty()) {
        for sub in GAME_SEARCH_USER_SUBDIRS {
            if let Some(found) = scan_dir_for_game(&profile.join(sub), 2, &mut fallback) {
                return Some(found);
            }
        }
    }

    for drive in fixed_drive_roots {
        if let Some(found) = check_game_dir_candidate(drive, &mut fallback) {
            return Some(found);
        }
        for sub in GAME_SEARCH_DRIVE_SUBDIRS {
            if let Some(found) = scan_dir_for_game(&drive.join(sub), 2, &mut fallback) {
                return Some(found);
            }
        }
        let users_dir = drive.join("Users");
        if unlinked_metadata(&users_dir).is_some_and(|m| m.is_dir())
            && let Ok(entries) = fs::read_dir(&users_dir)
        {
            for entry in entries.flatten() {
                let Ok(file_type) = entry.file_type() else {
                    continue;
                };
                if !file_type.is_dir() || file_type.is_symlink() {
                    continue;
                }
                let user_root = entry.path();
                for sub in GAME_SEARCH_FIXED_USER_SUBDIRS {
                    if let Some(found) = scan_dir_for_game(&user_root.join(sub), 2, &mut fallback) {
                        return Some(found);
                    }
                }
            }
        }
    }

    fallback
}

/// Automatically locates the game files directory across remembered AppData config,
/// relative launcher folders, `USERPROFILE` folders, and fixed local drives only.
pub fn auto_find_game_dir(base: Option<&Path>) -> Option<PathBuf> {
    let dukkan_cfg = crate::dukkan_config::load_default();
    let remembered = (!dukkan_cfg.game_path.trim().is_empty())
        .then(|| PathBuf::from(dukkan_cfg.game_path.trim()));
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf));
    let user_profile = std::env::var_os("USERPROFILE")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    let drives = fixed_local_drives();
    auto_find_game_dir_with_roots(
        remembered.as_deref(),
        base,
        exe_dir.as_deref(),
        user_profile.as_deref(),
        &drives,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_follow_vram() {
        assert_eq!(recommended_preset(5.9), Some(("series-s", "default")));
        assert_eq!(recommended_preset(8.0), Some(("series-s", "default")));
        assert_eq!(recommended_preset(10.9), Some(("series-s", "default")));
        assert_eq!(recommended_preset(11.0), Some(("series-x", "default")));
        assert_eq!(recommended_preset(12.0), Some(("series-x", "default")));
        assert_eq!(recommended_preset(0.0), None);
    }

    #[test]
    fn hardware_profiles_optimize_each_rtx_tier_and_vram() {
        let p2060 = recommend_hardware_profile("NVIDIA GeForce RTX 2060", 6.0, "auto");
        assert_eq!(p2060.tier, GpuTier::Rtx2030);
        assert_eq!(p2060.console, "series-s");
        assert_eq!(p2060.texture, "default");
        assert_eq!(p2060.upscaler, "dlss");
        assert_eq!(p2060.upscaler_mode, "balanced");
        assert_eq!(p2060.dlss_preset, "L");
        assert_eq!(p2060.dlss_int8, "l-int8");
        assert_eq!(p2060.frame_generator, "xess");
        assert_eq!(p2060.frame_generation, "2x");
        assert!(!p2060.use_mfg_unlocker);
        assert!(!p2060.supports_mfg_selector);
        assert_eq!(p2060.draw_scale, "125%");
        assert_eq!(p2060.motion_blur, "off");
        assert_eq!(p2060.subrender_workers, 0);
        assert!(p2060.rain_fix);

        let p3060 = recommend_hardware_profile("NVIDIA GeForce RTX 3060", 12.0, "optimized");
        assert_eq!(p3060.tier, GpuTier::Rtx2030);
        assert_eq!(p3060.console, "series-x");
        assert_eq!(p3060.dlss_preset, "L");
        assert_eq!(p3060.dlss_int8, "l-int8");
        assert_eq!(p3060.frame_generator, "xess");
        assert_eq!(p3060.frame_generation, "2x");

        let p4060 = recommend_hardware_profile("NVIDIA GeForce RTX 4060 Laptop GPU", 8.0, "auto");
        assert_eq!(p4060.tier, GpuTier::Rtx40);
        assert_eq!(p4060.console, "series-s");
        assert_eq!(p4060.dlss_preset, "L");
        assert_eq!(p4060.dlss_int8, "off");
        assert_eq!(p4060.frame_generator, "dlss");
        assert_eq!(p4060.frame_generation, "2x");
        assert!(p4060.use_mfg_unlocker);
        assert!(p4060.supports_mfg_selector);

        let p5080 = recommend_hardware_profile("NVIDIA GeForce RTX 5080", 16.0, "auto");
        assert_eq!(p5080.tier, GpuTier::Rtx50);
        assert_eq!(p5080.console, "series-x");
        assert_eq!(p5080.dlss_preset, "L");
        assert_eq!(p5080.dlss_int8, "off");
        assert_eq!(p5080.frame_generator, "dlss");
        assert_eq!(p5080.frame_generation, "3x");
        assert!(p5080.use_mfg_unlocker);

        let p_fallback = recommend_hardware_profile("AMD Radeon RX 6800", 16.0, "auto");
        assert_eq!(p_fallback.tier, GpuTier::Fallback);
        assert_eq!(p_fallback.console, "series-x");
        assert_eq!(p_fallback.upscaler, "fsr");
        assert_eq!(p_fallback.frame_generator, "fsr");
        assert_eq!(p_fallback.frame_generation, "off");
        assert_eq!(p_fallback.reflex, "off");
    }

    #[test]
    fn recommend_hardware_profile_covers_all_four_tiers_and_three_modes() {
        let cases = [
            ("NVIDIA GeForce RTX 3070", 8.0, "auto", "dlss", "balanced", "L", "l-int8", "xess", "2x", false, "125%", "default", "default", "default", "on"),
            ("NVIDIA GeForce RTX 3070", 8.0, "dukkan-special", "dlss", "performance", "L", "l-perf", "xess", "2x", false, "90%", "75%", "75%", "30", "on"),
            ("NVIDIA GeForce RTX 3070", 8.0, "smooth", "dlss", "performance", "L", "l-perf", "xess", "2x", false, "90%", "75%", "75%", "30", "on"),
            ("NVIDIA GeForce RTX 3070", 8.0, "quality", "dlss", "quality", "L", "l-int8", "xess", "2x", false, "125%", "default", "default", "default", "on"),
            ("NVIDIA GeForce RTX 4070", 12.0, "auto", "dlss", "balanced", "L", "off", "dlss", "2x", true, "125%", "default", "default", "default", "on"),
            ("NVIDIA GeForce RTX 4070", 12.0, "dukkan-special", "dlss", "performance", "L", "off", "dlss", "3x", true, "90%", "75%", "75%", "30", "on"),
            ("NVIDIA GeForce RTX 4070", 12.0, "quality", "dlss", "quality", "L", "off", "dlss", "2x", true, "125%", "default", "default", "default", "on"),
            ("NVIDIA GeForce RTX 5080", 16.0, "auto", "dlss", "balanced", "L", "off", "dlss", "3x", true, "125%", "default", "default", "default", "on"),
            ("NVIDIA GeForce RTX 5080", 16.0, "dukkan-special", "dlss", "performance", "L", "off", "dlss", "4x", true, "90%", "75%", "75%", "30", "on"),
            ("NVIDIA GeForce RTX 5080", 16.0, "quality", "dlss", "quality", "L", "off", "dlss", "2x", true, "125%", "default", "default", "default", "on"),
            ("AMD Radeon RX 7900 XT", 20.0, "auto", "fsr", "balanced", "default", "off", "fsr", "off", false, "125%", "default", "default", "default", "off"),
            ("AMD Radeon RX 7900 XT", 20.0, "dukkan-special", "fsr", "performance", "default", "off", "fsr", "2x", false, "90%", "75%", "75%", "30", "off"),
            ("AMD Radeon RX 7900 XT", 20.0, "quality", "fsr", "quality", "default", "off", "fsr", "off", false, "125%", "default", "default", "default", "off"),
        ];
        for (gpu, vram, mode, upscaler, u_mode, preset, int8, fg_gen, fg, mfg, draw, crowd, traffic, fps, reflex) in cases {
            let p = recommend_hardware_profile(gpu, vram, mode);
            assert_eq!(p.upscaler, upscaler, "{gpu}/{mode}");
            assert_eq!(p.upscaler_mode, u_mode, "{gpu}/{mode}");
            assert_eq!(p.dlss_preset, preset, "{gpu}/{mode}");
            assert_eq!(p.dlss_int8, int8, "{gpu}/{mode}");
            assert_eq!(p.frame_generator, fg_gen, "{gpu}/{mode}");
            assert_eq!(p.frame_generation, fg, "{gpu}/{mode}");
            assert_eq!(p.use_mfg_unlocker, mfg, "{gpu}/{mode}");
            assert_eq!(p.draw_scale, draw, "{gpu}/{mode}");
            assert_eq!(p.crowd_density, crowd, "{gpu}/{mode}");
            assert_eq!(p.traffic_density, traffic, "{gpu}/{mode}");
            assert_eq!(p.frame_rate, fps, "{gpu}/{mode}");
            assert_eq!(p.reflex, reflex, "{gpu}/{mode}");
            assert_eq!(p.texture, "default");
            assert_eq!(p.motion_blur, "off");
            assert_eq!(p.subrender_workers, 0);
            assert!(p.async_compute && p.allow_tearing && !p.vsync && p.rain_fix);
            assert_eq!(p.upscaler_sharpening, "0.2");
            assert_eq!(p.upscaler_sharpener, "default");
        }
    }

    #[test]
    fn pagefile_values_are_read() {
        assert_eq!(parse_pagefile(r"?:\pagefile.sys"), Pagefile::Managed);
        assert_eq!(parse_pagefile(r"C:\pagefile.sys 0 0"), Pagefile::Managed);
        assert_eq!(parse_pagefile(r"C:\pagefile.sys 16 4096"), Pagefile::Custom(4096));
        assert_eq!(parse_pagefile(r"C:\pagefile.sys 1024 2048\0D:\pagefile.sys 8192 32768"), Pagefile::Custom(32768));
        assert_eq!(parse_pagefile(""), Pagefile::None);
        // Issue #236: configured non-C: managed pagefile drive is respected instead of assuming C:.
        assert_eq!(managed_pagefile_drives(r"g:\pagefile.sys 0 0", None, "C:"), vec!["G:"]);
        assert_eq!(
            managed_pagefile_drives(r"C:\pagefile.sys 1024 2048\0G:\pagefile.sys 0 0", None, "C:"),
            vec!["G:"]
        );
        assert_eq!(
            managed_pagefile_drives(r"?:\pagefile.sys", Some(r"\??\G:\pagefile.sys"), "C:"),
            vec!["G:"]
        );
        assert_eq!(managed_pagefile_drives(r"?:\pagefile.sys", None, "C:"), vec!["C:"]);
    }

    #[test]
    fn reg_query_output_is_parsed() {
        let text = "\r\nHKEY_LOCAL_MACHINE\\SYSTEM\\...\\GraphicsDrivers\r\n    HwSchMode    REG_DWORD    0x2\r\n\r\n";
        assert_eq!(parse_reg_value(text, "HwSchMode").as_deref(), Some("0x2"));
        assert_eq!(parse_reg_value(text, "hwschmode").as_deref(), Some("0x2"));
        assert_eq!(dword("0x2"), Some(2));
        let text = "    f:\\Games\\DukkanGamesEngine.exe    REG_SZ    GpuPreference=2;\r\n";
        assert_eq!(parse_reg_value(text, "F:\\Games\\DukkanGamesEngine.exe").as_deref(), Some("GpuPreference=2;"));
        assert_eq!(parse_reg_value(text, "F:\\Games\\Dukkan").as_deref(), None);
    }

    #[test]
    fn elevation_scripts_never_return_zero_when_uac_is_canceled() {
        let wrapper = elevated_wrapper_ps_script("QQBCAA==");
        assert!(wrapper.contains("$ErrorActionPreference = 'Stop'"));
        assert!(wrapper.contains("if ($null -eq $p) { exit 1 }"));
        assert!(wrapper.contains("catch { exit 1 }"));

        let hags = hags_ps_snippet();
        assert!(!hags.contains("New-Item"), "hags_ps_snippet must never use New-Item -Force on GraphicsDrivers");
        assert!(hags.contains("reg.exe"));
        assert!(hags.contains("HwSchMode"));
        assert!(hags.contains("/t REG_DWORD /d 2 /f"));
        assert!(hags.contains("$LASTEXITCODE -ne 0"));

        let nv = crate::process::nvprofile_elevated_ps_script(
            Path::new(r"G:\GTA 6\Port\DukkanGamesEngine.exe"),
            Path::new(r"G:\GTA 6\Port"),
        );
        assert!(nv.contains("-WindowStyle Hidden"));
        assert!(nv.contains("if ($null -eq $p) { exit 1 }"));
        assert!(nv.contains("catch { exit 1 }"));
    }

    #[test]
    fn nvidia_versions_come_from_the_umd_version() {
        // 32.0.15.7216
        let umd = (32u64 << 48) | (15 << 16) | 7216;
        assert_eq!(nvidia_version(umd), (572, 16));
        // 32.0.16.2147 → 621.47
        assert_eq!(nvidia_version((32u64 << 48) | (16 << 16) | 2147), (621, 47));
    }

    #[test]
    fn saves_import_keeps_a_backup() {
        let temp = tempfile::tempdir().unwrap();
        let larp = temp.path().join("larp").join("data");
        let slot = larp.join(TITLE).join("saves").join("0009000000000001").join("t").join("SARC0001~x").join("v1");
        fs::create_dir_all(&slot).unwrap();
        fs::write(slot.join("0"), b"save").unwrap();
        let port_dir = temp.path().join("isolated").join("port");
        let own = port_dir.join(TITLE).join("saves").join("old");
        fs::create_dir_all(&own).unwrap();

        let found = find_saves_in(&port_dir, Some(&larp), None, None);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].slots, 1);

        let message = import_saves(&larp, &port_dir).unwrap();
        assert!(message.contains("Imported 1"), "{message}");
        assert!(port_dir.join(TITLE).join("saves").join("0009000000000001").is_dir());
        let backups = fs::read_dir(port_dir.join(TITLE)).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().starts_with("saves-backup-")).count();
        assert_eq!(backups, 1);
    }

    #[test]
    fn shader_replace_audit_flags_and_removes_foreign_packs() {
        assert!(!SHIPPED_SHADERS.is_empty(), "build.rs should populate SHIPPED_SHADERS");
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("shader-replace");
        fs::create_dir_all(&dir).unwrap();
        let shipped = SHIPPED_SHADERS[0];
        fs::write(dir.join(shipped), b"dukkan").unwrap();

        let mut cfg = Config::default();
        cfg.paths.shader_replace = dir.clone();
        let clean = check_shader_replace(&cfg, temp.path());
        assert_eq!(clean.status, Status::Ok);
        assert!(clean.fix.is_none());

        fs::write(dir.join("custom.dxil"), b"keep").unwrap();
        assert_eq!(check_shader_replace(&cfg, temp.path()).status, Status::Ok);

        fs::write(dir.join(".shader-pack-version"), b"1").unwrap();
        fs::write(dir.join("a53a7977fe762268.compute.dxil"), b"foreign").unwrap();
        let dirty = check_shader_replace(&cfg, temp.path());
        assert_eq!(dirty.status, Status::Bad);
        assert_eq!(dirty.fix, Some("Remove foreign shaders"));
        assert!(dirty.detail.contains("Victory"), "{}", dirty.detail);

        let msg = apply("shaders", &cfg, temp.path()).unwrap();
        assert!(msg.contains("Removed 2"), "{msg}");
        assert!(dir.join(shipped).is_file(), "Shipped shader file must remain");
        assert!(dir.join("custom.dxil").is_file(), "Non-release custom file must remain");
        assert!(!dir.join(".shader-pack-version").exists());
        assert!(!dir.join("a53a7977fe762268.compute.dxil").exists());

        let after = check_shader_replace(&cfg, temp.path());
        assert_eq!(after.status, Status::Ok);
    }

    #[test]
    fn bundled_shaders_repair_sidecars_and_flag_missing_shadow_od() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("shader-replace");
        fs::create_dir_all(dir.join("nvidia-od")).unwrap();
        let mut config = Config::default();
        config.paths.shader_replace.clear();
        for name in RELEASE_SHADERS {
            fs::write(dir.join(name), b"fixture").unwrap();
        }
        fs::write(dir.join(SHADOW_OD), b"guard").unwrap();
        assert_eq!(check_shader_replace(&config, temp.path()).status, Status::Ok);

        // Removing a promoted sidecar auto-repairs while keeping status Ok.
        let promoted = "2dc364df5d3278b8.compute.cbvs";
        fs::remove_file(dir.join(promoted)).unwrap();
        assert_eq!(check_shader_replace(&config, temp.path()).status, Status::Ok);
        assert!(dir.join(promoted).is_file());

        // Missing SHADOW_OD flags Bad.
        fs::remove_file(dir.join(SHADOW_OD)).unwrap();
        let missing_od = check_shader_replace(&config, temp.path());
        assert_eq!(missing_od.status, Status::Bad);
        assert!(missing_od.detail.contains(SHADOW_OD));

        // Retired shader lingering warns once SHADOW_OD is present.
        fs::write(dir.join(SHADOW_OD), b"guard").unwrap();
        let retired = SHIPPED_SHADERS
            .iter()
            .copied()
            .find(|s| RELEASE_SHADERS.binary_search(s).is_err())
            .unwrap();
        fs::write(dir.join(retired), b"old").unwrap();
        let retired_check = check_shader_replace(&config, temp.path());
        assert_eq!(retired_check.status, Status::Warn);
        assert!(retired_check.detail.contains(retired));
    }

    #[test]
    fn check_gpu_and_driver_report_amd_info_and_r580_rtx2030_hint() {
        let amd = Facts {
            gpu: "AMD Radeon RX 7900 XT".into(),
            vendor: 0x1002,
            vram_gb: 20.0,
            ..Facts::default()
        };
        let amd_check = check_gpu(&amd);
        assert_eq!(amd_check.status, Status::Info);
        assert!(amd_check.detail.contains("Experimental"));

        let old_rtx30 = Facts {
            gpu: "NVIDIA GeForce RTX 3070".into(),
            vendor: 0x10de,
            vram_gb: 8.0,
            nvidia_driver: Some((576, 80)),
            ..Facts::default()
        };
        let drv = check_driver(&old_rtx30).unwrap();
        assert_eq!(drv.status, Status::Info);
        assert!(drv.detail.contains("R580+"));
    }

    #[test]
    fn import_saves_rejects_same_directory_and_encodes_utf16le_ps() {
        let temp = tempfile::tempdir().unwrap();
        assert!(import_saves(temp.path(), temp.path()).is_err());
        let encoded = crate::process::encode_ps_utf16le_base64("abc");
        assert_eq!(encoded, "YQBiAGMA");
    }

    #[test]
    fn backup_and_restore_saves_zip_roundtrips_and_backs_up_existing() {
        let temp = tempfile::tempdir().unwrap();
        let data_dir = temp.path().join("data");
        let slot = data_dir
            .join(TITLE)
            .join("saves")
            .join("0009000000000001")
            .join("slot1");
        fs::create_dir_all(&slot).unwrap();
        fs::write(slot.join("save.dat"), b"story-progress-v1").unwrap();

        let zip_path = temp.path().join("backups").join("my-saves.zip");
        let msg = backup_saves_zip(&data_dir, &zip_path).unwrap();
        assert!(msg.contains("Backed up 1 save files"), "{msg}");
        assert!(zip_path.is_file());

        // Modify live saves and add old marker, then restore from zip
        let saves_root = data_dir.join(TITLE).join("saves");
        fs::write(slot.join("save.dat"), b"overwritten").unwrap();
        fs::write(saves_root.join("extra.tmp"), b"old").unwrap();

        let restore_msg = restore_saves_zip(&zip_path, &data_dir).unwrap();
        assert!(restore_msg.contains("Restored 1 save files"), "{restore_msg}");
        assert_eq!(
            fs::read(slot.join("save.dat")).unwrap(),
            b"story-progress-v1"
        );
        assert!(!saves_root.join("extra.tmp").exists());
        let backups = fs::read_dir(data_dir.join(TITLE))
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with("saves-backup-"))
            .count();
        assert_eq!(backups, 1);
    }

    #[test]
    fn pre_update_save_backup_snapshots_saves_creates_mirror_and_rotates() {
        let temp = tempfile::tempdir().unwrap();
        let data_dir = temp.path().join("Port").join("data");
        let empty_dir = temp.path().join("EmptyData");
        fs::create_dir_all(&empty_dir).unwrap();
        let slot = data_dir
            .join(TITLE)
            .join("saves")
            .join("0009000000000001")
            .join("SARC0001~slot");
        fs::create_dir_all(&slot).unwrap();
        fs::write(slot.join("story.sav"), b"mission-42").unwrap();

        let mirror = temp.path().join("LocalAppData").join("DukkanGames").join("Port").join("save-backups");
        let manual_keep = data_dir.join(TITLE).join("save-backups").join("manual-backup.zip");
        fs::create_dir_all(manual_keep.parent().unwrap()).unwrap();
        fs::write(&manual_keep, b"user-manual-zip").unwrap();

        assert!(has_saved_game_data(&data_dir));
        assert!(!has_saved_game_data(&empty_dir));

        for rev in 1..=7 {
            let paths = backup_saves_before_update_with_mirror(
                &format!("0.7.5-dukkangames.{rev}"),
                &[empty_dir.clone(), data_dir.clone(), data_dir.clone()],
                Some(&mirror),
            )
            .unwrap();
            assert_eq!(paths.len(), 2, "Should write local + mirror backup once per unique data dir");
        }

        // Active saves & user manual backups remain untouched; auto-backups rotate at 5
        assert_eq!(fs::read(slot.join("story.sav")).unwrap(), b"mission-42");
        assert!(manual_keep.is_file());
        let local_autos = fs::read_dir(data_dir.join(TITLE).join("save-backups"))
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with("pre-update-"))
            .count();
        let mirror_autos = fs::read_dir(&mirror)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with("pre-update-"))
            .count();
        assert_eq!(local_autos, 5);
        assert_eq!(mirror_autos, 5);
    }

    #[test]
    fn find_saves_discovers_sibling_port_and_game_folders() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("GTA 6");
        let old_port_saves = root.join("DukkanGames Port").join("data").join(TITLE).join("saves").join("0009000000000001").join("t").join("SARC0001~x");
        fs::create_dir_all(&old_port_saves).unwrap();
        fs::write(old_port_saves.join("v1"), b"save-bytes").unwrap();

        let new_data = root.join("DukkanGames Port v2").join("data");
        fs::create_dir_all(&new_data).unwrap();
        let found = find_saves(&new_data, None);
        assert!(
            found.iter().any(|s| s.data_dir == root.join("DukkanGames Port").join("data") && s.slots == 1),
            "Expected sibling old Port data folder in find_saves: {found:?}"
        );
    }

    #[test]
    fn vault_sync_is_additive_and_never_downgrades_higher_sarc_version() {
        let temp = tempfile::tempdir().unwrap();
        let data_dir = temp.path().join("data");
        let vault_dir = temp.path().join("SavesVault").join("latest");
        let live_slot = data_dir
            .join(TITLE)
            .join("saves")
            .join("0009000000000001")
            .join("t")
            .join("SARC0001~slot");
        fs::create_dir_all(&live_slot).unwrap();
        fs::write(live_slot.join("v5"), b"progress-v5").unwrap();

        let first = sync_saves_to_vault_with(&data_dir, &vault_dir).unwrap();
        assert_eq!(first, 1);

        let vault_slot = vault_dir
            .join("0009000000000001")
            .join("t")
            .join("SARC0001~slot");
        assert_eq!(fs::read(vault_slot.join("v5")).unwrap(), b"progress-v5");

        // Downgrading live saves to v2 must not overwrite or remove v5 in vault.
        fs::remove_file(live_slot.join("v5")).unwrap();
        fs::write(live_slot.join("v2"), b"old-v2").unwrap();
        let second = sync_saves_to_vault_with(&data_dir, &vault_dir).unwrap();
        assert_eq!(second, 0);
        assert!(vault_slot.join("v5").is_file());
        assert!(!vault_slot.join("v2").exists());
    }

    #[test]
    fn auto_recover_picks_higher_progression_and_backs_up_displaced() {
        let temp = tempfile::tempdir().unwrap();
        let data_dir = temp.path().join("data");
        let vault_dir = temp.path().join("SavesVault").join("latest");

        let live_slot = data_dir
            .join(TITLE)
            .join("saves")
            .join("0009000000000001")
            .join("t")
            .join("SARC0001~slot");
        fs::create_dir_all(&live_slot).unwrap();
        fs::write(live_slot.join("v1"), b"live-v1").unwrap();

        let vault_slot = vault_dir
            .join("0009000000000001")
            .join("t")
            .join("SARC0001~slot");
        fs::create_dir_all(&vault_slot).unwrap();
        fs::write(vault_slot.join("v4"), b"vault-v4").unwrap();
        fs::write(vault_dir.join("xgamesave.manifest"), b"manifest").unwrap();

        let recovered = auto_recover_saves_from_vault_with(&data_dir, &vault_dir).unwrap();
        assert_eq!(recovered, Some(2));
        assert_eq!(fs::read(live_slot.join("v4")).unwrap(), b"vault-v4");

        let backups = fs::read_dir(data_dir.join(TITLE))
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with("saves-backup-"))
            .count();
        assert_eq!(backups, 1);
    }

    #[test]
    fn space_helpers_compute_sizes_and_preflight() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("payload");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("a.bin"), vec![0u8; 64]).unwrap();
        fs::write(dir.join("b.bin"), vec![0u8; 64]).unwrap();

        assert_eq!(dir_size_bytes_capped(&dir, 1024), 128);
        assert!(dir_size_bytes_capped(&dir, 32) >= 64);

        let preflight = assess_space_requirements(&[(temp.path(), 0)]);
        assert!(preflight.ok);
        assert!(preflight.drives.is_empty());
    }

    #[test]
    fn auto_find_game_dir_prefers_appdata_rpf_and_respects_priority_and_depth() {
        let temp = tempfile::tempdir().unwrap();
        let remembered = temp.path().join("remembered");
        fs::create_dir_all(&remembered).unwrap();
        fs::write(remembered.join(crate::config::GAME_EXE), b"exe").unwrap();

        let drive = temp.path().join("drive");
        let preferred = drive.join("GTA 6").join("Game Files");
        fs::create_dir_all(&preferred).unwrap();
        fs::write(preferred.join(crate::config::GAME_EXE), b"exe").unwrap();
        fs::write(preferred.join("appdata0.rpf"), b"rpf").unwrap();

        // Preferred folder with appdata0.rpf beats remembered exe-only folder.
        let found = auto_find_game_dir_with_roots(
            Some(&remembered),
            None,
            None,
            None,
            std::slice::from_ref(&drive),
        );
        assert_eq!(found.as_deref(), Some(preferred.as_path()));

        // Without appdata0.rpf anywhere, remembered folder wins as fallback.
        fs::remove_file(preferred.join("appdata0.rpf")).unwrap();
        let fallback = auto_find_game_dir_with_roots(
            Some(&remembered),
            None,
            None,
            None,
            std::slice::from_ref(&drive),
        );
        assert_eq!(fallback.as_deref(), Some(remembered.as_path()));

        // Depth > 2 inside a drive subfolder is ignored; Users\*\Desktop works.
        let too_deep = drive.join("Games").join("a").join("b").join("c");
        fs::create_dir_all(&too_deep).unwrap();
        fs::write(too_deep.join(crate::config::GAME_EXE), b"exe").unwrap();
        fs::write(too_deep.join("appdata0.rpf"), b"rpf").unwrap();
        assert_eq!(
            auto_find_game_dir_with_roots(None, None, None, None, &[temp.path().join("empty")]),
            None
        );

        let user_desktop = drive.join("Users").join("Alice").join("Desktop").join("GTA6");
        fs::create_dir_all(&user_desktop).unwrap();
        fs::write(user_desktop.join(crate::config::GAME_EXE), b"exe").unwrap();
        fs::write(user_desktop.join("appdata0.rpf"), b"rpf").unwrap();
        let from_user = auto_find_game_dir_with_roots(
            None,
            None,
            None,
            None,
            std::slice::from_ref(&drive),
        );
        assert_eq!(from_user.as_deref(), Some(user_desktop.as_path()));

        // Base relative `Game Files` with appdata0.rpf is found directly.
        let base = temp.path().join("Port");
        let base_game = base.join("Game Files");
        fs::create_dir_all(&base_game).unwrap();
        fs::write(base_game.join(crate::config::GAME_EXE), b"exe").unwrap();
        fs::write(base_game.join("appdata0.rpf"), b"rpf").unwrap();
        let from_base = auto_find_game_dir_with_roots(
            None,
            Some(&base),
            None,
            None,
            std::slice::from_ref(&drive),
        );
        assert_eq!(from_base.as_deref(), Some(base_game.as_path()));
    }
}

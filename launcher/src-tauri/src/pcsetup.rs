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

fn shader_fingerprint<'a>(
    dir: &Path,
    names: &[&str],
    supplied: impl Fn(&str) -> Option<&'a [u8]>,
) -> Result<String> {
    use sha2::{Digest, Sha256};
    use std::io::{ErrorKind, Read};

    let mut pack = Sha256::new();
    for &name in names {
        let path = dir.join(name);
        let mut digest = Sha256::new();
        match fs::File::open(&path) {
            Ok(mut file) => {
                let len = file.metadata()?.len();
                anyhow::ensure!((1..=16 * 1024 * 1024).contains(&len), "Invalid size for {name}");
                let read = std::io::copy(&mut file.by_ref().take(len + 1), &mut digest)?;
                anyhow::ensure!(read == len, "Incomplete read of {name}");
            }
            Err(error)
                if error.kind() == ErrorKind::NotFound
                    && fs::symlink_metadata(&path).is_err_and(|e| e.kind() == ErrorKind::NotFound)
                    && let Some(bytes) = supplied(name) =>
            {
                anyhow::ensure!((1..=16 * 1024 * 1024).contains(&bytes.len()), "Invalid size for {name}");
                digest.update(bytes);
            }
            Err(error) => return Err(error).with_context(|| format!("Missing {name}")),
        }
        pack.update(name.as_bytes());
        pack.update([0]);
        pack.update(digest.finalize());
    }
    Ok(format!("{:x}", pack.finalize()))
}

fn bundled_names() -> Vec<&'static str> {
    let mut names = RELEASE_SHADERS.to_vec();
    names.push(SHADOW_OD);
    names.sort_unstable();
    names
}

const KNOWN_OLD_RUNTIMES: &[(&str, &str)] = &[("88d765f72692-20261211220843", "v0.6.0")];

#[derive(Debug, Clone, PartialEq, Eq)]
enum SelectedRuntime {
    Paired,
    Unpaired(Option<String>),
}

impl SelectedRuntime {
    fn of(runtime: Option<String>, launcher: &str) -> Self {
        match runtime {
            Some(id) if id == launcher => Self::Paired,
            other => Self::Unpaired(other),
        }
    }

    fn selected(config: &Config) -> Self {
        Self::of(
            crate::updater::installed_build_id(&config.paths.larp_exe),
            env!("DUKKAN_PORT_BUILD_ID"),
        )
    }

    fn describe(&self) -> String {
        match self {
            Self::Paired => format!("build {}", env!("DUKKAN_PORT_BUILD_ID")),
            Self::Unpaired(None) => "an engine binary without a readable build ID".to_owned(),
            Self::Unpaired(Some(id)) => match KNOWN_OLD_RUNTIMES.iter().find(|(known, _)| known == id) {
                Some((_, version)) => format!("VODKA {version} (build {id})"),
                None => format!("build {id}"),
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum SidecarRepair {
    Nothing,
    Restored(usize),
    OtherRuntime(SelectedRuntime),
    OtherPack,
}

impl SidecarRepair {
    fn note(&self) -> Option<String> {
        match self {
            Self::Nothing | Self::Restored(_) => None,
            Self::OtherRuntime(runtime) => Some(format!(
                " Missing declarations were not restored because the selected engine binary is {} and this launcher is build {}. Reinstall DukkanGames Port so engine and shaders match.",
                runtime.describe(),
                env!("DUKKAN_PORT_BUILD_ID"),
            )),
            Self::OtherPack => Some(
                " Missing declarations were not restored because shader-replace does not match this release's clean bundled pack."
                    .to_owned(),
            ),
        }
    }
}

fn missing_promoted_sidecars(
    dir: &Path,
    sidecars: &[(&'static str, &'static [u8])],
) -> Vec<(&'static str, &'static [u8])> {
    use std::io::ErrorKind;

    if !unlinked_metadata(dir).is_some_and(|m| m.is_dir()) {
        return Vec::new();
    }
    sidecars
        .iter()
        .copied()
        .filter(|&(name, _)| {
            let dest = dir.join(name);
            RELEASE_SHADERS.binary_search(&name).is_ok()
                && fs::symlink_metadata(&dest).is_err_and(|e| e.kind() == ErrorKind::NotFound)
                && unlinked_metadata(&dest.with_extension("dxil")).is_some_and(|m| m.is_file())
        })
        .collect()
}

fn only_bundled_members(dir: &Path) -> bool {
    let Ok(mut entries) = fs::read_dir(dir) else {
        return false;
    };
    entries.all(|entry| {
        let Ok(entry) = entry else {
            return false;
        };
        let path = entry.path();
        let Some(meta) = unlinked_metadata(&path) else {
            return false;
        };
        if meta.is_dir() && entry.file_name() == "nvidia-od" {
            let Ok(mut variants) = fs::read_dir(path) else {
                return false;
            };
            return variants.all(|file| {
                file.is_ok_and(|file| {
                    file.path() == dir.join(SHADOW_OD)
                        && unlinked_metadata(&file.path()).is_some_and(|m| m.is_file())
                })
            });
        }
        meta.is_file()
            && entry
                .file_name()
                .to_str()
                .is_some_and(|name| RELEASE_SHADERS.binary_search(&name).is_ok())
    })
}

fn restore_promoted_sidecars_checked(
    dir: &Path,
    sidecars: &[(&'static str, &'static [u8])],
    expected_sha256: Option<&str>,
    runtime: impl FnOnce() -> SelectedRuntime,
) -> SidecarRepair {
    use std::io::Write;

    let missing = missing_promoted_sidecars(dir, sidecars);
    if missing.is_empty() {
        return SidecarRepair::Nothing;
    }
    let runtime = runtime();
    if runtime != SelectedRuntime::Paired {
        return SidecarRepair::OtherRuntime(runtime);
    }
    if !only_bundled_members(dir) {
        return SidecarRepair::OtherPack;
    }
    let supplied = |name: &str| missing.iter().find(|(n, _)| *n == name).map(|&(_, bytes)| bytes);
    match shader_fingerprint(dir, &bundled_names(), supplied) {
        Ok(hash) if expected_sha256.is_none_or(|exp| hash == exp) => {}
        _ => return SidecarRepair::OtherPack,
    }
    let mut restored = 0;
    for (name, bytes) in missing {
        // Publish complete bytes only, without replacing a concurrently created
        // file or link. The normal audit below reports any remaining omissions.
        if let Ok(mut file) = tempfile::NamedTempFile::new_in(dir)
            && file.write_all(bytes).is_ok()
            && file.persist_noclobber(dir.join(name)).is_ok()
        {
            restored += 1;
        }
    }
    SidecarRepair::Restored(restored)
}

fn restore_promoted_sidecars(config: &Config, dir: &Path) -> SidecarRepair {
    restore_promoted_sidecars_checked(dir, PROMOTED_SIDECARS, None, || {
        SelectedRuntime::selected(config)
    })
}

pub(crate) fn repair_bundled_promoted_sidecars(config: &Config, root: &Path) {
    let bundled = root.join("shader-replace");
    if config.paths.shader_replace.as_os_str().is_empty() || config.paths.shader_replace == bundled {
        restore_promoted_sidecars(config, &bundled);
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

/// Minimum DXGI VRAM (GiB) before recommending Series X (~11.7–11.9 GiB reports cleanly for 12 GB cards).
pub const SERIES_X_MIN_VRAM_GB: f64 = 11.5;

/// VRAM ceiling (GiB) identifying 6 GB-class GPUs that benefit from 1 level down textures in Dukkan Special.
pub const LOW_VRAM_GB: f64 = 7.5;

/// CPU performance bracket for Dukkan Special CPU draw/simulation scaling.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum CpuTier {
    Low,
    Mid,
    High,
}

/// Classifies the host CPU into Low (`<= 8` threads), Mid (`9..=19` threads), or High (`>= 20` threads / Ryzen X3D).
pub fn classify_cpu_tier(logical_cores: usize, cpu_brand: &str) -> CpuTier {
    let lower = cpu_brand.to_ascii_lowercase();
    if logical_cores >= 20 || lower.contains("x3d") {
        CpuTier::High
    } else if logical_cores > 0 && logical_cores <= 8 {
        CpuTier::Low
    } else {
        CpuTier::Mid
    }
}

/// Complete recommended launch + graphics profile for detected hardware.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HardwareProfile {
    pub tier: GpuTier,
    pub cpu_tier: CpuTier,
    pub is_rtx: bool,
    pub supports_mfg_selector: bool,
    pub console: &'static str,
    pub resolution: &'static str,
    pub ultrawide: Option<bool>,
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
    pub hdr: &'static str,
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

/// Builds DukkanGames Port defaults across all 4 GPU tiers × 3 CPU tiers × 3 VRAM tiers × 3 tune modes
/// (`smooth`, `balanced`, `quality`) using pure VODKA v0.7.6 official settings (zero `[untested]` overrides):
/// - Shared baseline: `hdr = "off"`, `motion_blur = "off"`, `subrender_workers = 0` (Auto),
///   `async_compute = true`, `allow_tearing = true`, `vsync = false`, `rain_fix = true`,
///   `upscaler_sharpener = "default"` (RCAS), Frame Generation ALWAYS ON (`dlss` 2x/3x on RTX 40/50,
///   `xess` 2x on RTX 20/30, `fsr` 2x on AMD/Intel), and experimental FX untouched (`"default"`).
/// - `smooth` (also accepts `dukkan-special` / `dukkan_special` aliases): `1920x1080` (`ultrawide = Some(false)`),
///   DLSS Preset K (`"default"`, `dlss_int8 = "off"`), CPU-scaled draw/population (`70/65/65`, `80/75/75`, `90/85/85`),
///   `frame_rate = "30"`, `1 level down` + `performance` on `< 7.5 GiB` (`balanced` / `quality` + Full on 8 GB+),
///   protects `12 GB+` + `Low` CPU on `series-s`, `upscaler_sharpening = "0.2"`.
/// - `balanced` (default; also accepts `auto` / `optimized` aliases): `resolution = "default"`,
///   `ultrawide = None`, DLSS Preset M (`m-int8` on RTX 20/30, `off` on RTX 40/50), Full textures (`"default"`),
///   `draw_scale = "100%"`, `crowd_density = "default"`, `traffic_density = "default"`, `frame_rate = "30"`,
///   `upscaler_mode = performance / balanced / quality` by VRAM, `upscaler_sharpening = "0.2"`.
/// - `quality`: `resolution = "default"`, `ultrawide = None`, DLSS Preset L (`l-int8` on RTX 20/30, `off` on RTX 40/50),
///   Full textures (`"default"`), `upscaler_mode = balanced (< 7.5 GiB) / quality (8 GB+)`,
///   `draw_scale = "125%"`, `crowd_density = "default"`, `traffic_density = "default"`,
///   `frame_rate = "default"`, `upscaler_sharpening = "0.3"`.
pub fn recommend_hardware_profile(
    gpu: &str,
    vram_gb: f64,
    logical_cores: usize,
    cpu_brand: &str,
    mode: &str,
) -> HardwareProfile {
    let tier = classify_gpu_tier(gpu);
    let cpu_tier = classify_cpu_tier(logical_cores, cpu_brand);
    let has_12gb = vram_gb >= SERIES_X_MIN_VRAM_GB;
    let is_6gb = vram_gb > 0.0 && vram_gb < LOW_VRAM_GB;

    let normalized_mode = match mode.trim().to_ascii_lowercase().as_str() {
        "smooth" | "dukkan-special" | "dukkan_special" => "smooth",
        "quality" => "quality",
        _ => "balanced",
    };
    let is_smooth = normalized_mode == "smooth";
    let is_quality = normalized_mode == "quality";

    let console = if is_smooth {
        if has_12gb && cpu_tier != CpuTier::Low {
            "series-x"
        } else {
            "series-s"
        }
    } else if has_12gb {
        "series-x"
    } else {
        "series-s"
    };

    let resolution = if is_smooth { "1920x1080" } else { "default" };
    let ultrawide = is_smooth.then_some(false);
    let texture = if is_smooth && is_6gb {
        "1 level down"
    } else {
        "default"
    };

    let (draw_scale, crowd_density, traffic_density) = if is_smooth {
        match cpu_tier {
            CpuTier::Low => ("70%", "65%", "65%"),
            CpuTier::Mid => ("80%", "75%", "75%"),
            CpuTier::High => ("90%", "85%", "85%"),
        }
    } else if is_quality {
        ("125%", "default", "default")
    } else {
        ("100%", "default", "default")
    };
    let frame_rate = if is_quality { "default" } else { "30" };
    let upscaler_sharpening = if is_quality { "0.3" } else { "0.2" };

    let preset_upscaler_mode = if is_quality {
        if is_6gb { "balanced" } else { "quality" }
    } else if is_6gb {
        "performance"
    } else if has_12gb {
        "quality"
    } else {
        "balanced"
    };

    let rtx_dlss_preset = if is_quality {
        "L"
    } else if is_smooth {
        "default"
    } else {
        "M"
    };

    let rtx2030_dlss_int8 = if is_quality {
        "l-int8"
    } else if is_smooth {
        "off"
    } else {
        "m-int8"
    };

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
            preset_upscaler_mode,
            rtx_dlss_preset,
            "off",
            if is_quality || (is_smooth && is_6gb) { "2x" } else { "3x" },
            "dlss",
            true,
            "on",
        ),
        GpuTier::Rtx40 => (
            true,
            true,
            "dlss",
            preset_upscaler_mode,
            rtx_dlss_preset,
            "off",
            if !is_quality && has_12gb { "3x" } else { "2x" },
            "dlss",
            true,
            "on",
        ),
        GpuTier::Rtx2030 => (
            true,
            false,
            "dlss",
            preset_upscaler_mode,
            rtx_dlss_preset,
            rtx2030_dlss_int8,
            "2x",
            "xess",
            false,
            "on",
        ),
        GpuTier::Fallback => (
            false,
            false,
            "fsr",
            preset_upscaler_mode,
            "default",
            "off",
            "2x",
            "fsr",
            false,
            "off",
        ),
    };

    HardwareProfile {
        tier,
        cpu_tier,
        is_rtx,
        supports_mfg_selector,
        console,
        resolution,
        ultrawide,
        texture,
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
        upscaler_sharpening,
        upscaler_sharpener: "default",
        hdr: "off",
    }
}

/// Recommended console profile and texture detail for a card with
/// `vram_gb` GiB: Series S below 11.5 GiB, Series X from 11.5 GiB upward,
/// keeping Texture Detail at Full (`default`) unless in Smooth mode on 6 GB.
pub fn recommended_preset(vram_gb: f64) -> Option<(&'static str, &'static str)> {
    if vram_gb <= 0.0 {
        None
    } else if vram_gb < SERIES_X_MIN_VRAM_GB {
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
    cpu_tier: CpuTier,
}

#[cfg(windows)]
fn facts() -> Facts {
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let gpu_info = crate::hardware::detect_gpu_driver();
    let logical_cores = std::thread::available_parallelism().map_or(1, usize::from);
    let cpu_brand = crate::hardware::detect_cpu_brand().unwrap_or_default();
    let mut facts = Facts {
        gpu: gpu_info.gpu,
        vendor: gpu_info.vendor,
        vram_gb: gpu_info.vram_bytes as f64 / (1u64 << 30) as f64,
        nvidia_driver: gpu_info.nvidia_driver,
        adapters: gpu_info.adapters,
        ram_gb: 0.0,
        cpu_tier: classify_cpu_tier(logical_cores, &cpu_brand),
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
    let logical_cores = std::thread::available_parallelism().map_or(1, usize::from);
    let cpu_brand = crate::hardware::detect_cpu_brand().unwrap_or_default();
    Facts {
        cpu_tier: classify_cpu_tier(logical_cores, &cpu_brand),
        ..Default::default()
    }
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

impl Default for CpuTier {
    fn default() -> Self {
        Self::Mid
    }
}

fn check_preset(facts: &Facts, console: &str, texture: &str, auto_tune_mode: &str) -> Option<Check> {
    let (want_console, want_texture) = if matches!(auto_tune_mode, "dukkan-special" | "smooth") {
        if facts.vram_gb <= 0.0 {
            return None;
        }
        let want_console = if facts.vram_gb >= SERIES_X_MIN_VRAM_GB && facts.cpu_tier != CpuTier::Low {
            "series-x"
        } else {
            "series-s"
        };
        let want_texture = if facts.vram_gb < LOW_VRAM_GB {
            "1 level down"
        } else {
            "default"
        };
        (want_console, want_texture)
    } else {
        recommended_preset(facts.vram_gb)?
    };
    let title = "Settings for your VRAM";
    let ok = console == want_console && (want_texture == "default" || texture == want_texture);
    let wanted = if want_texture == "default" {
        if want_console == "series-x" {
            "Series X".to_owned()
        } else {
            "Series S".to_owned()
        }
    } else {
        "Series S and Texture Detail −1 level".to_owned()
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
    let repair = if custom_unset {
        restore_promoted_sidecars(config, &root.join("shader-replace"))
    } else {
        SidecarRepair::Nothing
    };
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
        if let Some(note) = repair.note() {
            detail.push_str(&note);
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
fn free_gb(path: &Path) -> Option<f64> {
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
    (ok != 0).then(|| free_avail as f64 / (1u64 << 30) as f64)
}

#[cfg(not(windows))]
fn free_gb(_path: &Path) -> Option<f64> {
    None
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
    checks.extend(check_preset(&facts, console, texture, &config.auto_tune_mode));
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
    let mut candidates: Vec<(PathBuf, String)> = Vec::new();
    if let Some(app_data) = std::env::var_os("APPDATA").map(PathBuf::from) {
        candidates.push((
            app_data.join("com.dukkangames.port").join("data"),
            "DukkanGames Port profile (Roaming)".into(),
        ));
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_follow_vram() {
        assert_eq!(recommended_preset(5.9), Some(("series-s", "default")));
        assert_eq!(recommended_preset(8.0), Some(("series-s", "default")));
        assert_eq!(recommended_preset(11.4), Some(("series-s", "default")));
        assert_eq!(recommended_preset(11.5), Some(("series-x", "default")));
        assert_eq!(recommended_preset(12.0), Some(("series-x", "default")));
        assert_eq!(recommended_preset(0.0), None);
    }

    #[test]
    fn classify_cpu_tiers_handle_low_mid_high_and_x3d() {
        assert_eq!(classify_cpu_tier(4, "Intel Core i3-10100F"), CpuTier::Low);
        assert_eq!(classify_cpu_tier(8, "AMD Ryzen 7 3700X 4-Core"), CpuTier::Low);
        assert_eq!(classify_cpu_tier(12, "AMD Ryzen 5 5600"), CpuTier::Mid);
        assert_eq!(classify_cpu_tier(16, "13th Gen Intel(R) Core(TM) i5-13400F"), CpuTier::Mid);
        assert_eq!(classify_cpu_tier(20, "Intel Core i7-14700K"), CpuTier::High);
        assert_eq!(classify_cpu_tier(16, "AMD Ryzen 7 7800X3D 8-Core Processor"), CpuTier::High);
        assert_eq!(classify_cpu_tier(0, ""), CpuTier::Mid);
    }

    #[test]
    fn hardware_profiles_optimize_each_rtx_tier_and_vram() {
        // Default balanced mode (`balanced`, and legacy `auto` / `optimized` aliases):
        // DLSS Preset M (`m-int8` on RTX 20/30, `off` on RTX 40/50), Frame Gen ALWAYS ON, 100% draw, HDR off
        let p2060 = recommend_hardware_profile("NVIDIA GeForce RTX 2060", 6.0, 12, "Intel Core i5-10400", "auto");
        assert_eq!(p2060.tier, GpuTier::Rtx2030);
        assert_eq!(p2060.cpu_tier, CpuTier::Mid);
        assert_eq!(p2060.console, "series-s");
        assert_eq!(p2060.resolution, "default");
        assert_eq!(p2060.ultrawide, None);
        assert_eq!(p2060.texture, "default");
        assert_eq!(p2060.upscaler, "dlss");
        assert_eq!(p2060.upscaler_mode, "performance");
        assert_eq!(p2060.dlss_preset, "M");
        assert_eq!(p2060.dlss_int8, "m-int8");
        assert_eq!(p2060.frame_generator, "xess");
        assert_eq!(p2060.frame_generation, "2x");
        assert!(!p2060.use_mfg_unlocker);
        assert!(!p2060.supports_mfg_selector);
        assert_eq!(p2060.draw_scale, "100%");
        assert_eq!(p2060.crowd_density, "default");
        assert_eq!(p2060.traffic_density, "default");
        assert_eq!(p2060.frame_rate, "30");
        assert_eq!(p2060.upscaler_sharpening, "0.2");
        assert_eq!(p2060.hdr, "off");
        assert_eq!(p2060.motion_blur, "off");
        assert_eq!(p2060.subrender_workers, 0);
        assert!(p2060.rain_fix);

        let p3060 = recommend_hardware_profile("NVIDIA GeForce RTX 3060", 12.0, 12, "AMD Ryzen 5 5600", "optimized");
        assert_eq!(p3060.tier, GpuTier::Rtx2030);
        assert_eq!(p3060.console, "series-x");
        assert_eq!(p3060.upscaler_mode, "quality");
        assert_eq!(p3060.dlss_preset, "M");
        assert_eq!(p3060.dlss_int8, "m-int8");
        assert_eq!(p3060.frame_generator, "xess");
        assert_eq!(p3060.frame_generation, "2x");

        let p4060 = recommend_hardware_profile("NVIDIA GeForce RTX 4060 Laptop GPU", 8.0, 16, "Intel Core i7-13700H", "balanced");
        assert_eq!(p4060.tier, GpuTier::Rtx40);
        assert_eq!(p4060.console, "series-s");
        assert_eq!(p4060.upscaler_mode, "balanced");
        assert_eq!(p4060.dlss_preset, "M");
        assert_eq!(p4060.dlss_int8, "off");
        assert_eq!(p4060.frame_generator, "dlss");
        assert_eq!(p4060.frame_generation, "2x");
        assert!(p4060.use_mfg_unlocker);
        assert!(p4060.supports_mfg_selector);

        let p5080 = recommend_hardware_profile("NVIDIA GeForce RTX 5080", 16.0, 16, "AMD Ryzen 7 7800X3D", "balanced");
        assert_eq!(p5080.tier, GpuTier::Rtx50);
        assert_eq!(p5080.cpu_tier, CpuTier::High);
        assert_eq!(p5080.console, "series-x");
        assert_eq!(p5080.upscaler_mode, "quality");
        assert_eq!(p5080.dlss_preset, "M");
        assert_eq!(p5080.dlss_int8, "off");
        assert_eq!(p5080.frame_generator, "dlss");
        assert_eq!(p5080.frame_generation, "3x");
        assert!(p5080.use_mfg_unlocker);

        let p_fallback = recommend_hardware_profile("AMD Radeon RX 6800", 16.0, 16, "AMD Ryzen 7 5800X", "balanced");
        assert_eq!(p_fallback.tier, GpuTier::Fallback);
        assert_eq!(p_fallback.console, "series-x");
        assert_eq!(p_fallback.upscaler, "fsr");
        assert_eq!(p_fallback.dlss_preset, "default");
        assert_eq!(p_fallback.dlss_int8, "off");
        assert_eq!(p_fallback.frame_generator, "fsr");
        assert_eq!(p_fallback.frame_generation, "2x");
        assert_eq!(p_fallback.reflex, "off");
        assert_eq!(p_fallback.hdr, "off");
    }

    #[test]
    fn recommend_hardware_profile_covers_smooth_balanced_and_quality_ladder() {
        // Smooth + 6 GB RTX 2060 + Low CPU (8T) -> 1080p, DLSS K (`default`), INT8 off, 70/65/65%, 1 level down
        let r2060_low = recommend_hardware_profile("NVIDIA GeForce RTX 2060", 6.0, 8, "Intel Core i3-12100F", "smooth");
        assert_eq!(r2060_low.console, "series-s");
        assert_eq!(r2060_low.resolution, "1920x1080");
        assert_eq!(r2060_low.ultrawide, Some(false));
        assert_eq!(r2060_low.texture, "1 level down");
        assert_eq!(r2060_low.upscaler_mode, "performance");
        assert_eq!(r2060_low.dlss_preset, "default");
        assert_eq!(r2060_low.dlss_int8, "off");
        assert_eq!(r2060_low.frame_generator, "xess");
        assert_eq!(r2060_low.frame_generation, "2x");
        assert_eq!(r2060_low.draw_scale, "70%");
        assert_eq!(r2060_low.crowd_density, "65%");
        assert_eq!(r2060_low.traffic_density, "65%");
        assert_eq!(r2060_low.frame_rate, "30");
        assert_eq!(r2060_low.upscaler_sharpening, "0.2");
        assert_eq!(r2060_low.hdr, "off");

        // Smooth + 8 GB RTX 3070 + Mid CPU (16T) -> 1080p, DLSS K (`default`), INT8 off, XeSS 2x, 80/75/75%, 30 fps
        let r3070_mid = recommend_hardware_profile("NVIDIA GeForce RTX 3070", 7.83, 16, "Intel(R) Core(TM) i5-14400F", "smooth");
        assert_eq!(r3070_mid.console, "series-s");
        assert_eq!(r3070_mid.resolution, "1920x1080");
        assert_eq!(r3070_mid.ultrawide, Some(false));
        assert_eq!(r3070_mid.texture, "default");
        assert_eq!(r3070_mid.upscaler_mode, "balanced");
        assert_eq!(r3070_mid.dlss_preset, "default");
        assert_eq!(r3070_mid.dlss_int8, "off");
        assert_eq!(r3070_mid.frame_generator, "xess");
        assert_eq!(r3070_mid.frame_generation, "2x");
        assert_eq!(r3070_mid.draw_scale, "80%");
        assert_eq!(r3070_mid.crowd_density, "75%");
        assert_eq!(r3070_mid.traffic_density, "75%");
        assert_eq!(r3070_mid.frame_rate, "30");
        assert_eq!(r3070_mid.upscaler_sharpening, "0.2");

        // Legacy `dukkan-special` alias maps cleanly to `smooth`
        assert_eq!(
            recommend_hardware_profile("NVIDIA GeForce RTX 3070", 7.83, 16, "Intel(R) Core(TM) i5-14400F", "dukkan-special"),
            r3070_mid
        );

        // Smooth + 12 GB + Low CPU (8T) -> stays on Series S (CPU protection)
        let r4070_low = recommend_hardware_profile("NVIDIA GeForce RTX 4070", 11.7, 8, "AMD Ryzen 3 3300X", "smooth");
        assert_eq!(r4070_low.console, "series-s");
        assert_eq!(r4070_low.texture, "default");
        assert_eq!(r4070_low.upscaler_mode, "quality");
        assert_eq!(r4070_low.dlss_preset, "default");
        assert_eq!(r4070_low.dlss_int8, "off");
        assert_eq!(r4070_low.draw_scale, "70%");

        // Smooth + 12 GB + Mid CPU (12T) -> Series X + DLSS K + DLSS 3x + 80%
        let r4070_mid = recommend_hardware_profile("NVIDIA GeForce RTX 4070", 11.7, 12, "AMD Ryzen 5 7600", "smooth");
        assert_eq!(r4070_mid.console, "series-x");
        assert_eq!(r4070_mid.upscaler_mode, "quality");
        assert_eq!(r4070_mid.dlss_preset, "default");
        assert_eq!(r4070_mid.dlss_int8, "off");
        assert_eq!(r4070_mid.frame_generator, "dlss");
        assert_eq!(r4070_mid.frame_generation, "3x");
        assert!(r4070_mid.use_mfg_unlocker);
        assert_eq!(r4070_mid.draw_scale, "80%");

        // Smooth + 16 GB RTX 5080 + High X3D CPU -> Series X + 90%/85%/85% + DLSS 3x
        let r5080_x3d = recommend_hardware_profile("NVIDIA GeForce RTX 5080", 16.0, 16, "AMD Ryzen 7 7800X3D 8-Core", "smooth");
        assert_eq!(r5080_x3d.cpu_tier, CpuTier::High);
        assert_eq!(r5080_x3d.console, "series-x");
        assert_eq!(r5080_x3d.upscaler_mode, "quality");
        assert_eq!(r5080_x3d.dlss_preset, "default");
        assert_eq!(r5080_x3d.frame_generation, "3x");
        assert_eq!(r5080_x3d.draw_scale, "90%");
        assert_eq!(r5080_x3d.crowd_density, "85%");
        assert_eq!(r5080_x3d.traffic_density, "85%");

        // Balanced + 8 GB RTX 3070 -> DLSS M + m-int8, 100% draw, default density, 30 fps
        let b3070 = recommend_hardware_profile("NVIDIA GeForce RTX 3070", 7.83, 16, "Intel(R) Core(TM) i5-14400F", "balanced");
        assert_eq!(b3070.console, "series-s");
        assert_eq!(b3070.resolution, "default");
        assert_eq!(b3070.ultrawide, None);
        assert_eq!(b3070.upscaler_mode, "balanced");
        assert_eq!(b3070.dlss_preset, "M");
        assert_eq!(b3070.dlss_int8, "m-int8");
        assert_eq!(b3070.frame_generator, "xess");
        assert_eq!(b3070.frame_generation, "2x");
        assert_eq!(b3070.draw_scale, "100%");
        assert_eq!(b3070.crowd_density, "default");
        assert_eq!(b3070.traffic_density, "default");
        assert_eq!(b3070.frame_rate, "30");
        assert_eq!(b3070.upscaler_sharpening, "0.2");

        // Quality + 8 GB RTX 3070 -> DLSS L + l-int8, Quality upscaler, 125% draw, sharpening 0.3, default frame_rate
        let q3070 = recommend_hardware_profile("NVIDIA GeForce RTX 3070", 7.83, 16, "Intel(R) Core(TM) i5-14400F", "quality");
        assert_eq!(q3070.console, "series-s");
        assert_eq!(q3070.resolution, "default");
        assert_eq!(q3070.ultrawide, None);
        assert_eq!(q3070.texture, "default");
        assert_eq!(q3070.upscaler_mode, "quality");
        assert_eq!(q3070.dlss_preset, "L");
        assert_eq!(q3070.dlss_int8, "l-int8");
        assert_eq!(q3070.frame_generator, "xess");
        assert_eq!(q3070.frame_generation, "2x");
        assert_eq!(q3070.draw_scale, "125%");
        assert_eq!(q3070.crowd_density, "default");
        assert_eq!(q3070.traffic_density, "default");
        assert_eq!(q3070.frame_rate, "default");
        assert_eq!(q3070.upscaler_sharpening, "0.3");
        assert_eq!(q3070.hdr, "off");

        // Quality + 6 GB RTX 2060 -> balanced upscaler + Full textures + L + l-int8
        let q2060 = recommend_hardware_profile("NVIDIA GeForce RTX 2060", 6.0, 12, "Intel Core i5-10400", "quality");
        assert_eq!(q2060.upscaler_mode, "balanced");
        assert_eq!(q2060.texture, "default");
        assert_eq!(q2060.dlss_preset, "L");
        assert_eq!(q2060.dlss_int8, "l-int8");

        // Quality + 12 GB RTX 4070 -> DLSS L, int8 off, DLSS 2x FG
        let q4070 = recommend_hardware_profile("NVIDIA GeForce RTX 4070", 11.7, 12, "AMD Ryzen 5 7600", "quality");
        assert_eq!(q4070.dlss_preset, "L");
        assert_eq!(q4070.dlss_int8, "off");
        assert_eq!(q4070.frame_generator, "dlss");
        assert_eq!(q4070.frame_generation, "2x");
        assert_eq!(q4070.draw_scale, "125%");

        // AMD RX 7900 XT + Smooth -> Series X + FSR Quality + FSR 2x FG + 90%
        let rx7900_smooth = recommend_hardware_profile("AMD Radeon RX 7900 XT", 20.0, 24, "AMD Ryzen 9 7900X", "smooth");
        assert_eq!(rx7900_smooth.console, "series-x");
        assert_eq!(rx7900_smooth.upscaler, "fsr");
        assert_eq!(rx7900_smooth.upscaler_mode, "quality");
        assert_eq!(rx7900_smooth.dlss_preset, "default");
        assert_eq!(rx7900_smooth.dlss_int8, "off");
        assert_eq!(rx7900_smooth.frame_generator, "fsr");
        assert_eq!(rx7900_smooth.frame_generation, "2x");
        assert_eq!(rx7900_smooth.draw_scale, "90%");
    }

    #[test]
    fn check_preset_respects_smooth_6gb_and_low_cpu_12gb() {
        let low_cpu_12gb = Facts {
            vram_gb: 11.8,
            cpu_tier: CpuTier::Low,
            ..Default::default()
        };
        let chk_low_cpu = check_preset(&low_cpu_12gb, "series-s", "default", "smooth").unwrap();
        assert_eq!(chk_low_cpu.status, Status::Ok);

        let low_vram_6gb = Facts {
            vram_gb: 6.0,
            cpu_tier: CpuTier::Mid,
            ..Default::default()
        };
        let chk_6gb = check_preset(&low_vram_6gb, "series-s", "1 level down", "smooth").unwrap();
        assert_eq!(chk_6gb.status, Status::Ok);

        let chk_6gb_balanced = check_preset(&low_vram_6gb, "series-s", "default", "balanced").unwrap();
        assert_eq!(chk_6gb_balanced.status, Status::Ok);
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
        let port_dir = temp.path().join("port");
        let own = port_dir.join(TITLE).join("saves").join("old");
        fs::create_dir_all(&own).unwrap();

        let found = find_saves(&port_dir, Some(&larp));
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
            let embedded = PROMOTED_SIDECARS
                .iter()
                .find(|(n, _)| n == name)
                .map(|&(_, b)| b);
            fs::write(dir.join(name), embedded.unwrap_or(b"fixture")).unwrap();
        }
        fs::write(dir.join(SHADOW_OD), b"guard").unwrap();
        let expected = shader_fingerprint(&dir, &bundled_names(), |_| None).unwrap();
        assert_eq!(check_shader_replace(&config, temp.path()).status, Status::Ok);

        // Removing a promoted sidecar auto-repairs cleanly when the paired runtime and clean pack match.
        let promoted = "2dc364df5d3278b8.compute.cbvs";
        fs::remove_file(dir.join(promoted)).unwrap();
        let repaired = restore_promoted_sidecars_checked(
            &dir,
            PROMOTED_SIDECARS,
            Some(&expected),
            || SelectedRuntime::Paired,
        );
        assert_eq!(repaired, SidecarRepair::Restored(1));
        assert!(dir.join(promoted).is_file());

        // Partial/foreign pack or unpaired runtime refuses to write declarations.
        fs::remove_file(dir.join(promoted)).unwrap();
        let unpaired = check_shader_replace(&config, temp.path());
        assert_eq!(unpaired.status, Status::Warn);
        assert!(unpaired.detail.contains("were not restored"), "{}", unpaired.detail);
        assert!(!dir.join(promoted).exists());
        assert_eq!(
            restore_promoted_sidecars_checked(
                &dir,
                PROMOTED_SIDECARS,
                Some("0000000000000000000000000000000000000000000000000000000000000000"),
                || SelectedRuntime::Paired,
            ),
            SidecarRepair::OtherPack
        );
        assert_eq!(
            restore_promoted_sidecars_checked(&dir, PROMOTED_SIDECARS, Some(&expected), || {
                SelectedRuntime::Paired
            }),
            SidecarRepair::Restored(1)
        );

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
}

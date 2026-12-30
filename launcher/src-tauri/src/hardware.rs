use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail};
use flate2::read::ZlibDecoder;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::cpu_profile::{self, AutoChoice, CpuInfo, Profile};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Hardware {
    pub gpu: Option<String>,
    pub arch: String,
    pub vendor_id: Option<u32>,
    pub vram_bytes: Option<usize>,
    pub vram_budget_bytes: Option<u64>,
    pub ram_bytes: Option<u64>,
    pub logical_cores: usize,
    pub cpu: Option<String>,
    pub os: String,
    pub driver: Option<String>,
    pub monitor_max_width: Option<u32>,
    pub monitor_max_height: Option<u32>,
    pub display_width: Option<u32>,
    pub display_height: Option<u32>,
    pub estimated_vram_mib: Option<i64>,
    pub cpu_info: CpuInfo,
    pub cpu_auto: AutoChoice,
    pub cpu_profiles: Vec<Profile>,
}

/// Reads the processor brand string via CPUID leaves `0x8000_0002..=0x8000_0004` without spawning processes.
pub(crate) fn detect_cpu_brand() -> Option<String> {
    #[cfg(target_arch = "x86_64")]
    {
        #[allow(unused_unsafe)]
        let max_ext = unsafe { core::arch::x86_64::__cpuid(0x8000_0000) }.eax;
        if max_ext < 0x8000_0004 {
            return None;
        }
        let mut raw = [0u8; 48];
        for (i, leaf) in [0x8000_0002u32, 0x8000_0003, 0x8000_0004]
            .into_iter()
            .enumerate()
        {
            #[allow(unused_unsafe)]
            let res = unsafe { core::arch::x86_64::__cpuid(leaf) };
            let offset = i * 16;
            raw[offset..offset + 4].copy_from_slice(&res.eax.to_le_bytes());
            raw[offset + 4..offset + 8].copy_from_slice(&res.ebx.to_le_bytes());
            raw[offset + 8..offset + 12].copy_from_slice(&res.ecx.to_le_bytes());
            raw[offset + 12..offset + 16].copy_from_slice(&res.edx.to_le_bytes());
        }
        let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
        let cleaned = String::from_utf8_lossy(&raw[..end])
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        return (!cleaned.is_empty()).then_some(cleaned);
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        None
    }
}

pub(crate) fn architecture(name: Option<&str>) -> String {
    adapter_family(name.unwrap_or_default()).into()
}

// Keep this classifier in sync with larp-gpu's overlay/advisor.rs.
fn adapter_family(adapter: &str) -> &'static str {
    let lower = adapter.trim_end_matches('\0').to_ascii_lowercase();
    if lower.contains("rtx") {
        for word in lower.split_ascii_whitespace() {
            match word {
                "blackwell" => return "blackwell",
                "ada" => return "ada",
                "quadro" => return "turing",
                _ => {}
            }
        }
    }
    if let Some((_, suffix)) = lower.split_once("rx") {
        let model = suffix.trim_start().as_bytes();
        if model.iter().take_while(|b| b.is_ascii_digit()).count() == 4 {
            return match model[0] {
                b'6' => "rdna2",
                b'7' => "rdna3",
                b'9' => "rdna4",
                _ => "unknown",
            };
        }
    }
    let name = lower.replace(' ', "");
    for (model, arch) in [
        ("titanrtx", "turing"),
        ("rtxa", "ampere"),
        ("rtx2050", "ampere"),
        ("rtx20", "turing"),
        ("gtx16", "turing"),
        ("rtx30", "ampere"),
        ("rtx40", "ada"),
        ("rtx50", "blackwell"),
        ("intel(r)arc", "arc"),
        ("intelarc", "arc"),
    ] {
        if name.contains(model) {
            return arch;
        }
    }
    "unknown"
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeRebarStatus {
    pub status: String,
    pub windows_build: u32,
    pub needs_dev_mode: bool,
    pub dev_mode_enabled: bool,
    pub gpu_name: Option<String>,
    pub gpu_tier: String,
    pub gpu_upload_supported: bool,
    pub nvapi_cvv_bytes: Option<u64>,
    pub pci_bar_bytes: Option<u64>,
    pub can_lacks: Option<serde_json::Value>,
    pub reason: String,
    #[serde(default)]
    pub adapter_luid: Option<String>,
    #[serde(default)]
    pub driver_version: Option<String>,
    #[serde(default)]
    pub transient_failure: bool,
    #[serde(default)]
    pub uefi_boot: bool,
    #[serde(default)]
    pub firmware_year: Option<u32>,
    #[serde(default)]
    pub is_laptop: bool,
    #[serde(default)]
    pub rebar_capable_gpu: bool,
    #[serde(default)]
    pub rebar_platform_modern: bool,
    #[serde(default)]
    pub routing_case: u8,
    #[serde(default)]
    pub show_optional_rebar_tip: bool,
    #[serde(default)]
    pub show_win11_note: bool,
    #[serde(default)]
    pub needs_auto_drs_setup: bool,
}

impl NativeRebarStatus {
    /// Returns `true` strictly when the child-process probe verified `"ready"`.
    pub fn is_eligible(&self) -> bool {
        self.status == "ready" && !self.transient_failure
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedEngine {
    pub requested: String,
    pub active: String,
    pub fallback_reason: Option<String>,
    pub transient_fallback: bool,
}

pub fn is_nvidia_driver_621(driver: Option<&str>) -> bool {
    let Some(trimmed) = driver.map(str::trim) else {
        return false;
    };
    trimmed == "621" || trimmed.starts_with("621.")
}

pub fn resolve_active_engine(requested: &str, probe: &NativeRebarStatus) -> ResolvedEngine {
    let req = crate::config::normalize_engine_mode(requested);
    match req.as_str() {
        "classic" => ResolvedEngine {
            requested: req,
            active: "classic".to_owned(),
            fallback_reason: None,
            transient_fallback: false,
        },
        "native" => {
            if probe.status == "ready" && !probe.transient_failure {
                ResolvedEngine {
                    requested: req,
                    active: "native".to_owned(),
                    fallback_reason: None,
                    transient_fallback: false,
                }
            } else {
                ResolvedEngine {
                    requested: req,
                    active: "classic".to_owned(),
                    fallback_reason: Some(probe.reason.clone()),
                    transient_fallback: probe.transient_failure,
                }
            }
        }
        _ => {
            if probe.status == "ready" && !probe.transient_failure {
                ResolvedEngine {
                    requested: req,
                    active: "native".to_owned(),
                    fallback_reason: None,
                    transient_fallback: false,
                }
            } else {
                ResolvedEngine {
                    requested: req,
                    active: "classic".to_owned(),
                    fallback_reason: if probe.transient_failure {
                        Some(probe.reason.clone())
                    } else {
                        None
                    },
                    transient_fallback: probe.transient_failure,
                }
            }
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct NativeCardSchema1 {
    #[serde(default)]
    status: String,
    #[serde(default)]
    gpu: Option<String>,
    #[serde(default)]
    windows_build: u32,
    #[serde(default)]
    dev_mode_enabled: bool,
    #[serde(default)]
    gpu_upload_supported: bool,
    #[serde(default)]
    nvapi_cvv_bytes: Option<u64>,
    #[serde(default)]
    pci_bar_bytes: Option<u64>,
    #[serde(default)]
    can_lacks: Option<serde_json::Value>,
    #[serde(default)]
    reason: Option<String>,
    #[serde(default)]
    adapter_luid: Option<String>,
    #[serde(default)]
    driver_version: Option<String>,
    #[serde(default)]
    uefi_boot: bool,
    #[serde(default)]
    firmware_year: Option<u32>,
    #[serde(default)]
    is_laptop: bool,
    #[serde(default)]
    rebar_capable_gpu: bool,
    #[serde(default)]
    rebar_platform_modern: bool,
    #[serde(default)]
    routing_case: u8,
}

const GPU_UPLOAD_OS_BUILD: u32 = 26080;
const NATIVE_CARD_PROBE_TIMEOUT: Duration = Duration::from_secs(10);
const EMBEDDED_PROBE_EXE_ZLIB: &[u8] = include_bytes!("../assets/dukkan-gpu-probe.exe.zlib");
const EMBEDDED_D3D12CORE_DLL_ZLIB: &[u8] = include_bytes!("../assets/D3D12Core.dll.zlib");

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut hex = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(hex, "{b:02x}");
    }
    hex
}

fn embedded_probe_short_hash() -> String {
    let mut hasher = Sha256::new();
    hasher.update((EMBEDDED_PROBE_EXE_ZLIB.len() as u64).to_le_bytes());
    hasher.update(EMBEDDED_PROBE_EXE_ZLIB);
    hasher.update((EMBEDDED_D3D12CORE_DLL_ZLIB.len() as u64).to_le_bytes());
    hasher.update(EMBEDDED_D3D12CORE_DLL_ZLIB);
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(16);
    for b in &digest[..8] {
        use std::fmt::Write as _;
        let _ = write!(hex, "{b:02x}");
    }
    hex
}

fn verify_file_matches(path: &Path, expected_len: u64, expected_sha256: &str) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() || meta.len() != expected_len {
        return false;
    }
    let Ok(mut file) = fs::File::open(path) else {
        return false;
    };
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        match file.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => hasher.update(&buf[..n]),
            Err(_) => return false,
        }
    }
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(hex, "{b:02x}");
    }
    hex == expected_sha256
}

fn write_file_atomic(target: &Path, bytes: &[u8]) -> Result<()> {
    let parent = target
        .parent()
        .context("target path has no parent directory")?;
    fs::create_dir_all(parent)?;
    let expected_len = bytes.len() as u64;
    let expected_sha = sha256_hex(bytes);
    let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
    tmp.write_all(bytes)?;
    tmp.as_file().sync_all()?;
    match tmp.persist(target) {
        Ok(_) => Ok(()),
        Err(err) => {
            if verify_file_matches(target, expected_len, &expected_sha) {
                Ok(())
            } else {
                Err(err.error).with_context(|| format!("failed to persist {}", target.display()))
            }
        }
    }
}

fn decompress_zlib(compressed: &[u8], label: &str) -> Result<Vec<u8>> {
    let mut decoder = ZlibDecoder::new(compressed);
    let mut out = Vec::new();
    decoder
        .read_to_end(&mut out)
        .with_context(|| format!("failed to decompress embedded {label}"))?;
    if out.is_empty() {
        bail!("embedded {label} decompressed to 0 bytes");
    }
    Ok(out)
}

pub fn extract_embedded_gpu_probe() -> Result<PathBuf> {
    let short_hash = embedded_probe_short_hash();
    let probe_dir = std::env::temp_dir().join(format!("dukkan-gpu-probe-{short_hash}"));
    let exe_path = probe_dir.join("dukkan-gpu-probe.exe");
    let dll_path = probe_dir.join("D3D12").join("D3D12Core.dll");
    let manifest_path = probe_dir.join("probe-manifest.txt");

    if let Ok(manifest) = fs::read_to_string(&manifest_path) {
        let lines: Vec<&str> = manifest.lines().collect();
        if lines.len() == 5
            && lines[0] == short_hash
            && let (Ok(exe_len), Ok(dll_len)) = (lines[1].parse::<u64>(), lines[3].parse::<u64>())
            && verify_file_matches(&exe_path, exe_len, lines[2])
            && verify_file_matches(&dll_path, dll_len, lines[4])
        {
            return Ok(exe_path);
        }
    }

    let exe_bytes = decompress_zlib(EMBEDDED_PROBE_EXE_ZLIB, "dukkan-gpu-probe.exe.zlib")?;
    let dll_bytes = decompress_zlib(EMBEDDED_D3D12CORE_DLL_ZLIB, "D3D12Core.dll.zlib")?;
    let exe_sha = sha256_hex(&exe_bytes);
    let dll_sha = sha256_hex(&dll_bytes);

    write_file_atomic(&dll_path, &dll_bytes)?;
    write_file_atomic(&exe_path, &exe_bytes)?;

    let manifest = format!(
        "{short_hash}\n{}\n{exe_sha}\n{}\n{dll_sha}\n",
        exe_bytes.len(),
        dll_bytes.len()
    );
    write_file_atomic(&manifest_path, manifest.as_bytes())?;

    Ok(exe_path)
}

#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RebarProbe {
    WindowsGpuUpload,
    NvapiCvv(u64),
    NvapiSmallAperture(u64),
    PciLargeBar(u64),
    PciSmallBar(u64),
    NvapiNotSupported,
    Unsupported { nvapi_status: Option<i32> },
    Unavailable,
}

fn gpu_tier_label(gpu: &str) -> String {
    match crate::pcsetup::classify_gpu_tier(gpu) {
        crate::pcsetup::GpuTier::Rtx50 => "rtx50",
        crate::pcsetup::GpuTier::Rtx40 => "rtx40",
        crate::pcsetup::GpuTier::Rtx2030 => "rtx2030",
        crate::pcsetup::GpuTier::Fallback => "fallback",
    }
    .to_owned()
}

fn normalize_adapter_luid(raw: Option<String>) -> Option<String> {
    let trimmed = raw?.trim().to_ascii_lowercase();
    if trimmed.len() == 16
        && trimmed.bytes().all(|b| b.is_ascii_hexdigit())
        && trimmed != "0000000000000000"
    {
        Some(trimmed)
    } else {
        None
    }
}

fn normalize_driver_version(raw: Option<String>) -> Option<String> {
    raw.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty())
}

fn compat_only_status(
    reason: impl Into<String>,
    windows_build: u32,
    dev_mode_enabled: bool,
    transient_failure: bool,
) -> NativeRebarStatus {
    NativeRebarStatus {
        status: "compat_only".to_owned(),
        windows_build,
        needs_dev_mode: false,
        dev_mode_enabled,
        gpu_name: None,
        gpu_tier: "fallback".to_owned(),
        gpu_upload_supported: false,
        nvapi_cvv_bytes: None,
        pci_bar_bytes: None,
        can_lacks: None,
        reason: reason.into(),
        adapter_luid: None,
        driver_version: None,
        transient_failure,
        uefi_boot: false,
        firmware_year: None,
        is_laptop: false,
        rebar_capable_gpu: false,
        rebar_platform_modern: false,
        routing_case: 1,
        show_optional_rebar_tip: false,
        show_win11_note: false,
        needs_auto_drs_setup: false,
    }
}

/// Parses JSON schema 1 emitted by `dukkan-gpu-probe.exe --json` or `DukkanGamesEngine.exe native-card --json`.
/// Strict fail-closed: any parse failure or unknown status returns `"compat_only"`.
fn parse_native_card_json(raw: &str) -> NativeRebarStatus {
    let parsed: NativeCardSchema1 = match serde_json::from_str(raw.trim()) {
        Ok(v) => v,
        Err(err) => {
            return compat_only_status(
                format!("Native card probe returned invalid JSON: {err}"),
                0,
                false,
                true,
            );
        }
    };
    let (status, needs_dev_mode, default_reason) = match parsed.status.as_str() {
        "ready" => (
            "ready".to_owned(),
            false,
            "Native GPU_UPLOAD / CPU-visible VRAM verified.".to_owned(),
        ),
        "dev_mode_needed" => (
            "dev_mode_needed".to_owned(),
            true,
            format!(
                "Windows build {} requires Developer Mode (AllowDevelopmentWithoutDevLicense = 1).",
                parsed.windows_build
            ),
        ),
        "compat_only" => (
            "compat_only".to_owned(),
            false,
            "GPU_UPLOAD / CPU-visible VRAM is unavailable on this configuration.".to_owned(),
        ),
        other => (
            "compat_only".to_owned(),
            false,
            format!("Unrecognized native-card status ({other}); failing closed to compat_only."),
        ),
    };
    let gpu_name = parsed
        .gpu
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());
    let gpu_tier = gpu_tier_label(gpu_name.as_deref().unwrap_or_default());
    let reason = parsed
        .reason
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or(default_reason);
    NativeRebarStatus {
        status,
        windows_build: parsed.windows_build,
        needs_dev_mode,
        dev_mode_enabled: parsed.dev_mode_enabled,
        gpu_name,
        gpu_tier,
        gpu_upload_supported: parsed.gpu_upload_supported,
        nvapi_cvv_bytes: parsed.nvapi_cvv_bytes,
        pci_bar_bytes: parsed.pci_bar_bytes,
        can_lacks: parsed.can_lacks,
        reason,
        adapter_luid: normalize_adapter_luid(parsed.adapter_luid),
        driver_version: normalize_driver_version(parsed.driver_version),
        transient_failure: false,
        uefi_boot: parsed.uefi_boot,
        firmware_year: parsed.firmware_year,
        is_laptop: parsed.is_laptop,
        rebar_capable_gpu: parsed.rebar_capable_gpu,
        rebar_platform_modern: parsed.rebar_platform_modern,
        routing_case: parsed.routing_case,
        show_optional_rebar_tip: parsed.routing_case == 3 && !parsed.is_laptop,
        show_win11_note: parsed.routing_case == 4,
        needs_auto_drs_setup: parsed.routing_case == 5 || parsed.routing_case == 6,
    }
}

fn find_engine_exe_beside_launcher() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let candidate = exe.parent()?.join("DukkanGamesEngine.exe");
    candidate.is_file().then_some(candidate)
}

enum ProbeRunError {
    SpawnFailed(String),
    Other(String),
}

fn run_probe_command(exe: &Path, args: &[&str], label: &str) -> Result<String, ProbeRunError> {
    let mut cmd = Command::new(exe);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = cmd
        .spawn()
        .map_err(|err| ProbeRunError::SpawnFailed(format!("failed to spawn {}: {err}", exe.display())))?;
    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| ProbeRunError::Other("missing stdout pipe".to_owned()))?;
    let reader = std::thread::spawn(move || {
        let mut buf = String::new();
        let _ = stdout.read_to_string(&mut buf);
        buf
    });
    let deadline = Instant::now() + NATIVE_CARD_PROBE_TIMEOUT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(25));
            }
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = reader.join();
                return Err(ProbeRunError::Other(format!("timed out waiting for {label}")));
            }
            Err(err) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = reader.join();
                return Err(ProbeRunError::Other(format!("wait failed: {err}")));
            }
        }
    };
    let output = reader.join().unwrap_or_default();
    if !status.success() {
        if !output.trim().is_empty() {
            return Ok(output);
        }
        return Err(ProbeRunError::Other(format!("exited with {status}")));
    }
    Ok(output)
}

pub fn native_rebar_status_with_exe(engine_exe: Option<&Path>) -> NativeRebarStatus {
    let Some(exe) = engine_exe.filter(|p| p.is_file()) else {
        return compat_only_status(
            "DukkanGamesEngine.exe not found for native card probe.",
            0,
            false,
            true,
        );
    };
    match run_probe_command(exe, &["native-card", "--json"], "native-card probe") {
        Ok(raw) => parse_native_card_json(&raw),
        Err(ProbeRunError::SpawnFailed(err) | ProbeRunError::Other(err)) => {
            compat_only_status(format!("Native card probe failed: {err}"), 0, false, true)
        }
    }
}

pub fn native_rebar_status() -> NativeRebarStatus {
    match extract_embedded_gpu_probe() {
        Ok(probe_exe) => match run_probe_command(&probe_exe, &["--json"], "GPU probe") {
            Ok(raw) => parse_native_card_json(&raw),
            Err(ProbeRunError::SpawnFailed(err)) => {
                let engine_exe = find_engine_exe_beside_launcher();
                if let Some(exe) = engine_exe.as_deref() {
                    native_rebar_status_with_exe(Some(exe))
                } else {
                    compat_only_status(format!("GPU probe failed to spawn: {err}"), 0, false, true)
                }
            }
            Err(ProbeRunError::Other(err)) => {
                compat_only_status(format!("GPU probe failed: {err}"), 0, false, true)
            }
        },
        Err(err) => {
            let engine_exe = find_engine_exe_beside_launcher();
            if let Some(exe) = engine_exe.as_deref() {
                native_rebar_status_with_exe(Some(exe))
            } else {
                compat_only_status(
                    format!("GPU probe could not be extracted: {err}"),
                    0,
                    false,
                    true,
                )
            }
        }
    }
}

#[cfg(test)]
fn classify_native_rebar_status(
    gpu: &str,
    _vendor: u32,
    windows_build: u32,
    dev_mode_enabled: bool,
    probe: RebarProbe,
) -> NativeRebarStatus {
    let gpu_name = (!gpu.is_empty()).then_some(gpu.to_owned());
    let gpu_tier = gpu_tier_label(gpu);
    let older_windows = windows_build > 0 && windows_build < GPU_UPLOAD_OS_BUILD;

    match probe {
        RebarProbe::WindowsGpuUpload => NativeRebarStatus {
            status: "ready".to_owned(),
            windows_build,
            needs_dev_mode: false,
            dev_mode_enabled,
            gpu_name,
            gpu_tier,
            gpu_upload_supported: true,
            nvapi_cvv_bytes: None,
            pci_bar_bytes: None,
            can_lacks: None,
            reason: format!("Windows GPU_UPLOAD heap verified (build {windows_build})."),
        adapter_luid: None,
        driver_version: None,
        transient_failure: false,
        uefi_boot: false,
        firmware_year: None,
        is_laptop: false,
        rebar_capable_gpu: false,
        rebar_platform_modern: false,
        routing_case: 0,
        show_optional_rebar_tip: false,
        show_win11_note: false,
        needs_auto_drs_setup: false,
    },
        RebarProbe::NvapiCvv(bytes) => NativeRebarStatus {
            status: "ready".to_owned(),
            windows_build,
            needs_dev_mode: false,
            dev_mode_enabled,
            gpu_name,
            gpu_tier,
            gpu_upload_supported: false,
            nvapi_cvv_bytes: Some(bytes),
            pci_bar_bytes: None,
            can_lacks: None,
            reason: format!("NVIDIA CPU-visible VRAM verified ({} MiB).", bytes >> 20),
        adapter_luid: None,
        driver_version: None,
        transient_failure: false,
        uefi_boot: false,
        firmware_year: None,
        is_laptop: false,
        rebar_capable_gpu: false,
        rebar_platform_modern: false,
        routing_case: 0,
        show_optional_rebar_tip: false,
        show_win11_note: false,
        needs_auto_drs_setup: false,
    },
        RebarProbe::PciLargeBar(bytes) if older_windows && !dev_mode_enabled => NativeRebarStatus {
            status: "dev_mode_needed".to_owned(),
            windows_build,
            needs_dev_mode: true,
            dev_mode_enabled,
            gpu_name,
            gpu_tier,
            gpu_upload_supported: false,
            nvapi_cvv_bytes: None,
            pci_bar_bytes: Some(bytes),
            can_lacks: None,
            reason: format!(
                "Windows build {windows_build} requires Developer Mode (AllowDevelopmentWithoutDevLicense = 1); PCIe BAR alone ({} MiB) does not verify GPU_UPLOAD.",
                bytes >> 20
            ),
        adapter_luid: None,
        driver_version: None,
        transient_failure: false,
        uefi_boot: false,
        firmware_year: None,
        is_laptop: false,
        rebar_capable_gpu: false,
        rebar_platform_modern: false,
        routing_case: 0,
        show_optional_rebar_tip: false,
        show_win11_note: false,
        needs_auto_drs_setup: false,
    },
        RebarProbe::PciLargeBar(bytes) => NativeRebarStatus {
            status: "compat_only".to_owned(),
            windows_build,
            needs_dev_mode: false,
            dev_mode_enabled,
            gpu_name,
            gpu_tier,
            gpu_upload_supported: false,
            nvapi_cvv_bytes: None,
            pci_bar_bytes: Some(bytes),
            can_lacks: None,
            reason: format!(
                "PCIe BAR size ({} MiB) alone does not verify GPU_UPLOAD or CPU-visible VRAM support.",
                bytes >> 20
            ),
        adapter_luid: None,
        driver_version: None,
        transient_failure: false,
        uefi_boot: false,
        firmware_year: None,
        is_laptop: false,
        rebar_capable_gpu: false,
        rebar_platform_modern: false,
        routing_case: 0,
        show_optional_rebar_tip: false,
        show_win11_note: false,
        needs_auto_drs_setup: false,
    },
        RebarProbe::NvapiSmallAperture(bytes) | RebarProbe::PciSmallBar(bytes) => {
            NativeRebarStatus {
                status: "compat_only".to_owned(),
                windows_build,
                needs_dev_mode: false,
                dev_mode_enabled,
                gpu_name,
                gpu_tier,
                gpu_upload_supported: false,
                nvapi_cvv_bytes: None,
                pci_bar_bytes: Some(bytes),
                can_lacks: None,
                reason: format!(
                    "GPU reports only {} MiB CPU-visible aperture (>256 MiB required).",
                    bytes >> 20
                ),
        adapter_luid: None,
        driver_version: None,
        transient_failure: false,
        uefi_boot: false,
        firmware_year: None,
        is_laptop: false,
        rebar_capable_gpu: false,
        rebar_platform_modern: false,
        routing_case: 0,
        show_optional_rebar_tip: false,
        show_win11_note: false,
        needs_auto_drs_setup: false,
    }
        }
        RebarProbe::NvapiNotSupported | RebarProbe::Unsupported { .. }
            if older_windows && !dev_mode_enabled =>
        {
            NativeRebarStatus {
                status: "dev_mode_needed".to_owned(),
                windows_build,
                needs_dev_mode: true,
                dev_mode_enabled,
                gpu_name,
                gpu_tier,
                gpu_upload_supported: false,
                nvapi_cvv_bytes: None,
                pci_bar_bytes: None,
                can_lacks: None,
                reason: format!(
                    "Windows build {windows_build} requires Developer Mode (AllowDevelopmentWithoutDevLicense = 1)."
                ),
        adapter_luid: None,
        driver_version: None,
        transient_failure: false,
        uefi_boot: false,
        firmware_year: None,
        is_laptop: false,
        rebar_capable_gpu: false,
        rebar_platform_modern: false,
        routing_case: 0,
        show_optional_rebar_tip: false,
        show_win11_note: false,
        needs_auto_drs_setup: false,
    }
        }
        RebarProbe::NvapiNotSupported | RebarProbe::Unsupported { .. } | RebarProbe::Unavailable => {
            NativeRebarStatus {
                status: "compat_only".to_owned(),
                windows_build,
                needs_dev_mode: false,
                dev_mode_enabled,
                gpu_name,
                gpu_tier,
                gpu_upload_supported: false,
                nvapi_cvv_bytes: None,
                pci_bar_bytes: None,
                can_lacks: None,
                reason: "GPU_UPLOAD / CPU-visible VRAM probe unavailable or unsupported."
                    .to_owned(),
        adapter_luid: None,
        driver_version: None,
        transient_failure: false,
        uefi_boot: false,
        firmware_year: None,
        is_laptop: false,
        rebar_capable_gpu: false,
        rebar_platform_modern: false,
        routing_case: 0,
        show_optional_rebar_tip: false,
        show_win11_note: false,
        needs_auto_drs_setup: false,
    }
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct GpuDriverInfo {
    pub gpu: String,
    pub vendor: u32,
    pub vram_bytes: u64,
    pub vram_budget_bytes: Option<u64>,
    pub driver_id: String,
    pub nvidia_driver: Option<(u32, u32)>,
    pub adapters: usize,
}

/// Extracts NVIDIA's user-mode driver version (`572.16`) from DXGI `a.b.c.d`.
pub fn nvidia_version(umd: u64) -> (u32, u32) {
    let c = ((umd >> 16) & 0xffff) as u32;
    let d = (umd & 0xffff) as u32;
    let joined = (c % 10) * 10000 + d;
    (joined / 100, joined % 100)
}

#[cfg(windows)]
pub fn detect_gpu_driver() -> GpuDriverInfo {
    use windows::{
        Win32::Graphics::Dxgi::{
            CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE,
            DXGI_MEMORY_SEGMENT_GROUP_LOCAL, DXGI_QUERY_VIDEO_MEMORY_INFO, IDXGIAdapter1,
            IDXGIAdapter3, IDXGIDevice, IDXGIFactory1, IDXGIFactory6,
        },
        core::Interface,
    };

    let mut info = GpuDriverInfo::default();
    unsafe {
        if let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>() {
            let mut adapters: Vec<IDXGIAdapter1> = Vec::new();
            if let Ok(f6) = factory.cast::<IDXGIFactory6>() {
                let mut i = 0;
                while let Ok(a) = f6.EnumAdapterByGpuPreference::<IDXGIAdapter1>(
                    i,
                    DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE,
                ) {
                    adapters.push(a);
                    i += 1;
                }
            } else {
                let mut i = 0;
                while let Ok(a) = factory.EnumAdapters1(i) {
                    adapters.push(a);
                    i += 1;
                }
            }
            let hardware: Vec<_> = adapters
                .into_iter()
                .filter_map(|a| a.GetDesc1().ok().map(|d| (a, d)))
                .filter(|(_, d)| d.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 == 0)
                .filter(|(_, d)| {
                    d.DedicatedVideoMemory > 0 || matches!(d.VendorId, 0x10de | 0x1002 | 0x8086)
                })
                .collect();
            info.adapters = hardware.len();
            const DISCRETE_VRAM_MIN: usize = 2 << 30;
            let chosen = hardware
                .iter()
                .find(|(_, d)| {
                    let name = String::from_utf16_lossy(&d.Description).to_ascii_lowercase();
                    d.VendorId == 0x10de
                        && name.contains("rtx")
                        && d.DedicatedVideoMemory >= DISCRETE_VRAM_MIN
                })
                .or_else(|| {
                    hardware
                        .iter()
                        .find(|(_, d)| d.DedicatedVideoMemory >= DISCRETE_VRAM_MIN)
                })
                .or_else(|| hardware.iter().find(|(_, d)| d.VendorId == 0x10de))
                .or_else(|| hardware.first());
            if let Some((adapter, desc)) = chosen {
                info.gpu = String::from_utf16_lossy(&desc.Description)
                    .trim_end_matches('\0')
                    .trim()
                    .to_owned();
                info.vendor = desc.VendorId;
                info.vram_bytes = desc.DedicatedVideoMemory as u64;
                if let Ok(a3) = adapter.cast::<IDXGIAdapter3>() {
                    let mut mem_info = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
                    if a3.QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut mem_info)
                        .is_ok()
                        && mem_info.Budget > 0
                    {
                        info.vram_budget_bytes = Some(mem_info.Budget);
                    }
                }
                if let Ok(umd) = adapter.CheckInterfaceSupport(&IDXGIDevice::IID) {
                    let raw = umd as u64;
                    if desc.VendorId == 0x10de {
                        let (major, minor) = nvidia_version(raw);
                        info.nvidia_driver = Some((major, minor));
                        info.driver_id = format!("{major}.{minor:02}");
                    } else {
                        info.driver_id = format!("umd:{raw:016x}");
                    }
                }
            }
        }
    }
    info
}

#[cfg(not(windows))]
pub fn detect_gpu_driver() -> GpuDriverInfo {
    GpuDriverInfo::default()
}

#[cfg(windows)]
fn primary_display() -> Option<(u32, u32)> {
    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetSystemMetrics(index: i32) -> i32;
        fn SetThreadDpiAwarenessContext(context: isize) -> isize;
    }
    unsafe {
        let previous = SetThreadDpiAwarenessContext(-4);
        let (w, h) = (GetSystemMetrics(0), GetSystemMetrics(1));
        if previous != 0 {
            SetThreadDpiAwarenessContext(previous);
        }
        (w > 0 && h > 0).then_some((w as u32, h as u32))
    }
}

#[cfg(not(windows))]
fn primary_display() -> Option<(u32, u32)> {
    None
}

#[allow(dead_code)]
pub(crate) fn output_size(opt: &crate::config::LaunchOptions, display: Option<(u32, u32)>) -> String {
    if opt.resolution != crate::settings::DEFAULT {
        return opt.resolution.clone();
    }
    if let Some((w @ 640..=7680, h @ 360..=4320)) = display.filter(|_| opt.ultrawide) {
        return format!("{w}x{h}");
    }
    if opt.console == "series-x" {
        "3840x2160"
    } else {
        "1920x1080"
    }
    .into()
}

#[cfg(target_os = "windows")]
pub(crate) fn detect_monitor_max_resolution() -> (Option<u32>, Option<u32>) {
    use windows::{
        core::{BOOL, PCWSTR},
        Win32::{
            Foundation::{LPARAM, RECT},
            Graphics::Gdi::{
                EnumDisplayMonitors, EnumDisplaySettingsW, GetMonitorInfoW, DEVMODEW,
                ENUM_CURRENT_SETTINGS, HDC, HMONITOR, MONITORINFO, MONITORINFOEXW,
            },
        },
    };
    #[link(name = "user32")]
    unsafe extern "system" {
        fn SetThreadDpiAwarenessContext(context: isize) -> isize;
    }

    unsafe extern "system" fn callback(
        hmon: HMONITOR,
        _hdc: HDC,
        _rect: *mut RECT,
        data: LPARAM,
    ) -> BOOL {
        let best = unsafe { &mut *(data.0 as *mut Option<(u32, u32)>) };
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        if unsafe { GetMonitorInfoW(hmon, &mut info as *mut MONITORINFOEXW as *mut MONITORINFO) }
            .as_bool()
        {
            let mut devmode = DEVMODEW {
                dmSize: std::mem::size_of::<DEVMODEW>() as u16,
                ..Default::default()
            };
            if unsafe {
                EnumDisplaySettingsW(
                    PCWSTR(info.szDevice.as_ptr()),
                    ENUM_CURRENT_SETTINGS,
                    &mut devmode,
                )
            }
            .as_bool()
            {
                let w = devmode.dmPelsWidth;
                let h = devmode.dmPelsHeight;
                if w > 0 && h > 0 {
                    let pixels = u64::from(w) * u64::from(h);
                    let replace = best
                        .map_or(true, |(bw, bh)| pixels > u64::from(bw) * u64::from(bh));
                    if replace {
                        *best = Some((w, h));
                    }
                }
            }
        }
        BOOL(1)
    }

    let mut best: Option<(u32, u32)> = None;
    unsafe {
        let previous = SetThreadDpiAwarenessContext(-4isize as _);
        let _ = EnumDisplayMonitors(
            None,
            None,
            Some(callback),
            LPARAM(&mut best as *mut Option<(u32, u32)> as isize),
        );
        if previous != 0 {
            SetThreadDpiAwarenessContext(previous);
        }
    }
    match best {
        Some((w, h)) => (Some(w), Some(h)),
        None => (None, None),
    }
}

#[cfg(not(target_os = "windows"))]
pub(crate) fn detect_monitor_max_resolution() -> (Option<u32>, Option<u32>) {
    (None, None)
}

#[cfg(windows)]
pub fn detect() -> Hardware {
    use windows::{
        Wdk::System::SystemServices::RtlGetVersion,
        Win32::System::SystemInformation::OSVERSIONINFOW,
    };

    let gpu_info = detect_gpu_driver();
    let mut version = OSVERSIONINFOW {
        dwOSVersionInfoSize: std::mem::size_of::<OSVERSIONINFOW>() as u32,
        ..Default::default()
    };
    let os = if unsafe { RtlGetVersion(&mut version) }.is_ok() {
        let name = if version.dwBuildNumber >= 22000 {
            "Windows 11"
        } else if version.dwBuildNumber >= 10240 {
            "Windows 10"
        } else {
            "Windows"
        };
        format!(
            "{name} · {}.{}.{}",
            version.dwMajorVersion, version.dwMinorVersion, version.dwBuildNumber
        )
    } else {
        "Windows".into()
    };
    let gpu = (!gpu_info.gpu.is_empty()).then_some(gpu_info.gpu);
    let arch = architecture(gpu.as_deref());
    let (monitor_max_width, monitor_max_height) = detect_monitor_max_resolution();
    let display = primary_display();
    let cpu_info = cpu_profile::detect();
    let cpu = cpu_info.name.clone().or_else(detect_cpu_brand);
    let ram = crate::config::host_ram();
    Hardware {
        arch,
        gpu,
        vendor_id: (gpu_info.vendor != 0).then_some(gpu_info.vendor),
        vram_bytes: (gpu_info.vram_bytes > 0).then_some(gpu_info.vram_bytes as usize),
        vram_budget_bytes: gpu_info.vram_budget_bytes,
        ram_bytes: (ram > 0).then_some(ram),
        logical_cores: cpu_info.logical_cores,
        cpu,
        os,
        driver: (!gpu_info.driver_id.is_empty()).then_some(gpu_info.driver_id),
        monitor_max_width,
        monitor_max_height,
        display_width: display.map(|d| d.0),
        display_height: display.map(|d| d.1),
        estimated_vram_mib: None,
        cpu_auto: cpu_profile::auto_choice(&cpu_info),
        cpu_profiles: cpu_profile::profiles(&cpu_info),
        cpu_info,
    }
}

#[cfg(not(windows))]
pub fn detect() -> Hardware {
    let gpu_info = detect_gpu_driver();
    let gpu = (!gpu_info.gpu.is_empty()).then_some(gpu_info.gpu);
    let arch = architecture(gpu.as_deref());
    let cpu_info = cpu_profile::detect();
    let cpu = cpu_info.name.clone().or_else(detect_cpu_brand);
    let ram = crate::config::host_ram();
    Hardware {
        arch,
        gpu,
        vendor_id: (gpu_info.vendor != 0).then_some(gpu_info.vendor),
        vram_bytes: (gpu_info.vram_bytes > 0).then_some(gpu_info.vram_bytes as usize),
        vram_budget_bytes: gpu_info.vram_budget_bytes,
        ram_bytes: (ram > 0).then_some(ram),
        logical_cores: cpu_info.logical_cores,
        cpu,
        os: std::env::consts::OS.to_owned(),
        driver: (!gpu_info.driver_id.is_empty()).then_some(gpu_info.driver_id),
        monitor_max_width: None,
        monitor_max_height: None,
        display_width: None,
        display_height: None,
        estimated_vram_mib: None,
        cpu_auto: cpu_profile::auto_choice(&cpu_info),
        cpu_profiles: cpu_profile::profiles(&cpu_info),
        cpu_info,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_hw() -> Hardware {
        let cpu_info = CpuInfo {
            name: Some("AMD Ryzen 7 7800X3D".to_owned()),
            hybrid: Some(false),
            x3d: true,
            logical_cores: 16,
        };
        Hardware {
            arch: "ada".to_owned(),
            gpu: Some("NVIDIA GeForce RTX 4070".to_owned()),
            vendor_id: Some(0x10de),
            vram_bytes: Some(12 * 1024 * 1024 * 1024),
            vram_budget_bytes: None,
            ram_bytes: Some(32 * 1024 * 1024 * 1024),
            logical_cores: 16,
            cpu: Some("AMD Ryzen 7 7800X3D".to_owned()),
            os: "Windows 11".to_owned(),
            driver: Some("572.16".to_owned()),
            monitor_max_width: Some(2560),
            monitor_max_height: Some(1440),
            display_width: Some(2560),
            display_height: Some(1440),
            estimated_vram_mib: None,
            cpu_auto: cpu_profile::auto_choice(&cpu_info),
            cpu_profiles: cpu_profile::profiles(&cpu_info),
            cpu_info,
        }
    }

    #[test]
    fn adapter_names_identify_only_known_families() {
        for (name, arch) in [
            ("GeForce RTX 2080 Ti", "turing"),
            ("card0 NVIDIA GeForce RTX 3070 Laptop GPU", "ampere"),
            ("rtx4060ti", "ada"),
            ("NVIDIA GeForce RTX 5090 D", "blackwell"),
            ("AMD Radeon RX 6700 XT", "rdna2"),
            ("Radeon RX 7900XTX", "rdna3"),
            ("RX 9070 XT", "rdna4"),
            ("Intel(R) Arc(TM) A770 Graphics", "arc"),
            ("Intel Arc B580", "arc"),
            ("Intel UHD Graphics", "unknown"),
            ("GeForce GTX 1660 SUPER", "turing"),
            ("NVIDIA TITAN RTX", "turing"),
            ("Quadro RTX 5000", "turing"),
            ("RTX 2050", "ampere"),
            ("RTX A4000", "ampere"),
            ("RTX A5000", "ampere"),
            ("RTX A6000", "ampere"),
            ("RTX 2000 Ada", "ada"),
            ("NVIDIA RTX 5000 Ada Generation", "ada"),
            (
                "NVIDIA RTX PRO 6000 Blackwell Workstation Edition",
                "blackwell",
            ),
            ("AMD Radeon RX 640", "unknown"),
            ("Radeon RX 640 4GB", "unknown"),
            ("Radeon RX 790", "unknown"),
            ("Radeon RX7900XTX", "rdna3"),
            ("AMD Radeon RX 67000", "unknown"),
            ("AMD Radeon RX 580", "unknown"),
            ("Microsoft Basic Display Adapter", "unknown"),
        ] {
            assert_eq!(architecture(Some(name)), arch, "{name}");
        }
        assert_eq!(architecture(None), "unknown");
    }

    #[test]
    fn neural_rendering_receives_the_adapter_name_and_pci_vendor_even_without_a_driver_version() {
        for (name, vendor) in [
            (Some("NVIDIA GeForce RTX 5080"), Some(0x10de)),
            (Some("AMD Radeon RX 7900 XTX"), Some(0x1002)),
            (None, None),
        ] {
            let mut hardware = test_hw();
            hardware.arch = architecture(name);
            hardware.gpu = name.map(str::to_owned);
            hardware.vendor_id = vendor;
            hardware.vram_bytes = None;
            hardware.driver = None;
            let json = serde_json::to_value(hardware).unwrap();
            assert_eq!(json["gpu"].as_str(), name);
            assert_eq!(json["arch"], architecture(name));
            assert_eq!(json["vendorId"].as_u64(), vendor.map(u64::from));
        }
    }

    #[test]
    fn hardware_serializes_monitor_max_resolution_camel_case() {
        let hardware = test_hw();
        let json = serde_json::to_value(hardware).unwrap();
        assert_eq!(json["monitorMaxWidth"], 2560);
        assert_eq!(json["monitorMaxHeight"], 1440);
    }

    #[test]
    fn native_rebar_classification_is_strict_fail_closed() {
        let s = |gpu, vendor, build, dev, probe| {
            classify_native_rebar_status(gpu, vendor, build, dev, probe)
        };
        let r = s("NVIDIA GeForce RTX 3070", 0x10de, 26100, false, RebarProbe::WindowsGpuUpload);
        assert_eq!(r.status, "ready");
        assert!(r.is_eligible());
        assert!(!r.needs_dev_mode);

        let r = s("NVIDIA GeForce RTX 4070", 0x10de, 22631, false, RebarProbe::NvapiCvv(12 << 30));
        assert_eq!(r.status, "ready");
        assert!(r.is_eligible());
        assert!(!r.needs_dev_mode);

        let r = s("NVIDIA GeForce RTX 3070", 0x10de, 26100, false, RebarProbe::NvapiSmallAperture(256 << 20));
        assert_eq!(r.status, "compat_only");
        assert!(!r.is_eligible());

        let r = s("NVIDIA GeForce RTX 3070", 0x10de, 26100, false, RebarProbe::Unsupported { nvapi_status: None });
        assert_eq!(r.status, "compat_only");
        assert!(!r.is_eligible());

        let r = s("NVIDIA GeForce RTX 3070", 0x10de, 19045, false, RebarProbe::NvapiNotSupported);
        assert_eq!(r.status, "dev_mode_needed");
        assert!(r.needs_dev_mode);
        assert!(!r.is_eligible());

        let r = s("NVIDIA GeForce RTX 3070", 0x10de, 19045, true, RebarProbe::NvapiNotSupported);
        assert_eq!(r.status, "compat_only");
        assert!(!r.is_eligible());

        // Unavailable must fail closed to compat_only.
        let r = s("NVIDIA GeForce RTX 3070", 0x10de, 26100, false, RebarProbe::Unavailable);
        assert_eq!(r.status, "compat_only");
        assert!(!r.is_eligible());

        // PciLargeBar alone must NEVER be promoted to ready.
        let r = s("NVIDIA GeForce RTX 3070", 0x10de, 19045, false, RebarProbe::PciLargeBar(8 << 30));
        assert_eq!(r.status, "dev_mode_needed");
        assert!(r.needs_dev_mode);
        assert!(!r.is_eligible());

        let r = s("NVIDIA GeForce RTX 3070", 0x10de, 19045, true, RebarProbe::PciLargeBar(8 << 30));
        assert_eq!(r.status, "compat_only");
        assert!(!r.is_eligible());

        let r = s("AMD Radeon RX 7900 XTX", 0x1002, 22631, true, RebarProbe::PciLargeBar(24 << 30));
        assert_eq!(r.status, "compat_only");
        assert!(!r.is_eligible());

        let r = s("NVIDIA GeForce RTX 3070", 0x10de, 19045, true, RebarProbe::PciSmallBar(256 << 20));
        assert_eq!(r.status, "compat_only");
        assert!(!r.is_eligible());
    }

    #[test]
    fn parse_native_card_json_handles_schema1_and_fails_closed() {
        let ready = parse_native_card_json(
            r#"{"status":"ready","gpu":"NVIDIA GeForce RTX 4070","windowsBuild":26100,"devModeEnabled":false,"gpuUploadSupported":true,"nvapiCvvBytes":12884901888,"pciBarBytes":17179869184,"canLacks":false,"reason":"OK"}"#,
        );
        assert_eq!(ready.status, "ready");
        assert!(ready.is_eligible());
        assert!(ready.gpu_upload_supported);
        assert_eq!(ready.nvapi_cvv_bytes, Some(12884901888));
        assert_eq!(ready.pci_bar_bytes, Some(17179869184));
        assert_eq!(ready.gpu_name.as_deref(), Some("NVIDIA GeForce RTX 4070"));

        let dev = parse_native_card_json(
            r#"{"status":"dev_mode_needed","gpu":"NVIDIA GeForce RTX 3070","windowsBuild":19045,"devModeEnabled":false}"#,
        );
        assert_eq!(dev.status, "dev_mode_needed");
        assert!(dev.needs_dev_mode);
        assert!(!dev.is_eligible());

        let invalid = parse_native_card_json("not json");
        assert_eq!(invalid.status, "compat_only");
        assert!(!invalid.is_eligible());

        let unknown = parse_native_card_json(r#"{"status":"pci_bar_only"}"#);
        assert_eq!(unknown.status, "compat_only");
        assert!(!unknown.is_eligible());

        let missing = native_rebar_status_with_exe(None);
        assert_eq!(missing.status, "compat_only");
        assert!(!missing.is_eligible());
        assert!(missing.transient_failure);
    }

    #[test]
    fn parse_native_card_json_extracts_adapter_luid_and_driver_version() {
        let valid = parse_native_card_json(
            r#"{"status":"ready","adapterLuid":"000000000001ABCD","driverVersion":" 621.47 "}"#,
        );
        assert_eq!(valid.adapter_luid.as_deref(), Some("000000000001abcd"));
        assert_eq!(valid.driver_version.as_deref(), Some("621.47"));
        assert!(!valid.transient_failure);

        let zero = parse_native_card_json(
            r#"{"status":"ready","adapterLuid":"0000000000000000","driverVersion":"   "}"#,
        );
        assert_eq!(zero.adapter_luid, None);
        assert_eq!(zero.driver_version, None);

        let short = parse_native_card_json(r#"{"status":"ready","adapterLuid":"abcd"}"#);
        assert_eq!(short.adapter_luid, None);

        let invalid = parse_native_card_json("{bad json");
        assert!(invalid.transient_failure);
    }

    #[test]
    fn detects_nvidia_driver_621() {
        assert!(is_nvidia_driver_621(Some("621")));
        assert!(is_nvidia_driver_621(Some("621.47")));
        assert!(is_nvidia_driver_621(Some(" 621.00 ")));
        assert!(!is_nvidia_driver_621(Some("6210.1")));
        assert!(!is_nvidia_driver_621(Some("572.16")));
        assert!(!is_nvidia_driver_621(Some("")));
        assert!(!is_nvidia_driver_621(None));
    }

    #[test]
    fn parse_native_card_json_routes_all_7_cases_and_laptop_suppression() {
        // Case 1: non-ReBAR GPU
        let c1 = parse_native_card_json(
            r#"{"schema":1,"status":"compat_only","uefiBoot":true,"firmwareYear":2024,"isLaptop":false,"rebarCapableGpu":false,"rebarPlatformModern":true,"routingCase":1}"#,
        );
        assert_eq!(c1.routing_case, 1);
        assert!(!c1.show_optional_rebar_tip);
        assert!(!c1.show_win11_note);
        assert!(!c1.needs_auto_drs_setup);

        // Case 2: ReBAR GPU + pre-ReBAR platform
        let c2 = parse_native_card_json(
            r#"{"schema":1,"status":"compat_only","uefiBoot":false,"firmwareYear":2019,"isLaptop":false,"rebarCapableGpu":true,"rebarPlatformModern":false,"routingCase":2}"#,
        );
        assert_eq!(c2.routing_case, 2);
        assert!(!c2.show_optional_rebar_tip);
        assert!(!c2.show_win11_note);
        assert!(!c2.needs_auto_drs_setup);

        // Case 3 desktop: optional tip enabled
        let c3_desktop = parse_native_card_json(
            r#"{"schema":1,"status":"compat_only","uefiBoot":true,"firmwareYear":2024,"isLaptop":false,"rebarCapableGpu":true,"rebarPlatformModern":true,"routingCase":3}"#,
        );
        assert_eq!(c3_desktop.routing_case, 3);
        assert!(c3_desktop.uefi_boot);
        assert_eq!(c3_desktop.firmware_year, Some(2024));
        assert!(c3_desktop.rebar_capable_gpu);
        assert!(c3_desktop.rebar_platform_modern);
        assert!(c3_desktop.show_optional_rebar_tip);
        assert!(!c3_desktop.show_win11_note);
        assert!(!c3_desktop.needs_auto_drs_setup);

        // Case 3 laptop: optional tip suppressed
        let c3_laptop = parse_native_card_json(
            r#"{"schema":1,"status":"compat_only","uefiBoot":true,"firmwareYear":2024,"isLaptop":true,"rebarCapableGpu":true,"rebarPlatformModern":true,"routingCase":3}"#,
        );
        assert_eq!(c3_laptop.routing_case, 3);
        assert!(c3_laptop.is_laptop);
        assert!(!c3_laptop.show_optional_rebar_tip);

        // Case 4: Windows 10 < 19041
        let c4 = parse_native_card_json(
            r#"{"schema":1,"status":"compat_only","windowsBuild":18363,"uefiBoot":true,"firmwareYear":2024,"isLaptop":false,"rebarCapableGpu":true,"rebarPlatformModern":true,"routingCase":4}"#,
        );
        assert_eq!(c4.routing_case, 4);
        assert!(!c4.show_optional_rebar_tip);
        assert!(c4.show_win11_note);
        assert!(!c4.needs_auto_drs_setup);

        // Case 5: Windows 19041..=26079 needing Developer Mode + DRS
        let c5 = parse_native_card_json(
            r#"{"schema":1,"status":"dev_mode_needed","windowsBuild":22631,"devModeEnabled":false,"uefiBoot":true,"firmwareYear":2024,"isLaptop":false,"rebarCapableGpu":true,"rebarPlatformModern":true,"routingCase":5}"#,
        );
        assert_eq!(c5.routing_case, 5);
        assert!(c5.needs_dev_mode);
        assert!(c5.needs_auto_drs_setup);
        assert!(!c5.show_optional_rebar_tip);
        assert!(!c5.show_win11_note);

        // Case 6: Windows 11 24H2+ needing DRS
        let c6 = parse_native_card_json(
            r#"{"schema":1,"status":"compat_only","windowsBuild":26300,"uefiBoot":true,"firmwareYear":2024,"isLaptop":false,"rebarCapableGpu":true,"rebarPlatformModern":true,"routingCase":6}"#,
        );
        assert_eq!(c6.routing_case, 6);
        assert!(c6.needs_auto_drs_setup);
        assert!(!c6.show_optional_rebar_tip);
        assert!(!c6.show_win11_note);

        // Case 7: Ready Direct Native
        let c7 = parse_native_card_json(
            r#"{"schema":1,"status":"ready","windowsBuild":26300,"gpuUploadSupported":true,"uefiBoot":true,"firmwareYear":2025,"isLaptop":false,"rebarCapableGpu":true,"rebarPlatformModern":true,"routingCase":7}"#,
        );
        assert_eq!(c7.routing_case, 7);
        assert!(c7.is_eligible());
        assert!(!c7.show_optional_rebar_tip);
        assert!(!c7.show_win11_note);
        assert!(!c7.needs_auto_drs_setup);

        // Legacy probe JSON without new fields stays backward compatible
        let legacy = parse_native_card_json(r#"{"schema":1,"status":"compat_only"}"#);
        assert_eq!(legacy.routing_case, 0);
        assert!(!legacy.uefi_boot);
        assert_eq!(legacy.firmware_year, None);
        assert!(!legacy.is_laptop);
        assert!(!legacy.rebar_capable_gpu);
        assert!(!legacy.rebar_platform_modern);
        assert!(!legacy.show_optional_rebar_tip);
        assert!(!legacy.show_win11_note);
        assert!(!legacy.needs_auto_drs_setup);
    }
    #[test]
    fn resolve_active_engine_handles_all_modes_and_probe_states() {
        let ready = parse_native_card_json(r#"{"status":"ready","reason":"OK"}"#);
        let compat = parse_native_card_json(r#"{"status":"compat_only","reason":"no rebar"}"#);
        let dev = parse_native_card_json(r#"{"status":"dev_mode_needed","reason":"dev mode"}"#);
        let transient = compat_only_status("probe timeout", 0, false, true);

        for probe in [&ready, &compat, &dev, &transient] {
            let res = resolve_active_engine("classic", probe);
            assert_eq!(res.requested, "classic");
            assert_eq!(res.active, "classic");
            assert_eq!(res.fallback_reason, None);
            assert!(!res.transient_fallback);
        }

        let r = resolve_active_engine("native", &ready);
        assert_eq!(r.active, "native");
        assert_eq!(r.fallback_reason, None);
        assert!(!r.transient_fallback);

        let r = resolve_active_engine("native", &compat);
        assert_eq!(r.active, "classic");
        assert_eq!(r.fallback_reason.as_deref(), Some("no rebar"));
        assert!(!r.transient_fallback);

        let r = resolve_active_engine("native", &dev);
        assert_eq!(r.active, "classic");
        assert_eq!(r.fallback_reason.as_deref(), Some("dev mode"));
        assert!(!r.transient_fallback);

        let r = resolve_active_engine("native", &transient);
        assert_eq!(r.active, "classic");
        assert_eq!(r.fallback_reason.as_deref(), Some("probe timeout"));
        assert!(r.transient_fallback);

        let r = resolve_active_engine("auto", &ready);
        assert_eq!(r.active, "native");
        assert_eq!(r.fallback_reason, None);
        assert!(!r.transient_fallback);

        let r = resolve_active_engine("auto", &compat);
        assert_eq!(r.active, "classic");
        assert_eq!(r.fallback_reason, None);
        assert!(!r.transient_fallback);

        let r = resolve_active_engine("auto", &dev);
        assert_eq!(r.active, "classic");
        assert_eq!(r.fallback_reason, None);
        assert!(!r.transient_fallback);

        let r = resolve_active_engine("auto", &transient);
        assert_eq!(r.active, "classic");
        assert_eq!(r.fallback_reason.as_deref(), Some("probe timeout"));
        assert!(r.transient_fallback);
    }
}

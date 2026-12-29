use anyhow::{Context, Result, bail};
use flate2::read::ZlibDecoder;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Hardware {
    pub gpu: Option<String>,
    pub arch: String,
    pub vendor_id: Option<u32>,
    pub vram_bytes: Option<usize>,
    pub logical_cores: usize,
    pub cpu: Option<String>,
    pub os: String,
    pub driver: Option<String>,
    pub monitor_max_width: Option<u32>,
    pub monitor_max_height: Option<u32>,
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
    // Workstation model numbers overlap multiple GeForce generations.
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
    pub reason: String,
    #[serde(default)]
    pub adapter_luid: Option<String>,
    #[serde(default)]
    pub driver_version: Option<String>,
    #[serde(default)]
    pub uefi_boot: Option<bool>,
    #[serde(default)]
    pub firmware_year: Option<u32>,
    #[serde(default)]
    pub rebar_capable_gpu: bool,
    #[serde(default)]
    pub rebar_platform_modern: bool,
    pub routing_case: u8,
    pub is_laptop: bool,
    #[serde(default)]
    pub show_optional_rebar_tip: bool,
    #[serde(default)]
    pub show_win11_note: bool,
}

pub type NativeRebarEligibility = NativeRebarStatus;

impl NativeRebarStatus {
    /// Returns `true` when the GPU/OS can run Engine v1.0 Native mode without falling back.
    pub fn is_eligible(&self) -> bool {
        self.status == "ready"
    }

    /// Resolves the target engine (`"native"` for Cases 5/6/7, `"classic"` for Cases 1/2/3/4).
    pub fn resolved_target_engine(&self) -> &'static str {
        if matches!(self.routing_case, 5..=7) {
            "native"
        } else {
            "classic"
        }
    }

    /// Resolves the target v1.0 engine (`"native"` for Cases 5/6/7, `"classic"` for Cases 1/2/3/4).
    pub fn resolved_v1_engine(&self) -> &'static str {
        self.resolved_target_engine()
    }
}

const EMBEDDED_PROBE_EXE_ZLIB: &[u8] = include_bytes!("../assets/dukkan-gpu-probe.exe.zlib");
const EMBEDDED_D3D12CORE_DLL_ZLIB: &[u8] = include_bytes!("../assets/d3d12core.dll.zlib");
const PROBE_TIMEOUT: Duration = Duration::from_secs(15);

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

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
    let dll_bytes = decompress_zlib(EMBEDDED_D3D12CORE_DLL_ZLIB, "d3d12core.dll.zlib")?;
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

#[cfg(windows)]
fn detect_windows_rebar_env() -> (u32, bool) {
    use windows::{
        Wdk::System::SystemServices::RtlGetVersion,
        Win32::Foundation::ERROR_SUCCESS,
        Win32::System::Registry::{
            HKEY, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_64KEY, REG_DWORD, REG_VALUE_TYPE,
            RegCloseKey, RegOpenKeyExW, RegQueryValueExW,
        },
        Win32::System::SystemInformation::OSVERSIONINFOW,
        core::w,
    };

    let mut version = OSVERSIONINFOW {
        dwOSVersionInfoSize: std::mem::size_of::<OSVERSIONINFOW>() as u32,
        ..Default::default()
    };
    let build = if unsafe { RtlGetVersion(&mut version) }.is_ok() {
        version.dwBuildNumber
    } else {
        0
    };

    let mut dev_mode = false;
    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(
            HKEY_LOCAL_MACHINE,
            w!("SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\AppModelUnlock"),
            Some(0),
            KEY_READ | KEY_WOW64_64KEY,
            &mut hkey,
        ) == ERROR_SUCCESS
        {
            let mut val: u32 = 0;
            let mut size = std::mem::size_of::<u32>() as u32;
            let mut val_type = REG_VALUE_TYPE::default();
            if RegQueryValueExW(
                hkey,
                w!("AllowDevelopmentWithoutDevLicense"),
                None,
                Some(&mut val_type),
                Some((&mut val as *mut u32).cast::<u8>()),
                Some(&mut size),
            ) == ERROR_SUCCESS
                && val_type == REG_DWORD
                && size == std::mem::size_of::<u32>() as u32
                && val == 1
            {
                dev_mode = true;
            }
            let _ = RegCloseKey(hkey);
        }
    }

    (build, dev_mode)
}

#[cfg(not(windows))]
fn detect_windows_rebar_env() -> (u32, bool) {
    (0, false)
}

#[derive(Debug, Deserialize)]
struct GpuProbeOutput {
    #[serde(default, alias = "schemaVersion")]
    schema_version: Option<u32>,
    #[serde(default)]
    schema: Option<u32>,
    status: String,
    #[serde(default)]
    reason: Option<String>,
    #[serde(default)]
    windows_build: Option<u32>,
    #[serde(default)]
    needs_dev_mode: Option<bool>,
    #[serde(default)]
    dev_mode_enabled: Option<bool>,
    #[serde(default)]
    gpu_name: Option<String>,
    #[serde(default)]
    gpu_tier: Option<String>,
    #[serde(default, alias = "adapterLuid")]
    adapter_luid: Option<String>,
    #[serde(default, alias = "driverVersion")]
    driver_version: Option<String>,
    #[serde(default, alias = "uefiBoot")]
    uefi_boot: Option<bool>,
    #[serde(default, alias = "firmwareYear")]
    firmware_year: Option<u32>,
    #[serde(default, alias = "rebarCapableGpu")]
    rebar_capable_gpu: Option<bool>,
    #[serde(default, alias = "rebarPlatformModern")]
    rebar_platform_modern: Option<bool>,
    #[serde(default, alias = "routingCase")]
    routing_case: Option<u8>,
    #[serde(default, alias = "isLaptop")]
    is_laptop: Option<bool>,
    #[serde(default, alias = "showOptionalRebarTip")]
    show_optional_rebar_tip: Option<bool>,
    #[serde(default, alias = "showWin11Note")]
    show_win11_note: Option<bool>,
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

fn is_laptop_gpu_name(gpu: &str) -> bool {
    let lower = gpu.to_ascii_lowercase();
    lower.contains("laptop") || lower.contains("mobile") || lower.contains("max-q")
}

fn compat_only_status(
    gpu: &str,
    windows_build: u32,
    dev_mode_enabled: bool,
    reason: impl Into<String>,
) -> NativeRebarStatus {
    NativeRebarStatus {
        status: "compat_only".to_owned(),
        windows_build,
        needs_dev_mode: false,
        dev_mode_enabled,
        gpu_name: (!gpu.is_empty()).then_some(gpu.to_owned()),
        gpu_tier: gpu_tier_label(gpu),
        reason: reason.into(),
        adapter_luid: None,
        driver_version: None,
        uefi_boot: None,
        firmware_year: None,
        rebar_capable_gpu: false,
        rebar_platform_modern: false,
        routing_case: 1,
        is_laptop: is_laptop_gpu_name(gpu),
        show_optional_rebar_tip: false,
        show_win11_note: false,
    }
}

fn parse_probe_output(
    raw: &str,
    gpu: &str,
    windows_build: u32,
    dev_mode_enabled: bool,
) -> NativeRebarStatus {
    let parsed: GpuProbeOutput = match serde_json::from_str(raw.trim()) {
        Ok(val) => val,
        Err(err) => {
            return compat_only_status(
                gpu,
                windows_build,
                dev_mode_enabled,
                format!("GPU probe returned invalid JSON: {err}"),
            );
        }
    };

    if let Some(version) = parsed.schema_version.or(parsed.schema)
        && version != 1
    {
        return compat_only_status(
            gpu,
            windows_build,
            dev_mode_enabled,
            format!("Unsupported GPU probe schema version: {version}"),
        );
    }

    let status = match parsed.status.as_str() {
        "ready" => "ready",
        "dev_mode_needed" => "dev_mode_needed",
        "compat_only" => "compat_only",
        other => {
            return compat_only_status(
                gpu,
                windows_build,
                dev_mode_enabled,
                format!("Unsupported GPU probe status: {other}"),
            );
        }
    };

    let needs_dev_mode = parsed
        .needs_dev_mode
        .unwrap_or(status == "dev_mode_needed");
    let reason = parsed
        .reason
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| match status {
            "ready" => "GPU probe confirmed native support.".to_owned(),
            "dev_mode_needed" => "Windows Developer Mode is required for native mode.".to_owned(),
            _ => "This system is limited to compatibility mode.".to_owned(),
        });

    let resolved_gpu = parsed
        .gpu_name
        .filter(|s| !s.trim().is_empty())
        .or_else(|| (!gpu.is_empty()).then_some(gpu.to_owned()));
    let resolved_windows_build = parsed.windows_build.unwrap_or(windows_build);
    let routing_case = parsed
        .routing_case
        .filter(|&c| (1..=7).contains(&c))
        .unwrap_or(match status {
            "ready" => 7,
            "dev_mode_needed" => {
                if resolved_windows_build >= 26080 {
                    6
                } else if (19041..=19045).contains(&resolved_windows_build)
                    || (22000..=26079).contains(&resolved_windows_build)
                {
                    5
                } else {
                    4
                }
            }
            _ => 1,
        });
    let is_laptop = parsed
        .is_laptop
        .unwrap_or_else(|| resolved_gpu.as_deref().is_some_and(is_laptop_gpu_name));
    let show_optional_rebar_tip = if routing_case == 3 {
        parsed.show_optional_rebar_tip.unwrap_or(true) && !is_laptop
    } else {
        false
    };
    let show_win11_note = if routing_case == 4 {
        parsed.show_win11_note.unwrap_or(true)
    } else {
        false
    };
    let rebar_capable_gpu = parsed
        .rebar_capable_gpu
        .unwrap_or(matches!(routing_case, 2..=7));
    let rebar_platform_modern = parsed
        .rebar_platform_modern
        .unwrap_or(matches!(routing_case, 3..=7));

    NativeRebarStatus {
        status: status.to_owned(),
        windows_build: resolved_windows_build,
        needs_dev_mode,
        dev_mode_enabled: parsed.dev_mode_enabled.unwrap_or(dev_mode_enabled),
        gpu_name: resolved_gpu,
        gpu_tier: parsed
            .gpu_tier
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| gpu_tier_label(gpu)),
        reason,
        adapter_luid: parsed.adapter_luid.filter(|s| !s.trim().is_empty()),
        driver_version: parsed.driver_version.filter(|s| !s.trim().is_empty()),
        uefi_boot: parsed.uefi_boot,
        firmware_year: parsed.firmware_year,
        rebar_capable_gpu,
        rebar_platform_modern,
        routing_case,
        is_laptop,
        show_optional_rebar_tip,
        show_win11_note,
    }
}

fn run_gpu_probe(exe_path: &Path, timeout: Duration) -> Result<String> {
    let mut cmd = Command::new(exe_path);
    cmd.arg("--json")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let mut child = cmd
        .spawn()
        .with_context(|| format!("failed to spawn {}", exe_path.display()))?;
    let mut stdout = child
        .stdout
        .take()
        .context("GPU probe stdout pipe unavailable")?;
    let reader = std::thread::spawn(move || {
        let mut buf = String::new();
        let _ = stdout.read_to_string(&mut buf);
        buf
    });

    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = reader.join();
                    bail!("GPU probe timed out after {}s", timeout.as_secs());
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(err) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = reader.join();
                return Err(err).context("failed waiting for GPU probe");
            }
        }
    };

    let output = reader
        .join()
        .map_err(|_| anyhow::anyhow!("GPU probe stdout reader panicked"))?;
    if !status.success() {
        bail!("GPU probe exited with status {status}");
    }
    Ok(output)
}

pub fn native_rebar_status() -> NativeRebarStatus {
    let gpu_info = detect_gpu_driver();
    let (windows_build, dev_mode_enabled) = detect_windows_rebar_env();
    let exe_path = match extract_embedded_gpu_probe() {
        Ok(path) => path,
        Err(err) => {
            return compat_only_status(
                &gpu_info.gpu,
                windows_build,
                dev_mode_enabled,
                format!("Failed to extract embedded GPU probe: {err}"),
            );
        }
    };
    let output = match run_gpu_probe(&exe_path, PROBE_TIMEOUT) {
        Ok(text) => text,
        Err(err) => {
            return compat_only_status(
                &gpu_info.gpu,
                windows_build,
                dev_mode_enabled,
                format!("GPU probe failed: {err}"),
            );
        }
    };
    parse_probe_output(&output, &gpu_info.gpu, windows_build, dev_mode_enabled)
}

#[derive(Clone, Debug, Default)]
pub struct GpuDriverInfo {
    pub gpu: String,
    pub vendor: u32,
    pub vram_bytes: u64,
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
            IDXGIAdapter1, IDXGIDevice, IDXGIFactory1, IDXGIFactory6,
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

#[cfg(target_os = "windows")]
fn detect_monitor_max_resolution() -> (Option<u32>, Option<u32>) {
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
        let _ = EnumDisplayMonitors(
            None,
            None,
            Some(callback),
            LPARAM(&mut best as *mut Option<(u32, u32)> as isize),
        );
    }
    match best {
        Some((w, h)) => (Some(w), Some(h)),
        None => (None, None),
    }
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
    Hardware {
        arch,
        gpu,
        vendor_id: (gpu_info.vendor != 0).then_some(gpu_info.vendor),
        vram_bytes: (gpu_info.vram_bytes > 0).then_some(gpu_info.vram_bytes as usize),
        logical_cores: std::thread::available_parallelism().map_or(1, usize::from),
        cpu: detect_cpu_brand(),
        os,
        driver: (!gpu_info.driver_id.is_empty()).then_some(gpu_info.driver_id),
        monitor_max_width,
        monitor_max_height,
    }
}

#[cfg(not(windows))]
pub fn detect() -> Hardware {
    let gpu_info = detect_gpu_driver();
    let gpu = (!gpu_info.gpu.is_empty()).then_some(gpu_info.gpu);
    let arch = architecture(gpu.as_deref());
    Hardware {
        arch,
        gpu,
        vendor_id: (gpu_info.vendor != 0).then_some(gpu_info.vendor),
        vram_bytes: (gpu_info.vram_bytes > 0).then_some(gpu_info.vram_bytes as usize),
        logical_cores: std::thread::available_parallelism().map_or(1, usize::from),
        cpu: detect_cpu_brand(),
        os: std::env::consts::OS.to_owned(),
        driver: (!gpu_info.driver_id.is_empty()).then_some(gpu_info.driver_id),
        monitor_max_width: None,
        monitor_max_height: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
            let hardware = Hardware {
                arch: architecture(name),
                gpu: name.map(str::to_owned),
                vendor_id: vendor,
                vram_bytes: None,
                logical_cores: 8,
                cpu: Some("AMD Ryzen 7 7800X3D".to_owned()),
                os: "Windows".to_owned(),
                driver: None,
                monitor_max_width: None,
                monitor_max_height: None,
            };
            let json = serde_json::to_value(hardware).unwrap();
            assert_eq!(json["gpu"].as_str(), name);
            assert_eq!(json["arch"], architecture(name));
            assert_eq!(json["vendorId"].as_u64(), vendor.map(u64::from));
        }
    }

    #[test]
    fn hardware_serializes_monitor_max_resolution_camel_case() {
        let hardware = Hardware {
            arch: "ada".to_owned(),
            gpu: Some("NVIDIA GeForce RTX 4070".to_owned()),
            vendor_id: Some(0x10de),
            vram_bytes: Some(12 * 1024 * 1024 * 1024),
            logical_cores: 16,
            cpu: Some("AMD Ryzen 7 7800X3D".to_owned()),
            os: "Windows 11".to_owned(),
            driver: Some("572.16".to_owned()),
            monitor_max_width: Some(2560),
            monitor_max_height: Some(1440),
        };
        let json = serde_json::to_value(hardware).unwrap();
        assert_eq!(json["monitorMaxWidth"], 2560);
        assert_eq!(json["monitorMaxHeight"], 1440);
    }

    #[test]
    fn parse_probe_output_handles_schema_1_and_fails_closed() {
        let ready = parse_probe_output(
            r#"{"schema_version":1,"status":"ready","reason":"GPU_UPLOAD verified.","adapterLuid":"00000000:00012345","driverVersion":"32.0.15.7216"}"#,
            "NVIDIA GeForce RTX 4070",
            26100,
            false,
        );
        assert_eq!(ready.status, "ready");
        assert!(ready.is_eligible());
        assert!(!ready.needs_dev_mode);
        assert_eq!(ready.gpu_name.as_deref(), Some("NVIDIA GeForce RTX 4070"));
        assert_eq!(ready.adapter_luid.as_deref(), Some("00000000:00012345"));
        assert_eq!(ready.driver_version.as_deref(), Some("32.0.15.7216"));
        assert_eq!(ready.routing_case, 7);
        assert!(!ready.is_laptop);
        assert_eq!(ready.resolved_v1_engine(), "native");

        let dev_needed = parse_probe_output(
            r#"{"schema_version":1,"status":"dev_mode_needed","reason":"Developer Mode required."}"#,
            "NVIDIA GeForce RTX 3070",
            19045,
            false,
        );
        assert_eq!(dev_needed.status, "dev_mode_needed");
        assert!(dev_needed.needs_dev_mode);
        assert!(!dev_needed.is_eligible());
        assert_eq!(dev_needed.routing_case, 5);
        assert_eq!(dev_needed.resolved_target_engine(), "native");
        assert_eq!(dev_needed.resolved_v1_engine(), "native");

        let compat = parse_probe_output(
            r#"{"schema_version":1,"status":"compat_only","reason":"Compatibility mode only."}"#,
            "NVIDIA GeForce RTX 2060 Laptop GPU",
            26100,
            false,
        );
        assert_eq!(compat.status, "compat_only");
        assert!(!compat.is_eligible());
        assert_eq!(compat.routing_case, 1);
        assert!(compat.is_laptop);
        assert_eq!(compat.resolved_v1_engine(), "classic");

        // Malformed JSON, unknown status, and wrong schema version must fail closed to compat_only.
        for bad in [
            "",
            "not json",
            r#"{"schema_version":2,"status":"ready"}"#,
            r#"{"schema_version":1,"status":"unknown"}"#,
            r#"{"schema":99,"status":"ready"}"#,
        ] {
            let res = parse_probe_output(bad, "NVIDIA GeForce RTX 4070", 26100, false);
            assert_eq!(res.status, "compat_only", "input: {bad}");
            assert!(!res.is_eligible(), "input: {bad}");
        }
    }

    #[test]
    fn routing_cases_1_through_7_match_table_and_suppress_laptop_tip() {
        // Case 1: Non-ReBAR GPU -> classic, no tips
        let c1 = parse_probe_output(
            r#"{"schemaVersion":1,"status":"compat_only","routingCase":1,"rebarCapableGpu":false,"rebarPlatformModern":false,"showOptionalRebarTip":true,"showWin11Note":true}"#,
            "NVIDIA GeForce RTX 2070",
            26100,
            false,
        );
        assert_eq!(c1.routing_case, 1);
        assert_eq!(c1.resolved_target_engine(), "classic");
        assert!(!c1.rebar_capable_gpu);
        assert!(!c1.show_optional_rebar_tip);
        assert!(!c1.show_win11_note);

        // Case 2: ReBAR GPU + pre-ReBAR platform (Legacy/CSM) -> classic, no notices
        let c2 = parse_probe_output(
            r#"{"schemaVersion":1,"status":"compat_only","routingCase":2,"uefiBoot":false,"firmwareYear":2019,"rebarCapableGpu":true,"rebarPlatformModern":false}"#,
            "NVIDIA GeForce RTX 3070",
            26100,
            false,
        );
        assert_eq!(c2.routing_case, 2);
        assert_eq!(c2.resolved_target_engine(), "classic");
        assert_eq!(c2.uefi_boot, Some(false));
        assert_eq!(c2.firmware_year, Some(2019));
        assert!(c2.rebar_capable_gpu);
        assert!(!c2.rebar_platform_modern);
        assert!(!c2.show_optional_rebar_tip);
        assert!(!c2.show_win11_note);

        // Case 3 desktop: Modern UEFI 2021+ + BAR1 <= 256 MiB -> classic + optional ReBAR tip
        let c3_desktop = parse_probe_output(
            r#"{"schemaVersion":1,"status":"compat_only","routingCase":3,"uefiBoot":true,"firmwareYear":2023,"isLaptop":false,"rebarCapableGpu":true,"rebarPlatformModern":true,"showOptionalRebarTip":true}"#,
            "NVIDIA GeForce RTX 4070",
            26100,
            false,
        );
        assert_eq!(c3_desktop.routing_case, 3);
        assert_eq!(c3_desktop.resolved_target_engine(), "classic");
        assert!(!c3_desktop.is_laptop);
        assert!(c3_desktop.show_optional_rebar_tip);
        assert!(!c3_desktop.show_win11_note);

        // Case 3 laptop: optional ReBAR tip MUST be suppressed even if probe says true
        let c3_laptop = parse_probe_output(
            r#"{"schemaVersion":1,"status":"compat_only","routingCase":3,"uefiBoot":true,"firmwareYear":2023,"isLaptop":true,"rebarCapableGpu":true,"rebarPlatformModern":true,"showOptionalRebarTip":true}"#,
            "NVIDIA GeForce RTX 4070 Laptop GPU",
            26100,
            false,
        );
        assert_eq!(c3_laptop.routing_case, 3);
        assert_eq!(c3_laptop.resolved_target_engine(), "classic");
        assert!(c3_laptop.is_laptop);
        assert!(!c3_laptop.show_optional_rebar_tip);
        assert!(!c3_laptop.show_win11_note);

        // Case 4: BAR1 > 256 MiB + Win10 < 19041 -> classic + Win11 note
        let c4 = parse_probe_output(
            r#"{"schemaVersion":1,"status":"compat_only","routingCase":4,"windows_build":18363,"rebarCapableGpu":true,"rebarPlatformModern":true}"#,
            "NVIDIA GeForce RTX 3080",
            18363,
            false,
        );
        assert_eq!(c4.routing_case, 4);
        assert_eq!(c4.resolved_target_engine(), "classic");
        assert!(!c4.show_optional_rebar_tip);
        assert!(c4.show_win11_note);

        // Case 5: BAR1 > 256 MiB + Win10 19045 / Win11 22000..26079 + Dev Mode OFF -> native
        let c5 = parse_probe_output(
            r#"{"schemaVersion":1,"status":"dev_mode_needed","routingCase":5,"windows_build":22631,"dev_mode_enabled":false,"rebarCapableGpu":true,"rebarPlatformModern":true}"#,
            "NVIDIA GeForce RTX 4080",
            22631,
            false,
        );
        assert_eq!(c5.routing_case, 5);
        assert_eq!(c5.resolved_target_engine(), "native");
        assert!(!c5.show_optional_rebar_tip);
        assert!(!c5.show_win11_note);

        // Case 6: BAR1 > 256 MiB + Win11 24H2+ >= 26080 + NVIDIA Profile ReBAR OFF -> native
        let c6 = parse_probe_output(
            r#"{"schemaVersion":1,"status":"dev_mode_needed","routingCase":6,"windows_build":26100,"rebarCapableGpu":true,"rebarPlatformModern":true}"#,
            "NVIDIA GeForce RTX 4090",
            26100,
            false,
        );
        assert_eq!(c6.routing_case, 6);
        assert_eq!(c6.resolved_target_engine(), "native");
        assert!(!c6.show_optional_rebar_tip);
        assert!(!c6.show_win11_note);

        // Case 7: BAR1 > 256 MiB + ready OS + NVIDIA Profile ON -> native
        let c7 = parse_probe_output(
            r#"{"schemaVersion":1,"status":"ready","routingCase":7,"windows_build":26100,"rebarCapableGpu":true,"rebarPlatformModern":true}"#,
            "NVIDIA GeForce RTX 5080",
            26100,
            true,
        );
        assert_eq!(c7.routing_case, 7);
        assert_eq!(c7.resolved_target_engine(), "native");
        assert!(!c7.show_optional_rebar_tip);
        assert!(!c7.show_win11_note);
    }
}

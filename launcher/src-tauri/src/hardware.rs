use serde::Serialize;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Hardware {
    pub gpu: Option<String>,
    vram_bytes: Option<usize>,
    logical_cores: usize,
    pub os: String,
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
            if let Some((adapter, desc)) = hardware.first() {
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
    Hardware {
        gpu: (!gpu_info.gpu.is_empty()).then_some(gpu_info.gpu),
        vram_bytes: (gpu_info.vram_bytes > 0).then_some(gpu_info.vram_bytes as usize),
        logical_cores: std::thread::available_parallelism().map_or(1, usize::from),
        os,
    }
}

#[cfg(not(windows))]
pub fn detect() -> Hardware {
    let gpu_info = detect_gpu_driver();
    Hardware {
        gpu: (!gpu_info.gpu.is_empty()).then_some(gpu_info.gpu),
        vram_bytes: (gpu_info.vram_bytes > 0).then_some(gpu_info.vram_bytes as usize),
        logical_cores: std::thread::available_parallelism().map_or(1, usize::from),
        os: std::env::consts::OS.to_owned(),
    }
}

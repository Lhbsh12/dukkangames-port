//! Adapter selection and CPU-visible VRAM checks shared by the isolated native-card
//! process and Native's render/cvv.rs. This module must have no launcher or game state.
//! From Darner's native/card.rs and nvapi.rs (GPL-3.0-or-later).

use std::ffi::c_void;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::core::{GUID, Interface};

pub(crate) const NVIDIA: u32 = 0x10de;

/// The two choices needed before a device exists. Match Native settings' last valid
/// value and environment precedence without initializing the game or writing a profile.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Options {
    pub(crate) cvv: bool,
    pub(crate) adapter: Option<usize>,
}

fn toggle(value: &str) -> Option<bool> {
    match value.trim().to_ascii_lowercase().as_str() {
        "on" => Some(true),
        "off" => Some(false),
        n => {
            let n = n.parse::<f64>().ok()?;
            [0.0, 1.0].into_iter().find(|v| (v - n).abs() < 1e-4).map(|v| v == 1.0)
        }
    }
}

fn number(value: &str, max: usize) -> Option<usize> {
    let n = value.trim().trim_start_matches('#').parse::<f64>().ok()?;
    (1..=max).find(|&i| (i as f64 - n).abs() < 1e-4)
}

pub(crate) fn options(text: &str, cvv: Option<&str>, adapter: Option<&str>) -> Options {
    let mut out = Options::default();
    let text = if text.contains('\0') { "" } else { text };
    for line in text.trim_start_matches('\u{feff}').lines() {
        let Some((key, value)) = line.split_once('=') else { continue };
        let key = key.trim();
        // In "adapter = #2" the first hash belongs to the choice.
        let value = value.trim_start();
        let value = if key == "adapter" { value.strip_prefix('#').unwrap_or(value) } else { value };
        let value = value.split([';', '#']).next().unwrap_or_default().trim();
        let reset = value.eq_ignore_ascii_case("default");
        match key {
            "nvapi_cvv" if reset => out.cvv = false,
            "nvapi_cvv" => out.cvv = toggle(value).unwrap_or(out.cvv),
            "adapter" if reset => out.adapter = None,
            "adapter" => out.adapter = number(value, 4).or(out.adapter),
            _ => {}
        }
    }
    if let Some(value) = cvv {
        out.cvv = match value.trim().to_ascii_lowercase().as_str() {
            "yes" | "true" => true,
            "no" | "false" => false,
            _ => toggle(value).unwrap_or(out.cvv),
        };
    }
    out.adapter = adapter.and_then(|v| number(v, 16)).or(out.adapter);
    out
}

/// Boot-local identity. Never put this in a persistent pipeline/cache key.
pub(crate) const ADAPTER_LUID: &str = "LARP_PC_ADAPTER_LUID";

pub(crate) fn luid(id: windows::Win32::Foundation::LUID) -> u64 {
    (id.HighPart as u64) << 32 | u64::from(id.LowPart)
}

pub(crate) fn parse_luid(text: &str) -> Result<u64, String> {
    let text = text.trim();
    if text.len() == 16 && text.bytes().all(|c| c.is_ascii_hexdigit()) {
        return u64::from_str_radix(text, 16).map_err(|e| e.to_string());
    }
    Err(format!("invalid {ADAPTER_LUID} (expected 16 hex digits)"))
}

/// Of cards with these names and this much memory, the places of those a player can choose: each name once, and none that has next to nothing of its
/// own while another has. (From Darner's `adapter.rs`, GPL-3.0-or-later.)
pub(crate) fn listed(cards: &[(String, u64)]) -> Vec<usize> {
    const ENOUGH: u64 = 2 << 30;
    let first = |i: usize| cards[..i].iter().all(|(name, _)| *name != cards[i].0);
    let large: Vec<_> = (0..cards.len()).filter(|&i| cards[i].1 >= ENOUGH && first(i)).collect();
    if large.is_empty() { (0..cards.len()).filter(|&i| first(i)).collect() } else { large }
}

pub(crate) fn named<T>(cards: &[(T, DXGI_ADAPTER_DESC1)]) -> Vec<(String, u64)> {
    cards.iter().map(|(_, said)| (name_of(said), said.DedicatedVideoMemory as u64)).collect()
}

pub(crate) fn name_of(said: &DXGI_ADAPTER_DESC1) -> String {
    String::from_utf16_lossy(&said.Description).trim_end_matches('\0').trim().to_owned()
}

/// DXGI can list an integrated GPU ahead of an external one, even for HIGH_PERFORMANCE.
/// Use only the descriptor here: probing UMA with a device would open the wrong GPU first.
/// Between cards that are not integrated Windows' order stands, which is also the player's choice in its
/// graphics settings: the one with more memory need not be the faster one (an RTX 3090 beside an RTX 5080).
fn comes_last(desc: &DXGI_ADAPTER_DESC1) -> bool {
    let vram = desc.DedicatedVideoMemory;
    let name = || name_of(desc).to_ascii_lowercase().replace("(tm)", "").replace('™', "");
    let integrated = match desc.VendorId {
        0x8086 => {
            let name = name();
            // Shared memory grows with system RAM even on discrete Arc A/B cards.
            name.contains("uhd") || name.contains("iris") || name.contains("arc graphics")
                || (vram < 6 << 30 && (name.contains("arc") || vram <= desc.SharedSystemMemory / 2))
        }
        0x1002 => {
            let name = name();
            name.contains("radeon graphics") || name.contains("radeon vega") && name.ends_with(" graphics")
                || name.split_once("radeon ").is_some_and(|(_, model)| {
                    // Integrated models such as 680M and 780M. RX and Pro names keep their tier.
                    matches!(model.as_bytes(), [b'0'..=b'9', b'0'..=b'9', b'0'..=b'9', b'm', ..])
                })
        }
        _ => false,
    };
    integrated || vram < 2 << 30
}

/// Keep the menu's numbering in DXGI order. A preference is a first try, while
/// a LUID from a successful preflight is binding, even if enumeration changed.
pub(crate) fn order<T>(cards: &[(T, DXGI_ADAPTER_DESC1)], which: Option<usize>, pin: Option<u64>) -> Result<Vec<usize>, String> {
    if let Some(id) = pin {
        return cards.iter().position(|(_, desc)| luid(desc.AdapterLuid) == id).map(|i| vec![i])
            .ok_or_else(|| format!("the selected adapter (LUID {id:016x}) is no longer available"));
    }
    let mut order: Vec<_> = (0..cards.len()).collect();
    if let Some(n) = which {
        // Preserve the previous fallback order, including for an unavailable preference.
        order.sort_by_key(|&i| cards[i].1.DedicatedVideoMemory < 2 << 30);
        let choice = n.checked_sub(1).and_then(|i| listed(&named(cards)).get(i).copied());
        match choice.and_then(|choice| order.iter().position(|&i| i == choice)) {
            Some(i) => order[..=i].rotate_right(1),
            None => tracing::warn!("PC renderer: no card #{n} on this PC, trying the available adapters"),
        }
    } else {
        // Stable: within the two groups Windows' order stays.
        order.sort_by_cached_key(|&i| comes_last(&cards[i].1));
    }
    Ok(order)
}

/// The cards of this PC, the one Windows (or the player, in its settings) wants for a game first.
pub(crate) fn cards() -> Result<Vec<(IDXGIAdapter1, DXGI_ADAPTER_DESC1)>, String> {
    // SAFETY: plain creations and queries.
    unsafe {
        let factory: IDXGIFactory6 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)).map_err(|e| format!("the list of graphics cards: {e}"))?;
        let all = (0..).map_while(|i| factory.EnumAdapterByGpuPreference::<IDXGIAdapter1>(i, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE).ok());
        Ok(all
            .filter_map(|card| card.GetDesc1().ok().map(|said| (card, said)))
            // (Windows lists a program that draws on the processor among them.)
            .filter(|(_, said)| said.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 == 0)
            .collect())
    }
}

pub(crate) fn in_turn(which: Option<usize>) -> Result<Vec<(IDXGIAdapter1, DXGI_ADAPTER_DESC1)>, String> {
    let all = cards()?;
    let pin = std::env::var_os(ADAPTER_LUID).map(|s| parse_luid(&s.to_string_lossy())).transpose()?;
    let order = order(&all, which, pin)?;
    Ok(order.into_iter().map(|i| all[i].clone()).collect())
}

/// RtlGetVersion reports the installed build even without a compatibility manifest.
fn windows_build() -> Option<u32> {
    use windows_sys::Win32::System::SystemInformation::OSVERSIONINFOW;
    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn RtlGetVersion(version: *mut OSVERSIONINFOW) -> i32;
    }
    let mut version = OSVERSIONINFOW { dwOSVersionInfoSize: size_of::<OSVERSIONINFOW>() as u32, ..Default::default() };
    // SAFETY: a writable, sized OSVERSIONINFOW for the duration of the call.
    (unsafe { RtlGetVersion(&mut version) } >= 0).then_some(version.dwBuildNumber)
}

/// Windows has heaps of the card's memory that the processor writes by itself from this build on (11 24H2).
const ITSELF: u32 = 26080;
/// `D3D12GPUUploadHeapsOnUnsupportedOS` of `d3d12.h`: an older one has them for a program that asks, in its Developer Mode.
const ON_OLDER: GUID = GUID::from_u128(0x45dc51f3_767f_4588_b206_0baa2b16fbae);
/// An older Windows was asked and said no: its Developer Mode is off.
static REFUSED: AtomicBool = AtomicBool::new(false);

fn is_off(value: Option<&str>) -> bool {
    value.is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "off" | "false" | "no"))
}

/// (Wine calls itself an older Windows.)
fn on_wine() -> bool {
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleA, GetProcAddress};
    // SAFETY: plain lookups in ntdll, always loaded.
    unsafe {
        let ntdll = GetModuleHandleA(c"ntdll.dll".as_ptr().cast());
        !ntdll.is_null() && GetProcAddress(ntdll, c"wine_get_version".as_ptr().cast()).is_some()
    }
}

fn asks_windows(build: Option<u32>, wine: bool, switch: Option<&str>) -> bool {
    !wine && !is_off(switch) && build.is_some_and(|build| build < ITSELF)
}

/// Asks a Windows before 11 24H2 for memory of the card that the processor writes. Before the first device of a process: it takes those made earlier
/// away. NVIDIA's driver answers -104 on Windows 10 even with Resizable BAR on, so there this is the only way. (From Darner and Ememas07/tequila,
/// GPL-3.0-or-later.)
pub(crate) fn ask_windows() {
    let build = windows_build();
    if !asks_windows(build, on_wine(), std::env::var("LARP_UPLOAD_HEAPS_OPT_IN").ok().as_deref()) {
        return;
    }
    let build = build.unwrap_or_default();
    // SAFETY: one feature that takes no configuration, before there is a device.
    match unsafe { D3D12EnableExperimentalFeatures(1, &ON_OLDER, None, None) } {
        Ok(()) => tracing::info!("PC renderer: Windows build {build} was asked for GPU upload heaps, and agreed"),
        Err(why) => {
            REFUSED.store(true, Relaxed);
            tracing::warn!("PC renderer: Windows build {build} has GPU upload heaps only in Developer Mode, which is off ({why})");
        }
    }
}

/// What `LARP_PC_RENDER_GPU_UPLOAD` says: `0` as if Windows had no such heaps, `1` to take them whatever was found before ([`remember`]).
fn wanted(value: Option<&str>) -> Option<bool> {
    match value?.trim().to_ascii_lowercase().as_str() {
        "0" | "off" => Some(false),
        "1" | "on" => Some(true),
        _ => None,
    }
}

fn asked_for() -> Option<bool> {
    static ASKED: OnceLock<Option<bool>> = OnceLock::new();
    *ASKED.get_or_init(|| wanted(std::env::var("LARP_PC_RENDER_GPU_UPLOAD").ok().as_deref()))
}

/// Where it is written down that Windows moves such heaps out of the card although there is room: one line, [`Pc::line`].
fn note() -> Option<std::path::PathBuf> {
    std::env::var_os("LOCALAPPDATA").filter(|dir| !dir.is_empty()).map(|dir| std::path::PathBuf::from(dir).join("larp").join("upload-heaps-astray.txt"))
}

/// What that was found with. With another Windows, driver or card the heaps get their chance again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Pc {
    build: u32,
    driver: u64,
    vendor: u32,
    card: u32,
}

impl Pc {
    fn of(device: &ID3D12Device) -> Option<Pc> {
        // SAFETY: plain queries on a live device and on the adapter it was made of.
        unsafe {
            let factory: IDXGIFactory4 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)).ok()?;
            let adapter: IDXGIAdapter1 = factory.EnumAdapterByLuid(device.GetAdapterLuid()).ok()?;
            let said = adapter.GetDesc1().ok()?;
            let driver = adapter.CheckInterfaceSupport(&IDXGIDevice::IID).ok()? as u64;
            Some(Pc { build: windows_build()?, driver, vendor: said.VendorId, card: said.DeviceId })
        }
    }

    fn line(&self) -> String {
        format!("1 {} {:016x} {:04x}:{:04x}", self.build, self.driver, self.vendor, self.card)
    }
}

/// Whether the note is about this device. It is read once: what is found during a game counts from the next start on.
fn astray(device: &ID3D12Device) -> bool {
    static NOTE: OnceLock<Option<String>> = OnceLock::new();
    static KNOWN: std::sync::Mutex<Option<(u64, bool)>> = std::sync::Mutex::new(None);
    let Some(note) = NOTE.get_or_init(|| std::fs::read_to_string(note()?).ok()) else { return false };
    // SAFETY: a plain query on a live device.
    let id = luid(unsafe { device.GetAdapterLuid() });
    let mut known = KNOWN.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    match *known {
        Some((of, is)) if of == id => is,
        _ => known.insert((id, Pc::of(device).is_some_and(|pc| note.trim() == pc.line()))).1,
    }
}

/// Writes down that Windows moves this device's upload heaps out of the card although there is room. From the next start on their work is done by
/// copies ([`Upload::Staged`]).
#[allow(dead_code)] // (The renderer's: the launcher's build only reads it.)
pub(crate) fn remember(device: &ID3D12Device) -> Result<(), String> {
    let (file, pc) = note().zip(Pc::of(device)).ok_or("the PC or its folder for such notes is not known")?;
    let write = || {
        std::fs::create_dir_all(file.parent().unwrap_or(&file))?;
        std::fs::write(&file, pc.line())
    };
    write().map_err(|e: std::io::Error| format!("{}: {e}", file.display()))
}

/// Whether that may be looked for: not if the player wants these heaps.
#[allow(dead_code)]
pub(crate) fn may_give_up() -> bool {
    asked_for() != Some(true)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WindowsUpload {
    Supported,
    Missing,
    QueryFailed(i32),
    Masked,
    /// Windows has them, and moves them out of the card although there is room ([`remember`]).
    Astray,
}

pub(crate) fn windows_upload(device: &ID3D12Device) -> WindowsUpload {
    if asked_for() == Some(false) {
        return WindowsUpload::Masked;
    }
    let mut said = D3D12_FEATURE_DATA_D3D12_OPTIONS16::default();
    // SAFETY: the size and type match OPTIONS16.
    match unsafe { device.CheckFeatureSupport(D3D12_FEATURE_D3D12_OPTIONS16, (&raw mut said).cast(), size_of_val(&said) as u32) } {
        Err(e) => WindowsUpload::QueryFailed(e.code().0),
        Ok(()) if said.GPUUploadHeapSupported.as_bool() => {
            if may_give_up() && astray(device) { WindowsUpload::Astray } else { WindowsUpload::Supported }
        }
        Ok(()) => WindowsUpload::Missing,
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Refusal {
    OtherVendor,
    NotRequested,
    Driver(String),
    Status(i32),
    Small(u64),
}

fn visible(status: i32, bytes: u64) -> Result<u64, Refusal> {
    match status {
        0 if bytes > LITTLE => Ok(bytes),
        0 => Err(Refusal::Small(bytes)),
        code => Err(Refusal::Status(code)),
    }
}

/// Whether it is Resizable BAR that is not active: a Windows that has such memory by itself does not have it here, or NVIDIA's driver shows no more
/// of the card than the usual window. (An older Windows has it from neither, whatever the BIOS says.)
fn without_rebar(build: Option<u32>, windows: WindowsUpload, why: &Refusal) -> bool {
    matches!(windows, WindowsUpload::Missing) && (matches!(why, Refusal::Small(_)) || build.is_some_and(|build| build >= ITSELF))
}

/// What to do about it, for the player: it goes behind the card's name.
fn turn_rebar_on(vendor: u32) -> String {
    let card = match vendor {
        NVIDIA => " RTX 20 cards and older do not support Direct Native.",
        0x1002 => " Radeon RX 5000 cards and older may not support it.",
        _ => "",
    };
    format!(
        "does not expose CPU-visible GPU memory (>256 MiB) for Direct Native on this configuration.{card} Use Classic Compatibility Engine instead."
    )
}

/// What a card without such memory is told. `refused`: an older Windows was asked for it, and its Developer Mode is off.
fn diagnostic(build: Option<u32>, refused: bool, windows: WindowsUpload, why: Refusal) -> String {
    let mut text = String::new();
    match build {
        Some(build) if build < ITSELF && refused => text.push_str(&format!(
            "Windows build {build} (before 11 24H2) exposes GPU upload heaps only when Developer Mode is enabled in Windows Settings. "
        )),
        Some(build) if build < ITSELF => text.push_str(&format!("Windows build {build} is below build {ITSELF} (11 24H2), which has GPU upload heaps by itself. ")),
        _ => {}
    }
    match windows {
        WindowsUpload::Missing => text.push_str("The device reports no GPU_UPLOAD support. "),
        WindowsUpload::QueryFailed(hr) => text.push_str(&format!("The GPU_UPLOAD feature query failed (OPTIONS16, {hr:#010x}). ")),
        WindowsUpload::Masked => text.push_str("GPU_UPLOAD is disabled by LARP_PC_RENDER_GPU_UPLOAD. "),
        WindowsUpload::Supported | WindowsUpload::Astray => unreachable!(),
    }
    match why {
        Refusal::OtherVendor => text.push_str("Resizable BAR or an updated graphics driver is required."),
        Refusal::NotRequested => text.push_str("NVIDIA's driver was not asked for it (LARP_CVV=0)."),
        Refusal::Driver(error) => text.push_str(&format!("NVIDIA's driver could not be asked for it ({error}).")),
        Refusal::Status(-104) => text.push_str("NVIDIA's driver does not offer it either: NVAPI_NOT_SUPPORTED (-104)."),
        Refusal::Status(code) => text.push_str(&format!("NVIDIA's driver does not offer it either: NvAPI_D3D12_QueryCpuVisibleVidmem returned {code}.")),
        Refusal::Small(bytes) => text.push_str(&format!("NVIDIA's driver shows only {} MiB of the card's memory (more than 256 MiB required): Resizable BAR is unavailable.", bytes >> 20)),
    }
    text
}

const QUERY: u32 = 0x2632_2bc3;
const CREATE_HEAP: u32 = 0x924b_e9d6;
/// A card shows as much without Resizable BAR.
const LITTLE: u64 = 256 << 20;

/// `NV_HEAP_PARAMS_V1`.
#[repr(C)]
pub(crate) struct Params {
    pub(crate) version: u32,
    pub(crate) flags: u32,
}

pub(crate) const VERSION: u32 = size_of::<Params>() as u32 | 1 << 16;
const _: () = assert!(VERSION == 0x0001_0008);

type Query = unsafe extern "C" fn(*mut c_void, *mut u64, *mut u64) -> i32;
pub(crate) type CreateHeap = unsafe extern "C" fn(*mut c_void, *const D3D12_HEAP_DESC, *const Params, *const GUID, *mut *mut c_void) -> i32;

/// Keep the module loaded, but only resolve the creator after a successful query.
pub(crate) fn seen(device: &ID3D12Device) -> Result<(u64, CreateHeap), Refusal> {
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
    type InterfaceFn = unsafe extern "C" fn(u32) -> *const c_void;
    type Initialize = unsafe extern "C" fn() -> i32;
    // SAFETY: the system DLL stays loaded. The entry point IDs and signatures
    // come from nvapi_interface.h and nvapi.h. Check every address before use.
    unsafe {
        let dll = LoadLibraryExW(windows_sys::w!("nvapi64.dll"), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
        if dll.is_null() {
            return Err(Refusal::Driver(format!("nvapi64.dll: {}", std::io::Error::last_os_error())));
        }
        let get = GetProcAddress(dll, c"nvapi_QueryInterface".as_ptr().cast()).ok_or_else(|| Refusal::Driver("no nvapi_QueryInterface".into()))?;
        let get = std::mem::transmute::<unsafe extern "system" fn() -> isize, InterfaceFn>(get);
        let init = get(0x0150_e828);
        if init.is_null() {
            return Err(Refusal::Driver("no NvAPI_Initialize".into()));
        }
        let status = std::mem::transmute::<*const c_void, Initialize>(init)();
        if status != 0 {
            return Err(Refusal::Driver(format!("NvAPI_Initialize returned {status}")));
        }
        let query = get(QUERY);
        if query.is_null() {
            return Err(Refusal::Driver("no NvAPI_D3D12_QueryCpuVisibleVidmem".into()));
        }
        let query = std::mem::transmute::<*const c_void, Query>(query);
        let (mut all, mut free) = (0, 0);
        let status = query(device.as_raw(), &mut all, &mut free);
        let bytes = visible(status, all)?;
        let create = get(CREATE_HEAP);
        if create.is_null() {
            return Err(Refusal::Driver("no NvAPI_D3D12_CreateHeap2".into()));
        }
        Ok((bytes, std::mem::transmute::<*const c_void, CreateHeap>(create)))
    }
}

pub(crate) enum Upload {
    Windows,
    Nvidia((u64, CreateHeap)),
    Shared,
    /// As with `Shared`, but nobody asked: the card's own memory in place did not stay on the card.
    Staged,
}

impl Upload {
    pub(crate) fn description(&self) -> String {
        match self {
            Self::Windows => "Windows GPU_UPLOAD".into(),
            Self::Nvidia((bytes, _)) => format!("NVIDIA CPU-visible VRAM ({} MiB)", bytes >> 20),
            Self::Shared => "shared system memory (very slow, asked for with LARP_PC_RENDER_SHARED=1)".into(),
            Self::Staged => "copies to its own memory, as Windows moved GPU upload heaps out of it before (LARP_PC_RENDER_GPU_UPLOAD=1 takes them all the same)".into(),
        }
    }
}

// L0 fallback from Ememas07/tequila (GPL-3.0-or-later). Both adapter probes use this policy. Players who got it unasked had 7 to 15 frames a second,
// far less than in Classic, so it has to be asked for.
fn shared_fallback_allowed(value: Option<&str>) -> bool {
    value.is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "on" | "true" | "yes"))
}

pub(crate) fn shared() -> bool {
    static SHARED: OnceLock<bool> = OnceLock::new();
    *SHARED.get_or_init(|| shared_fallback_allowed(std::env::var("LARP_PC_RENDER_SHARED").ok().as_deref()))
}

/// Whether NVIDIA's driver may be asked where Windows has none. It is, unless `LARP_CVV` says no: a card is not to be refused that would do.
pub(crate) fn driver_allowed(value: Option<&str>) -> bool {
    !is_off(value)
}

fn probe(windows: WindowsUpload, vendor: u32, asked: bool, query: impl FnOnce() -> Result<(u64, CreateHeap), Refusal>) -> Result<Upload, Refusal> {
    if windows == WindowsUpload::Supported {
        return Ok(Upload::Windows);
    }
    // (Not NVIDIA's heaps either: Windows manages those too.)
    if windows == WindowsUpload::Astray {
        return Ok(Upload::Staged);
    }
    if vendor != NVIDIA {
        return Err(Refusal::OtherVendor);
    }
    if !asked {
        return Err(Refusal::NotRequested);
    }
    query().map(Upload::Nvidia)
}

/// Why a card has no such memory, and whether that is for want of Resizable BAR.
struct NoUpload {
    rebar: bool,
    why: String,
}

fn upload(device: &ID3D12Device, vendor: u32, asked: bool) -> Result<Upload, NoUpload> {
    let windows = windows_upload(device);
    match probe(windows, vendor, asked, || seen(device)) {
        Ok(method) => Ok(method),
        Err(why) => {
            let rebar = without_rebar(windows_build(), windows, &why);
            let why = diagnostic(windows_build(), REFUSED.load(Relaxed), windows, why);
            if shared() {
                tracing::warn!("PC renderer: {why} Drawing out of shared system memory, which is very slow (LARP_PC_RENDER_SHARED=1)");
                Ok(Upload::Shared)
            } else {
                Err(NoUpload { rebar, why })
            }
        }
    }
}

/// Preflight and both renderer modes apply exactly the same requirements. Never
/// accept a redirected device or publish a creator from a rejected candidate.
pub(crate) fn check(device: &ID3D12Device, desc: &DXGI_ADAPTER_DESC1, asked: bool) -> Result<(Can, Upload), String> {
    let expected = luid(desc.AdapterLuid);
    // SAFETY: a plain query on the device created for this adapter.
    let actual = luid(unsafe { device.GetAdapterLuid() });
    if expected != actual {
        return Err(format!("Direct3D opened LUID {actual:016x} instead of the selected LUID {expected:016x}"));
    }
    let upload = upload(device, desc.VendorId, asked);
    let can = Can::of(device, upload.is_ok());
    let lacks = can.lacks();
    if !lacks.is_empty() {
        return Err(match upload {
            // (The rest is for a report of a fault.)
            Err(no) if no.rebar && lacks.len() == 1 => format!("{} [{}]", turn_rebar_on(desc.VendorId), no.why),
            Err(no) => format!("lacks {}. {}", lacks.join(", "), no.why),
            Ok(_) => format!("lacks {}", lacks.join(", ")),
        });
    }
    Ok((can, upload.map_err(|no| no.why)?))
}

/// What this renderer cannot do without, as far as a device says it can.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Can {
    /// Shader models, 0x66 and so on; the tiers of the rest.
    model: i32,
    binding: i32,
    tiles: i32,
    mesh: i32,
    rays: i32,
    barriers: bool,
    in_place: bool,
}

/// What the device says about one group of what it can; noughts if it does not know the group.
///
/// # Safety
/// `T` is the structure for `group`.
unsafe fn asked<T: Default>(device: &ID3D12Device, group: D3D12_FEATURE) -> T {
    let mut said = T::default();
    // SAFETY: the caller's: a structure of the size the query writes.
    let known = unsafe { device.CheckFeatureSupport(group, (&raw mut said).cast(), size_of::<T>() as u32) }.is_ok();
    if known { said } else { T::default() }
}

impl Can {
    pub(crate) fn of(device: &ID3D12Device, in_place: bool) -> Can {
        // (This one says how much of what it is asked for there is.)
        let mut model = D3D12_FEATURE_DATA_SHADER_MODEL { HighestShaderModel: D3D_SHADER_MODEL_6_6 };
        // SAFETY: plain queries, each with the structure it is for.
        unsafe {
            let known = device.CheckFeatureSupport(D3D12_FEATURE_SHADER_MODEL, (&raw mut model).cast(), size_of_val(&model) as u32).is_ok();
            let plain: D3D12_FEATURE_DATA_D3D12_OPTIONS = asked(device, D3D12_FEATURE_D3D12_OPTIONS);
            Can {
                model: if known { model.HighestShaderModel.0 } else { 0 },
                binding: plain.ResourceBindingTier.0,
                tiles: plain.TiledResourcesTier.0,
                mesh: asked::<D3D12_FEATURE_DATA_D3D12_OPTIONS7>(device, D3D12_FEATURE_D3D12_OPTIONS7).MeshShaderTier.0,
                rays: asked::<D3D12_FEATURE_DATA_D3D12_OPTIONS5>(device, D3D12_FEATURE_D3D12_OPTIONS5).RaytracingTier.0,
                barriers: asked::<D3D12_FEATURE_DATA_D3D12_OPTIONS12>(device, D3D12_FEATURE_D3D12_OPTIONS12).EnhancedBarriersSupported.as_bool(),
                in_place,
            }
        }
    }

    // Darner f45d664 (GPL-3.0-or-later). The launcher and renderer share this probe.
    pub(crate) fn traces(&self) -> bool {
        self.rays >= D3D12_RAYTRACING_TIER_1_1.0
    }

    pub(crate) fn lacks(&self) -> Vec<&'static str> {
        [
            (self.model >= D3D_SHADER_MODEL_6_6.0, "programs of shader model 6.6"),
            (self.binding >= D3D12_RESOURCE_BINDING_TIER_3.0, "room for a million views at once (resource binding tier 3)"),
            (self.tiles >= D3D12_TILED_RESOURCES_TIER_2.0, "memory filled in piece by piece (tiled resources tier 2)"),
            (self.mesh >= D3D12_MESH_SHADER_TIER_1.0, "mesh shaders"),
            (self.barriers, "enhanced barriers"),
            (self.in_place, "memory the processor writes in place (GPU upload heaps)"),
        ]
        .into_iter()
        .filter(|(can, _)| !can)
        .map(|(_, what)| what)
        .collect()
    }
}

fn format_luid(id: u64) -> String {
    format!("{id:016x}")
}

/// Extracts NVIDIA's user-mode driver version (e.g. `621.47`) from DXGI `a.b.c.d`.
fn nvidia_version(umd: u64) -> (u32, u32) {
    let c = ((umd >> 16) & 0xffff) as u32;
    let d = (umd & 0xffff) as u32;
    let joined = (c % 10) * 10000 + d;
    (joined / 100, joined % 100)
}

fn format_driver_version(vendor_id: u32, umd: Option<u64>) -> String {
    let Some(raw) = umd else {
        return String::new();
    };
    if vendor_id == NVIDIA {
        let (major, minor) = nvidia_version(raw);
        format!("{major}.{minor:02}")
    } else {
        format!("umd:{raw:016x}")
    }
}

fn query_driver_version(adapter: &IDXGIAdapter1, vendor_id: u32) -> String {
    // SAFETY: plain DXGI interface version query on a live adapter.
    let umd = unsafe { adapter.CheckInterfaceSupport(&IDXGIDevice::IID) }
        .ok()
        .map(|raw| raw as u64);
    format_driver_version(vendor_id, umd)
}

const CFG_RES_TYPE_MASK: u32 = 0x0000_001F;
const CFG_RES_TYPE_IGNORED_BIT: u32 = 0x0000_8000;
const CFG_RES_TYPE_MEM: u32 = 1;
const CFG_RES_TYPE_MEM_LARGE: u32 = 7;

fn is_pci_memory_resource_id(res_id: u32) -> bool {
    if (res_id & CFG_RES_TYPE_IGNORED_BIT) != 0 {
        return false;
    }
    matches!(res_id & CFG_RES_TYPE_MASK, CFG_RES_TYPE_MEM | CFG_RES_TYPE_MEM_LARGE)
}

/// Reads the GPU's largest allocated PCIe memory BAR span (including 64-bit `ResType_MemLarge`)
/// via `cfgmgr32.dll`. Works across NVIDIA, AMD, and Intel on Windows 10 and Windows 11 without
/// requiring Agility SDK or NVAPI (immune to NVAPI `-104` on Windows 10).
#[cfg(windows)]
pub(crate) fn probe_pci_large_bar_bytes(vendor_id: u32, device_id: u32) -> Option<u64> {
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};

    type GetDevIdListSizeW = unsafe extern "system" fn(*mut u32, *const u16, u32) -> u32;
    type GetDevIdListW = unsafe extern "system" fn(*const u16, *mut u16, u32, u32) -> u32;
    type LocateDevNodeW = unsafe extern "system" fn(*mut u32, *const u16, u32) -> u32;
    type GetFirstLogConf = unsafe extern "system" fn(*mut usize, u32, u32) -> u32;
    type GetNextResDes = unsafe extern "system" fn(*mut usize, usize, u32, *mut u32, u32) -> u32;
    type GetResDesDataSize = unsafe extern "system" fn(*mut u32, usize, u32) -> u32;
    type GetResDesData = unsafe extern "system" fn(usize, *mut u8, u32, u32) -> u32;
    type FreeHandle = unsafe extern "system" fn(usize) -> u32;

    struct CfgMgr {
        get_list_size: GetDevIdListSizeW,
        get_list: GetDevIdListW,
        locate: LocateDevNodeW,
        first_log_conf: GetFirstLogConf,
        next_res_des: GetNextResDes,
        res_data_size: GetResDesDataSize,
        res_data: GetResDesData,
        free_res_des: FreeHandle,
        free_log_conf: FreeHandle,
    }

    static API: std::sync::LazyLock<Option<CfgMgr>> = std::sync::LazyLock::new(|| unsafe {
        let dll = LoadLibraryExW(windows_sys::w!("cfgmgr32.dll"), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
        if dll.is_null() {
            return None;
        }
        Some(CfgMgr {
            get_list_size: std::mem::transmute::<unsafe extern "system" fn() -> isize, GetDevIdListSizeW>(
                GetProcAddress(dll, c"CM_Get_Device_ID_List_SizeW".as_ptr().cast())?,
            ),
            get_list: std::mem::transmute::<unsafe extern "system" fn() -> isize, GetDevIdListW>(
                GetProcAddress(dll, c"CM_Get_Device_ID_ListW".as_ptr().cast())?,
            ),
            locate: std::mem::transmute::<unsafe extern "system" fn() -> isize, LocateDevNodeW>(
                GetProcAddress(dll, c"CM_Locate_DevNodeW".as_ptr().cast())?,
            ),
            first_log_conf: std::mem::transmute::<unsafe extern "system" fn() -> isize, GetFirstLogConf>(
                GetProcAddress(dll, c"CM_Get_First_Log_Conf".as_ptr().cast())?,
            ),
            next_res_des: std::mem::transmute::<unsafe extern "system" fn() -> isize, GetNextResDes>(
                GetProcAddress(dll, c"CM_Get_Next_Res_Des".as_ptr().cast())?,
            ),
            res_data_size: std::mem::transmute::<unsafe extern "system" fn() -> isize, GetResDesDataSize>(
                GetProcAddress(dll, c"CM_Get_Res_Des_Data_Size".as_ptr().cast())?,
            ),
            res_data: std::mem::transmute::<unsafe extern "system" fn() -> isize, GetResDesData>(
                GetProcAddress(dll, c"CM_Get_Res_Des_Data".as_ptr().cast())?,
            ),
            free_res_des: std::mem::transmute::<unsafe extern "system" fn() -> isize, FreeHandle>(
                GetProcAddress(dll, c"CM_Free_Res_Des_Handle".as_ptr().cast())?,
            ),
            free_log_conf: std::mem::transmute::<unsafe extern "system" fn() -> isize, FreeHandle>(
                GetProcAddress(dll, c"CM_Free_Log_Conf_Handle".as_ptr().cast())?,
            ),
        })
    });
    let api = API.as_ref()?;

    if vendor_id == 0 {
        return None;
    }

    const CM_GETIDLIST_FILTER_PRESENT: u32 = 0x0000_0100;
    const CM_GETIDLIST_FILTER_CLASS: u32 = 0x0000_0200;
    const ALLOC_LOG_CONF: u32 = 2;
    const RES_TYPE_ALL: u32 = 0;

    let display_guid: Vec<u16> = "{4d36e968-e325-11ce-bfc1-08002be10318}\0".encode_utf16().collect();
    let flags = CM_GETIDLIST_FILTER_CLASS | CM_GETIDLIST_FILTER_PRESENT;
    let mut len: u32 = 0;
    if unsafe { (api.get_list_size)(&mut len, display_guid.as_ptr(), flags) } != 0 || len < 2 {
        return None;
    }
    let mut buf = vec![0u16; len as usize];
    if unsafe { (api.get_list)(display_guid.as_ptr(), buf.as_mut_ptr(), len, flags) } != 0 {
        return None;
    }

    let exact_pat = format!("ven_{vendor_id:04x}&dev_{device_id:04x}");
    let vendor_pat = format!("ven_{vendor_id:04x}&");
    let mut exact_ids = Vec::new();
    let mut vendor_ids = Vec::new();
    for slice in buf.split(|&c| c == 0) {
        if slice.is_empty() {
            break;
        }
        let s = String::from_utf16_lossy(slice);
        let lower = s.to_ascii_lowercase();
        if device_id != 0 && lower.contains(&exact_pat) {
            exact_ids.push(s);
        } else if lower.contains(&vendor_pat) {
            vendor_ids.push(s);
        }
    }
    let candidates = if !exact_ids.is_empty() { exact_ids } else { vendor_ids };

    let mut max_bar: Option<u64> = None;
    for id in candidates {
        let wide: Vec<u16> = id.encode_utf16().chain(std::iter::once(0)).collect();
        let mut dev_inst: u32 = 0;
        if unsafe { (api.locate)(&mut dev_inst, wide.as_ptr(), 0) } != 0 {
            continue;
        }
        let mut log_conf: usize = 0;
        if unsafe { (api.first_log_conf)(&mut log_conf, dev_inst, ALLOC_LOG_CONF) } != 0 {
            continue;
        }
        let mut cur = log_conf;
        loop {
            let mut next: usize = 0;
            let mut res_id: u32 = 0;
            let rc = unsafe { (api.next_res_des)(&mut next, cur, RES_TYPE_ALL, &mut res_id, 0) };
            if cur != log_conf {
                unsafe {
                    (api.free_res_des)(cur);
                }
            }
            if rc != 0 {
                break;
            }
            cur = next;
            if is_pci_memory_resource_id(res_id) {
                let mut sz: u32 = 0;
                if unsafe { (api.res_data_size)(&mut sz, cur, 0) } == 0 && sz >= 32 {
                    let mut data = vec![0u8; sz as usize];
                    if unsafe { (api.res_data)(cur, data.as_mut_ptr(), sz, 0) } == 0
                        && let (Ok(start_bytes), Ok(end_bytes)) = (data[8..16].try_into(), data[16..24].try_into())
                    {
                        let start = u64::from_le_bytes(start_bytes);
                        let end = u64::from_le_bytes(end_bytes);
                        if end >= start {
                            let span = end.saturating_sub(start).saturating_add(1);
                            max_bar = Some(max_bar.map_or(span, |prev| prev.max(span)));
                        }
                    }
                }
            }
        }
        unsafe {
            (api.free_log_conf)(log_conf);
        }
    }
    max_bar
}

#[cfg(not(windows))]
pub(crate) fn probe_pci_large_bar_bytes(_vendor_id: u32, _device_id: u32) -> Option<u64> {
    None
}

#[cfg(windows)]
fn dev_mode_enabled() -> bool {
    const HKEY_LOCAL_MACHINE: isize = 0x8000_0002_u32 as i32 as isize;
    const RRF_RT_REG_DWORD: u32 = 0x0000_0010;
    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn RegGetValueW(
            hkey: isize,
            lp_sub_key: *const u16,
            lp_value: *const u16,
            dw_flags: u32,
            pdw_type: *mut u32,
            pv_data: *mut c_void,
            pcb_data: *mut u32,
        ) -> i32;
    }
    let mut value: u32 = 0;
    let mut size: u32 = size_of::<u32>() as u32;
    // SAFETY: valid HKEY, static NUL-terminated UTF-16 strings, and sized u32 output buffer.
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            windows_sys::w!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\AppModelUnlock"),
            windows_sys::w!("AllowDevelopmentWithoutDevLicense"),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            (&raw mut value).cast(),
            &mut size,
        )
    };
    status == 0 && size == size_of::<u32>() as u32 && value == 1
}

#[cfg(not(windows))]
fn dev_mode_enabled() -> bool {
    false
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NativeStatus {
    Ready,
    DevModeNeeded,
    CompatOnly,
}

impl NativeStatus {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Ready => "ready",
            Self::DevModeNeeded => "dev_mode_needed",
            Self::CompatOnly => "compat_only",
        }
    }
}

pub(crate) fn classify_native_status(
    windows_build: u32,
    dev_mode_enabled: bool,
    gpu_upload_supported: bool,
    nvapi_cvv_bytes: u64,
    pci_bar_bytes: u64,
    can_lacks: &[&str],
) -> NativeStatus {
    if can_lacks.is_empty() && (gpu_upload_supported || nvapi_cvv_bytes > LITTLE) {
        return NativeStatus::Ready;
    }
    if windows_build > 0
        && windows_build < ITSELF
        && !dev_mode_enabled
        && can_lacks.is_empty()
        && pci_bar_bytes > LITTLE
    {
        return NativeStatus::DevModeNeeded;
    }
    NativeStatus::CompatOnly
}

fn json_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn format_probe_json(
    status: NativeStatus,
    gpu: &str,
    vendor_id: u32,
    device_id: u32,
    windows_build: u32,
    dev_mode_enabled: bool,
    gpu_upload_supported: bool,
    nvapi_cvv_bytes: u64,
    pci_bar_bytes: u64,
    can_lacks: &[&str],
    reason: &str,
    adapter_luid: &str,
    driver_version: &str,
) -> String {
    let lacks_json = can_lacks
        .iter()
        .map(|s| format!("\"{}\"", json_escape(s)))
        .collect::<Vec<_>>()
        .join(",");
    format!(
        "{{\"schema\":1,\"status\":\"{}\",\"gpu\":\"{}\",\"vendorId\":{vendor_id},\"deviceId\":{device_id},\"windowsBuild\":{windows_build},\"devModeEnabled\":{dev_mode_enabled},\"gpuUploadSupported\":{gpu_upload_supported},\"nvapiCvvBytes\":{nvapi_cvv_bytes},\"pciBarBytes\":{pci_bar_bytes},\"canLacks\":[{lacks_json}],\"reason\":\"{}\",\"adapterLuid\":\"{}\",\"driverVersion\":\"{}\"}}",
        status.as_str(),
        json_escape(gpu),
        json_escape(reason),
        json_escape(adapter_luid),
        json_escape(driver_version),
    )
}

pub(crate) fn compat_only_json(windows_build: u32, dev_mode_enabled: bool, reason: &str) -> String {
    format_probe_json(
        NativeStatus::CompatOnly,
        "",
        0,
        0,
        windows_build,
        dev_mode_enabled,
        false,
        0,
        0,
        &[],
        reason,
        "0000000000000000",
        "",
    )
}

pub(crate) fn probe_json() -> String {
    use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;

    let build = windows_build().unwrap_or(0);
    let dev_mode = dev_mode_enabled();
    ask_windows();
    let options = options("", std::env::var("LARP_CVV").ok().as_deref(), std::env::var("LARP_ADAPTER").ok().as_deref());
    let adapters = match in_turn(options.adapter) {
        Ok(list) => list,
        Err(why) => return compat_only_json(build, dev_mode, &why),
    };
    let Some((adapter, desc)) = adapters.first() else {
        return compat_only_json(build, dev_mode, "No compatible Direct3D 12 graphics card was found.");
    };
    let gpu = name_of(desc);
    let vendor_id = desc.VendorId;
    let device_id = desc.DeviceId;
    let expected_luid = luid(desc.AdapterLuid);
    let adapter_luid = format_luid(expected_luid);
    let driver_version = query_driver_version(adapter, vendor_id);
    let pci_bar_bytes = probe_pci_large_bar_bytes(vendor_id, device_id).unwrap_or(0);

    let mut device: Option<ID3D12Device> = None;
    // SAFETY: a live hardware adapter and room for one device.
    let made = unsafe { D3D12CreateDevice(adapter, D3D_FEATURE_LEVEL_12_0, &mut device) };
    let Some(device) = made.ok().and(device) else {
        return format_probe_json(
            NativeStatus::CompatOnly,
            &gpu,
            vendor_id,
            device_id,
            build,
            dev_mode,
            false,
            0,
            pci_bar_bytes,
            &[],
            "Could not create a Direct3D 12 device on this graphics card.",
            &adapter_luid,
            &driver_version,
        );
    };

    // SAFETY: plain query on the device created for the selected adapter.
    let actual_luid = luid(unsafe { device.GetAdapterLuid() });
    if expected_luid != actual_luid {
        return format_probe_json(
            NativeStatus::CompatOnly,
            &gpu,
            vendor_id,
            device_id,
            build,
            dev_mode,
            false,
            0,
            pci_bar_bytes,
            &[],
            "Direct3D opened a different graphics adapter than selected.",
            &adapter_luid,
            &driver_version,
        );
    }

    let can = Can::of(&device, true);
    let can_lacks = can.lacks();
    let upload_state = windows_upload(&device);
    let gpu_upload_supported = upload_state == WindowsUpload::Supported;
    let nvapi_result = if vendor_id == NVIDIA && driver_allowed(std::env::var("LARP_CVV").ok().as_deref()) {
        seen(&device)
    } else if vendor_id != NVIDIA {
        Err(Refusal::OtherVendor)
    } else {
        Err(Refusal::NotRequested)
    };
    let nvapi_cvv_bytes = match &nvapi_result {
        Ok((bytes, _)) => *bytes,
        Err(_) => 0,
    };

    let status = classify_native_status(build, dev_mode, gpu_upload_supported, nvapi_cvv_bytes, pci_bar_bytes, &can_lacks);
    let reason = match status {
        NativeStatus::Ready if gpu_upload_supported => "Windows GPU_UPLOAD heaps are available.".to_owned(),
        NativeStatus::Ready => format!("NVIDIA CPU-visible VRAM ({} MiB) is available.", nvapi_cvv_bytes >> 20),
        NativeStatus::DevModeNeeded => format!(
            "Windows build {build} requires Developer Mode in Windows Settings to enable GPU upload heaps on this graphics card."
        ),
        NativeStatus::CompatOnly if !can_lacks.is_empty() => format!("This graphics card lacks {}.", can_lacks.join(", ")),
        NativeStatus::CompatOnly => {
            let refusal = match nvapi_result {
                Err(why) => why,
                Ok((bytes, _)) => Refusal::Small(bytes),
            };
            diagnostic(Some(build).filter(|&b| b > 0), REFUSED.load(Relaxed), upload_state, refusal)
        }
    };
    format_probe_json(
        status,
        &gpu,
        vendor_id,
        device_id,
        build,
        dev_mode,
        gpu_upload_supported,
        nvapi_cvv_bytes,
        pci_bar_bytes,
        &can_lacks,
        &reason,
        &adapter_luid,
        &driver_version,
    )
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn adapter(name: &str, vendor: u32, vram: usize, shared: usize, id: u64) -> ((), DXGI_ADAPTER_DESC1) {
        let mut desc = DXGI_ADAPTER_DESC1 {
            VendorId: vendor,
            DedicatedVideoMemory: vram,
            SharedSystemMemory: shared,
            ..Default::default()
        };
        desc.AdapterLuid.LowPart = id as u32;
        desc.AdapterLuid.HighPart = (id >> 32) as i32;
        for (dst, c) in desc.Description.iter_mut().zip(name.encode_utf16()) {
            *dst = c;
        }
        ((), desc)
    }

    #[test]
    fn shared_memory_has_to_be_asked_for() {
        for value in [None, Some(""), Some("0"), Some(" off "), Some("FALSE"), Some("No"), Some("x")] {
            assert!(!shared_fallback_allowed(value), "{value:?}");
        }
        for on in ["1", " on ", "TRUE", "Yes"] {
            assert!(shared_fallback_allowed(Some(on)), "{on:?}");
        }
    }

    #[test]
    fn the_driver_is_asked_unless_the_player_says_no() {
        assert!([None, Some(""), Some("1"), Some("on")].into_iter().all(driver_allowed));
        assert!(!["0", " OFF ", "false", "no"].into_iter().any(|v| driver_allowed(Some(v))));
    }

    #[test]
    fn only_a_windows_without_such_heaps_is_asked_for_them() {
        assert!([19045, 22631, ITSELF - 1].iter().all(|&build| asks_windows(Some(build), false, None)));
        assert!([Some(ITSELF), Some(26300), None].iter().all(|&build| !asks_windows(build, false, None)));
        assert!(!asks_windows(Some(19045), true, None) && !asks_windows(Some(19045), false, Some("0")));
        assert_eq!(format!("{ON_OLDER:?}"), "45DC51F3-767F-4588-B206-0BAA2B16FBAE");
        assert!(!on_wine());
    }

    #[test]
    fn a_card_that_is_not_enough_is_told_all_it_lacks() {
        assert_eq!(Can::default().lacks().len(), 6);
        let enough = Can { model: 0x66, binding: 3, tiles: 2, mesh: 10, rays: 11, barriers: true, in_place: true };
        assert_eq!(enough.lacks(), Vec::<&str>::new());
        assert!(enough.traces());
        for rays in [0, 10] {
            let card = Can { rays, ..enough };
            assert!(card.lacks().is_empty() && !card.traces());
        }
        assert_eq!(Can { mesh: 0, in_place: false, ..enough }.lacks().iter().map(|l| &l[..6]).collect::<Vec<_>>(), ["mesh s", "memory"]);
    }

    #[test]
    fn opt_in_and_adapter_use_the_last_valid_entry_and_explicit_overrides() {
        assert_eq!(options("", None, None), Options::default());
        let text = "\u{feff}nvapi_cvv = On ; opt in\r\nadapter = #2 # second\r\nnvapi_cvv = invalid\nadapter = 99";
        assert_eq!(options(text, None, None), Options { cvv: true, adapter: Some(2) });
        assert_eq!(options(text, Some("garbage"), Some("bad")), options(text, None, None));
        assert_eq!(options(text, Some(" NO "), Some("#1")), Options { cvv: false, adapter: Some(1) });
        assert_eq!(options(&format!("{text}\nnvapi_cvv=default\nadapter=default"), None, None), Options::default());
        for yes in ["true", " YeS ", "ON", "1", "1.0"] {
            assert!(options("nvapi_cvv = off", Some(yes), None).cvv);
        }
        for no in ["false", " No ", "OFF", "0", "0.0"] {
            assert!(!options("nvapi_cvv = on", Some(no), None).cvv);
        }
        assert!(options("nvapi_cvv=1 # yes", Some(""), None).cvv);
        assert!(!options("nvapi_cvv=on\nnvapi_cvv=0", None, None).cvv);
        assert!(!options("; nvapi_cvv=on\n# nvapi_cvv = on\nnvapi_cvv=maybe", None, None).cvv);
    }

    #[test]
    fn only_opted_in_nvidia_without_windows_support_queries_the_driver() {
        let never = || panic!("unexpected NVAPI query");
        for on in [false, true] {
            assert!(matches!(probe(WindowsUpload::Supported, NVIDIA, on, never), Ok(Upload::Windows)));
            assert!(matches!(probe(WindowsUpload::Missing, 0x1002, on, never), Err(Refusal::OtherVendor)));
        }
        assert!(matches!(probe(WindowsUpload::Missing, NVIDIA, false, never), Err(Refusal::NotRequested)));
        for windows in [WindowsUpload::Missing, WindowsUpload::Masked, WindowsUpload::QueryFailed(-1)] {
            let result = probe(windows, NVIDIA, true, || Err(Refusal::Status(-104)));
            assert!(matches!(result, Err(Refusal::Status(-104))));
        }
    }

    #[test]
    fn heaps_that_go_astray_are_replaced_by_copies_without_asking_the_driver() {
        for vendor in [NVIDIA, 0x1002] {
            assert!(matches!(probe(WindowsUpload::Astray, vendor, true, || panic!("unexpected NVAPI query")), Ok(Upload::Staged)));
        }
    }

    #[test]
    fn the_heaps_can_be_forced_on_and_off() {
        assert!([None, Some(""), Some("x")].into_iter().all(|v| wanted(v).is_none()));
        assert!([" 0 ", "off", "OFF"].into_iter().all(|v| wanted(Some(v)) == Some(false)));
        assert!(["1", " On "].into_iter().all(|v| wanted(Some(v)) == Some(true)));
    }

    #[test]
    fn the_note_is_for_one_windows_driver_and_card() {
        let pc = Pc { build: 29728, driver: 0x0020_0000_0010_0863, vendor: NVIDIA, card: 0x2c58 };
        assert_eq!(pc.line(), "1 29728 0020000000100863 10de:2c58");
        for other in [Pc { build: 29800, ..pc }, Pc { driver: pc.driver + 1, ..pc }, Pc { card: 0x2c59, ..pc }] {
            assert_ne!(pc.line(), other.line());
        }
    }

    #[test]
    fn a_refused_query_or_small_aperture_cannot_supply_a_creator() {
        assert_eq!(visible(-104, 12 << 30), Err(Refusal::Status(-104)));
        for bytes in [0, 200 << 20, 256 << 20] {
            assert_eq!(visible(0, bytes), Err(Refusal::Small(bytes)));
        }
        for bytes in [LITTLE + 1, 12 << 30] {
            assert_eq!(visible(0, bytes), Ok(bytes));
        }
    }

    #[test]
    fn windows_build_and_nvapi_status_are_independent() {
        let of = |build, windows, why| diagnostic(build, false, windows, why);
        let assert_no_banned = |msg: &str| {
            let lower = msg.to_ascii_lowercase();
            assert!(!lower.contains("bios"), "unexpected BIOS in: {msg}");
            assert!(!lower.contains("vbios"), "unexpected VBIOS in: {msg}");
            assert!(!lower.contains("firmware"), "unexpected firmware in: {msg}");
            assert!(!lower.contains("above 4g"), "unexpected Above 4G in: {msg}");
            assert!(!lower.contains("csm"), "unexpected CSM in: {msg}");
            assert!(!lower.contains("classic"), "unexpected Classic in: {msg}");
        };
        let why = of(Some(19045), WindowsUpload::Missing, Refusal::Status(-104));
        assert!(why.contains("Windows build 19045 is below build 26080"));
        assert!(why.contains("NVAPI_NOT_SUPPORTED (-104)"));
        assert!(!why.contains("Resizable BAR") && !why.contains("Developer Mode"));
        assert_no_banned(&why);
        let mode = diagnostic(Some(19045), true, WindowsUpload::Missing, Refusal::Status(-104));
        assert!(mode.contains("Windows build 19045") && mode.contains("Developer Mode"));
        assert_no_banned(&mode);
        let off = of(Some(19045), WindowsUpload::Missing, Refusal::NotRequested);
        assert!(off.contains("19045") && off.contains("not asked") && off.contains("LARP_CVV=0"));
        assert!(!off.contains("-104"));
        assert_no_banned(&off);
        for build in [None, Some(26080), Some(26300)] {
            let failed = of(build, WindowsUpload::QueryFailed(0x80070057_u32 as i32), Refusal::Status(-5));
            assert!(failed.contains("query failed") && failed.contains("0x80070057") && failed.contains("-5"));
            assert!(!failed.contains("below") && !failed.contains("-104"));
            assert_no_banned(&failed);
            let little = of(build, WindowsUpload::Missing, Refusal::Small(LITTLE));
            assert!(little.contains("256 MiB") && little.contains("Resizable BAR"));
            assert!(!little.contains("query failed"));
            assert_no_banned(&little);
        }
        let other = of(Some(26100), WindowsUpload::Missing, Refusal::OtherVendor);
        assert!(!other.contains("NVIDIA") && !other.contains("LARP_CVV"));
        assert_no_banned(&other);
        let masked = of(None, WindowsUpload::Masked, Refusal::Driver("no entry point".into()));
        assert!(masked.contains("LARP_PC_RENDER_GPU_UPLOAD") && masked.contains("no entry point"));
        assert_no_banned(&masked);
        assert!(windows_build().is_some_and(|build| build > 0));
    }

    #[test]
    fn classify_native_status_is_fail_closed() {
        // Win11 24H2+ (26300) ReBAR OFF -> compat_only
        assert_eq!(classify_native_status(26300, false, false, 0, LITTLE, &[]), NativeStatus::CompatOnly);
        // Win11 23H2 (22631) NVAPI CVV > 256 MiB without Dev Mode -> ready
        assert_eq!(classify_native_status(22631, false, false, LITTLE + 1, 0, &[]), NativeStatus::Ready);
        // Win10/11 < 26080 with pci_bar_bytes > 256 MiB and !dev_mode_enabled -> dev_mode_needed
        assert_eq!(classify_native_status(19045, false, false, 0, LITTLE + 1, &[]), NativeStatus::DevModeNeeded);
        assert_eq!(classify_native_status(22631, false, false, 0, 8 << 30, &[]), NativeStatus::DevModeNeeded);
        // Same build with dev mode enabled but still no upload/CVV -> compat_only
        assert_eq!(classify_native_status(19045, true, false, 0, 8 << 30, &[]), NativeStatus::CompatOnly);
        // Non-empty can_lacks -> compat_only even with upload or large BAR
        assert_eq!(classify_native_status(26300, true, true, 8 << 30, 8 << 30, &["mesh shaders"]), NativeStatus::CompatOnly);
        assert_eq!(classify_native_status(19045, false, false, 0, 8 << 30, &["mesh shaders"]), NativeStatus::CompatOnly);
        // Error/missing values (0) -> compat_only
        assert_eq!(classify_native_status(0, false, false, 0, 0, &[]), NativeStatus::CompatOnly);
        assert_eq!(classify_native_status(0, false, false, 0, 8 << 30, &[]), NativeStatus::CompatOnly);
        assert_eq!(classify_native_status(26300, false, false, LITTLE, LITTLE, &[]), NativeStatus::CompatOnly);
        // Windows GPU_UPLOAD supported with empty can_lacks -> ready
        assert_eq!(classify_native_status(26300, false, true, 0, 0, &[]), NativeStatus::Ready);
    }

    #[test]
    fn compat_only_json_includes_fallback_luid_and_driver_version() {
        let json = compat_only_json(0, false, "Probe failed");
        assert!(json.contains("\"schema\":1"));
        assert!(json.contains("\"status\":\"compat_only\""));
        assert!(json.contains("\"adapterLuid\":\"0000000000000000\""));
        assert!(json.contains("\"driverVersion\":\"\""));
    }

    #[test]
    fn format_luid_outputs_16_lowercase_hex_digits() {
        assert_eq!(format_luid(0), "0000000000000000");
        assert_eq!(format_luid(0x0000_0001_0000_ab12), "000000010000ab12");
    }

    #[test]
    fn format_driver_version_handles_nvidia_non_nvidia_and_missing() {
        // 32.0.16.2147 -> NVIDIA 621.47
        let nv_umd = (32u64 << 48) | (16u64 << 16) | 2147u64;
        assert_eq!(format_driver_version(NVIDIA, Some(nv_umd)), "621.47");
        assert_eq!(
            format_driver_version(0x1002, Some(0x001f_0000_520a_1234)),
            "umd:001f0000520a1234"
        );
        assert_eq!(format_driver_version(NVIDIA, None), "");
        assert_eq!(format_driver_version(0x8086, None), "");
    }

    #[test]
    fn a_player_without_resizable_bar_is_told_what_to_do() {
        use WindowsUpload::*;
        // (As in the reports: an RTX 4060 on Windows 26300, and an RTX 3070 whose driver shows 224 MiB.)
        assert!(without_rebar(Some(26300), Missing, &Refusal::Status(-104)));
        assert!(without_rebar(Some(19045), Missing, &Refusal::Small(224 << 20)));
        assert!(without_rebar(Some(26100), Missing, &Refusal::OtherVendor));
        // An older Windows may be the reason, and the switches are the player's own.
        assert!(!without_rebar(Some(19045), Missing, &Refusal::Status(-104)) && !without_rebar(None, Missing, &Refusal::Status(-104)));
        assert!(!without_rebar(Some(26300), Masked, &Refusal::Status(-104)) && !without_rebar(Some(26300), QueryFailed(-1), &Refusal::Status(-104)));
        let text = turn_rebar_on(NVIDIA);
        let lower = text.to_lowercase();
        assert!(["CPU-visible GPU memory", ">256 MiB", "Direct Native", "RTX 20", "Classic Compatibility Engine"].iter().all(|part| text.contains(part)));
        assert!(
            !lower.contains("bios")
                && !lower.contains("vbios")
                && !lower.contains("firmware")
                && !lower.contains("above 4g")
                && !lower.contains("csm")
        );
        // One line: the launcher takes the reason from a line of the log.
        assert!([NVIDIA, 0x1002, 0x8086].iter().all(|&vendor| !turn_rebar_on(vendor).contains(['\n', '\r'])));
        assert!(!turn_rebar_on(0x1002).contains("NVIDIA"));
    }

    #[test]
    fn windows_order_decides_between_dedicated_cards() {
        let card = |name, vendor, vram, id| adapter(name, vendor, vram, 64 << 30, id);
        let amd = 0x1002;
        let cards = [
            card("NVIDIA GeForce RTX 5080", NVIDIA, 16 << 30, 1),
            card("NVIDIA GeForce RTX 3090", NVIDIA, 24 << 30, 2),
            card("AMD Radeon(TM) Graphics", amd, 485 << 20, 3),
        ];
        assert_eq!(order(&cards, None, None).unwrap(), [0, 1, 2]);
        let turned = [cards[1], cards[0], cards[2]];
        assert_eq!(order(&turned, None, None).unwrap(), [0, 1, 2]);
        // An integrated one still comes last, also where Windows has it first and it was given much memory.
        let large = card("AMD Radeon(TM) 780M", amd, 16 << 30, 4);
        assert_eq!(order(&[large, cards[2], cards[0], cards[1]], None, None).unwrap(), [2, 3, 0, 1]);
        // The number chosen in the menu goes before all of it.
        assert_eq!(order(&cards, Some(2), None).unwrap(), [1, 0, 2]);
    }

    #[test]
    fn the_selected_luid_survives_reordering_and_duplicate_model_names() {
        let id = luid(windows::Win32::Foundation::LUID { HighPart: -2, LowPart: 0x1234 });
        assert_eq!(format!("{id:016x}"), "fffffffe00001234");
        assert_eq!(parse_luid("FFFFFFFE00001234"), Ok(id));
        for bad in ["", "#2", "1", "000000000000000g", "+000000000000001", "00000000000000000"] {
            assert!(parse_luid(bad).is_err());
        }
        let card = |name, vram, id| adapter(name, NVIDIA, vram, 0, id);
        let mut cards = [card("integrated", 128 << 20, 1), card("RTX", 8 << 30, 2), card("RTX", 8 << 30, id), card("other", 4 << 30, 4)];
        assert_eq!(order(&cards, None, None).unwrap(), [1, 2, 3, 0]);
        assert_eq!(order(&cards, Some(2), None).unwrap(), [3, 1, 2, 0]);
        assert_eq!(order(&cards, Some(2), Some(id)).unwrap(), [2]);
        assert!(order(&cards, Some(1), Some(42)).unwrap_err().contains("no longer available"));
        // A preferred adapter that cannot draw must leave capable alternatives in the search.
        let capable = [false, false, true, false];
        let winner = order(&cards, Some(2), None).unwrap().into_iter().find(|&i| capable[i]);
        assert_eq!(winner.map(|i| luid(cards[i].1.AdapterLuid)), Some(id));
        cards.swap(1, 2);
        assert_eq!(order(&cards, Some(2), Some(id)).unwrap(), [1]);
    }
}

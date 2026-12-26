//! Native mod DLL/ASI loader and MFG Unlocker loader for `larp`.
//!
//! - `LARP_MFG_UNLOCKER=1` (or `true`/`on`) or `LARP_MFG_UNLOCKER_DLL=<path>`: enables the
//!   built-in native MFG unlocker (`2x`–`6x` on RTX 40 Ada / RTX 50 Blackwell) and also loads
//!   an external MFG Unlocker DLL (`winmm.dll` or `MFGUnlocker.dll`) before the D3D12 device or
//!   Streamline initializes when present (picking Streamline automatically if external proxy +
//!   Streamline files exist on RTX 30/20-series GPUs via `fg_choice`).
//! - Built-in `mods\` loader: loads every `.dll` / `.asi` in `<larp-root>\mods`, `<exe-dir>\mods`,
//!   and `%LOCALAPPDATA%\larp\mods` (deduplicated by filename). Set `LARP_NO_MODS=1` to disable.
//!   Non-proxy `.dll` and `.asi` plugins load after the title image is ready. When an optional
//!   delegated plugin host (`LARP_PLUGIN_HOST=<dll>`) loads successfully, it owns neighboring
//!   `.asi` plugins; if the host fails to load, larp still tries those plugins itself.
//! - A `winmm.dll` proxy beside `larp.exe`: `winmm.dll` is delay-loaded (`build.rs`), so it is
//!   loaded here, first, by its full path, instead of while Windows starts the process (the
//!   log and the run summary say which `winmm.dll` was loaded and from where).
//! - `LARP_HOST_NAME=<file name>` (`host_name`): the main module goes by that name while all of
//!   the above load, for mods that only start in a host program they know.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// Non-system `winmm.dll` proxy loaded beside `larp.exe` by [`load_winmm`].
static WINMM_PROXY: OnceLock<PathBuf> = OnceLock::new();

#[cfg(windows)]
fn without_load_dialogs<T>(load: impl FnOnce() -> Result<T, u32>) -> Result<T, u32> {
    use windows_sys::Win32::Foundation::GetLastError;
    use windows_sys::Win32::System::Diagnostics::Debug::{
        GetThreadErrorMode, SEM_FAILCRITICALERRORS, SEM_NOOPENFILEERRORBOX, SetThreadErrorMode,
    };

    struct RestoreErrorMode(u32);
    impl Drop for RestoreErrorMode {
        fn drop(&mut self) {
            // SAFETY: restore the mode saved on this thread by SetThreadErrorMode.
            unsafe { SetThreadErrorMode(self.0, std::ptr::null_mut()) };
        }
    }

    let mut previous = 0;
    // SAFETY: the flags are valid and the out pointer lives through the call.
    unsafe {
        let mode = GetThreadErrorMode() | SEM_FAILCRITICALERRORS | SEM_NOOPENFILEERRORBOX;
        if SetThreadErrorMode(mode, &mut previous) == 0 {
            return Err(GetLastError());
        }
    }
    let _restore = RestoreErrorMode(previous);
    load()
}

#[cfg(windows)]
fn load_library_wide(path: &[u16]) -> Result<windows_sys::Win32::Foundation::HMODULE, u32> {
    use windows_sys::Win32::Foundation::GetLastError;
    use windows_sys::Win32::System::LibraryLoader::{
        LOAD_LIBRARY_SEARCH_DEFAULT_DIRS, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LoadLibraryExW,
        LoadLibraryW,
    };

    assert_eq!(path.last(), Some(&0));
    let is_abs = path.len() >= 3 && (path[1] == b':' as u16 || (path[0] == b'\\' as u16 && path[1] == b'\\' as u16));
    without_load_dialogs(|| {
        // SAFETY: the UTF-16 name or path is NUL-terminated.
        let handle = if is_abs {
            let ex = unsafe {
                LoadLibraryExW(
                    path.as_ptr(),
                    std::ptr::null_mut(),
                    LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS,
                )
            };
            if ex.is_null() {
                unsafe { LoadLibraryW(path.as_ptr()) }
            } else {
                ex
            }
        } else {
            unsafe { LoadLibraryW(path.as_ptr()) }
        };
        if handle.is_null() {
            Err(unsafe { GetLastError() })
        } else {
            Ok(handle)
        }
    })
}

#[cfg(windows)]
fn load_library(path: &Path) -> Result<(), u32> {
    use std::os::windows::ffi::OsStrExt;

    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    load_library_wide(&wide).map(|_| ())
}

#[cfg(not(windows))]
fn load_library(_path: &Path) -> Result<(), u32> {
    Err(0)
}

/// Optional delegated plugin-host DLL filename (`LARP_PLUGIN_HOST=<name.dll>`).
fn configured_plugin_host() -> Option<String> {
    let raw = std::env::var("LARP_PLUGIN_HOST").ok()?;
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.contains(['/', '\\']) {
        return None;
    }
    Some(trimmed.to_ascii_lowercase())
}

/// Matches an XInput forwarding proxy that tries to bootstrap a delegated
/// plugin host early, using both UTF-16 marker literals so unrelated XInput
/// proxies keep their startup behavior.
fn contains_utf16le_ascii_icase(bytes: &[u8], needle: &str) -> bool {
    let want: Vec<u16> = needle
        .encode_utf16()
        .map(|u| if u < 128 { (u as u8).to_ascii_lowercase() as u16 } else { u })
        .collect();
    if want.is_empty() {
        return true;
    }
    let byte_len = want.len() * 2;
    bytes.windows(byte_len).any(|window| {
        want.iter().enumerate().all(|(i, &w)| {
            let u = u16::from_le_bytes([window[i * 2], window[i * 2 + 1]]);
            let folded = if u < 128 { (u as u8).to_ascii_lowercase() as u16 } else { u };
            folded == w
        })
    })
}

fn is_plugin_host_xinput_proxy(bytes: &[u8], host_dll: &str, loader_log: &str) -> bool {
    [loader_log, host_dll]
        .into_iter()
        .all(|text| contains_utf16le_ascii_icase(bytes, text))
}

/// Returns the reason host proxy DLLs (`xinput1_4.dll` and mod-host `winmm.dll`)
/// must be skipped, if either `LARP_NO_MODS=1` or `all-off.txt` is active.
fn host_proxy_skip_reason(env_off: bool, dirs: &[PathBuf]) -> Option<&'static str> {
    if env_off {
        Some("LARP_NO_MODS=1")
    } else if dirs.iter().any(|dir| larp_modman::is_all_off(dir)) {
        Some(larp_modman::OFF_MARKER)
    } else {
        None
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum XinputChoice {
    /// No local `xinput1_4.dll` proxy exists; leave delay-loading alone.
    Default,
    /// Load this local `xinput1_4.dll` proxy by full path.
    LoadProxy(PathBuf),
    /// Load Windows' system `xinput1_4.dll` instead of local proxy(ies).
    UseSystem {
        reason: Option<&'static str>,
        skipped_proxy: Option<PathBuf>,
    },
}

fn xinput_candidates(bin_dir: Option<&Path>, mod_dirs: &[PathBuf]) -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    let mut push_unique = |path: PathBuf| {
        if !candidates.contains(&path) {
            candidates.push(path);
        }
    };
    if let Some(bin) = bin_dir {
        push_unique(bin.join("xinput1_4.dll"));
    }
    for dir in mod_dirs {
        push_unique(dir.join("xinput1_4.dll"));
    }
    candidates
}

fn choose_xinput(
    bin_dir: Option<&Path>,
    mod_dirs: &[PathBuf],
    env_off: bool,
    plugin_host: Option<&str>,
    mut forwards_host: impl FnMut(&Path, &str) -> bool,
) -> XinputChoice {
    if let Some(reason) = host_proxy_skip_reason(env_off, mod_dirs) {
        if env_off {
            return XinputChoice::UseSystem {
                reason: Some(reason),
                skipped_proxy: None,
            };
        }
        let skipped_proxy = xinput_candidates(bin_dir, mod_dirs)
            .into_iter()
            .find(|p| p.is_file());
        return if skipped_proxy.is_some() {
            XinputChoice::UseSystem {
                reason: Some(reason),
                skipped_proxy,
            }
        } else {
            XinputChoice::Default
        };
    }

    let mut first_forwarder = None;
    for candidate in xinput_candidates(bin_dir, mod_dirs) {
        if !candidate.is_file() {
            continue;
        }
        if let Some(host) = plugin_host
            && forwards_host(&candidate, host)
        {
            if first_forwarder.is_none() {
                first_forwarder = Some(candidate);
            }
            continue;
        }
        return XinputChoice::LoadProxy(candidate);
    }

    if let Some(proxy) = first_forwarder {
        XinputChoice::UseSystem {
            reason: None,
            skipped_proxy: Some(proxy),
        }
    } else {
        XinputChoice::Default
    }
}

/// Select XInput while it is still delay-loaded. Probes both the exe folder and
/// `installed_mod_dirs()`, skips local `xinput1_4.dll` proxies under
/// `LARP_NO_MODS=1` or `all-off.txt`, and if a forwarding proxy would bootstrap
/// a configured plugin host early, loads system XInput instead and lets the
/// native plugin loader run after the title image is ready.
#[cfg(windows)]
pub(crate) fn load_xinput() -> anyhow::Result<()> {
    use anyhow::Context;
    use windows_sys::Win32::Foundation::GetLastError;
    use windows_sys::Win32::System::LibraryLoader::{LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};

    let exe = std::env::current_exe().ok();
    let bin_dir = exe.as_deref().and_then(Path::parent);
    let mod_dirs = installed_mod_dirs();
    let env_off = larp_modman::env_off();
    let plugin_host = configured_plugin_host();

    let load_system_xinput = || -> anyhow::Result<()> {
        let name: Vec<u16> = "xinput1_4.dll\0".encode_utf16().collect();
        without_load_dialogs(|| {
            // SAFETY: NUL-terminated name; System32 is the only directory searched.
            let handle = unsafe { LoadLibraryExW(name.as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32) };
            if handle.is_null() {
                Err(unsafe { GetLastError() })
            } else {
                Ok(())
            }
        })
        .map_err(|code| std::io::Error::from_raw_os_error(code as i32))
        .context("loading system XInput")
    };

    let choice = choose_xinput(
        bin_dir,
        &mod_dirs,
        env_off,
        plugin_host.as_deref(),
        |proxy, host| match std::fs::read(proxy) {
            Ok(bytes) => {
                let stem = Path::new(host).file_stem().and_then(|s| s.to_str()).unwrap_or(host);
                let log = format!("{stem}Loader.log");
                is_plugin_host_xinput_proxy(&bytes, host, &log)
            }
            Err(err) => {
                tracing::warn!(path = %proxy.display(), error = %err, "could not inspect xinput1_4.dll for plugin host markers");
                false
            }
        },
    );

    match choice {
        XinputChoice::Default => {}
        XinputChoice::LoadProxy(proxy) => {
            if let Err(code) = load_library(&proxy) {
                tracing::warn!(path = %proxy.display(), error = code, "XInput proxy failed to load");
            }
        }
        XinputChoice::UseSystem { reason, skipped_proxy } => {
            load_system_xinput()?;
            match (reason, skipped_proxy) {
                (Some(reason), Some(proxy)) => {
                    tracing::info!(path = %proxy.display(), reason, "skipping xinput1_4.dll proxy; using system XInput");
                }
                (Some(reason), None) => {
                    tracing::info!(reason, "skipping xinput1_4.dll proxy; using system XInput");
                }
                (None, Some(proxy)) => {
                    tracing::info!(path = %proxy.display(), "using system XInput and deferring plugin host to the native mod loader");
                }
                (None, None) => {
                    tracing::info!("using system XInput");
                }
            }
        }
    }
    Ok(())
}

#[cfg(not(windows))]
pub(crate) fn load_xinput() -> anyhow::Result<()> {
    Ok(())
}

/// Whether an external MFG Unlocker DLL was loaded.
#[allow(dead_code)]
pub fn winmm_proxy_loaded() -> bool {
    WINMM_PROXY.get().is_some()
}

pub fn mfg_loaded() -> bool {
    larp_hle::mfg::external_loaded()
}

/// Auto can use an available external proxy. On can also use the built-in path.
fn mfg_asked_with(has_external: bool, mode: larp_hle::mfg::Mode) -> bool {
    use larp_hle::mfg::Mode;
    mode == Mode::On || (mode == Mode::Auto && has_external)
}

fn auto_external_mfg_allowed(
    backend: Option<&str>,
    generator: Option<&str>,
    multiplier: Option<&str>,
    runtime_found: bool,
) -> bool {
    fn names(value: Option<&str>, tokens: &[&str]) -> bool {
        value.is_some_and(|value| tokens.iter().any(|token| value.trim().eq_ignore_ascii_case(token)))
    }

    runtime_found
        && !names(
            backend,
            &["ngx", "dlss_ngx", "native", "mvfg", "fsr", "xess", "off", "0", "false", "no"],
        )
        && !names(generator, &["fsr", "xess", "mvfg"])
        && !names(multiplier, &["off", "0", "1x"])
}

fn unlocker_yields_to_framewarp(framewarp: bool, explicit_dll: bool) -> bool {
    framewarp && !explicit_dll
}

fn proxy_stands_down_builtin(is_system: bool, external_loaded: bool) -> bool {
    !is_system && !external_loaded
}

fn winmm_beside_exe() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join("winmm.dll")))
}

/// Where an external MFG Unlocker DLL (`winmm.dll` or `MFGUnlocker.dll`) is
/// looked for, in order: `LARP_MFG_UNLOCKER_DLL` alone when set, else the
/// `mfg` folders, falling back to a `winmm.dll` proxy beside `larp.exe`.
fn mfg_candidates() -> Vec<PathBuf> {
    if let Some(explicit) = std::env::var_os("LARP_MFG_UNLOCKER_DLL")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
    {
        return vec![explicit];
    }
    let mut dirs = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(bin_dir) = exe.parent() {
            dirs.push(bin_dir.join("mfg"));
            if let Some(root) = bin_dir.parent() {
                dirs.push(root.join("mfg"));
            }
        }
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) {
        dirs.push(local.join("DukkanGames").join("Port").join("mfg"));
        dirs.push(local.join("DukkanGames").join("Port").join("mfg-unlocker"));
        dirs.push(local.join("larp").join("mfg"));
        dirs.push(local.join("larp").join("mfg-unlocker"));
    }
    let mut candidates: Vec<PathBuf> = dirs
        .into_iter()
        .flat_map(|dir| [dir.join("winmm.dll"), dir.join("MFGUnlocker.dll")])
        .collect();
    if let Some(beside) = winmm_beside_exe() {
        candidates.push(beside);
    }
    candidates
}

/// What MFG Unlocker needs that is not there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Missing {
    /// Streamline's files (`larp_hle::slfg::find_runtime`).
    Streamline,
    /// The unlocker's own `winmm.dll`.
    Proxy,
    Both,
}

/// What is done about the frame generation backend at the start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FgChoice {
    /// The Streamline backend is picked for the unlocker
    /// (`larp_hle::slfg::prefer`); else the backend is as without it.
    streamline: bool,
    /// What the one warning is of, if there is one.
    warn: Option<Missing>,
}

/// The frame generation backend with MFG Unlocker. The unlocker lets DLSS
/// frame generation through only once Streamline has started; on larp's own
/// NGX path it refuses every creation (`0xBAD00001`). So with the unlocker
/// asked for (`unlocker`), no backend named by the user (`backend_named`:
/// `LARP_FG_BACKEND` is set), Streamline's files found (`streamline`) and
/// the unlocker's `winmm.dll` found (`proxy`), Streamline is picked. A
/// backend the user named stands; without the unlocker nothing is done.
/// Whatever is missing is warned of once and the backend left as it was.
fn fg_choice(unlocker: bool, backend_named: bool, streamline: bool, proxy: bool) -> FgChoice {
    let leave = |warn| FgChoice { streamline: false, warn };
    if !unlocker {
        return leave(None);
    }
    if backend_named {
        // Streamline's own start says what it misses.
        return leave((!proxy).then_some(Missing::Proxy));
    }
    match (streamline, proxy) {
        (true, true) => FgChoice { streamline: true, warn: None },
        (false, true) => leave(Some(Missing::Streamline)),
        (true, false) => leave(Some(Missing::Proxy)),
        (false, false) => leave(Some(Missing::Both)),
    }
}

fn folders(paths: &[PathBuf]) -> String {
    let shown: Vec<String> = paths.iter().map(|p| p.display().to_string()).collect();
    if shown.is_empty() { "no folder".to_owned() } else { shown.join(", ") }
}

/// The one warning of [`fg_choice`]: each file missing, where it was looked
/// for and what follows, then what to do on a line of its own. `streamline` is what
/// `larp_hle::slfg::find_runtime` missed, `proxy` every path tried for the
/// unlocker's `winmm.dll`.
fn fg_warning(missing: Missing, streamline: Option<&larp_hle::slfg::MissingFile>, proxy: &[PathBuf]) -> String {
    let mut lines = Vec::new();
    if matches!(missing, Missing::Proxy | Missing::Both) {
        lines.push(format!(
            "MFG Unlocker: its winmm.dll was not found (looked for: {}), so it is not loaded",
            folders(proxy)
        ));
        lines.push("put it in the mfg folder beside larp.exe, or set LARP_MFG_UNLOCKER_DLL to the file".to_owned());
    }
    if matches!(missing, Missing::Streamline | Missing::Both) {
        let nowhere: &[PathBuf] = &[];
        let (file, searched) = streamline.map_or(("sl.interposer.dll", nowhere), |m| (m.file, m.searched.as_slice()));
        lines.push(format!(
            "MFG Unlocker: Streamline's {file} was not found (looked in: {}), so frame generation stays on the ngx \
             backend, where the unlocker refuses DLSS frame generation",
            folders(searched)
        ));
        lines.push(
            "put sl.interposer.dll, sl.common.dll, sl.dlss_g.dll, sl.reflex.dll and sl.pcl.dll in the streamline \
             folder beside larp.exe, or set LARP_STREAMLINE_DIR to their folder"
                .to_owned(),
        );
    }
    lines.join("\n  ")
}

fn should_use_builtin_unlocker(has_dll: bool, explicit_dll: bool, arch: larp_hle::mfg::Arch) -> bool {
    !has_dll && !explicit_dll && arch != larp_hle::mfg::Arch::AmpereTuring
}

/// Never auto-loads external `mfg\winmm.dll` on RTX 20/30 (`AmpereTuring`) when
/// `LARP_MFG_UNLOCKER` is unset/`auto`, avoiding `0xBAD00004` DLSS SR init failures
/// under Streamline. External DLL loading requires explicit `LARP_MFG_UNLOCKER=1|on|true`
/// or `LARP_MFG_UNLOCKER_DLL`.
fn should_load_external_mfg(
    explicit_dll: bool,
    mode: larp_hle::mfg::Mode,
    arch: larp_hle::mfg::Arch,
) -> bool {
    if arch == larp_hle::mfg::Arch::AmpereTuring && !explicit_dll && mode != larp_hle::mfg::Mode::On {
        return false;
    }
    mfg_asked_with(explicit_dll, mode)
}

fn builtin_mfg_arch(
    has_proxy: bool,
    explicit_dll: bool,
    probe: impl FnOnce() -> larp_hle::mfg::Arch,
) -> Option<larp_hle::mfg::Arch> {
    // An external proxy must load before a DXGI architecture probe.
    if has_proxy || explicit_dll {
        return None;
    }
    let arch = probe();
    should_use_builtin_unlocker(false, false, arch).then_some(arch)
}

/// Loads MFG Unlocker before D3D12 / Streamline initialization when
/// requested, and picks the frame generation backend it works with
/// ([`fg_choice`]). Returns true when the adjacent winmm candidate must
/// also be skipped by the ordinary WinMM loader.
fn load_mfg() -> bool {
    let explicit_dll = std::env::var_os("LARP_MFG_UNLOCKER_DLL").is_some_and(|v| !v.is_empty());
    let mode = larp_hle::mfg::mode();
    let searched = mfg_candidates();
    let dll = searched.iter().find(|p| p.is_file()).cloned();
    let beside_proxy = (!explicit_dll).then(|| WINMM_PROXY.get().cloned()).flatten();
    let has_proxy = dll.is_some() || beside_proxy.is_some();
    let adjacent = winmm_beside_exe().filter(|path| path.is_file());
    let same_path = |candidate: &Path, beside: &Path| {
        candidate
            .to_string_lossy()
            .eq_ignore_ascii_case(&beside.to_string_lossy())
            || (explicit_dll
                && std::fs::canonicalize(candidate)
                    .ok()
                    .zip(std::fs::canonicalize(beside).ok())
                    .is_some_and(|(a, b)| a == b))
    };
    let selected_adjacent = dll
        .as_deref()
        .zip(adjacent.as_deref())
        .is_some_and(|(candidate, beside)| same_path(candidate, beside));
    if !mfg_asked_with(has_proxy || explicit_dll, mode) {
        return explicit_dll && selected_adjacent;
    }
    if unlocker_yields_to_framewarp(larp_hle::framewarp::wanted(), explicit_dll) {
        tracing::warn!(
            "MFG Unlocker DLL not loaded because Reflex 2 Frame Warp requires the native host-paced presenter"
        );
        return selected_adjacent || (mode == larp_hle::mfg::Mode::Auto && adjacent.is_some());
    }
    if let Some(arch) = builtin_mfg_arch(has_proxy, explicit_dll, larp_hle::mfg::arch) {
        tracing::info!(
            ?arch,
            "LARP_MFG_UNLOCKER=1: built-in native MFG unlocker active (no external mfg\\winmm.dll needed on RTX 40/50)"
        );
        return false;
    }
    let backend = std::env::var("LARP_FG_BACKEND").ok();
    let backend_named = backend.as_deref().is_some_and(|v| !v.trim().is_empty());
    let streamline = larp_hle::slfg::find_runtime();
    if mode == larp_hle::mfg::Mode::Auto
        && !explicit_dll
        && !auto_external_mfg_allowed(
            backend.as_deref(),
            std::env::var("LARP_FRAME_GENERATOR").ok().as_deref(),
            std::env::var("LARP_FRAME_GENERATION").ok().as_deref(),
            streamline.is_ok(),
        )
    {
        return adjacent.is_some();
    }
    // Dukkan safety invariant: never auto-load external mfg\winmm.dll or beside-exe winmm.dll
    // on RTX 20/30 (AmpereTuring) under Mode::Auto without explicit LARP_MFG_UNLOCKER_DLL,
    // avoiding 0xBAD00004 DLSS SR init failures under Streamline.
    if has_proxy && !explicit_dll && mode == larp_hle::mfg::Mode::Auto {
        let arch = larp_hle::mfg::arch();
        if arch == larp_hle::mfg::Arch::AmpereTuring {
            tracing::info!(
                ?arch,
                "MFG Unlocker auto-load skipped on Ampere/Turing (RTX 20/30) to avoid 0xBAD00004; set LARP_MFG_UNLOCKER=1 or LARP_MFG_UNLOCKER_DLL to override"
            );
            return adjacent.is_some();
        }
    }
    let choice = fg_choice(true, backend_named, streamline.is_ok(), has_proxy);
    if let Some(missing) = choice.warn {
        tracing::warn!("{}", fg_warning(missing, streamline.as_ref().err(), &searched));
    }
    let already_loaded_beside = beside_proxy.as_ref().is_some_and(|proxy| {
        dll.as_ref().is_none_or(|d| {
            d.to_string_lossy()
                .eq_ignore_ascii_case(&proxy.to_string_lossy())
        })
    });
    if already_loaded_beside
        && let Some(proxy) = beside_proxy
    {
        larp_hle::mfg::set_external_loaded(true);
        if choice.streamline
            && let Ok(dir) = &streamline
        {
            larp_hle::slfg::prefer();
            tracing::info!(
                streamline = %dir.display(),
                "frame generation: Streamline backend picked for MFG Unlocker (LARP_FG_BACKEND is not set)"
            );
        }
        tracing::info!(
            path = %proxy.display(),
            "MFG Unlocker active via winmm.dll proxy already loaded beside larp.exe (Backspace opens its menu)"
        );
        eprintln!("MFG Unlocker active ({}). Backspace opens its menu.", proxy.display());
        warn_ampere_external_unlocker_dlss();
        return false;
    }
    let Some(dll) = dll else { return false };
    match load_library(&dll) {
        Ok(()) => {
            larp_hle::mfg::set_external_loaded(true);
            if choice.streamline
                && let Ok(dir) = &streamline
            {
                larp_hle::slfg::prefer();
                tracing::info!(
                    streamline = %dir.display(),
                    "frame generation: Streamline backend picked for MFG Unlocker (LARP_FG_BACKEND is not set)"
                );
            }
            tracing::info!(path = %dll.display(), "MFG Unlocker loaded (Backspace opens its menu)");
            eprintln!("MFG Unlocker loaded ({}). Backspace opens its menu.", dll.display());
            warn_ampere_external_unlocker_dlss();
        }
        Err(code) => {
            tracing::warn!(path = %dll.display(), error = code, "MFG Unlocker failed to load");
            eprintln!("MFG Unlocker did not load (Windows error {code}): running without it.");
        }
    }
    false
}

/// External MFG Unlocker detours NGX; on Ampere/Turing that often breaks larp's
/// direct DLSS SuperSampling init (`0xBAD00004`) while Streamline FG still works
/// (#818, #1080). Ada/Blackwell use the built-in unlocker path above and skip this.
fn warn_ampere_external_unlocker_dlss() {
    if !matches!(larp_hle::mfg::arch(), larp_hle::mfg::Arch::AmpereTuring) {
        return;
    }
    tracing::warn!(
        "MFG Unlocker (external): on RTX 20/30 the unlocker's NGX detours often make larp's DLSS \
         upscaler fail with 0xBAD00004; Streamline frame generation still works. For DLSS \
         SuperSampling, set mfg_unlocker = \"off\" and remove the unlocker's bin\\winmm.dll \
         if installed there (see #818 / #1080)."
    );
}

/// Installed mods in load order after global filename deduplication.
#[derive(Default)]
struct ModPlan {
    early: Vec<PathBuf>,
    late: DeferredMods,
    skipped: Vec<PathBuf>,
}

#[derive(Default)]
pub(crate) struct DeferredMods {
    arabic_kept: bool,
    off_marker: Option<PathBuf>,
    user: Vec<DeferredMod>,
    disabled: Vec<PathBuf>,
    env_off: bool,
}

enum DeferredMod {
    Library(PathBuf),
    PluginHost { dll: PathBuf, plugins: Vec<PathBuf> },
}

#[derive(Debug, PartialEq, Eq)]
enum ModEvent {
    Loaded(PathBuf),
    Failed(PathBuf, u32),
    LeftToHost { asi: PathBuf, host: PathBuf },
    Disabled(PathBuf),
    AllOff { marker: PathBuf, arabic_kept: bool },
    EnvOff,
    Summary { loaded: usize, failed: usize, disabled: usize },
}

fn has_ext(path: &Path, ext: &str) -> bool {
    path.extension().is_some_and(|value| value.eq_ignore_ascii_case(ext))
}

const XINPUT_PROXIES: [&str; 6] = [
    "xinput1_1.dll",
    "xinput1_2.dll",
    "xinput1_3.dll",
    "xinput1_4.dll",
    "xinput9_1_0.dll",
    "xinputuap.dll",
];

const OTHER_PROXIES: [&str; 14] = [
    "dxgi.dll",
    "d3d9.dll",
    "d3d11.dll",
    "d3d12.dll",
    "dinput8.dll",
    "winmm.dll",
    "version.dll",
    "winhttp.dll",
    "dsound.dll",
    "mfgunlocker.dll",
    "nvngx.dll",
    "nvngx_dlss.dll",
    "nvngx_dlssd.dll",
    "nvngx_dlssg.dll",
];

fn is_xinput_proxy(name: &str) -> bool {
    XINPUT_PROXIES.contains(&name)
}

fn is_proxy_dll(name: &str) -> bool {
    is_xinput_proxy(name) || OTHER_PROXIES.contains(&name)
}

fn is_plugin_host_forwarder(path: &Path, host_dll: Option<&str>) -> bool {
    let Some(host) = host_dll else { return false };
    let stem = Path::new(host).file_stem().and_then(|s| s.to_str()).unwrap_or(host);
    let log = format!("{stem}Loader.log");
    std::fs::read(path).is_ok_and(|bytes| is_plugin_host_xinput_proxy(&bytes, host, &log))
}

const ARABIC_FULL_DLL: &str = "gta6_arabic_fr.dll";
const ARABIC_SUBS_DLL: &str = "gta6_arabic_subs.dll";

fn is_reparse_or_symlink(meta: &std::fs::Metadata) -> bool {
    if meta.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        if (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
            return true;
        }
    }
    false
}

/// Validates an explicit `LARP_ARABIC_DLL` path for the `LARP_NO_MODS=1` fast path.
/// Rejects empty values, symlinks/reparse points (on file or parent directory),
/// non-files, and any filename other than `gta6_arabic_fr.dll` or `gta6_arabic_subs.dll`.
fn validate_arabic_dll_path(raw: &std::ffi::OsStr) -> Option<PathBuf> {
    if raw.is_empty() {
        return None;
    }
    let path = Path::new(raw);
    let file_meta = std::fs::symlink_metadata(path).ok()?;
    if is_reparse_or_symlink(&file_meta) || !file_meta.is_file() {
        return None;
    }
    let parent = path.parent()?;
    if !parent.as_os_str().is_empty() {
        let parent_meta = std::fs::symlink_metadata(parent).ok()?;
        if is_reparse_or_symlink(&parent_meta) {
            return None;
        }
    }
    let canonical = std::fs::canonicalize(path).ok()?;
    let name = canonical.file_name()?.to_str()?;
    if !(name.eq_ignore_ascii_case(ARABIC_FULL_DLL) || name.eq_ignore_ascii_case(ARABIC_SUBS_DLL)) {
        return None;
    }
    Some(canonical)
}

fn plan_env_off(arabic_dll: Option<&std::ffi::OsStr>) -> ModPlan {
    let mut plan = ModPlan::default();
    if let Some(raw) = arabic_dll.filter(|v| !v.is_empty()) {
        if let Some(validated) = validate_arabic_dll_path(raw) {
            plan.early.push(validated);
            plan.late.arabic_kept = true;
        } else {
            tracing::warn!(path = %Path::new(raw).display(), "ignoring invalid LARP_ARABIC_DLL under LARP_NO_MODS=1");
        }
    }
    plan
}

#[derive(Default)]
struct FolderInput {
    arabic: Vec<PathBuf>,
    user: Vec<PathBuf>,
    disabled: Vec<PathBuf>,
}

fn plan_mods_with(
    folders: impl IntoIterator<Item = Vec<PathBuf>>,
    plugin_host: Option<&str>,
    forwards_host: impl Fn(&Path) -> bool,
) -> ModPlan {
    let inputs = folders.into_iter().map(|mut files| {
        files.sort();
        FolderInput {
            arabic: Vec::new(),
            user: files,
            disabled: Vec::new(),
        }
    });
    plan_mod_inputs(inputs, None, false, plugin_host, forwards_host)
}

fn plan_mod_inputs(
    folders: impl IntoIterator<Item = FolderInput>,
    off_marker: Option<PathBuf>,
    env_off: bool,
    plugin_host: Option<&str>,
    forwards_host: impl Fn(&Path) -> bool,
) -> ModPlan {
    let mut plan = ModPlan::default();
    if env_off {
        plan.late.env_off = true;
        return plan;
    }

    let mut folder_list = Vec::new();
    let mut arabic_candidates: Vec<(PathBuf, String)> = Vec::new();
    let mut seen_arabic_names = HashSet::new();
    for input in folders {
        for path in &input.arabic {
            if let Some(name) = path.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase())
                && seen_arabic_names.insert(name.clone())
            {
                arabic_candidates.push((path.clone(), name));
            }
        }
        folder_list.push(input);
    }

    // Strict Arabic DLL mutual exclusion: NEVER load both gta6_arabic_fr.dll and
    // gta6_arabic_subs.dll simultaneously. Prefer Full Arabic (gta6_arabic_fr.dll).
    if !arabic_candidates.is_empty() {
        let chosen_idx = arabic_candidates
            .iter()
            .position(|(_, name)| name == ARABIC_FULL_DLL)
            .unwrap_or(0);
        let chosen = arabic_candidates[chosen_idx].0.clone();
        for (idx, (path, _)) in arabic_candidates.iter().enumerate() {
            if idx != chosen_idx {
                tracing::warn!(
                    skipped = %path.display(),
                    active = %chosen.display(),
                    "skipping secondary Arabic localization DLL; only one Arabic DLL may load at a time"
                );
            }
        }
        // Arabic localization DLLs install LdrRegisterDllNotification in DllMain to
        // hook larp-image-* before entry execution, so the active one must load before larp_loader::load.
        plan.early.push(chosen);
        plan.late.arabic_kept = true;
    }

    if let Some(marker) = off_marker {
        plan.late.off_marker = Some(marker);
        return plan;
    }

    let mut seen_user = HashSet::new();
    for input in folder_list {
        plan.late.disabled.extend(input.disabled);
        let unique: Vec<_> = input
            .user
            .into_iter()
            .filter_map(|path| {
                let name = path.file_name()?.to_string_lossy().to_ascii_lowercase();
                if larp_modman::is_arabic_managed(&name) {
                    return None;
                }
                if is_xinput_proxy(&name) && forwards_host(&path) {
                    plan.skipped.push(path);
                    return None;
                }
                seen_user.insert(name.clone()).then_some((path, name))
            })
            .collect();

        let effective_host: Option<String> = plugin_host
            .and_then(|h| {
                unique
                    .iter()
                    .any(|(_, name)| name == h)
                    .then(|| h.to_owned())
            })
            .or_else(|| {
                unique
                    .iter()
                    .find(|(_, name)| {
                        larp_modman::ASI_HOSTS
                            .iter()
                            .any(|host| host.eq_ignore_ascii_case(name))
                    })
                    .map(|(_, name)| name.clone())
            });

        if let Some(host_name) = effective_host {
            let mut host_path = None;
            let mut asi_plugins = Vec::new();
            let mut remaining_dlls = Vec::new();
            for (path, name) in unique {
                if name == host_name {
                    host_path = Some(path);
                } else if larp_modman::ASI_HOSTS
                    .iter()
                    .any(|host| host.eq_ignore_ascii_case(&name))
                {
                    tracing::warn!(
                        skipped = %path.display(),
                        active_host = %host_name,
                        "skipping secondary ASI plugin host to avoid double-loading plugins"
                    );
                    plan.skipped.push(path);
                } else if has_ext(&path, "asi") {
                    asi_plugins.push(path);
                } else if is_proxy_dll(&name) {
                    plan.early.push(path);
                } else {
                    remaining_dlls.push(path);
                }
            }
            if let Some(dll) = host_path {
                plan.late.user.push(DeferredMod::PluginHost {
                    dll,
                    plugins: asi_plugins,
                });
            }
            for dll in remaining_dlls {
                plan.late.user.push(DeferredMod::Library(dll));
            }
        } else {
            for (path, name) in unique {
                if is_proxy_dll(&name) {
                    plan.early.push(path);
                } else {
                    plan.late.user.push(DeferredMod::Library(path));
                }
            }
        }
    }
    plan
}

/// Skip macOS AppleDouble sidecars before looking at the extension.
fn is_mod_file(path: &Path) -> bool {
    path.file_name().is_some_and(|name| !name.as_encoded_bytes().starts_with(b"._")) && path.is_file()
}

/// If the exe folder itself holds a configured plugin host, only scan it and adjacent ASIs.
fn bin_plugin_host_files(bin_dir: &Path, host_dll: &str) -> Option<Vec<PathBuf>> {
    let entries: Vec<PathBuf> = std::fs::read_dir(bin_dir)
        .ok()?
        .flatten()
        .map(|entry| entry.path())
        .filter(|p| is_mod_file(p))
        .collect();
    let has_host = entries
        .iter()
        .any(|p| p.file_name().is_some_and(|n| n.eq_ignore_ascii_case(host_dll)));
    if !has_host {
        return None;
    }
    Some(
        entries
            .into_iter()
            .filter(|p| {
                p.file_name().is_some_and(|n| n.eq_ignore_ascii_case(host_dll))
                    || has_ext(p, "asi")
            })
            .collect(),
    )
}

fn error_meaning(code: u32) -> Option<&'static str> {
    match code {
        126 => Some("a DLL it depends on was not found"),
        127 => Some("a function it needs is missing from a DLL it depends on"),
        193 => Some("not a valid 64-bit Windows DLL"),
        _ => None,
    }
}

fn file_stem(path: &Path) -> String {
    path.file_stem()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn report(event: ModEvent) {
    match event {
        ModEvent::EnvOff => {
            tracing::info!("mods: skipped (LARP_NO_MODS=1)");
        }
        ModEvent::AllOff { marker, arabic_kept } => {
            if arabic_kept {
                tracing::info!(
                    marker = %marker.display(),
                    "mods: user mods disabled via all-off.txt (Arabic kept active)"
                );
                eprintln!(
                    "mods: user mods disabled via all-off.txt ({}; Arabic kept active).",
                    marker.display()
                );
            } else {
                tracing::info!(marker = %marker.display(), "mods: off");
                eprintln!("mods: off ({} exists)", marker.display());
            }
        }
        ModEvent::Loaded(dll) => {
            let name = file_stem(&dll);
            tracing::info!(mod_name = %name, path = %dll.display(), "mod loaded");
            eprintln!("Mod {name} loaded ({}).", dll.display());
        }
        ModEvent::Failed(dll, code) => {
            let name = file_stem(&dll);
            let meaning = error_meaning(code)
                .map(|m| format!(": {m}"))
                .unwrap_or_default();
            tracing::warn!(mod_name = %name, path = %dll.display(), error = code, "mod failed to load");
            eprintln!("Mod {name} did not load (Windows error {code}{meaning}): running without it.");
        }
        ModEvent::LeftToHost { asi, host } => {
            let name = file_stem(&asi);
            let host_file = host.file_name().unwrap_or_default().to_string_lossy();
            tracing::info!(
                mod_name = %name,
                path = %asi.display(),
                host = %host.display(),
                "mod left to its plugin host"
            );
            eprintln!("Mod {name}: left to {host_file}, which loads the .asi files beside it.");
        }
        ModEvent::Disabled(dll) => {
            let name = file_stem(&dll);
            tracing::info!(mod_name = %name, path = %dll.display(), "mod skipped (disabled)");
            eprintln!("Mod {name}: skipped (disabled).");
        }
        ModEvent::Summary { loaded, failed, disabled } => {
            tracing::info!(loaded, failed, disabled, "mods summary");
            eprintln!("mods: {loaded} loaded, {failed} failed, {disabled} disabled");
        }
    }
}

fn load_mod(path: &Path) -> bool {
    match load_library(path) {
        Ok(()) => {
            report(ModEvent::Loaded(path.to_path_buf()));
            true
        }
        Err(code) => {
            report(ModEvent::Failed(path.to_path_buf(), code));
            false
        }
    }
}

const EXTERNAL_ACHIEVEMENT_DLLS: &[&str] = &[
    "achievements.dll",
    "achievements-with-graphics.dll",
    "local_achievements.dll",
    "vicetrack.dll",
    "rage9_ach_notifier.dll",
    "meritline.dll",
];

fn is_external_achievement_dll(path: &Path) -> bool {
    path.file_name().is_some_and(|name| {
        EXTERNAL_ACHIEVEMENT_DLLS
            .iter()
            .any(|known| name.eq_ignore_ascii_case(known))
    })
}

fn detect_external_achievement_mod(plan: &ModPlan) -> Option<String> {
    for path in &plan.early {
        if is_external_achievement_dll(path) {
            return path.file_name().map(|n| n.to_string_lossy().into_owned());
        }
    }
    for module in &plan.late.user {
        match module {
            DeferredMod::Library(path) => {
                if is_external_achievement_dll(path) {
                    return path.file_name().map(|n| n.to_string_lossy().into_owned());
                }
            }
            DeferredMod::PluginHost { dll, plugins } => {
                for path in std::iter::once(dll).chain(plugins.iter()) {
                    if is_external_achievement_dll(path) {
                        return path.file_name().map(|n| n.to_string_lossy().into_owned());
                    }
                }
            }
        }
    }
    None
}

impl DeferredMods {
    pub(crate) fn contains_library(&self, name: &str) -> bool {
        self.user.iter().any(|module| {
            let path = match module {
                DeferredMod::Library(path) | DeferredMod::PluginHost { dll: path, .. } => path,
            };
            path.file_name().is_some_and(|filename| filename.eq_ignore_ascii_case(name))
        })
    }

    #[cfg(test)]
    fn load_with(&self, mut load: impl FnMut(&Path) -> bool) {
        self.load_with_events(
            |path| if load(path) { Ok(()) } else { Err(126) },
            |_| {},
        );
    }

    fn load_with_events(&self, mut load: impl FnMut(&Path) -> Result<(), u32>, mut event: impl FnMut(ModEvent)) {
        if self.env_off {
            event(ModEvent::EnvOff);
            return;
        }
        let (mut loaded, mut failed, mut left, mut disabled) = (0usize, 0usize, 0usize, 0usize);
        let mut try_load = |path: &Path, event: &mut dyn FnMut(ModEvent)| -> bool {
            tracing::info!(path = %path.display(), "loading user mod");
            match load(path) {
                Ok(()) => {
                    loaded += 1;
                    event(ModEvent::Loaded(path.to_path_buf()));
                    true
                }
                Err(code) => {
                    failed += 1;
                    event(ModEvent::Failed(path.to_path_buf(), code));
                    false
                }
            }
        };

        if let Some(marker) = &self.off_marker {
            event(ModEvent::AllOff {
                marker: marker.clone(),
                arabic_kept: self.arabic_kept,
            });
            return;
        }

        for module in &self.user {
            match module {
                DeferredMod::Library(path) => {
                    try_load(path, &mut event);
                }
                DeferredMod::PluginHost { dll, plugins } => {
                    let host_ok = try_load(dll, &mut event);
                    for plugin in plugins {
                        if host_ok {
                            left += 1;
                            event(ModEvent::LeftToHost {
                                asi: plugin.clone(),
                                host: dll.clone(),
                            });
                        } else {
                            try_load(plugin, &mut event);
                        }
                    }
                }
            }
        }

        for path in &self.disabled {
            disabled += 1;
            event(ModEvent::Disabled(path.clone()));
        }

        if loaded + failed + left + disabled > 0 {
            event(ModEvent::Summary {
                loaded,
                failed,
                disabled,
            });
        }
    }

    /// Load user mods after image writes, preserving host alias.
    pub(crate) fn load(self) {
        let has_work = self.env_off
            || self.off_marker.is_some()
            || !self.user.is_empty()
            || !self.disabled.is_empty();
        if has_work {
            let _host = crate::host_name::apply();
            self.load_with_events(load_library, report);
        }
    }
}

fn only_mods_dir_flag(raw: Option<&str>) -> bool {
    raw.is_some_and(|v| {
        let trimmed = v.trim();
        trimmed == "1"
            || trimmed.eq_ignore_ascii_case("true")
            || trimmed.eq_ignore_ascii_case("on")
    })
}

fn mod_dirs_from(
    env_mods_dir: Option<PathBuf>,
    bin_dir: Option<&Path>,
    local_appdata: Option<PathBuf>,
    only_env_mods_dir: bool,
) -> Vec<PathBuf> {
    let env_dir = env_mods_dir.filter(|p| !p.as_os_str().is_empty());
    if only_env_mods_dir {
        return env_dir.into_iter().collect();
    }
    let mut dirs = Vec::new();
    let mut push_unique = |dir: PathBuf| {
        if !dirs.contains(&dir) {
            dirs.push(dir);
        }
    };
    if let Some(dir) = env_dir {
        push_unique(dir);
    }
    if let Some(bin) = bin_dir {
        push_unique(bin.join("mods"));
        if let Some(root) = bin.parent() {
            push_unique(root.join("mods"));
        }
    }
    if let Some(local) = local_appdata {
        push_unique(local.join("DukkanGames").join("Port").join("mods"));
        push_unique(local.join("larp").join("mods"));
    }
    dirs
}

fn installed_mod_dirs() -> Vec<PathBuf> {
    let exe = std::env::current_exe().ok();
    let bin_dir = exe.as_deref().and_then(Path::parent);
    let only_env = only_mods_dir_flag(std::env::var("LARP_ONLY_MODS_DIR").ok().as_deref());
    mod_dirs_from(
        std::env::var("LARP_MODS_DIR").ok().and_then(|raw| {
            let trimmed = raw.trim();
            let unquoted = trimmed
                .strip_prefix('"')
                .and_then(|s| s.strip_suffix('"'))
                .unwrap_or(trimmed)
                .trim();
            (!unquoted.is_empty()).then(|| PathBuf::from(unquoted))
        }),
        bin_dir,
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from),
        only_env,
    )
}

fn plan_from_dirs(
    dirs: &[PathBuf],
    bin_dir: Option<&Path>,
    env_off: bool,
    plugin_host: Option<&str>,
    forwards_host: impl Fn(&Path) -> bool,
) -> ModPlan {
    if env_off {
        return ModPlan {
            early: Vec::new(),
            late: DeferredMods {
                env_off: true,
                ..Default::default()
            },
            skipped: Vec::new(),
        };
    }

    let off_marker = dirs
        .iter()
        .find(|dir| larp_modman::is_all_off(dir))
        .map(|dir| dir.join(larp_modman::OFF_MARKER));

    let mut inputs: Vec<FolderInput> = dirs
        .iter()
        .map(|dir| {
            let arabic = larp_modman::active_arabic_mods(dir).unwrap_or_default();
            let user = larp_modman::resolve_load_order(dir).unwrap_or_default();
            let mut disabled = larp_modman::mod_files(&dir.join(larp_modman::DISABLED_DIR))
                .unwrap_or_default();
            disabled.sort();
            FolderInput {
                arabic,
                user,
                disabled,
            }
        })
        .collect();

    if let (Some(bin), Some(host_dll)) = (bin_dir, plugin_host) {
        let already_has_host = inputs.iter().any(|input| {
            input.user.iter().any(|p| {
                p.file_name()
                    .is_some_and(|n| n.eq_ignore_ascii_case(host_dll))
            })
        });
        if !already_has_host
            && let Some(beside) = bin_plugin_host_files(bin, host_dll)
        {
            inputs.push(FolderInput {
                arabic: Vec::new(),
                user: beside,
                disabled: Vec::new(),
            });
        }
    }

    plan_mod_inputs(inputs, off_marker, false, plugin_host, forwards_host)
}

fn plan_installed_mods() -> ModPlan {
    if larp_modman::env_off() {
        let arabic = std::env::var_os("LARP_ARABIC_DLL");
        return plan_env_off(arabic.as_deref());
    }
    let exe = std::env::current_exe().ok();
    let bin_dir = exe.as_deref().and_then(Path::parent);
    let dirs = installed_mod_dirs();
    let host = configured_plugin_host();
    plan_from_dirs(
        &dirs,
        bin_dir,
        false,
        host.as_deref(),
        |p| is_plugin_host_forwarder(p, host.as_deref()),
    )
}

/// Load early proxies and mods under the host alias. Return title patching mods
/// for the post-map phase, then restore the real host name.
pub(crate) fn load_early(host: crate::host_name::Guard) -> DeferredMods {
    let skip_adjacent_winmm = load_mfg();
    load_winmm(host.shown_as(), skip_adjacent_winmm);
    let plan = plan_installed_mods();
    if let Some(mod_dll) = detect_external_achievement_mod(&plan) {
        tracing::info!(
            mod_dll = %mod_dll,
            "external achievement mod detected; built-in toasts and chime yield under toasts=auto while local tracking stays active"
        );
        larp_hle::achievements::set_external_mod_detected(Some(mod_dll));
    } else {
        larp_hle::achievements::set_external_mod_detected(None);
    }
    for path in &plan.skipped {
        tracing::info!(path = %path.display(), "skipping the plugin-host XInput forwarder; the native plugin loader starts it");
    }
    for path in &plan.early {
        load_mod(path);
    }
    drop(host);
    plan.late
}

/// Loads (or finds) `winmm.dll` and says which one it is: the proxy beside
/// `larp.exe`, loaded by its full path, or Windows' own. Skips loading if
/// an external MFG Unlocker already loaded.
#[cfg(windows)]
fn load_winmm(host_name: Option<&str>, skip_adjacent: bool) {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::System::LibraryLoader::{
        GetModuleFileNameW, GetModuleHandleW, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
    };
    use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;

    if larp_hle::mfg::external_loaded() {
        let name: Vec<u16> = "winmm.dll\0".encode_utf16().collect();
        // SAFETY: NUL-terminated name.
        let module = unsafe { GetModuleHandleW(name.as_ptr()) };
        if !module.is_null() {
            let mut path = [0u16; 520];
            // SAFETY: our own buffer and its length.
            let n = unsafe { GetModuleFileNameW(module, path.as_mut_ptr(), path.len() as u32) };
            let path = String::from_utf16_lossy(&path[..n as usize]);
            let host = host_name.map_or("real name".to_owned(), |n| format!("shown as {n}"));
            tracing::info!(path = %path, host = %host, "winmm.dll already loaded by MFG Unlocker");
            println!("mods           winmm.dll: {path} (MFG Unlocker, already loaded); program {host} while it loaded");
        } else {
            tracing::debug!("mods: skipping load_winmm (external MFG Unlocker already active)");
        }
        return;
    }

    let skip_reason = if larp_modman::env_off() {
        Some("LARP_NO_MODS=1")
    } else {
        host_proxy_skip_reason(false, &installed_mod_dirs())
    };
    if let Some(reason) = skip_reason {
        let name: Vec<u16> = "winmm.dll\0".encode_utf16().collect();
        // SAFETY: NUL-terminated name.
        let module = unsafe { GetModuleHandleW(name.as_ptr()) };
        if module.is_null() {
            let _ = without_load_dialogs(|| {
                // SAFETY: NUL-terminated name; System32 is the only directory searched.
                let handle = unsafe {
                    LoadLibraryExW(name.as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32)
                };
                if handle.is_null() {
                    Err(unsafe { windows_sys::Win32::Foundation::GetLastError() })
                } else {
                    Ok(handle)
                }
            });
        }
        tracing::info!(reason, "mods: skipping mod-host winmm.dll proxy; using system winmm.dll");
        return;
    }

    fn wide(s: &std::ffi::OsStr) -> Vec<u16> {
        s.encode_wide().chain(Some(0)).collect()
    }
    let beside = winmm_beside_exe().filter(|p| p.is_file());
    let name = wide("winmm.dll".as_ref());
    // SAFETY: NUL-terminated name.
    let mut module = unsafe { GetModuleHandleW(name.as_ptr()) };
    let already = !module.is_null();
    if module.is_null() {
        if skip_adjacent {
            // SAFETY: NUL-terminated name; System32 is the only directory searched.
            module = unsafe { LoadLibraryExW(name.as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32) };
        } else {
            let target = beside.as_ref().map_or(name.clone(), |p| wide(p.as_os_str()));
            module = load_library_wide(&target).unwrap_or(std::ptr::null_mut());
        }
    }
    if module.is_null() {
        tracing::warn!("winmm.dll did not load");
        eprintln!("mods: winmm.dll did not load.");
        return;
    }
    let mut path = [0u16; 520];
    // SAFETY: our own buffer and its length.
    let n = unsafe { GetModuleFileNameW(module, path.as_mut_ptr(), path.len() as u32) };
    let path = String::from_utf16_lossy(&path[..n as usize]);
    let mut system = vec![0u16; 260];
    // SAFETY: our own buffer and its length.
    let mut sys_n = unsafe { GetSystemDirectoryW(system.as_mut_ptr(), system.len() as u32) };
    if (sys_n as usize) >= system.len() {
        system.resize(sys_n as usize + 1, 0);
        // SAFETY: resized to required length including NUL.
        sys_n = unsafe { GetSystemDirectoryW(system.as_mut_ptr(), system.len() as u32) };
    }
    let is_system = if sys_n > 0 && (sys_n as usize) < system.len() {
        let mut sys_dir = String::from_utf16_lossy(&system[..sys_n as usize]).to_ascii_lowercase();
        if !sys_dir.ends_with('\\') {
            sys_dir.push('\\');
        }
        path.to_ascii_lowercase().starts_with(&sys_dir)
    } else {
        tracing::warn!(code = sys_n, "GetSystemDirectoryW failed while classifying winmm.dll");
        false
    };
    if !is_system {
        let _ = WINMM_PROXY.set(PathBuf::from(&path));
    }
    if proxy_stands_down_builtin(is_system, larp_hle::mfg::external_loaded()) {
        larp_hle::mfg::set_winmm_proxy_loaded(true);
    }
    let kind = if is_system { "Windows' own" } else { "proxy beside engine" };
    let when = if already { "already loaded at startup" } else { "loaded now" };
    let host = host_name.map_or("real name".to_owned(), |n| format!("shown as {n}"));
    tracing::info!(path = %path, kind, when, host = %host, "winmm.dll");
    println!("mods           winmm.dll: {path} ({kind}, {when}); program {host} while it loaded");
    if !is_system && !mfg_asked_with(true, larp_hle::mfg::mode()) {
        tracing::info!(
            "if this winmm.dll is MFG Unlocker, enable F10 -> Start -> MFG Unlocker (or LARP_MFG_UNLOCKER=1) and place Streamline DLLs in bin\\streamline\\; the built-in RTX 40 unlocker stays off beside it"
        );
    }
    if skip_adjacent && is_system {
        tracing::info!("using system winmm.dll after declining the adjacent MFG Unlocker candidate");
    } else if skip_adjacent {
        tracing::warn!("a non-system winmm.dll was already loaded when the adjacent MFG Unlocker candidate was declined");
    } else if is_system && beside.is_some() {
        tracing::warn!("a winmm.dll beside DukkanGamesEngine.exe exists, but Windows' own is the one loaded");
        println!("mods           winmm.dll beside DukkanGamesEngine.exe NOT in use: Windows' own was loaded first");
    }
}

#[cfg(not(windows))]
fn load_winmm(_host_name: Option<&str>, _skip_adjacent: bool) {}

pub(crate) fn run_cli(dir: Option<PathBuf>, action: crate::ModsAction) -> anyhow::Result<()> {
    use anyhow::Context;
    let mods_dir = match dir {
        Some(dir) => dir,
        None => std::env::current_exe()
            .context("locating DukkanGamesEngine.exe")?
            .parent()
            .context("resolving engine directory")?
            .join("mods"),
    };
    let mut stdout = std::io::stdout().lock();
    run_cli_with(&mods_dir, action, larp_modman::env_off(), &mut stdout)
}

fn run_cli_with(
    dir: &Path,
    action: crate::ModsAction,
    env_off: bool,
    out: &mut dyn std::io::Write,
) -> anyhow::Result<()> {
    use crate::ModsAction;
    match action {
        ModsAction::List => {
            let mods = larp_modman::list(dir)?;
            writeln!(out, "Mods folder: {}", dir.display())?;
            if larp_modman::is_all_off(dir) {
                writeln!(out, "All user mods are OFF ({}).", larp_modman::OFF_MARKER)?;
            }
            if env_off {
                writeln!(out, "All mods are OFF here (LARP_NO_MODS=1).")?;
            }
            if mods.is_empty() {
                writeln!(out, "No mods.")?;
                return Ok(());
            }
            writeln!(
                out,
                "{:>3}  {:<10}  {:<4}  {:>10}  name",
                "#", "state", "kind", "bytes"
            )?;
            for m in mods {
                let pos = match (m.managed_by, m.position) {
                    (Some(larp_modman::ManagedOwner::ArabicLocalization), _) => "ar".to_owned(),
                    (None, Some(p)) => p.to_string(),
                    (None, None) => "-".to_owned(),
                };
                let state = if m.managed_by.is_some() {
                    "arabic"
                } else if m.enabled {
                    "enabled"
                } else {
                    "disabled"
                };
                writeln!(
                    out,
                    "{pos:>3}  {state:<10}  {:<4}  {:>10}  {}",
                    m.kind.as_str(),
                    m.size,
                    m.name
                )?;
            }
        }
        ModsAction::Enable { name } => {
            larp_modman::enable(dir, &name)?;
            writeln!(out, "{name} is enabled.")?;
        }
        ModsAction::Disable { name } => {
            larp_modman::disable(dir, &name)?;
            writeln!(out, "{name} is disabled.")?;
        }
        ModsAction::Add { file, overwrite } => match larp_modman::add(dir, &file, overwrite) {
            Ok(path) => {
                writeln!(
                    out,
                    "Added {}.\nMods are native code with full access to your PC. Only install mods from sources you trust.",
                    path.display()
                )?;
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                anyhow::bail!("{error}. Add --overwrite to replace it.");
            }
            Err(error) => return Err(error.into()),
        },
        ModsAction::Remove { name } => {
            larp_modman::remove(dir, &name)?;
            writeln!(out, "Moved {name} to {}.", larp_modman::REMOVED_DIR)?;
        }
        ModsAction::Order { name, position } => {
            larp_modman::set_order(dir, &name, position)?;
            run_cli_with(dir, ModsAction::List, env_off, out)?;
        }
        ModsAction::Off => {
            larp_modman::set_all_off(dir, true)?;
            writeln!(out, "All user mods are off (Arabic localization stays active).")?;
        }
        ModsAction::On => {
            larp_modman::set_all_off(dir, false)?;
            writeln!(out, "User mods are on.")?;
            if env_off {
                writeln!(
                    out,
                    "LARP_NO_MODS=1 is still set here, which turns all mods off."
                )?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod mod_phase_tests {
    use super::*;

    fn plan_mods(folders: impl IntoIterator<Item = Vec<PathBuf>>) -> ModPlan {
        let host = configured_plugin_host();
        plan_mods_with(folders, host.as_deref(), |p| is_plugin_host_forwarder(p, host.as_deref()))
    }

    fn folder(dir: &str, files: &[&str]) -> Vec<PathBuf> {
        files.iter().map(|name| Path::new(dir).join(name)).collect()
    }

    #[test]
    fn only_the_plugin_host_xinput_proxy_is_recognised() {
        let wide = |text: &str| text.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<_>>();
        assert!(!is_plugin_host_xinput_proxy(&wide("other-proxy"), "PluginHost.dll", "PluginHostLoader.log"));
        assert!(!is_plugin_host_xinput_proxy(&wide("PluginHost.dll"), "PluginHost.dll", "PluginHostLoader.log"));
        assert!(!is_plugin_host_xinput_proxy(&wide("PluginHostLoader.log"), "PluginHost.dll", "PluginHostLoader.log"));
        assert!(is_plugin_host_xinput_proxy(
            &wide("PluginHost.dll\0path\\PluginHostLoader.log\0"),
            "PluginHost.dll",
            "PluginHostLoader.log",
        ));
    }

    #[test]
    fn plugin_host_owns_neighboring_asi_after_the_title_is_ready() {
        let plan = plan_mods_with(
            [folder("mods", &["SampleMenu.asi", "pluginhost.DLL", "SampleMod.asi", "helper.dll"])],
            Some("pluginhost.dll"),
            |_| false,
        );
        assert!(plan.early.is_empty());
        let mut called = Vec::new();
        plan.late.load_with(|path| {
            called.push(path.to_owned());
            true
        });
        assert_eq!(called, folder("mods", &["pluginhost.DLL", "helper.dll"]));
    }

    #[test]
    fn standalone_mods_wait_for_the_title_and_only_proxies_load_early() {
        let plan = plan_mods([folder(
            "mods",
            &["Trainer.asi", "dinput8.dll", "ModMee.dll", "XInput1_3.dll", "nvngx_dlss.dll", "winmm.dll.bak.asi"],
        )]);
        assert_eq!(plan.early, folder("mods", &["XInput1_3.dll", "dinput8.dll", "nvngx_dlss.dll"]));
        let mut called = Vec::new();
        plan.late.load_with(|path| {
            called.push(path.to_owned());
            true
        });
        assert_eq!(called, folder("mods", &["ModMee.dll", "Trainer.asi", "winmm.dll.bak.asi"]));
    }

    #[test]
    fn standalone_spawn_spot_is_present_in_deferred_mods() {
        let plan = plan_mods([folder("mods", &["Spawn_Spot.DLL", "winmm.dll"])]);
        assert!(plan.late.contains_library("spawn_spot.dll"));
        assert!(!plan.late.contains_library("winmm.dll"));
    }

    fn late_paths(plan: ModPlan) -> Vec<PathBuf> {
        let mut called = Vec::new();
        plan.late.load_with(|path| {
            called.push(path.to_owned());
            true
        });
        called
    }

    #[test]
    fn only_exact_proxy_names_load_early_and_lookalike_plugins_wait_for_the_title() {
        let plan = plan_mods([folder(
            "mods",
            &[
                "XInputMapper.dll",
                "xinput1_4.dll",
                "XInput9_1_0.dll",
                "xinputplus.dll",
                "nvngx_dlss.dll",
                "nvngx_helper.dll",
                "dxgi.dll",
                "dxgi_wrapper.dll",
            ],
        )]);
        assert_eq!(
            plan.early,
            folder("mods", &["XInput9_1_0.dll", "dxgi.dll", "nvngx_dlss.dll", "xinput1_4.dll"])
        );
        assert!(plan.skipped.is_empty());
        assert_eq!(
            late_paths(plan),
            folder("mods", &["XInputMapper.dll", "dxgi_wrapper.dll", "nvngx_helper.dll", "xinputplus.dll"])
        );
        for name in XINPUT_PROXIES.iter().chain(&OTHER_PROXIES) {
            assert!(is_proxy_dll(name), "{name}");
            assert!(!is_proxy_dll(&name.replace(".dll", "x.dll")), "{name}");
        }
    }

    #[test]
    fn a_plugin_host_xinput_forwarder_in_mods_is_skipped_and_other_proxies_still_load_early() {
        let forwarder = Path::new("mods").join("xinput1_4.dll");
        let plan = plan_mods_with(
            [folder("mods", &["xinput1_4.dll", "dinput8.dll", "PluginHost.dll", "SampleMod.asi"])],
            Some("pluginhost.dll"),
            |path| path == forwarder,
        );
        assert_eq!(plan.skipped, vec![forwarder.clone()]);
        assert_eq!(plan.early, folder("mods", &["dinput8.dll"]));
        assert_eq!(late_paths(plan), folder("mods", &["PluginHost.dll"]));

        let dinput_lookalike = plan_mods_with([folder("mods", &["dinput8.dll"])], Some("pluginhost.dll"), |_| true);
        assert!(dinput_lookalike.skipped.is_empty(), "only an XInput name can be the forwarder");
        assert_eq!(dinput_lookalike.early, folder("mods", &["dinput8.dll"]));
    }

    #[test]
    fn a_skipped_forwarder_leaves_its_name_free_for_a_real_proxy_in_a_later_folder() {
        let forwarder = Path::new("mods").join("xinput1_4.dll");
        let real = Path::new("bin").join("mods").join("XInput1_4.dll");
        let plan = plan_mods_with(
            [folder("mods", &["xinput1_4.dll", "PluginHost.dll"]), vec![real.clone()]],
            Some("pluginhost.dll"),
            |path| path == forwarder,
        );
        assert_eq!(plan.skipped, vec![forwarder]);
        assert_eq!(plan.early, vec![real]);
        assert_eq!(late_paths(plan), folder("mods", &["PluginHost.dll"]));
    }

    #[test]
    fn the_forwarder_check_reads_the_dll_on_disk() {
        let dir = std::env::temp_dir().join(format!("larp-mods-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let wide = |text: &str| text.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<_>>();
        let forwarder = dir.join("xinput1_3.dll");
        let plain = dir.join("xinput1_4.dll");
        std::fs::write(&forwarder, [wide("PluginHost.dll"), wide("PluginHostLoader.log")].concat()).unwrap();
        std::fs::write(&plain, wide("XInputGetState")).unwrap();
        let plan = plan_mods_with(
            [vec![forwarder.clone(), plain.clone()]],
            Some("PluginHost.dll"),
            |p| is_plugin_host_forwarder(p, Some("PluginHost.dll")),
        );
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(plan.skipped, vec![forwarder]);
        assert_eq!(plan.early, vec![plain]);
    }

    #[test]
    fn failed_plugin_host_falls_back_to_larp_for_its_plugins() {
        let plan = plan_mods_with(
            [folder("mods", &["SampleMenu.asi", "PluginHost.dll", "SampleMod.ASI"])],
            Some("pluginhost.dll"),
            |_| false,
        );
        assert!(plan.early.is_empty());
        let mut called = Vec::new();
        plan.late.load_with(|path| {
            called.push(path.to_owned());
            !path.ends_with("PluginHost.dll")
        });
        assert_eq!(called, folder("mods", &["PluginHost.dll", "SampleMenu.asi", "SampleMod.ASI"]));
    }

    #[test]
    fn earliest_folder_wins_and_its_plugin_host_only_owns_that_folders_plugins() {
        let plan = plan_mods_with(
            [
                folder("root", &["PluginHost.dll", "SampleMod.asi", "script_loader.dll"]),
                folder("bin", &["pluginhost.DLL", "SAMPLEMOD.ASI", "script_loader.dll", "Standalone.asi"]),
            ],
            Some("pluginhost.dll"),
            |_| false,
        );
        assert!(plan.early.is_empty());
        let mut called = Vec::new();
        plan.late.load_with(|path| {
            called.push(path.to_owned());
            true
        });
        let mut expected = folder("root", &["PluginHost.dll", "script_loader.dll"]);
        expected.extend(folder("bin", &["Standalone.asi"]));
        assert_eq!(called, expected);
    }
}

#[cfg(test)]
mod fg_choice_tests {
    use super::*;

    const LEFT: FgChoice = FgChoice { streamline: false, warn: None };

    #[test]
    fn without_the_unlocker_nothing_is_picked_or_warned_of() {
        for backend_named in [false, true] {
            for streamline in [false, true] {
                for proxy in [false, true] {
                    assert_eq!(
                        fg_choice(false, backend_named, streamline, proxy),
                        LEFT,
                        "backend named {backend_named}, Streamline {streamline}, proxy {proxy}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_backend_the_user_named_is_never_replaced() {
        for streamline in [false, true] {
            assert_eq!(fg_choice(true, true, streamline, true), LEFT, "Streamline {streamline}");
            assert_eq!(
                fg_choice(true, true, streamline, false),
                FgChoice { streamline: false, warn: Some(Missing::Proxy) },
                "Streamline {streamline}"
            );
        }
    }

    #[test]
    fn streamline_is_picked_with_the_unlocker_when_both_are_found() {
        assert_eq!(fg_choice(true, false, true, true), FgChoice { streamline: true, warn: None });
    }

    #[test]
    fn what_is_missing_is_warned_of_and_the_backend_left() {
        assert_eq!(fg_choice(true, false, false, true), FgChoice { streamline: false, warn: Some(Missing::Streamline) });
        assert_eq!(fg_choice(true, false, true, false), FgChoice { streamline: false, warn: Some(Missing::Proxy) });
        assert_eq!(fg_choice(true, false, false, false), FgChoice { streamline: false, warn: Some(Missing::Both) });
    }

    #[test]
    fn streamline_is_picked_in_one_combination_of_sixteen() {
        let mut picked = 0;
        for bits in 0..16u32 {
            let on = |bit: u32| bits & (1 << bit) != 0;
            let choice = fg_choice(on(0), on(1), on(2), on(3));
            // Never both a pick and a warning.
            assert!(!(choice.streamline && choice.warn.is_some()), "{bits:04b}");
            picked += u32::from(choice.streamline);
        }
        assert_eq!(picked, 1);
    }

    fn missed(file: &'static str, searched: &[&str]) -> larp_hle::slfg::MissingFile {
        larp_hle::slfg::MissingFile { file, searched: searched.iter().map(PathBuf::from).collect() }
    }

    #[test]
    fn the_warning_names_the_missing_streamline_file_and_its_folders() {
        let streamline = missed("sl.interposer.dll", &[r"C:\larp\bin\streamline", r"C:\larp\bin\dlss"]);
        let text = fg_warning(Missing::Streamline, Some(&streamline), &[]);
        assert!(text.contains("Streamline's sl.interposer.dll was not found"), "{text}");
        assert!(text.contains(r"C:\larp\bin\streamline, C:\larp\bin\dlss"), "{text}");
        assert!(text.contains("LARP_STREAMLINE_DIR"), "{text}");
        assert!(!text.contains("winmm.dll"), "{text}");
        assert_eq!(text.lines().count(), 2, "{text}");
    }

    #[test]
    fn the_warning_names_a_missing_plugin_in_the_folder_found() {
        let streamline = missed("sl.dlss_g.dll", &[r"D:\sl"]);
        let text = fg_warning(Missing::Streamline, Some(&streamline), &[]);
        assert!(text.contains(r"Streamline's sl.dlss_g.dll was not found (looked in: D:\sl)"), "{text}");
    }

    #[test]
    fn the_warning_names_the_missing_proxy_and_where_it_was_looked_for() {
        let proxy = [PathBuf::from(r"C:\larp\bin\mfg\winmm.dll"), PathBuf::from(r"C:\larp\mfg\winmm.dll")];
        let text = fg_warning(Missing::Proxy, None, &proxy);
        assert!(text.contains(r"looked for: C:\larp\bin\mfg\winmm.dll, C:\larp\mfg\winmm.dll"), "{text}");
        assert!(text.contains("LARP_MFG_UNLOCKER_DLL"), "{text}");
        assert!(!text.contains("Streamline"), "{text}");
        assert_eq!(text.lines().count(), 2, "{text}");
    }

    #[test]
    fn the_warning_of_both_says_each_and_what_to_do_on_indented_lines() {
        let streamline = missed("sl.interposer.dll", &[r"C:\larp\bin\streamline"]);
        let proxy = [PathBuf::from(r"C:\larp\bin\mfg\winmm.dll")];
        let text = fg_warning(Missing::Both, Some(&streamline), &proxy);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 4, "{text}");
        assert!(lines[0].contains("winmm.dll") && lines[2].contains("Streamline's sl.interposer.dll"), "{text}");
        assert!(!lines[0].starts_with(' ') && lines[1..].iter().all(|l| l.starts_with("  ")), "{text}");
    }

    #[test]
    fn auto_accepts_an_external_proxy_without_probing_dxgi() {
        use larp_hle::mfg::{Arch, Mode};
        assert!(mfg_asked_with(true, Mode::Auto));
        assert!(mfg_asked_with(true, Mode::On));
        assert!(!mfg_asked_with(true, Mode::Off));
        assert!(!mfg_asked_with(false, Mode::Auto));
        assert!(mfg_asked_with(false, Mode::On));
        assert!(builtin_mfg_arch(true, false, || panic!("DXGI must wait for the proxy")).is_none());
        assert!(auto_external_mfg_allowed(None, None, None, true));
        assert!(auto_external_mfg_allowed(Some("streamline"), Some("dlss"), Some("2x"), true));
        for backend in ["ngx", "dlss_ngx", " NATIVE ", "mvfg", "fsr", "xess", "off", "0", "false", "no"] {
            assert!(!auto_external_mfg_allowed(Some(backend), None, None, true), "{backend}");
        }
        for generator in ["fsr", "xess", "mvfg"] {
            assert!(!auto_external_mfg_allowed(None, Some(generator), Some("2x"), true), "{generator}");
        }
        for multiplier in ["off", "0", "1x"] {
            assert!(!auto_external_mfg_allowed(None, None, Some(multiplier), true), "{multiplier}");
        }
        assert!(!auto_external_mfg_allowed(None, None, None, false));
        // An explicit path opts in even when discovery finds no file.
        let explicit_dll = true;
        assert!(mfg_asked_with(explicit_dll, Mode::Auto));
        assert!(!mfg_asked_with(explicit_dll, Mode::Off));
        // Ampere/Turing (RTX 20/30) never auto-loads external mfg\winmm.dll under Auto/Off.
        assert!(!should_load_external_mfg(false, Mode::Auto, Arch::AmpereTuring));
        assert!(!should_load_external_mfg(false, Mode::Off, Arch::AmpereTuring));
        assert!(should_load_external_mfg(false, Mode::On, Arch::AmpereTuring));
        assert!(should_load_external_mfg(true, Mode::Auto, Arch::AmpereTuring));
    }

    #[test]
    fn only_mods_dir_isolates_env_mods_folder() {
        let env_dir = PathBuf::from(r"C:\test-mods");
        let bin_dir = Path::new(r"C:\game\bin");
        let local = PathBuf::from(r"C:\Users\me\AppData\Local");
        assert!(only_mods_dir_flag(Some("1")));
        assert!(only_mods_dir_flag(Some(" TRUE ")));
        assert!(only_mods_dir_flag(Some("on")));
        assert!(!only_mods_dir_flag(Some("0")));
        assert!(!only_mods_dir_flag(None));

        assert_eq!(
            mod_dirs_from(Some(env_dir.clone()), Some(bin_dir), Some(local.clone()), true),
            vec![env_dir.clone()]
        );
        assert!(mod_dirs_from(None, Some(bin_dir), Some(local.clone()), true).is_empty());
        let normal = mod_dirs_from(Some(env_dir.clone()), Some(bin_dir), Some(local), false);
        assert!(normal.len() > 1 && normal[0] == env_dir);
    }

    #[test]
    fn a_found_unlocker_yields_to_framewarp_unless_its_dll_is_named() {
        assert!(unlocker_yields_to_framewarp(true, false));
        assert!(!unlocker_yields_to_framewarp(true, true));
        assert!(!unlocker_yields_to_framewarp(false, false));
        assert!(!unlocker_yields_to_framewarp(false, true));
    }

    #[test]
    fn a_proxy_beside_larp_stands_the_builtin_down_unless_an_external_unlocker_loaded() {
        assert!(proxy_stands_down_builtin(false, false));
        assert!(!proxy_stands_down_builtin(false, true));
        assert!(!proxy_stands_down_builtin(true, false));
        assert!(!proxy_stands_down_builtin(true, true));
    }

    #[test]
    fn builtin_short_circuit_respects_explicit_dll_and_ampere_turing() {
        use larp_hle::mfg::Arch;
        assert!(should_use_builtin_unlocker(false, false, Arch::Ada));
        assert!(should_use_builtin_unlocker(false, false, Arch::Blackwell));
        assert!(!should_use_builtin_unlocker(false, false, Arch::AmpereTuring));
        assert!(!should_use_builtin_unlocker(false, true, Arch::Ada));
        assert!(!should_use_builtin_unlocker(false, true, Arch::Blackwell));
        assert!(!should_use_builtin_unlocker(true, false, Arch::Ada));
    }

    #[test]
    fn bin_plugin_host_files_picks_only_host_and_asi_plugins() {
        let dir = std::env::temp_dir().join(format!("larp-bin-ph-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for f in ["SDL3.dll", "PluginHost.dll", "SampleMod.asi", "._foo.dll", "._foo.asi", "larp.exe"] {
            std::fs::write(dir.join(f), b"x").unwrap();
        }
        let mut got = bin_plugin_host_files(&dir, "pluginhost.dll").expect("should detect beside-exe plugin host");
        got.sort();
        let names: Vec<String> = got.iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
        assert_eq!(names, vec!["PluginHost.dll", "SampleMod.asi"]);
        let mut all = larp_modman::mod_files(&dir).unwrap();
        all.sort();
        let names: Vec<_> = all.iter().map(|p| p.file_name().unwrap().to_str().unwrap()).collect();
        assert_eq!(names, ["PluginHost.dll", "SDL3.dll", "SampleMod.asi"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(windows)]
    #[test]
    fn invalid_dll_load_restores_thread_error_mode() {
        use windows_sys::Win32::System::Diagnostics::Debug::{
            GetThreadErrorMode, SEM_FAILCRITICALERRORS, SEM_NOOPENFILEERRORBOX,
        };

        let dir = std::env::temp_dir().join(format!("larp-invalid-dll-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("invalid.dll");
        std::fs::write(&path, b"not a PE image").unwrap();

        let mode = unsafe { GetThreadErrorMode() };
        let during = without_load_dialogs(|| Ok(unsafe { GetThreadErrorMode() })).unwrap();
        assert_eq!(during, mode | SEM_FAILCRITICALERRORS | SEM_NOOPENFILEERRORBOX);
        assert!(load_library(&path).is_err());
        assert_eq!(unsafe { GetThreadErrorMode() }, mode);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn beside_exe_plugin_host_defers_host_and_delegates_adjacent_asi() {
        let plan = plan_mods_with(
            [
                vec![PathBuf::from(r"bin\mods\script_loader.dll")],
                vec![PathBuf::from(r"bin\PluginHost.dll"), PathBuf::from(r"bin\SampleMod.asi")],
            ],
            Some("pluginhost.dll"),
            |_| false,
        );
        assert!(plan.early.is_empty(), "beside-exe SampleMod.asi must not load early: {:?}", plan.early);
        let mut loaded = Vec::new();
        plan.late.load_with(|p| {
            loaded.push(p.to_path_buf());
            true
        });
        assert_eq!(
            loaded,
            vec![PathBuf::from(r"bin\mods\script_loader.dll"), PathBuf::from(r"bin\PluginHost.dll")]
        );
    }

    #[test]
    fn mfg_candidates_falls_back_to_winmm_beside_exe() {
        if std::env::var_os("LARP_MFG_UNLOCKER_DLL").is_some_and(|v| !v.is_empty()) {
            return;
        }
        let cands = mfg_candidates();
        if let Ok(exe) = std::env::current_exe()
            && let Some(bin_dir) = exe.parent()
        {
            assert_eq!(cands.last(), Some(&bin_dir.join("winmm.dll")));
        }
    }

    struct TempModTree(PathBuf);

    impl TempModTree {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("larp-mod-tree-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn write(&self, rel: &str, contents: &str) -> PathBuf {
            let path = self.0.join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, contents).unwrap();
            path
        }
    }

    impl Drop for TempModTree {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn arabic_loads_first_and_survives_all_off_while_no_mods_skips_everything() {
        let tree = TempModTree::new("arabic-coexist");
        let mods = tree.0.join("mods");
        let arabic = tree.write("mods/gta6_arabic_fr.dll", "ar");
        let proxy = tree.write("mods/dinput8.dll", "proxy");
        let host = tree.write("mods/vicehook.dll", "host");
        let asi = tree.write("mods/trainer.asi", "asi");
        let zmod = tree.write("mods/z.dll", "z");
        let amod = tree.write("mods/a.dll", "a");
        let off_mod = tree.write("mods/disabled/off.dll", "off");
        tree.write("mods/removed/old.dll", "old");
        tree.write("mods/arabic_data/ignored.dll", "ignored");
        tree.write("mods/load-order.txt", "z.dll\n");

        // 1. Normal run: Arabic FIRST and early proxy in plan.early; vicehook.dll -> defer .asi -> z.dll -> a.dll -> disabled summary in late.
        let plan = plan_from_dirs(&[mods.clone()], None, false, None, |_| false);
        assert_eq!(plan.early, vec![arabic.clone(), proxy.clone()]);
        assert_eq!(host_proxy_skip_reason(false, std::slice::from_ref(&mods)), None);
        let mut events = Vec::new();
        plan.late.load_with_events(|_| Ok(()), |e| events.push(e));
        assert_eq!(
            events,
            vec![
                ModEvent::Loaded(host.clone()),
                ModEvent::LeftToHost { asi: asi.clone(), host: host.clone() },
                ModEvent::Loaded(zmod.clone()),
                ModEvent::Loaded(amod.clone()),
                ModEvent::Disabled(off_mod.clone()),
                ModEvent::Summary { loaded: 3, failed: 0, disabled: 1 },
            ]
        );

        // 2. If vicehook.dll fails to load, .asi loads directly after it before remaining .dlls.
        let plan = plan_from_dirs(&[mods.clone()], None, false, None, |_| false);
        let mut failed_host_events = Vec::new();
        plan.late.load_with_events(
            |p| if p == host { Err(126) } else { Ok(()) },
            |e| failed_host_events.push(e),
        );
        assert_eq!(
            failed_host_events,
            vec![
                ModEvent::Failed(host.clone(), 126),
                ModEvent::Loaded(asi.clone()),
                ModEvent::Loaded(zmod.clone()),
                ModEvent::Loaded(amod.clone()),
                ModEvent::Disabled(off_mod.clone()),
                ModEvent::Summary { loaded: 3, failed: 1, disabled: 1 },
            ]
        );

        // 3. mods\all-off.txt: skips xinput1_4 / mod-host winmm + early proxy + vicehook.dll + user .dll/.asi, keeps single Arabic DLL active.
        let marker = tree.write("mods/all-off.txt", "off");
        assert_eq!(
            host_proxy_skip_reason(false, std::slice::from_ref(&mods)),
            Some(larp_modman::OFF_MARKER)
        );
        let plan = plan_from_dirs(&[mods.clone()], None, false, None, |_| false);
        assert_eq!(plan.early, vec![arabic.clone()]);
        let mut all_off_events = Vec::new();
        plan.late.load_with_events(|_| Ok(()), |e| all_off_events.push(e));
        assert_eq!(
            all_off_events,
            vec![ModEvent::AllOff { marker, arabic_kept: true }]
        );

        // 4. LARP_NO_MODS=1: skips host proxies AND 100% of mods including Arabic.
        assert_eq!(
            host_proxy_skip_reason(true, std::slice::from_ref(&mods)),
            Some("LARP_NO_MODS=1")
        );
        let plan = plan_from_dirs(&[mods], None, true, None, |_| false);
        assert!(plan.early.is_empty());
        let mut env_off_events = Vec::new();
        plan.late.load_with_events(|_| Ok(()), |e| env_off_events.push(e));
        assert_eq!(env_off_events, vec![ModEvent::EnvOff]);
    }

    #[test]
    fn arabic_mutual_exclusion_prefers_full_arabic_and_loads_at_most_one() {
        let tree = TempModTree::new("arabic-mutex");
        let mods_a = tree.0.join("mods_a");
        let mods_b = tree.0.join("mods_b");
        let subs = tree.write("mods_a/gta6_arabic_subs.dll", "subs");
        let full = tree.write("mods_b/gta6_arabic_fr.dll", "fr");

        // Even when gta6_arabic_subs.dll is in an earlier folder than gta6_arabic_fr.dll,
        // strictly gta6_arabic_fr.dll is chosen and at most 1 Arabic DLL enters plan.early.
        let plan = plan_from_dirs(&[mods_a.clone(), mods_b.clone()], None, false, None, |_| false);
        assert_eq!(plan.early, vec![full.clone()]);
        assert!(!plan.early.contains(&subs));

        // Same folder with both present + all-off.txt: strictly gta6_arabic_fr.dll survives.
        let same_dir = tree.0.join("mods_same");
        let _same_subs = tree.write("mods_same/gta6_arabic_subs.dll", "subs");
        let same_full = tree.write("mods_same/gta6_arabic_fr.dll", "fr");
        let marker = tree.write("mods_same/all-off.txt", "off");
        let plan = plan_from_dirs(&[same_dir.clone()], None, false, None, |_| false);
        assert_eq!(plan.early, vec![same_full]);
        let mut events = Vec::new();
        plan.late.load_with_events(|_| Ok(()), |e| events.push(e));
        assert_eq!(events, vec![ModEvent::AllOff { marker, arabic_kept: true }]);

        // LARP_NO_MODS=1 with both present: 0 DLLs loaded including Arabic.
        let plan = plan_from_dirs(&[same_dir], None, true, None, |_| false);
        assert!(plan.early.is_empty());
        let mut events = Vec::new();
        plan.late.load_with_events(|_| Ok(()), |e| events.push(e));
        assert_eq!(events, vec![ModEvent::EnvOff]);
    }

    #[test]
    fn detects_known_external_achievement_dlls_case_insensitively() {
        for dll in [
            "Achievements.dll",
            "achievements-with-graphics.DLL",
            "LOCAL_ACHIEVEMENTS.dll",
            "ViceTrack.dll",
            "rage9_ach_notifier.dll",
            "Meritline.dll",
        ] {
            let plan = plan_mods_with(
                vec![vec![PathBuf::from(format!(r"mods\{dll}"))]],
                None,
                |_| false,
            );
            assert_eq!(
                detect_external_achievement_mod(&plan).as_deref(),
                Some(dll),
                "expected detection for {dll}"
            );
        }

        let unrelated = plan_mods_with(
            vec![vec![PathBuf::from(r"mods\spawn_spot.dll"), PathBuf::from(r"mods\trainer.asi")]],
            None,
            |_| false,
        );
        assert_eq!(detect_external_achievement_mod(&unrelated), None);
    }

    #[test]
    fn mods_cli_commands_operate_through_larp_modman() {
        let tree = TempModTree::new("engine-cli");
        let mods = tree.0.join("mods");
        let src = tree.write("dl/sample.dll", "payload");
        let mut out = Vec::new();
        run_cli_with(&mods, crate::ModsAction::Add { file: src, overwrite: false }, false, &mut out).unwrap();
        assert!(mods.join("sample.dll").is_file());
        run_cli_with(&mods, crate::ModsAction::Off, false, &mut out).unwrap();
        assert!(larp_modman::is_all_off(&mods));
        run_cli_with(&mods, crate::ModsAction::On, false, &mut out).unwrap();
        assert!(!larp_modman::is_all_off(&mods));
        run_cli_with(&mods, crate::ModsAction::Remove { name: "sample.dll".into() }, false, &mut out).unwrap();
        assert!(mods.join("removed/sample.dll").is_file());
    }

    #[test]
    fn validate_arabic_dll_path_accepts_only_regular_arabic_dlls() {
        let tree = TempModTree::new("arabic-dll-validate");
        let full = tree.write("gta6_arabic_fr.dll", "fr");
        let subs = tree.write("gta6_arabic_subs.dll", "subs");
        let evil = tree.write("evil.dll", "nope");
        let missing = tree.0.join("gta6_arabic_fr_missing.dll");
        let dir = tree.0.join("gta6_arabic_fr_dir");
        std::fs::create_dir_all(&dir).unwrap();

        assert_eq!(
            validate_arabic_dll_path(full.as_os_str()),
            Some(std::fs::canonicalize(&full).unwrap())
        );
        assert_eq!(
            validate_arabic_dll_path(subs.as_os_str()),
            Some(std::fs::canonicalize(&subs).unwrap())
        );
        assert_eq!(validate_arabic_dll_path(std::ffi::OsStr::new("")), None);
        assert_eq!(validate_arabic_dll_path(evil.as_os_str()), None);
        assert_eq!(validate_arabic_dll_path(missing.as_os_str()), None);
        assert_eq!(validate_arabic_dll_path(dir.as_os_str()), None);
    }

    #[test]
    fn plan_env_off_skips_late_mods_and_allows_only_valid_arabic_dll() {
        let tree = TempModTree::new("env-off-fast-path");
        let full = tree.write("gta6_arabic_fr.dll", "fr");

        let empty = plan_env_off(None);
        assert!(empty.early.is_empty());
        assert!(!empty.late.env_off);
        assert!(empty.late.off_marker.is_none());
        assert!(empty.late.user.is_empty());
        assert!(empty.late.disabled.is_empty());
        let mut events = Vec::new();
        empty.late.load_with_events(|_| Ok(()), |e| events.push(e));
        assert!(events.is_empty());

        let with_arabic = plan_env_off(Some(full.as_os_str()));
        assert_eq!(with_arabic.early, vec![std::fs::canonicalize(&full).unwrap()]);
        assert!(with_arabic.late.arabic_kept);
        assert!(!with_arabic.late.env_off);
        assert!(with_arabic.late.user.is_empty());
        assert!(with_arabic.late.disabled.is_empty());
        let mut events = Vec::new();
        with_arabic.late.load_with_events(|_| Ok(()), |e| events.push(e));
        assert!(events.is_empty());
    }

    #[test]
    fn choose_xinput_probes_mods_dir_and_honors_disable_and_plugin_host_guards() {
        let tree = TempModTree::new("xinput-candidates");
        let bin = tree.0.join("bin");
        let mods = tree.0.join("mods");
        let fallback_mods = tree.0.join("fallback-mods");
        std::fs::create_dir_all(&bin).unwrap();
        let mods_proxy = tree.write("mods/xinput1_4.dll", "standalone proxy");
        let _host_dll = tree.write("mods/ViceHook.dll", "host");
        let _vise_dll = tree.write("mods/vise.dll", "alt host");

        let mod_dirs = mod_dirs_from(Some(mods.clone()), Some(&bin), None, true);
        assert_eq!(mod_dirs, vec![mods.clone()]);
        assert_eq!(
            xinput_candidates(Some(&bin), &mod_dirs),
            vec![bin.join("xinput1_4.dll"), mods_proxy.clone()]
        );

        // Discovers mods\xinput1_4.dll when no exe-adjacent proxy exists.
        assert_eq!(
            choose_xinput(Some(&bin), &mod_dirs, false, None, |p, h| {
                is_plugin_host_forwarder(p, Some(h))
            }),
            XinputChoice::LoadProxy(mods_proxy.clone())
        );

        // Honors LARP_NO_MODS=1 without probing proxy files.
        assert_eq!(
            choose_xinput(Some(&bin), &mod_dirs, true, None, |_, _| {
                panic!("must not inspect proxy under LARP_NO_MODS=1")
            }),
            XinputChoice::UseSystem {
                reason: Some("LARP_NO_MODS=1"),
                skipped_proxy: None,
            }
        );

        // Honors all-off.txt in LARP_MODS_DIR even when proxy is in mods\.
        let marker = tree.write("mods/all-off.txt", "");
        assert_eq!(
            choose_xinput(Some(&bin), &mod_dirs, false, None, |_, _| {
                panic!("must not inspect proxy under all-off.txt")
            }),
            XinputChoice::UseSystem {
                reason: Some(larp_modman::OFF_MARKER),
                skipped_proxy: Some(mods_proxy.clone()),
            }
        );
        std::fs::remove_file(&marker).unwrap();

        // Honors LARP_PLUGIN_HOST when mods\xinput1_4.dll forwards to that host.
        let wide = |s: &str| {
            s.encode_utf16()
                .flat_map(u16::to_le_bytes)
                .collect::<Vec<u8>>()
        };
        let mut forwarder_bytes = wide("ViceHook.dll");
        forwarder_bytes.extend(wide("ViceHookLoader.log"));
        std::fs::write(&mods_proxy, &forwarder_bytes).unwrap();
        assert_eq!(
            choose_xinput(
                Some(&bin),
                &mod_dirs,
                false,
                Some("ViceHook.dll"),
                |p, h| is_plugin_host_forwarder(p, Some(h))
            ),
            XinputChoice::UseSystem {
                reason: None,
                skipped_proxy: Some(mods_proxy.clone()),
            }
        );

        // A skipped forwarder leaves later mod dirs free to supply a non-forwarding proxy.
        let fallback_proxy = tree.write("fallback-mods/xinput1_4.dll", "real proxy");
        let two_dirs = vec![mods.clone(), fallback_mods];
        assert_eq!(
            choose_xinput(
                Some(&bin),
                &two_dirs,
                false,
                Some("ViceHook.dll"),
                |p, h| is_plugin_host_forwarder(p, Some(h))
            ),
            XinputChoice::LoadProxy(fallback_proxy)
        );

        // Exe-adjacent proxy takes priority when present and not a skipped forwarder.
        let bin_proxy = tree.write("bin/xinput1_4.dll", "exe proxy");
        assert_eq!(
            choose_xinput(
                Some(&bin),
                &mod_dirs,
                false,
                Some("ViceHook.dll"),
                |p, h| is_plugin_host_forwarder(p, Some(h))
            ),
            XinputChoice::LoadProxy(bin_proxy)
        );

        // ASI hosts stay deferred to plan.late rather than plan.early.
        let plan = plan_from_dirs(&mod_dirs, Some(&bin), false, Some("vicehook.dll"), |p| {
            is_plugin_host_forwarder(p, Some("ViceHook.dll"))
        });
        assert!(plan.early.is_empty());
        assert_eq!(plan.skipped, vec![mods_proxy, mods.join("vise.dll")]);
        assert_eq!(plan.late.user.len(), 1);
        match &plan.late.user[0] {
            DeferredMod::PluginHost { dll, plugins } => {
                assert_eq!(dll, &mods.join("ViceHook.dll"));
                assert!(plugins.is_empty());
            }
            DeferredMod::Library(other) => {
                panic!("expected deferred PluginHost, got Library({})", other.display());
            }
        }
    }
}

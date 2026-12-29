use std::{
    fs,
    path::{Component, Path, PathBuf},
};

use anyhow::{Context, Result, anyhow, ensure};

const GAME_ICON_BYTES: &[u8] = include_bytes!("../icons/game-icon.ico");

fn is_reparse_point_local(path: &Path) -> bool {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return false;
    };
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0
    }
    #[cfg(not(windows))]
    {
        meta.file_type().is_symlink()
    }
}

fn has_reparse_component_local(path: &Path) -> bool {
    let mut cur = PathBuf::new();
    for comp in path.components() {
        cur.push(comp);
        if matches!(comp, Component::Prefix(_) | Component::RootDir) {
            continue;
        }
        if is_reparse_point_local(&cur) {
            return true;
        }
    }
    false
}

fn is_legacy_port_exe_name(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "larp-launcher.exe" | "dukkanport.exe" | "dukkangameslauncher.exe"
    )
}

fn normalize_shortcut_path(raw: &str) -> String {
    let trimmed = raw.trim().trim_matches('"').replace('/', "\\");
    trimmed
        .strip_prefix(r"\\?\")
        .unwrap_or(&trimmed)
        .trim_end_matches('\\')
        .to_ascii_lowercase()
}

pub fn should_repair_shortcut_target(
    target_path: &str,
    target_exists: bool,
    current_exe: &Path,
) -> bool {
    let trimmed = target_path.trim().trim_matches('"');
    if trimmed.is_empty() {
        return true;
    }
    let basename = trimmed.rsplit(['\\', '/']).next().unwrap_or(trimmed);
    if is_legacy_port_exe_name(basename) {
        return true;
    }
    let norm_target = normalize_shortcut_path(trimmed);
    let norm_current = normalize_shortcut_path(&current_exe.to_string_lossy());
    if basename.eq_ignore_ascii_case("dukkangamesport.exe") && norm_target != norm_current {
        return true;
    }
    if norm_target == norm_current {
        return !target_exists;
    }
    !target_exists
}

pub fn should_repair_shortcut_entry(
    target_path: &str,
    args: &str,
    icon_path: &str,
    icon_index: i32,
    target_exists: bool,
    current_exe: &Path,
    expected_args: &str,
    expected_icon: &Path,
    expected_icon_index: i32,
) -> bool {
    if should_repair_shortcut_target(target_path, target_exists, current_exe) {
        return true;
    }
    if args.trim() != expected_args.trim() {
        return true;
    }
    if icon_index != expected_icon_index {
        return true;
    }
    let norm_icon = normalize_shortcut_path(icon_path);
    let norm_expected_icon = normalize_shortcut_path(&expected_icon.to_string_lossy());
    norm_icon.is_empty() || norm_icon != norm_expected_icon
}

/// Extracts the bundled GTA 6 game icon atomically into `dest_dir/game-icon.ico` if missing or changed in size.
pub fn ensure_game_icon_extracted(dest_dir: &Path) -> Result<PathBuf> {
    fs::create_dir_all(dest_dir)?;
    let icon_path = dest_dir.join("game-icon.ico");
    let needs_write = match fs::metadata(&icon_path) {
        Ok(meta) => meta.len() != GAME_ICON_BYTES.len() as u64,
        Err(_) => true,
    };
    if needs_write {
        ensure!(
            !has_reparse_component_local(&icon_path),
            "Refusing to write game icon through reparse point: {}",
            icon_path.display()
        );
        crate::settings::atomic_write(&icon_path, GAME_ICON_BYTES)?;
    }
    Ok(icon_path)
}

#[cfg(windows)]
struct ComGuard {
    should_uninit: bool,
}

#[cfg(windows)]
impl ComGuard {
    fn init() -> Result<Self> {
        use windows::Win32::Foundation::RPC_E_CHANGED_MODE;
        use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
        // SAFETY: Initializes COM on the current thread and only balances successful init calls.
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        if hr.is_ok() {
            Ok(Self { should_uninit: true })
        } else if hr == RPC_E_CHANGED_MODE {
            Ok(Self { should_uninit: false })
        } else {
            Err(anyhow!("CoInitializeEx failed: 0x{:08x}", hr.0 as u32))
        }
    }
}

#[cfg(windows)]
impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.should_uninit {
            // SAFETY: Paired with a successful CoInitializeEx on this thread.
            unsafe { windows::Win32::System::Com::CoUninitialize() };
        }
    }
}

#[cfg(windows)]
fn to_wide_null(s: &std::ffi::OsStr) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    s.encode_wide().chain(std::iter::once(0)).collect()
}

#[cfg(windows)]
fn known_folder_path(folder_id: &windows::core::GUID) -> Result<PathBuf> {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{KNOWN_FOLDER_FLAG, SHGetKnownFolderPath};
    // SAFETY: Frees the returned CoTaskMem buffer unconditionally after decoding UTF-16.
    unsafe {
        let ptr = SHGetKnownFolderPath(folder_id, KNOWN_FOLDER_FLAG(0), None)
            .context("Resolving Windows Shell known folder path")?;
        let text = ptr.to_string();
        CoTaskMemFree(Some(ptr.0.cast()));
        Ok(PathBuf::from(text?))
    }
}

#[cfg(windows)]
fn has_unexpanded_env_token(text: &str) -> bool {
    let mut rest = text;
    while let Some(start) = rest.find('%') {
        let after = &rest[start + 1..];
        let Some(end) = after.find('%') else {
            break;
        };
        let token = &after[..end];
        if !token.is_empty()
            && !token.contains(['\\', '/', ' ', '\t'])
            && token
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'(' | b')' | b'-' | b'.'))
        {
            return true;
        }
        rest = &after[end + 1..];
    }
    false
}

#[cfg(windows)]
fn expand_env_vars_wide(raw: &str) -> (String, bool) {
    use windows::Win32::System::Environment::ExpandEnvironmentStringsW;
    use windows::core::PCWSTR;
    if !raw.contains('%') {
        return (raw.to_owned(), true);
    }
    let wide = to_wide_null(std::ffi::OsStr::new(raw));
    // SAFETY: Passing valid null-terminated UTF-16 input and sized output slice.
    let needed = unsafe { ExpandEnvironmentStringsW(PCWSTR(wide.as_ptr()), None) };
    if needed == 0 {
        return (raw.to_owned(), false);
    }
    let mut buf = vec![0u16; needed as usize];
    let written = unsafe { ExpandEnvironmentStringsW(PCWSTR(wide.as_ptr()), Some(&mut buf)) };
    if written == 0 || written > needed {
        return (raw.to_owned(), false);
    }
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    let expanded = String::from_utf16_lossy(&buf[..end]);
    let ok = !has_unexpanded_env_token(&expanded);
    (expanded, ok)
}

#[cfg(windows)]
fn strip_verbatim_prefix(path: &Path) -> PathBuf {
    let raw = path.to_string_lossy();
    if let Some(rest) = raw.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{rest}"))
    } else if let Some(rest) = raw.strip_prefix(r"\\?\") {
        PathBuf::from(rest)
    } else {
        path.to_path_buf()
    }
}

#[cfg(windows)]
fn write_windows_shortcut_unicode(
    lnk_path: &Path,
    target_exe: &Path,
    args: &str,
    work_dir: &Path,
    description: &str,
    icon_path: &Path,
) -> Result<()> {
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistFile};
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
    use windows::core::{Interface, PCWSTR};

    if let Some(parent) = lnk_path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("Creating shortcut parent directory {}", parent.display()))?;
    }
    let clean_target = strip_verbatim_prefix(target_exe);
    let clean_work = strip_verbatim_prefix(work_dir);
    let clean_icon = strip_verbatim_prefix(icon_path);
    let lnk_w = to_wide_null(lnk_path.as_os_str());
    let target_w = to_wide_null(clean_target.as_os_str());
    let args_w = to_wide_null(std::ffi::OsStr::new(args));
    let work_w = to_wide_null(clean_work.as_os_str());
    let desc_w = to_wide_null(std::ffi::OsStr::new(description));
    let icon_w = to_wide_null(clean_icon.as_os_str());

    // SAFETY: COM is initialized via ComGuard in the caller and all UTF-16 buffers outlive COM calls.
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)
            .context("Creating ShellLink COM object")?;
        link.SetPath(PCWSTR(target_w.as_ptr()))
            .context("Setting shortcut TargetPath")?;
        link.SetArguments(PCWSTR(args_w.as_ptr()))
            .context("Setting shortcut Arguments")?;
        link.SetWorkingDirectory(PCWSTR(work_w.as_ptr()))
            .context("Setting shortcut WorkingDirectory")?;
        link.SetDescription(PCWSTR(desc_w.as_ptr()))
            .context("Setting shortcut Description")?;
        link.SetIconLocation(PCWSTR(icon_w.as_ptr()), 0)
            .context("Setting shortcut IconLocation")?;
        let persist: IPersistFile = link
            .cast()
            .context("Querying IPersistFile on ShellLink")?;
        persist
            .Save(PCWSTR(lnk_w.as_ptr()), true)
            .with_context(|| format!("Saving shortcut {}", lnk_path.display()))?;
    }
    ensure!(
        lnk_path.is_file(),
        "Shortcut was not created: {}",
        lnk_path.display()
    );
    Ok(())
}

#[cfg(windows)]
fn read_windows_shortcut_details_unicode(lnk_path: &Path) -> Result<(String, String, String, i32)> {
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistFile, STGM_READ,
    };
    use windows::Win32::UI::Shell::{IShellLinkW, SLGP_RAWPATH, ShellLink};
    use windows::core::{Interface, PCWSTR};

    let lnk_w = to_wide_null(lnk_path.as_os_str());
    let mut path_buf = vec![0u16; 32_768];
    let mut args_buf = vec![0u16; 4_096];
    let mut icon_buf = vec![0u16; 32_768];
    let mut icon_idx: i32 = 0;
    // SAFETY: COM is initialized via ComGuard in the caller and buffers outlive COM calls.
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)
            .context("Creating ShellLink COM object")?;
        let persist: IPersistFile = link
            .cast()
            .context("Querying IPersistFile on ShellLink")?;
        persist
            .Load(PCWSTR(lnk_w.as_ptr()), STGM_READ)
            .with_context(|| format!("Loading shortcut {}", lnk_path.display()))?;
        link.GetPath(&mut path_buf, std::ptr::null_mut(), SLGP_RAWPATH.0 as u32)
            .with_context(|| format!("Reading TargetPath from {}", lnk_path.display()))?;
        link.GetArguments(&mut args_buf)
            .with_context(|| format!("Reading Arguments from {}", lnk_path.display()))?;
        link.GetIconLocation(&mut icon_buf, &mut icon_idx)
            .with_context(|| format!("Reading IconLocation from {}", lnk_path.display()))?;
    }
    let slice_str = |buf: &[u16]| {
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        String::from_utf16_lossy(&buf[..end])
    };
    Ok((
        slice_str(&path_buf),
        slice_str(&args_buf),
        slice_str(&icon_buf),
        icon_idx,
    ))
}

#[cfg(windows)]
fn remove_legacy_port_shortcuts(dir: &Path) {
    for legacy_name in ["Dukkan Port.lnk", "Grand Theft Auto VI.lnk"] {
        let legacy_lnk = dir.join(legacy_name);
        if legacy_lnk.is_file() {
            let _ = fs::remove_file(legacy_lnk);
        }
    }
}

#[cfg(windows)]
fn create_windows_shortcuts_in_dirs(
    desktop_override: Option<&Path>,
    programs_override: Option<&Path>,
    launcher_exe: &Path,
    icon_path: &Path,
) -> Result<Vec<String>> {
    use windows::Win32::UI::Shell::{FOLDERID_Desktop, FOLDERID_Programs};

    let _com = ComGuard::init()?;
    let work_dir = launcher_exe.parent().unwrap_or_else(|| Path::new("."));
    let effective_icon = if icon_path.is_file() {
        icon_path
    } else {
        launcher_exe
    };

    let desk = match desktop_override {
        Some(p) => Some(p.to_path_buf()),
        None => known_folder_path(&FOLDERID_Desktop).ok(),
    };
    let progs = match programs_override {
        Some(p) => Some(p.to_path_buf()),
        None => known_folder_path(&FOLDERID_Programs).ok(),
    };

    let should_rewrite = |lnk: &Path, expected_args: &str, expected_icon: &Path| -> bool {
        if !lnk.is_file() {
            return true;
        }
        match read_windows_shortcut_details_unicode(lnk) {
            Ok((raw_target, raw_args, raw_icon, icon_idx)) => {
                let (expanded_target, expand_ok) = expand_env_vars_wide(&raw_target);
                let (expanded_icon, icon_expand_ok) = expand_env_vars_wide(&raw_icon);
                let clean = expanded_target.trim().trim_matches('"');
                let exists = if expand_ok {
                    !clean.is_empty() && Path::new(clean).is_file()
                } else {
                    true
                };
                if !icon_expand_ok {
                    return true;
                }
                should_repair_shortcut_entry(
                    &expanded_target,
                    &raw_args,
                    &expanded_icon,
                    icon_idx,
                    exists,
                    launcher_exe,
                    expected_args,
                    expected_icon,
                    0,
                )
            }
            Err(_) => fs::metadata(lnk).is_ok_and(|m| m.len() == 0),
        }
    };

    let ensure_pair_in_dir = |dir: &Path, confirmed: &mut Vec<String>| -> Result<()> {
        remove_legacy_port_shortcuts(dir);

        let specs = [
            (
                "Grand Theft Auto 6.lnk",
                "--quick-play",
                "Grand Theft Auto 6 (DukkanGames Port)",
                effective_icon,
            ),
            ("DukkanGames Port.lnk", "", "DukkanGames Port", launcher_exe),
        ];

        for (file_name, args, desc, ico) in specs {
            let lnk = dir.join(file_name);
            if should_rewrite(&lnk, args, ico) {
                write_windows_shortcut_unicode(&lnk, launcher_exe, args, work_dir, desc, ico)?;
            }
            if lnk.is_file() {
                confirmed.push(lnk.to_string_lossy().into_owned());
            }
        }
        Ok(())
    };

    let mut confirmed = Vec::new();
    if let Some(desk_dir) = desk.filter(|d| d.is_dir()) {
        ensure_pair_in_dir(&desk_dir, &mut confirmed)?;
    }

    if let Some(progs_dir) = progs.filter(|p| p.is_dir()) {
        let sm_dir = progs_dir.join("Dukkan Games");
        fs::create_dir_all(&sm_dir)?;
        ensure_pair_in_dir(&sm_dir, &mut confirmed)?;
    }

    ensure!(
        !confirmed.is_empty(),
        "Could not resolve Desktop or Start Menu folders"
    );
    Ok(confirmed)
}

#[cfg(windows)]
pub fn create_windows_shortcuts(launcher_exe: &Path) -> Result<Vec<String>> {
    let work_dir = launcher_exe.parent().unwrap_or_else(|| Path::new("."));
    let icon_path =
        ensure_game_icon_extracted(work_dir).unwrap_or_else(|_| launcher_exe.to_path_buf());
    create_windows_shortcuts_in_dirs(None, None, launcher_exe, &icon_path)
}

#[cfg(not(windows))]
pub fn create_windows_shortcuts(_launcher_exe: &Path) -> Result<Vec<String>> {
    Ok(Vec::new())
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn shortcuts_create_quickplay_and_port_and_remove_legacy_links() {
        let tmp = tempfile::tempdir().unwrap();
        let app_dir = tmp.path().join("app");
        let desktop = tmp.path().join("desktop");
        let programs = tmp.path().join("programs");
        fs::create_dir_all(&app_dir).unwrap();
        fs::create_dir_all(&desktop).unwrap();
        fs::create_dir_all(&programs).unwrap();

        let exe = app_dir.join("DukkanGamesPort.exe");
        fs::write(&exe, b"MZ-test").unwrap();
        let icon = ensure_game_icon_extracted(&app_dir).unwrap();
        assert!(icon.is_file());

        // Seed legacy shortcuts in both Desktop and Start Menu folder
        let sm_dir = programs.join("Dukkan Games");
        fs::create_dir_all(&sm_dir).unwrap();
        for dir in [&desktop, &sm_dir] {
            fs::write(dir.join("Dukkan Port.lnk"), b"legacy").unwrap();
            fs::write(dir.join("Grand Theft Auto VI.lnk"), b"legacy").unwrap();
        }

        let created = create_windows_shortcuts_in_dirs(
            Some(&desktop),
            Some(&programs),
            &exe,
            &icon,
        )
        .unwrap();
        assert_eq!(created.len(), 4);

        let _com = ComGuard::init().unwrap();
        for dir in [&desktop, &sm_dir] {
            assert!(!dir.join("Dukkan Port.lnk").exists());
            assert!(!dir.join("Grand Theft Auto VI.lnk").exists());

            let (qp_target, qp_args, qp_icon, qp_idx) =
                read_windows_shortcut_details_unicode(&dir.join("Grand Theft Auto 6.lnk"))
                    .unwrap();
            assert_eq!(
                normalize_shortcut_path(&qp_target),
                normalize_shortcut_path(&exe.to_string_lossy())
            );
            assert_eq!(qp_args, "--quick-play");
            assert_eq!(
                normalize_shortcut_path(&qp_icon),
                normalize_shortcut_path(&icon.to_string_lossy())
            );
            assert_eq!(qp_idx, 0);

            let (port_target, port_args, port_icon, port_idx) =
                read_windows_shortcut_details_unicode(&dir.join("DukkanGames Port.lnk")).unwrap();
            assert_eq!(
                normalize_shortcut_path(&port_target),
                normalize_shortcut_path(&exe.to_string_lossy())
            );
            assert_eq!(port_args, "");
            assert_eq!(
                normalize_shortcut_path(&port_icon),
                normalize_shortcut_path(&exe.to_string_lossy())
            );
            assert_eq!(port_idx, 0);
        }
    }
}

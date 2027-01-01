//! Tauri commands for the Launcher's Mods tab, backed by `larp-modman`,
//! static PE header/import checks (`mods/pe.rs`), and staged installer (`mods/install.rs`).
//!
//! Operates on `<engine_dir>\mods\` beside `DukkanGamesEngine.exe` (or on
//! `config.paths.mods_dir` when set). Active Arabic localization DLLs
//! (`gta6_arabic_fr.dll`, `gta6_arabic_subs.dll`) are exposed read-only with
//! `managedBy: "arabic_localization"` and every mutating operation refuses
//! them with `PermissionDenied`.

mod install;
mod pe;

use std::{
    collections::{HashMap, HashSet},
    fs,
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Component, Path, PathBuf},
    sync::{
        LazyLock, Mutex, TryLockError,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

static ATOMIC_TEMP_SEQ: AtomicU64 = AtomicU64::new(0);
static STANDARD_MODS_MUTEX: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));
/// Held during user-initiated mod folder changes so concurrent operations never interleave.
static CHANGES: Mutex<()> = Mutex::new(());

use anyhow::{Context, Result, bail, ensure};
use reqwest::blocking::Client;
use serde::Serialize;
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Emitter};
use tempfile::NamedTempFile;
use zip::ZipArchive;

use crate::{config::Config, process};

pub const STANDARD_MODS_ARCHIVE_CDN_URL: &str =
    "https://cdn.dukkangames.com/mods/DukkanGames-StandardMods-v0.8.4.zip";
pub const STANDARD_MODS_ARCHIVE_GITHUB_URL: &str =
    "https://github.com/Lhbsh12/dukkangames-port/releases/download/v0.8.4-dukkangames.2/DukkanGames-StandardMods-v0.8.4.zip";
pub const STANDARD_MODS_ARCHIVE_SHA256: &str =
    "b54883b988f8f84a0866fb208d909577d46ec7290d0320d9a68c12a2add35b49";
const STANDARD_MODS_ARCHIVE_URLS: &[&str] = &[
    STANDARD_MODS_ARCHIVE_CDN_URL,
    STANDARD_MODS_ARCHIVE_GITHUB_URL,
];
const MAX_STANDARD_MODS_DOWNLOAD: u64 = 64 * 1024 * 1024;
const MAX_STANDARD_MODS_MEMBER: u64 = 32 * 1024 * 1024;
const MAX_STANDARD_MODS_UNPACKED: u64 = 128 * 1024 * 1024;
const MAX_STANDARD_MODS_ENTRIES: usize = 1024;

pub const REQUIRED_STANDARD_PRESET_FILES: &[&str] = &[
    "xinput1_4.dll",
    "vise-menu.asi",
    "MangoMenu.asi",
    "companions/vise-host/ViceHook.dll",
    "companions/vise-host/vise_core.dll",
    "companions/vise-host/vise-bundle.json",
    "companions/vise-host/vise.ini",
    "companions/vise-host/profiles/1.0.2.1.json",
    "companions/vise-host/profiles/natives.1.0.2.1.json",
    "companions/vise-menu/locales/ar.json",
    "companions/vise-menu/vise-menu-settings.json",
    "companions/mango-menu/MangoMenu/locales/en-US.ini",
    "companions/mango-menu/MangoMenu/locales/ar-SA.ini",
    "companions/mango-menu/MangoMenu/settings.ini",
    "companions/mango-menu/MangoMenu/banner.png",
    "companions/mango-menu/MangoMenu/mangologo.png",
    "companions/mango-menu/MangoMenu/vehicles.txt",
    "companions/mango-menu/MangoMenu/weapons.txt",
    "companions/mango-menu/MangoMenu/locations.txt",
    "companions/mango-menu/MangoMenu/objects.txt",
    "companions/mango-menu/MangoMenu/peds.txt",
    "companions/mango-menu/MangoMenu/themes/mango.ini",
];

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct StandardModsProgress<'a> {
    stage: &'a str,
    message: &'a str,
    bytes: u64,
    total: Option<u64>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct StandardModsRepairReport {
    pub seeded_mods: usize,
    pub repaired_files: usize,
    pub upgraded_locales: usize,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct StandardModsEnsureResult {
    pub downloaded_presets: bool,
    pub repair: StandardModsRepairReport,
}

/// Returns `true` while a built-in mods recovery or repair operation holds the lock.
pub fn is_standard_mods_busy() -> bool {
    STANDARD_MODS_MUTEX.try_lock().is_err()
}

fn emit_standard_progress(
    app: Option<&AppHandle>,
    stage: &str,
    message: &str,
    bytes: u64,
    total: Option<u64>,
) {
    if let Some(app) = app {
        let _ = app.emit(
            "standard-mods-progress",
            StandardModsProgress {
                stage,
                message,
                bytes,
                total,
            },
        );
    }
}

fn emit_standard_updated(app: Option<&AppHandle>) {
    if let Some(app) = app {
        let _ = app.emit("standard-mods-updated", ());
    }
}

fn is_reparse_or_symlink(meta: &fs::Metadata) -> bool {
    if meta.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        if (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
            return true;
        }
    }
    false
}

fn check_not_symlink_path(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) if is_reparse_or_symlink(&meta) => Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!(
                "{} is a symlink or junction; refusing to write through linked paths",
                path.display()
            ),
        )),
        Ok(_) => Ok(()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err),
    }
}

/// Returns `true` when `presets_dir` is a regular (non-symlink) directory containing
/// every required built-in mod binary, host companion, locale, and asset file non-empty.
pub fn standard_presets_complete(presets_dir: &Path) -> bool {
    let Ok(dir_meta) = fs::symlink_metadata(presets_dir) else {
        return false;
    };
    if !dir_meta.is_dir() || is_reparse_or_symlink(&dir_meta) {
        return false;
    }
    for rel in REQUIRED_STANDARD_PRESET_FILES {
        let path = presets_dir.join(rel);
        let Ok(meta) = fs::symlink_metadata(&path) else {
            return false;
        };
        if !meta.is_file() || is_reparse_or_symlink(&meta) || meta.len() == 0 {
            return false;
        }
    }
    true
}

type Reply<T> = std::result::Result<T, String>;

fn reply<T>(result: Result<T>) -> Reply<T> {
    result.map_err(|error| format!("{error:#}"))
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModList {
    pub dir: PathBuf,
    pub all_off: bool,
    /// `LARP_NO_MODS=1` is set in the environment and disables 100% of mods.
    pub env_off: bool,
    /// Present if the mods folder sits inside the game install directory (read-only mode).
    pub game_folder: Option<PathBuf>,
    pub mods: Vec<ModRow>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModRow {
    pub name: String,
    pub path: PathBuf,
    pub kind: &'static str,
    pub size: u64,
    pub enabled: bool,
    pub position: Option<usize>,
    /// The enabled ASI host mod (`ViceHook.dll`) that loads this `.asi` file, if active.
    pub host: Option<String>,
    pub is_host: bool,
    pub problem: Option<Problem>,
    pub managed_by: Option<&'static str>,
}

/// Why a mod may not load. The UI maps each code to localized guidance.
#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Problem {
    /// `broken`, `not64Bit`, `notDll`, `unreadable`, `duplicate` or `missingDlls`.
    pub code: &'static str,
    /// Missing DLL names when `code == "missingDlls"`.
    pub names: Vec<String>,
}

impl Problem {
    fn new(code: &'static str) -> Self {
        Problem {
            code,
            names: Vec::new(),
        }
    }
}

/// What `mods_install` did. When `conflicts` is non-empty, nothing was written yet
/// and the user must confirm replacement (`overwrite: true`).
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallReport {
    pub list: ModList,
    pub installed: Vec<String>,
    pub conflicts: Vec<String>,
    pub notes: Vec<String>,
}

/// Mods that load `.asi` files themselves, in lowercase.
const ASI_HOSTS: [&str; 1] = ["vicehook.dll"];

fn mods_dir(config: &Config) -> Result<PathBuf> {
    if !config.paths.mods_dir.as_os_str().is_empty() {
        return Ok(config.paths.mods_dir.clone());
    }
    Ok(process::runtime_dir(&config.paths.larp_exe)?.join("mods"))
}

const COMPANIONS_STASH_DIR: &str = ".companions";

const LEGACY_VISE_AR_SHA256: &[&str] = &[
    "14a1c7e0659794abec328391925000141f562f9a49118432b238d932f42a45aa", // v0.8.0 LF
    "9117f64bee6337e9fa1b14ed1b2c63c0f8792bf8465ead618d45f8c5a884ba8e", // v0.8.0 CRLF
    "4b67bdde6fdaed1f2ab16a48a893926ca8e0b3d3c69d4c9a34437f3b6f95417c", // v0.8.1 LF
    "c1fdda501437d69f2a892874edf262a1c72b1c52d7ce55cea63f14cdaed9f481", // v0.8.1 CRLF
    "e0a4d1314d64cda4de031ea536140a789a79c380841a118908767907fd7ce9c3", // v0.8.2-pre-audit LF
    "76db4c15908dbe8404f48c50cecb77c975bf447906a1895b36ec16f0a6e538b8", // v0.8.2-pre-audit CRLF
    "194b524e7f59f40c0e731ca66daa2cfa2643dca296d974fec5379d988119b04e", // v0.8.2 LF
    "6b013c627ab5914a22cf65b65e30b6b9cbd4aa79b50bfd7ab49c8a212ef8544e", // v0.8.2 CRLF
    "3dd103b9a1f0dcb35a99bbf7380727216a4a7c5de4f9f1b44d6e50aefbcf5c95", // v0.8.3-pre LF
    "a6bab1d0f9de1cb2559c9e1f5508c97372822334d5eb949d429b8a8f4c4d763a", // v0.8.3-pre CRLF
    "21817f7914f6c7f71ceb05705c440f5434cd8d87c7d73af96a255b144d205969", // v0.8.3-v1.0-rc 770KB LF
    "586a79041afc4af0c874f3686741de62980342f4c6b9feb95d3b03d0c5b52b1b", // v0.8.3-v1.0-rc 770KB CRLF
];

const LEGACY_MANGO_AR_SHA256: &[&str] = &[
    "9c877df8755c396854efbe4f18ba8ba3b9eb0b96bb1c2231c33716c4dc96011e", // v0.8.0 LF
    "f4b89154a022648367cb6d02a7ac9083b604cc596bd29375413afabcc95309c5", // v0.8.0 CRLF
    "b7b8db309b5400cae485a1187e32a7cac870bca83f3e7f9fb46b02b6b62c31fb", // v0.8.1 LF
    "6f5ed853f8dbf0253c2b5b79d4144ab95902ae3d577b40d36be6c63ce2078aaa", // v0.8.1 CRLF
    "602aa4a3f5cbdbbae5881b410ccf885d2b88cfbd7db8966fc4af4f90538031eb", // v0.8.2-pre-audit LF
    "c476884042ba2cf83442c34bd969a963c3d5a038e3e30cdcb9fc4899157114a2", // v0.8.2-pre-audit CRLF
    "f4d0b3e9509024f9aab3429a72d56d9c16b647fa63077e53c92c6c927465c415", // v0.8.2 LF
    "5d85389ecdfa8534128b02e7b406901a4a4ff0f952af34a3d4169eeb0a14fa92", // v0.8.2 CRLF
    "0e99baf5e42f25fbd010696a99bc430b73877653f65f02021879a6715764697a", // v0.8.3-pre LF
    "f4cc74cb9a76cbdc517a18880fa34417c67be0340fd85a7656903c401d3b3b19", // v0.8.3-pre CRLF
];

struct StandardCompanionSpec {
    mod_name: &'static str,
    companion_dir: &'static str,
    /// Relative paths (DLLs, bundle manifests, or profile data) that must only sit in `mods\` while `mod_name` is enabled.
    runtime_files: &'static [&'static str],
    /// Config/seed files copied once on enable/restore if missing (preserving user edits).
    seed_files: &'static [&'static str],
    /// Copy any missing files from the companion preset tree on enable/restore.
    copy_missing_tree: bool,
    /// Bundled locale files `(rel_path, legacy_shipped_sha256s)` upgraded only when missing or matching a legacy shipped hash.
    managed_locale_files: &'static [(&'static str, &'static [&'static str])],
}

const STANDARD_COMPANIONS: &[StandardCompanionSpec] = &[
    StandardCompanionSpec {
        mod_name: "xinput1_4.dll",
        companion_dir: "vise-host",
        runtime_files: &[
            "ViceHook.dll",
            "vise_core.dll",
            "vise-bundle.json",
            "profiles/1.0.2.1.json",
            "profiles/natives.1.0.2.1.json",
        ],
        seed_files: &["vise.ini"],
        copy_missing_tree: false,
        managed_locale_files: &[],
    },
    StandardCompanionSpec {
        mod_name: "vise-menu.asi",
        companion_dir: "vise-menu",
        runtime_files: &[],
        seed_files: &["vise-menu-settings.json"],
        copy_missing_tree: false,
        managed_locale_files: &[("locales/ar.json", LEGACY_VISE_AR_SHA256)],
    },
    StandardCompanionSpec {
        mod_name: "MangoMenu.asi",
        companion_dir: "mango-menu",
        runtime_files: &[],
        seed_files: &[],
        copy_missing_tree: true,
        managed_locale_files: &[("MangoMenu/locales/ar-SA.ini", LEGACY_MANGO_AR_SHA256)],
    },
];

const VISE_HOST_DLL: &str = "xinput1_4.dll";
const HIDDEN_RUNTIME_DLLS: &[&str] = &["ViceHook.dll", "vise_core.dll"];
const EXCLUSIVE_MOD_MENUS: &[&str] = &["vise-menu.asi", "MangoMenu.asi"];
const STANDARD_MOD_FILES: &[&str] = &[VISE_HOST_DLL, "vise-menu.asi", "MangoMenu.asi"];

fn is_standard_mod(name: &str) -> bool {
    STANDARD_MOD_FILES
        .iter()
        .any(|entry| entry.eq_ignore_ascii_case(name))
}

fn is_hidden_support_mod(name: &str) -> bool {
    name.eq_ignore_ascii_case(VISE_HOST_DLL)
        || HIDDEN_RUNTIME_DLLS
            .iter()
            .any(|entry| entry.eq_ignore_ascii_case(name))
}

fn is_protected_standard_file(name: &str) -> bool {
    is_standard_mod(name)
        || HIDDEN_RUNTIME_DLLS
            .iter()
            .any(|entry| entry.eq_ignore_ascii_case(name))
}

fn is_managed_locale_rel_path(rel_norm: &str) -> bool {
    rel_norm.eq_ignore_ascii_case("locales/ar.json")
        || rel_norm.eq_ignore_ascii_case("MangoMenu/locales/ar-SA.ini")
}

fn is_exclusive_mod_menu(name: &str) -> bool {
    EXCLUSIVE_MOD_MENUS
        .iter()
        .any(|entry| entry.eq_ignore_ascii_case(name))
}

fn is_asi_name(name: &str) -> bool {
    Path::new(name)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("asi"))
}

fn exclusive_peers(name: &str) -> Vec<&'static str> {
    if !is_exclusive_mod_menu(name) {
        return Vec::new();
    }
    EXCLUSIVE_MOD_MENUS
        .iter()
        .copied()
        .filter(|entry| !entry.eq_ignore_ascii_case(name))
        .collect()
}

fn disable_exclusive_peers(dir: &Path, name: &str) -> io::Result<Vec<String>> {
    let mut disabled: Vec<String> = Vec::new();
    for peer in exclusive_peers(name) {
        match larp_modman::disable(dir, peer) {
            Ok(()) => {
                if let Err(err) = stash_companions_on_disable(dir, peer) {
                    let _ = larp_modman::enable(dir, peer);
                    for prev in disabled.iter().rev() {
                        let _ = larp_modman::enable(dir, prev);
                    }
                    return Err(err);
                }
                disabled.push(peer.to_owned());
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => {
                for prev in disabled.iter().rev() {
                    let _ = larp_modman::enable(dir, prev);
                }
                return Err(err);
            }
        }
    }
    Ok(disabled)
}

fn has_enabled_asi(dir: &Path) -> io::Result<bool> {
    Ok(larp_modman::list(dir)?
        .into_iter()
        .any(|m| m.managed_by.is_none() && m.enabled && m.kind == larp_modman::ModKind::Asi))
}

/// Auto-enables `xinput1_4.dll` (+ companions) when `enable_if_needed` is true and
/// at least one `.asi` plugin is enabled, and auto-disables `xinput1_4.dll`
/// (+ stashes companions) whenever no `.asi` plugin remains enabled.
/// Returns `Ok(true)` if `xinput1_4.dll` was newly enabled from `mods\disabled\`.
fn auto_manage_vise_host(
    dir: &Path,
    presets_dir: &Path,
    enable_if_needed: bool,
) -> io::Result<bool> {
    let any_asi = has_enabled_asi(dir)?;
    let entries = larp_modman::list(dir)?;
    let host = entries
        .iter()
        .find(|m| m.managed_by.is_none() && m.name.eq_ignore_ascii_case(VISE_HOST_DLL));

    if any_asi {
        if enable_if_needed {
            match host {
                Some(h) if !h.enabled => {
                    larp_modman::enable(dir, VISE_HOST_DLL)?;
                    if let Err(err) = sync_companions_on_enable(dir, presets_dir, VISE_HOST_DLL) {
                        let _ = stash_companions_on_disable(dir, VISE_HOST_DLL);
                        let _ = larp_modman::disable(dir, VISE_HOST_DLL);
                        return Err(err);
                    }
                    return Ok(true);
                }
                Some(_) => {
                    sync_companions_on_enable(dir, presets_dir, VISE_HOST_DLL)?;
                }
                None => {
                    if let Some(payload) = find_standard_payload(presets_dir, VISE_HOST_DLL)? {
                        if let Some(spec) = companion_spec(VISE_HOST_DLL) {
                            verify_companion_preset(presets_dir, spec)?;
                        }
                        larp_modman::ensure_writable_dir(dir)?;
                        let host_dst = dir.join(VISE_HOST_DLL);
                        copy_file_atomic(&payload, &host_dst)?;
                        if let Err(err) =
                            sync_companions_on_enable(dir, presets_dir, VISE_HOST_DLL)
                        {
                            let _ = stash_companions_on_disable(dir, VISE_HOST_DLL);
                            let _ = std::fs::remove_file(&host_dst);
                            return Err(err);
                        }
                        return Ok(true);
                    }
                }
            }
        }
        return Ok(false);
    }

    if host.is_some_and(|h| h.enabled) {
        larp_modman::disable(dir, VISE_HOST_DLL)?;
        stash_companions_on_disable(dir, VISE_HOST_DLL)?;
    }
    Ok(false)
}

fn copy_dir_missing_files(src_dir: &Path, dst_dir: &Path) -> io::Result<()> {
    if !src_dir.is_dir() {
        return Ok(());
    }
    for entry in std::fs::read_dir(src_dir)? {
        let entry = entry?;
        let src_path = entry.path();
        let src_meta = std::fs::symlink_metadata(&src_path)?;
        if is_reparse_or_symlink(&src_meta) {
            continue;
        }
        let dst_path = dst_dir.join(entry.file_name());
        if src_meta.is_dir() {
            copy_dir_missing_files(&src_path, &dst_path)?;
        } else if src_meta.is_file() {
            let needs_copy = match std::fs::symlink_metadata(&dst_path) {
                Err(err) if err.kind() == io::ErrorKind::NotFound => true,
                Ok(dst_meta) if dst_meta.is_file() && !is_reparse_or_symlink(&dst_meta) => {
                    dst_meta.len() == 0 && src_meta.len() > 0
                }
                _ => false,
            };
            if needs_copy {
                copy_file_atomic(&src_path, &dst_path)?;
            }
        }
    }
    Ok(())
}

fn companion_spec(name: &str) -> Option<&'static StandardCompanionSpec> {
    STANDARD_COMPANIONS
        .iter()
        .find(|spec| spec.mod_name.eq_ignore_ascii_case(name))
}

fn copy_file_atomic(src: &Path, dst: &Path) -> io::Result<()> {
    check_not_symlink_path(dst)?;
    if let Some(parent) = dst.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let seq = ATOMIC_TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let tmp_name = format!(
        ".{}.{pid}.{seq}.part",
        dst.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "companion".into())
    );
    let tmp = dst.with_file_name(tmp_name);
    std::fs::copy(src, &tmp)?;
    if dst.is_file() {
        if let Ok(meta) = std::fs::metadata(dst) {
            let mut perms = meta.permissions();
            if perms.readonly() {
                perms.set_readonly(false);
                let _ = std::fs::set_permissions(dst, perms);
            }
        }
    }
    if let Err(err) = std::fs::rename(&tmp, dst) {
        let _ = std::fs::remove_file(&tmp);
        return Err(err);
    }
    Ok(())
}

fn sha256_hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn sync_managed_locale_file_with(
    src: &Path,
    dst: &Path,
    legacy_sha256s: &[&str],
    hash_fn: fn(&[u8]) -> String,
) -> io::Result<bool> {
    if !src.is_file() {
        return Ok(false);
    }
    if !dst.is_file() {
        copy_file_atomic(src, dst)?;
        return Ok(true);
    }
    let src_len = std::fs::metadata(src)?.len();
    let dst_len = std::fs::metadata(dst)?.len();
    let dst_bytes = std::fs::read(dst)?;
    if src_len == dst_len {
        let src_bytes = std::fs::read(src)?;
        if src_bytes == dst_bytes {
            return Ok(false);
        }
    }
    let dst_bytes_no_bom = dst_bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&dst_bytes);
    let dst_hash = hash_fn(&dst_bytes);
    let dst_hash_no_bom = hash_fn(dst_bytes_no_bom);
    if legacy_sha256s.iter().any(|legacy| {
        legacy.eq_ignore_ascii_case(&dst_hash) || legacy.eq_ignore_ascii_case(&dst_hash_no_bom)
    }) {
        copy_file_atomic(src, dst)?;
        return Ok(true);
    }
    Ok(false)
}

fn sync_managed_locale_file(
    src: &Path,
    dst: &Path,
    legacy_sha256s: &[&str],
) -> io::Result<bool> {
    sync_managed_locale_file_with(src, dst, legacy_sha256s, sha256_hex)
}

fn upgrade_installed_companion_locales_with(
    mods_dir: &Path,
    presets_dir: &Path,
    hash_fn: fn(&[u8]) -> String,
) -> io::Result<usize> {
    let mut upgraded = 0usize;
    let mut last_err: Option<io::Error> = None;
    for spec in STANDARD_COMPANIONS {
        if spec.managed_locale_files.is_empty() {
            continue;
        }
        let installed = mods_dir.join(spec.mod_name).is_file()
            || mods_dir
                .join(larp_modman::DISABLED_DIR)
                .join(spec.mod_name)
                .is_file()
            || spec
                .managed_locale_files
                .iter()
                .any(|(rel, _)| mods_dir.join(rel).is_file());
        if !installed {
            continue;
        }
        let master = presets_dir.join("companions").join(spec.companion_dir);
        for (rel, legacy_sha256s) in spec.managed_locale_files {
            match sync_managed_locale_file_with(
                &master.join(rel),
                &mods_dir.join(rel),
                legacy_sha256s,
                hash_fn,
            ) {
                Ok(true) => upgraded += 1,
                Ok(false) => {}
                Err(err) => last_err = Some(err),
            }
        }
    }
    if let Some(err) = last_err {
        return Err(err);
    }
    Ok(upgraded)
}

pub fn upgrade_installed_companion_locales(
    mods_dir: &Path,
    presets_dir: &Path,
) -> io::Result<usize> {
    upgrade_installed_companion_locales_with(mods_dir, presets_dir, sha256_hex)
}

fn move_file_replace(src: &Path, dst: &Path) -> io::Result<()> {
    if let Some(parent) = dst.parent() {
        std::fs::create_dir_all(parent)?;
    }
    if dst.is_file() {
        std::fs::remove_file(dst)?;
    }
    std::fs::rename(src, dst)
}

fn sync_companions_on_enable(dir: &Path, presets_dir: &Path, name: &str) -> io::Result<()> {
    let Some(spec) = companion_spec(name) else {
        return Ok(());
    };
    let stash = dir
        .join(larp_modman::DISABLED_DIR)
        .join(COMPANIONS_STASH_DIR)
        .join(spec.companion_dir);
    let master = presets_dir.join("companions").join(spec.companion_dir);

    for rel in spec.runtime_files {
        let active = dir.join(rel);
        if active.is_file() {
            continue;
        }
        let stashed = stash.join(rel);
        let src = master.join(rel);
        if stashed.is_file() {
            move_file_replace(&stashed, &active)?;
        } else if src.is_file() {
            copy_file_atomic(&src, &active)?;
        }
    }
    for cfg in spec.seed_files {
        let active = dir.join(cfg);
        if active.is_file() {
            continue;
        }
        let src = master.join(cfg);
        if src.is_file() {
            copy_file_atomic(&src, &active)?;
        }
    }
    if name.eq_ignore_ascii_case(VISE_HOST_DLL) {
        repair_vise_plugins_dir(dir)?;
    }
    if spec.copy_missing_tree && master.is_dir() {
        copy_dir_missing_files(&master, dir)?;
    }
    for (rel, legacy_sha256s) in spec.managed_locale_files {
        sync_managed_locale_file(&master.join(rel), &dir.join(rel), legacy_sha256s)?;
    }
    Ok(())
}

fn dir_has_asi(path: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(path) else {
        return false;
    };
    entries.flatten().any(|entry| {
        let p = entry.path();
        p.is_file()
            && p.extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("asi"))
    })
}

/// Repairs a legacy `0.9.x` `plugins_dir = plugins` setting inside `mods\vise.ini`
/// back to `plugins_dir = .` when `mods\plugins\` contains no `.asi` files, so
/// root-level `mods\*.asi` menus load instead of failing silently with `loaded=0`.
fn repair_vise_plugins_dir(dir: &Path) -> io::Result<()> {
    let ini_path = dir.join("vise.ini");
    let Ok(raw) = std::fs::read_to_string(&ini_path) else {
        return Ok(());
    };
    if dir_has_asi(&dir.join("plugins")) {
        return Ok(());
    }
    let eol = if raw.contains("\r\n") { "\r\n" } else { "\n" };
    let trailing_newline = raw.ends_with('\n');
    let mut in_vise = false;
    let mut changed = false;
    let mut out_lines: Vec<String> = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            in_vise = trimmed.eq_ignore_ascii_case("[vise]");
            out_lines.push(line.to_owned());
            continue;
        }
        if in_vise
            && let Some((key, val)) = line.split_once('=')
            && key.trim().eq_ignore_ascii_case("plugins_dir")
        {
            let clean = val.trim().trim_matches('"').trim_end_matches(['/', '\\']);
            if clean.eq_ignore_ascii_case("plugins") {
                let prefix_len = line.len() - val.len();
                let ws_len = val.len() - val.trim_start().len();
                let leading_ws = &val[..ws_len];
                out_lines.push(format!("{}{leading_ws}.", &line[..prefix_len]));
                changed = true;
                continue;
            }
        }
        out_lines.push(line.to_owned());
    }
    if !changed {
        return Ok(());
    }
    let mut updated = out_lines.join(eol);
    if trailing_newline {
        updated.push_str(eol);
    }
    let tmp = ini_path.with_file_name("vise.ini.part");
    std::fs::write(&tmp, updated)?;
    if let Err(err) = std::fs::rename(&tmp, &ini_path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(err);
    }
    Ok(())
}

fn stash_companions_on_disable(dir: &Path, name: &str) -> io::Result<()> {
    let Some(spec) = companion_spec(name) else {
        return Ok(());
    };
    if spec.runtime_files.is_empty() {
        return Ok(());
    }
    let stash = dir
        .join(larp_modman::DISABLED_DIR)
        .join(COMPANIONS_STASH_DIR)
        .join(spec.companion_dir);
    for rel in spec.runtime_files {
        let active = dir.join(rel);
        if active.is_file() {
            move_file_replace(&active, &stash.join(rel))?;
            if let Some(parent) = active.parent()
                && parent != dir
            {
                let _ = std::fs::remove_dir(parent);
            }
        }
    }
    Ok(())
}

fn verify_companion_preset(presets_dir: &Path, spec: &StandardCompanionSpec) -> io::Result<()> {
    let master = presets_dir.join("companions").join(spec.companion_dir);
    for rel in spec.runtime_files {
        if !master.join(rel).is_file() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!(
                    "Missing required runtime companion '{rel}' for {} in {}",
                    spec.mod_name,
                    master.display()
                ),
            ));
        }
    }
    for rel in spec.seed_files {
        if !master.join(rel).is_file() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!(
                    "Missing required seed file '{rel}' for {} in {}",
                    spec.mod_name,
                    master.display()
                ),
            ));
        }
    }
    Ok(())
}

fn seed_companions_on_restore(dir: &Path, presets_dir: &Path, name: &str) -> io::Result<()> {
    let Some(spec) = companion_spec(name) else {
        return Ok(());
    };
    verify_companion_preset(presets_dir, spec)?;
    let master = presets_dir.join("companions").join(spec.companion_dir);
    let stash = dir
        .join(larp_modman::DISABLED_DIR)
        .join(COMPANIONS_STASH_DIR)
        .join(spec.companion_dir);
    for rel in spec.runtime_files {
        let active = dir.join(rel);
        let stashed = stash.join(rel);
        if !active.is_file() && !stashed.is_file() {
            copy_file_atomic(&master.join(rel), &stashed)?;
        }
    }
    for cfg in spec.seed_files {
        let active = dir.join(cfg);
        if active.is_file() {
            continue;
        }
        let src = master.join(cfg);
        if src.is_file() {
            copy_file_atomic(&src, &active)?;
        }
    }
    if name.eq_ignore_ascii_case(VISE_HOST_DLL) {
        repair_vise_plugins_dir(dir)?;
    }
    if spec.copy_missing_tree && master.is_dir() {
        copy_dir_missing_files(&master, dir)?;
    }
    for (rel, legacy_sha256s) in spec.managed_locale_files {
        sync_managed_locale_file(&master.join(rel), &dir.join(rel), legacy_sha256s)?;
    }
    Ok(())
}

fn rollback_enabled(
    dir: &Path,
    enabled_ok: &[String],
    newly_synced: &[String],
    disabled_peers: &[String],
) {
    for prev in newly_synced.iter().rev() {
        let _ = stash_companions_on_disable(dir, prev);
    }
    for prev in enabled_ok.iter().rev() {
        let _ = larp_modman::disable(dir, prev);
    }
    for peer in disabled_peers.iter().rev() {
        let _ = larp_modman::enable(dir, peer);
    }
}

fn standard_mods_dir(config: &Config) -> Result<PathBuf> {
    Ok(process::runtime_dir(&config.paths.larp_exe)?
        .join("presets")
        .join("standard-mods"))
}

fn sweep_standard_presets_temp_dirs(presets_parent: &Path) {
    let Ok(rd) = fs::read_dir(presets_parent) else {
        return;
    };
    for entry in rd.flatten() {
        let name = entry.file_name();
        let text = name.to_string_lossy();
        if text.starts_with(".standard-mods-stage-") || text.starts_with(".standard-mods-old-") {
            let path = entry.path();
            if let Ok(meta) = fs::symlink_metadata(&path)
                && meta.is_dir()
                && !is_reparse_or_symlink(&meta)
            {
                let _ = fs::remove_dir_all(&path);
            }
        }
    }
}

fn validate_standard_preset_rel(raw: &str) -> Result<PathBuf> {
    let normalized = raw.replace('\\', "/");
    let trimmed = normalized.trim_start_matches("./");
    ensure!(
        !trimmed.is_empty() && !trimmed.ends_with('/') && !trimmed.contains('\0') && !trimmed.contains(':'),
        "Unsafe standard-mods archive path: {raw}"
    );
    let mut clean = PathBuf::new();
    for part in trimmed.split('/') {
        ensure!(
            !part.is_empty()
                && part != "."
                && part != ".."
                && !part.ends_with([' ', '.'])
                && !part
                    .chars()
                    .any(|c| c < ' ' || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')),
            "Invalid path component in standard-mods archive: {raw}"
        );
        let stem = part
            .split('.')
            .next()
            .unwrap_or_default()
            .trim_end_matches(' ')
            .to_ascii_uppercase();
        let is_reserved = matches!(
            stem.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        ) || ((stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.len() == 4
            && stem.as_bytes()[3].is_ascii_digit());
        ensure!(
            !is_reserved,
            "Reserved Windows device name in standard-mods archive: {raw}"
        );
        clean.push(part);
    }
    ensure!(
        clean.components().all(|c| matches!(c, Component::Normal(_))),
        "Non-normal path in standard-mods archive: {raw}"
    );
    Ok(clean)
}

fn hash_stream_bounded(source: impl Read, limit: u64) -> Result<String> {
    let mut hasher = Sha256::new();
    let mut limited = source.take(limit + 1);
    let copied = io::copy(&mut limited, &mut hasher)?;
    ensure!(copied <= limit, "Standard mods archive exceeds size limit");
    Ok(format!("{:x}", hasher.finalize()))
}

fn copy_dir_tree_atomic(src_dir: &Path, dst_dir: &Path) -> io::Result<()> {
    fs::create_dir_all(dst_dir)?;
    for entry in fs::read_dir(src_dir)? {
        let entry = entry?;
        let src_path = entry.path();
        let meta = fs::symlink_metadata(&src_path)?;
        if is_reparse_or_symlink(&meta) {
            continue;
        }
        let dst_path = dst_dir.join(entry.file_name());
        if meta.is_dir() {
            copy_dir_tree_atomic(&src_path, &dst_path)?;
        } else if meta.is_file() {
            copy_file_atomic(&src_path, &dst_path)?;
        }
    }
    Ok(())
}

fn extract_verified_standard_presets_archive(
    mut archive_file: impl Read + Seek,
    presets_parent: &Path,
    expected_sha256: &str,
) -> Result<()> {
    let actual_sha = hash_stream_bounded(&mut archive_file, MAX_STANDARD_MODS_DOWNLOAD)?;
    ensure!(
        actual_sha.eq_ignore_ascii_case(expected_sha256),
        "SHA-256 verification failed for DukkanGames-StandardMods archive: expected {expected_sha256}, got {actual_sha}"
    );
    archive_file.seek(SeekFrom::Start(0))?;
    let mut archive =
        ZipArchive::new(archive_file).context("Opening DukkanGames-StandardMods archive")?;
    ensure!(
        archive.len() <= MAX_STANDARD_MODS_ENTRIES,
        "Standard mods archive contains too many entries"
    );

    let stage = tempfile::Builder::new()
        .prefix(".standard-mods-stage-")
        .tempdir_in(presets_parent)
        .context("Creating staging directory for standard-mods")?;

    let mut total_unpacked = 0u64;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).context("Reading standard-mods ZIP entry")?;
        if entry.is_symlink()
            || entry
                .unix_mode()
                .is_some_and(|mode| (mode & 0o170000) == 0o120000)
        {
            anyhow::bail!("Symlinks inside standard-mods archive are not allowed");
        }
        let norm = entry.name().replace('\\', "/");
        if entry.is_dir() || norm.ends_with('/') {
            continue;
        }
        let clean_rel = validate_standard_preset_rel(&norm)?;
        let out_path = stage.path().join(&clean_rel);
        if let Some(parent) = out_path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut out_file = fs::File::create(&out_path)?;
        let written = io::copy(
            &mut entry.by_ref().take(MAX_STANDARD_MODS_MEMBER + 1),
            &mut out_file,
        )?;
        ensure!(
            written <= MAX_STANDARD_MODS_MEMBER,
            "Standard mods archive entry {} exceeds member size limit",
            clean_rel.display()
        );
        total_unpacked = total_unpacked.saturating_add(written);
        ensure!(
            total_unpacked <= MAX_STANDARD_MODS_UNPACKED,
            "Standard mods archive exceeds total unpacked size limit"
        );
    }

    ensure!(
        standard_presets_complete(stage.path()),
        "Downloaded standard-mods archive is missing required built-in mod files"
    );

    let target = presets_parent.join("standard-mods");
    check_not_symlink_path(&target)?;

    if target.exists() {
        let seq = ATOMIC_TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let old_backup = presets_parent.join(format!(
            ".standard-mods-old-{}-{seq}",
            std::process::id()
        ));
        match fs::rename(&target, &old_backup) {
            Ok(()) => {
                let stage_path = stage.keep();
                if let Err(err) = fs::rename(&stage_path, &target) {
                    let _ = fs::rename(&old_backup, &target);
                    let _ = fs::remove_dir_all(&stage_path);
                    return Err(err).context("Installing verified presets/standard-mods");
                }
                let _ = fs::remove_dir_all(&old_backup);
            }
            Err(_) => {
                // Fallback when antivirus or another process holds a read handle inside old presets:
                // atomically replace individual files in place without removing existing directory.
                copy_dir_tree_atomic(stage.path(), &target)
                    .context("Updating presets/standard-mods files in place")?;
            }
        }
    } else {
        let stage_path = stage.keep();
        if let Err(err) = fs::rename(&stage_path, &target) {
            let _ = fs::remove_dir_all(&stage_path);
            return Err(err).context("Installing verified presets/standard-mods");
        }
    }

    ensure!(
        standard_presets_complete(&target),
        "Verification failed after installing presets/standard-mods"
    );
    Ok(())
}

fn download_and_extract_standard_presets_with(
    app: Option<&AppHandle>,
    root: &Path,
    urls: &[&str],
    expected_sha256: &str,
    fast_preflight: bool,
    allow_local_http: bool,
) -> Result<()> {
    ensure!(
        larp_modman::game_folder_of(root).is_none(),
        "Refusing to install standard-mods presets inside the game folder"
    );
    check_not_symlink_path(root)?;
    let presets_parent = root.join("presets");
    check_not_symlink_path(&presets_parent)?;
    fs::create_dir_all(&presets_parent).context("Creating presets directory")?;
    sweep_standard_presets_temp_dirs(&presets_parent);
    check_not_symlink_path(&presets_parent.join("standard-mods"))?;

    let timeout_secs = if fast_preflight { 25 } else { 120 };
    let client = Client::builder()
        .https_only(!allow_local_http)
        .redirect(reqwest::redirect::Policy::custom(move |attempt| {
            let url = attempt.url();
            let host = url.host_str();
            let allowed_https = url.scheme() == "https"
                && matches!(
                    host,
                    Some(
                        "cdn.dukkangames.com"
                            | "github.com"
                            | "objects.githubusercontent.com"
                            | "release-assets.githubusercontent.com"
                    )
                );
            let local_test = allow_local_http
                && url.scheme() == "http"
                && matches!(host, Some("127.0.0.1" | "localhost"));
            if attempt.previous().len() < 5 && (allowed_https || local_test) {
                attempt.follow()
            } else {
                attempt.stop()
            }
        }))
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(timeout_secs))
        .user_agent(format!(
            "DukkanGames-Port-Launcher/{}",
            crate::updater::CURRENT_VERSION
        ))
        .build()
        .context("Creating HTTP client for built-in mods recovery")?;

    emit_standard_progress(
        app,
        "downloading",
        "Downloading built-in mod menus packâ€¦",
        0,
        None,
    );

    let mut last_err: Option<anyhow::Error> = None;
    let mut response_opt = None;
    for url in urls {
        match client.get(*url).send().and_then(|r| r.error_for_status()) {
            Ok(resp) => {
                response_opt = Some(resp);
                break;
            }
            Err(err) => {
                last_err = Some(anyhow::Error::from(err).context(format!(
                    "Downloading built-in mod menus pack from {url}"
                )));
            }
        }
    }
    let mut response = match response_opt {
        Some(resp) => resp,
        None => {
            let err = last_err.unwrap_or_else(|| {
                anyhow::anyhow!("Downloading built-in mod menus pack failed")
            });
            emit_standard_progress(app, "error", "Could not download built-in mod menus pack", 0, None);
            return Err(err);
        }
    };

    let total = response.content_length();
    ensure!(
        total.is_none_or(|b| b <= MAX_STANDARD_MODS_DOWNLOAD),
        "Built-in mod menus archive exceeds download size limit"
    );

    let mut tmp_zip = NamedTempFile::new_in(&presets_parent)
        .context("Creating temporary file for standard-mods pack")?;
    let mut buf = vec![0u8; 64 * 1024];
    let mut downloaded = 0u64;
    let mut last_emit = Instant::now();
    loop {
        let n = response.read(&mut buf)?;
        if n == 0 {
            break;
        }
        downloaded = downloaded.saturating_add(n as u64);
        ensure!(
            downloaded <= MAX_STANDARD_MODS_DOWNLOAD,
            "Built-in mod menus archive exceeded download size limit"
        );
        tmp_zip.write_all(&buf[..n])?;
        if last_emit.elapsed() >= Duration::from_millis(90) {
            emit_standard_progress(
                app,
                "downloading",
                "Downloading built-in mod menus packâ€¦",
                downloaded,
                total,
            );
            last_emit = Instant::now();
        }
    }
    tmp_zip.flush()?;
    tmp_zip.seek(SeekFrom::Start(0))?;

    emit_standard_progress(
        app,
        "verifying",
        "Verifying & installing built-in mod menusâ€¦",
        downloaded,
        total,
    );
    if let Err(err) =
        extract_verified_standard_presets_archive(tmp_zip, &presets_parent, expected_sha256)
    {
        emit_standard_progress(app, "error", "Built-in mod menus verification failed", downloaded, total);
        return Err(err);
    }
    emit_standard_progress(app, "ready", "Built-in mod menus restored", downloaded, total);
    Ok(())
}

fn find_mod_file_ci(folder: &Path, name: &str) -> io::Result<Option<PathBuf>> {
    let entries = match fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err),
    };
    for entry in entries {
        let entry = entry?;
        let path = entry.path();
        if path
            .file_name()
            .is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(name))
            && fs::symlink_metadata(&path).is_ok_and(|m| m.is_file() && !is_reparse_or_symlink(&m))
        {
            return Ok(Some(path));
        }
    }
    Ok(None)
}

/// Safely ensures all built-in standard mods (`xinput1_4.dll`, `vise-menu.asi`, `MangoMenu.asi`)
/// and their companions exist inside `mods_dir` from verified `presets_dir`:
/// - Missing built-in mods are seeded atomically into `mods\disabled\` (never force-enabled).
/// - Surviving enabled/disabled states, user-edited configs, custom mods, and `all-off.txt` are preserved.
/// - Missing or 0-byte companions and legacy shipped Arabic locales are repaired cleanly.
/// - Refuses to write inside the game folder or through symlinks/junctions.
pub fn ensure_standard_mods_in_dir(
    mods_dir: &Path,
    presets_dir: &Path,
) -> io::Result<StandardModsRepairReport> {
    ensure_standard_mods_in_dir_for_engine(mods_dir, presets_dir, false)
}

/// Engine-aware variant of [`ensure_standard_mods_in_dir`]. When `preserve_classic_arabic` is
/// `true`, seeds `arabic_data/v1/` without retiring Classic's staged `gta6_arabic_*.{dll,ini}`.
pub fn ensure_standard_mods_in_dir_for_engine(
    mods_dir: &Path,
    presets_dir: &Path,
    preserve_classic_arabic: bool,
) -> io::Result<StandardModsRepairReport> {
    larp_modman::ensure_writable_dir(mods_dir)?;
    check_not_symlink_path(mods_dir)?;
    let disabled_dir = mods_dir.join(larp_modman::DISABLED_DIR);
    check_not_symlink_path(&disabled_dir)?;
    let migrate_res = if preserve_classic_arabic {
        crate::arabic_mod::seed_v1_from_legacy_arabic_data(mods_dir)
    } else {
        crate::arabic_mod::migrate_legacy_to_v1_if_present(mods_dir)
    };
    if let Err(err) = migrate_res {
        eprintln!("Arabic v1 migration warning: {err:#}");
    }
    let all_off = larp_modman::is_all_off(mods_dir);
    let mut report = StandardModsRepairReport::default();

    for name in STANDARD_MOD_FILES {
        let Some(payload) = find_standard_payload(presets_dir, name)? else {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!("Standard mod payload not found for {name}"),
            ));
        };
        let file_name = payload
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| (*name).to_owned());
        if let Some(spec) = companion_spec(&file_name) {
            verify_companion_preset(presets_dir, spec)?;
        }

        let enabled_path = find_mod_file_ci(mods_dir, &file_name)?;
        let disabled_path = find_mod_file_ci(&disabled_dir, &file_name)?;

        match (enabled_path, disabled_path) {
            (None, None) => {
                fs::create_dir_all(&disabled_dir)?;
                let dest = disabled_dir.join(&file_name);
                copy_file_atomic(&payload, &dest)?;
                if let Err(err) = seed_companions_on_restore(mods_dir, presets_dir, &file_name) {
                    let _ = fs::remove_file(&dest);
                    return Err(err);
                }
                report.seeded_mods += 1;
            }
            (Some(active), _) => {
                if fs::metadata(&active)?.len() == 0 {
                    copy_file_atomic(&payload, &active)?;
                    report.repaired_files += 1;
                }
                if all_off {
                    seed_companions_on_restore(mods_dir, presets_dir, &file_name)?;
                } else {
                    sync_companions_on_enable(mods_dir, presets_dir, &file_name)?;
                }
            }
            (None, Some(inactive)) => {
                if fs::metadata(&inactive)?.len() == 0 {
                    copy_file_atomic(&payload, &inactive)?;
                    report.repaired_files += 1;
                }
                seed_companions_on_restore(mods_dir, presets_dir, &file_name)?;
            }
        }
    }

    if !all_off {
        auto_manage_vise_host(mods_dir, presets_dir, true)?;
    }
    report.upgraded_locales = upgrade_installed_companion_locales(mods_dir, presets_dir)?;
    crate::arabic_mod::sync_mod_locales_for_mode(
        mods_dir,
        crate::arabic_mod::is_arabic_active(mods_dir),
    );
    Ok(report)
}

fn ensure_standard_presets_ready_locked(
    app: Option<&AppHandle>,
    root: &Path,
    fast_preflight: bool,
) -> Result<bool> {
    let presets_dir = root.join("presets").join("standard-mods");
    if standard_presets_complete(&presets_dir) {
        return Ok(false);
    }
    download_and_extract_standard_presets_with(
        app,
        root,
        STANDARD_MODS_ARCHIVE_URLS,
        STANDARD_MODS_ARCHIVE_SHA256,
        fast_preflight,
        false,
    )?;
    Ok(true)
}

/// Ensures `presets/standard-mods` is complete (downloading the SHA-256-verified recovery pack
/// from CDN with GitHub fallback if missing or incomplete) and safely seeds/repairs missing
/// built-in mods and companions inside `mods_dir`.
#[allow(dead_code)]
pub fn ensure_standard_mods(
    app: Option<&AppHandle>,
    root: &Path,
    mods_dir: &Path,
    fast_preflight: bool,
) -> Result<StandardModsEnsureResult> {
    ensure_standard_mods_for_engine(app, root, mods_dir, fast_preflight, false)
}

/// Engine-aware variant of [`ensure_standard_mods`].
pub fn ensure_standard_mods_for_engine(
    app: Option<&AppHandle>,
    root: &Path,
    mods_dir: &Path,
    fast_preflight: bool,
    preserve_classic_arabic: bool,
) -> Result<StandardModsEnsureResult> {
    if larp_modman::game_folder_of(root).is_some() || larp_modman::game_folder_of(mods_dir).is_some()
    {
        return Ok(StandardModsEnsureResult::default());
    }
    let _guard = STANDARD_MODS_MUTEX.lock().unwrap_or_else(|e| e.into_inner());
    let downloaded_presets = ensure_standard_presets_ready_locked(app, root, fast_preflight)?;
    let presets_dir = root.join("presets").join("standard-mods");
    let repair = ensure_standard_mods_in_dir_for_engine(
        mods_dir,
        &presets_dir,
        preserve_classic_arabic,
    )?;
    if downloaded_presets || repair.seeded_mods > 0 || repair.repaired_files > 0 || repair.upgraded_locales > 0 {
        emit_standard_updated(app);
    }
    Ok(StandardModsEnsureResult {
        downloaded_presets,
        repair,
    })
}

/// Async-friendly recovery wrapper used by the launcher's Restore Default button:
/// ensures `presets/standard-mods` exists (recovering online if missing), restores `name`
/// (and `xinput1_4.dll` if needed for an `.asi` menu), and returns the updated `ModList`.
pub fn restore_standard_mod_with_recovery(
    app: Option<&AppHandle>,
    config: &Config,
    name: &str,
) -> Result<ModList> {
    let _guard = STANDARD_MODS_MUTEX.lock().unwrap_or_else(|e| e.into_inner());
    let root = process::runtime_dir(&config.paths.larp_exe)?;
    let dir = mods_dir(config)?;
    let presets = root.join("presets").join("standard-mods");
    if !standard_presets_complete(&presets) && larp_modman::game_folder_of(&root).is_none() {
        ensure_standard_presets_ready_locked(app, &root, false)?;
    }
    let list = restore_standard_mod_local(config, name)?;
    if is_asi_name(name) && !find_mod_file_ci(&dir, VISE_HOST_DLL)?.is_some()
        && !find_mod_file_ci(&dir.join(larp_modman::DISABLED_DIR), VISE_HOST_DLL)?.is_some()
    {
        let _ = restore_standard_mod_local(config, VISE_HOST_DLL);
    }
    emit_standard_updated(app);
    snapshot(dir).or(Ok(list))
}

/// Async-friendly enable wrapper: if toggling on a built-in mod or `.asi` plugin while
/// `presets/standard-mods` is missing/incomplete, recovers the verified preset pack first
/// so companions and the auto-managed VISE host never fail silently.
pub fn enable_mod_with_recovery(
    app: Option<&AppHandle>,
    config: &Config,
    name: &str,
) -> Result<ModList> {
    let needs_presets = is_standard_mod(name) || is_asi_name(name);
    if needs_presets
        && let Ok(root) = process::runtime_dir(&config.paths.larp_exe)
        && larp_modman::game_folder_of(&root).is_none()
    {
        let presets = root.join("presets").join("standard-mods");
        if !standard_presets_complete(&presets) {
            let _guard = STANDARD_MODS_MUTEX.lock().unwrap_or_else(|e| e.into_inner());
            if let Err(err) = ensure_standard_presets_ready_locked(app, &root, true) {
                eprintln!("Built-in mod preset recovery warning before enable: {err:#}");
            }
        }
    }
    let list = mods_enable_local(config, name)?;
    emit_standard_updated(app);
    Ok(list)
}

pub fn ensure_all_standard_mods_for_config(
    app: Option<&AppHandle>,
    config: &Config,
) -> Result<ModList> {
    let root = process::runtime_dir(&config.paths.larp_exe)?;
    let dir = mods_dir(config)?;
    let classic_selected = config
        .last_active_engine
        .as_deref()
        .is_some_and(|e| e.eq_ignore_ascii_case("classic"))
        || (config.last_active_engine.is_none()
            && config.launch.engine.eq_ignore_ascii_case("classic"));
    let preserve_classic_arabic = classic_selected
        && crate::arabic_mod::normalize_mode(&config.arabic_mode) != crate::arabic_mod::MODE_OFF;
    ensure_standard_mods_for_engine(app, &root, &dir, false, preserve_classic_arabic)?;
    snapshot(dir)
}

fn find_standard_payload(presets_dir: &Path, name: &str) -> io::Result<Option<PathBuf>> {
    if !presets_dir.is_dir() {
        return Ok(None);
    }
    for entry in std::fs::read_dir(presets_dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.is_file()
            && path
                .file_name()
                .is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(name))
        {
            return Ok(Some(path));
        }
    }
    Ok(None)
}

fn is_asi_host(name: &str) -> bool {
    ASI_HOSTS.contains(&name.to_lowercase().as_str())
}

/// Folders and enabled mod names searched when resolving a mod's PE import table.
struct Provided {
    mods: HashSet<String>,
    folders: Vec<PathBuf>,
}

impl Provided {
    fn has(&self, dll: &str) -> bool {
        let dll = dll.to_lowercase();
        dll.starts_with("api-ms-")
            || dll.starts_with("ext-ms-")
            || self.mods.contains(&dll)
            || self
                .folders
                .iter()
                .any(|folder| folder.join(&dll).is_file())
    }
}

/// Builds DLL lookup scope from `dir` (`mods\`) and ALL enabled `larp_modman::list(dir)` entries
/// BEFORE any UI filtering of `HIDDEN_RUNTIME_DLLS` / `VISE_HOST_DLL` (A2).
fn provided_dlls(dir: &Path, entries: &[larp_modman::ModEntry]) -> Provided {
    let mut folders = vec![dir.to_owned()];
    // `mods` is beside DukkanGamesEngine.exe; the native engine sits in `native` beside it.
    if let Some(beside) = dir.parent() {
        folders.extend([beside.to_owned(), beside.join("native")]);
    }
    if let Some(windows) = std::env::var_os("WINDIR").map(PathBuf::from) {
        folders.extend([windows.join("System32"), windows]);
    }
    if let Some(path) = std::env::var_os("PATH") {
        folders.extend(std::env::split_paths(&path).filter(|folder| folder.is_absolute()));
    }
    Provided {
        mods: entries
            .iter()
            .filter(|entry| entry.enabled)
            .map(|entry| entry.name.to_lowercase())
            .collect(),
        folders,
    }
}

fn problem_of(path: &Path, provided: &Provided) -> Option<Problem> {
    let needed = match pe::inspect(path) {
        Err(_) => return Some(Problem::new("unreadable")),
        Ok(Err(fault)) => return Some(Problem::new(fault.code())),
        Ok(Ok(needed)) => needed,
    };
    let names: Vec<String> = needed
        .into_iter()
        .filter(|dll| !provided.has(dll))
        .collect();
    (!names.is_empty()).then_some(Problem {
        code: "missingDlls",
        names,
    })
}

fn snapshot(dir: PathBuf) -> Result<ModList> {
    let entries = larp_modman::list(&dir).with_context(|| format!("Reading {}", dir.display()))?;
    let host = entries
        .iter()
        .find(|entry| entry.managed_by.is_none() && entry.enabled && is_asi_host(&entry.name))
        .map(|entry| entry.name.clone());
    let mut copies: HashMap<String, usize> = HashMap::new();
    for entry in &entries {
        *copies.entry(entry.name.to_lowercase()).or_default() += 1;
    }
    let provided = provided_dlls(&dir, &entries);
    let mods = entries
        .into_iter()
        .map(|entry| {
            let is_host = entry.managed_by.is_none() && is_asi_host(&entry.name);
            let mod_host = (entry.managed_by.is_none()
                && entry.kind == larp_modman::ModKind::Asi)
                .then(|| host.clone())
                .flatten();
            let problem = if copies[&entry.name.to_lowercase()] > 1 {
                Some(Problem::new("duplicate"))
            } else {
                problem_of(&entry.path, &provided)
            };
            ModRow {
                kind: entry.kind.as_str(),
                host: mod_host,
                is_host,
                problem,
                name: entry.name,
                path: entry.path,
                size: entry.size,
                enabled: entry.enabled,
                position: entry.position,
                managed_by: entry.managed_by.map(larp_modman::ManagedOwner::as_str),
            }
        })
        .collect();
    Ok(ModList {
        all_off: larp_modman::is_all_off(&dir),
        env_off: larp_modman::env_off(),
        game_folder: larp_modman::game_folder_of(&dir),
        mods,
        dir,
    })
}

fn exclusive<T>(
    config: &Config,
    operation: impl FnOnce(&Path) -> Result<T>,
) -> Result<(T, PathBuf)> {
    let _held = match CHANGES.try_lock() {
        Ok(held) => held,
        Err(TryLockError::Poisoned(held)) => held.into_inner(),
        Err(TryLockError::WouldBlock) => bail!("Another change to the mods is still running"),
    };
    let dir = mods_dir(config)?;
    let done = operation(&dir)?;
    Ok((done, dir))
}

fn change(config: &Config, operation: impl FnOnce(&Path) -> io::Result<()>) -> Result<ModList> {
    let dir = mods_dir(config)?;
    operation(&dir)?;
    snapshot(dir)
}

fn folder_to_open(config: &Config) -> Result<PathBuf> {
    let dir = mods_dir(config)?;
    if !dir.is_dir() {
        larp_modman::ensure_writable_dir(&dir).context("Creating the mods folder")?;
    }
    Ok(dir)
}

#[tauri::command]
pub fn mods_list(config: Config) -> Reply<ModList> {
    reply(mods_dir(&config).and_then(snapshot))
}

#[tauri::command]
pub fn mods_set_all_off(config: Config, off: bool) -> Reply<ModList> {
    reply((|| {
        let dir = mods_dir(&config)?;
        let presets = standard_mods_dir(&config)?;
        let existing = larp_modman::list(&dir)?;
        if off {
            larp_modman::set_all_off(&dir, true)?;
            for m in existing.iter().filter(|m| m.managed_by.is_none() && m.enabled) {
                if companion_spec(&m.name).is_some() {
                    stash_companions_on_disable(&dir, &m.name)?;
                }
            }
        } else {
            larp_modman::set_all_off(&dir, false)?;
            let mut synced_companions: Vec<String> = Vec::new();
            let mut disabled_peers: Vec<String> = Vec::new();
            let mut kept_exclusive_menu = false;
            for m in existing.iter().filter(|m| m.managed_by.is_none() && m.enabled) {
                if is_exclusive_mod_menu(&m.name) {
                    if kept_exclusive_menu {
                        if let Err(err) = larp_modman::disable(&dir, &m.name)
                            .and_then(|()| stash_companions_on_disable(&dir, &m.name))
                        {
                            for prev in synced_companions.iter().rev() {
                                let _ = stash_companions_on_disable(&dir, prev);
                            }
                            for peer in disabled_peers.iter().rev() {
                                let _ = larp_modman::enable(&dir, peer);
                            }
                            let _ = larp_modman::set_all_off(&dir, true);
                            return Err(anyhow::Error::new(err)
                                .context(format!("Disabling conflicting mod menu {}", m.name)));
                        }
                        disabled_peers.push(m.name.clone());
                        continue;
                    }
                    kept_exclusive_menu = true;
                }
                if companion_spec(&m.name).is_some() {
                    if let Err(err) = sync_companions_on_enable(&dir, &presets, &m.name) {
                        for prev in synced_companions.iter().rev() {
                            let _ = stash_companions_on_disable(&dir, prev);
                        }
                        for peer in disabled_peers.iter().rev() {
                            let _ = larp_modman::enable(&dir, peer);
                        }
                        let _ = larp_modman::set_all_off(&dir, true);
                        return Err(anyhow::Error::new(err)
                            .context(format!("Syncing companions for {}", m.name)));
                    }
                    synced_companions.push(m.name.clone());
                }
            }
            if let Err(err) = auto_manage_vise_host(&dir, &presets, true) {
                for prev in synced_companions.iter().rev() {
                    let _ = stash_companions_on_disable(&dir, prev);
                }
                for peer in disabled_peers.iter().rev() {
                    let _ = larp_modman::enable(&dir, peer);
                }
                let _ = larp_modman::set_all_off(&dir, true);
                return Err(anyhow::Error::new(err).context("Updating mod engine state"));
            }
            crate::arabic_mod::sync_mod_locales_for_mode(
                &dir,
                crate::arabic_mod::is_arabic_active(&dir),
            );
        }
        snapshot(dir)
    })())
}

fn mods_enable_local(config: &Config, name: &str) -> Result<ModList> {
    let dir = mods_dir(config)?;
    let presets = standard_mods_dir(config)?;
    let existing = larp_modman::list(&dir)?;
    let was_enabled = existing
        .iter()
        .any(|m| m.managed_by.is_none() && m.name.eq_ignore_ascii_case(name) && m.enabled);
    let mut enabled_ok = if !was_enabled {
        larp_modman::enable(&dir, name)?;
        vec![name.to_owned()]
    } else {
        Vec::new()
    };
    let mut newly_synced: Vec<String> = Vec::new();
    if let Err(err) = sync_companions_on_enable(&dir, &presets, name) {
        rollback_enabled(&dir, &enabled_ok, &newly_synced, &[]);
        return Err(anyhow::Error::new(err).context(format!("Syncing companions for {name}")));
    }
    if !was_enabled {
        newly_synced.push(name.to_owned());
    }
    let disabled_peers = match disable_exclusive_peers(&dir, name) {
        Ok(peers) => peers,
        Err(err) => {
            rollback_enabled(&dir, &enabled_ok, &newly_synced, &[]);
            return Err(anyhow::Error::new(err)
                .context(format!("Disabling conflicting mod menu for {name}")));
        }
    };
    if is_asi_name(name) {
        match auto_manage_vise_host(&dir, &presets, true) {
            Ok(true) => {
                enabled_ok.push(VISE_HOST_DLL.to_owned());
                newly_synced.push(VISE_HOST_DLL.to_owned());
            }
            Ok(false) => {}
            Err(err) => {
                rollback_enabled(&dir, &enabled_ok, &newly_synced, &disabled_peers);
                return Err(anyhow::Error::new(err).context("Enabling VISE host"));
            }
        }
    }
    crate::arabic_mod::sync_mod_locales_for_mode(
        &dir,
        crate::arabic_mod::is_arabic_active(&dir),
    );
    snapshot(dir)
}

#[cfg(test)]
pub fn mods_enable(config: Config, name: String) -> Reply<ModList> {
    reply(mods_enable_local(&config, &name))
}

#[tauri::command]
pub fn mods_enable_many(config: Config, names: Vec<String>) -> Reply<ModList> {
    reply((|| {
        let dir = mods_dir(&config)?;
        let presets = standard_mods_dir(&config)?;
        let existing = larp_modman::list(&dir)?;
        let effective: Vec<&String> = names
            .iter()
            .enumerate()
            .filter(|(idx, name)| {
                let peers = exclusive_peers(name);
                if peers.is_empty() {
                    return true;
                }
                !names[idx + 1..].iter().any(|later| {
                    peers.iter().any(|peer| peer.eq_ignore_ascii_case(later))
                })
            })
            .map(|(_, name)| name)
            .collect();
        let mut enabled_ok: Vec<String> = Vec::new();
        let mut newly_synced: Vec<String> = Vec::new();
        let mut disabled_peers: Vec<String> = Vec::new();
        for name in &effective {
            let was_enabled = existing
                .iter()
                .any(|m| m.managed_by.is_none() && m.name.eq_ignore_ascii_case(name) && m.enabled);
            if !was_enabled {
                if let Err(err) = larp_modman::enable(&dir, name) {
                    rollback_enabled(&dir, &enabled_ok, &newly_synced, &disabled_peers);
                    return Err(anyhow::Error::new(err).context(format!("Enabling {name}")));
                }
                enabled_ok.push((*name).clone());
            }
            if let Err(err) = sync_companions_on_enable(&dir, &presets, name) {
                rollback_enabled(&dir, &enabled_ok, &newly_synced, &disabled_peers);
                return Err(anyhow::Error::new(err)
                    .context(format!("Syncing companions for {name}")));
            }
            if !was_enabled {
                newly_synced.push((*name).clone());
            }
            match disable_exclusive_peers(&dir, name) {
                Ok(peers) => disabled_peers.extend(peers),
                Err(err) => {
                    rollback_enabled(&dir, &enabled_ok, &newly_synced, &disabled_peers);
                    return Err(anyhow::Error::new(err)
                        .context(format!("Disabling conflicting mod menu for {name}")));
                }
            }
        }
        if effective.iter().any(|name| is_asi_name(name))
            && let Err(err) = auto_manage_vise_host(&dir, &presets, true)
        {
            rollback_enabled(&dir, &enabled_ok, &newly_synced, &disabled_peers);
            return Err(anyhow::Error::new(err).context("Enabling VISE host"));
        }
        crate::arabic_mod::sync_mod_locales_for_mode(
            &dir,
            crate::arabic_mod::is_arabic_active(&dir),
        );
        snapshot(dir)
    })())
}

#[tauri::command]
pub fn mods_standard_available(config: Config) -> Reply<Vec<String>> {
    reply((|| {
        let presets = standard_mods_dir(&config)?;
        if !presets.is_dir() {
            return Ok(Vec::new());
        }
        let mut names = Vec::new();
        for entry in std::fs::read_dir(&presets)? {
            let entry = entry?;
            let path = entry.path();
            if path.is_file()
                && larp_modman::mod_kind(&path).is_some()
                && let Some(name) = path.file_name()
            {
                names.push(name.to_string_lossy().into_owned());
            }
        }
        names.sort_by_key(|n| n.to_ascii_lowercase());
        Ok(names)
    })())
}

fn restore_standard_mod_local(config: &Config, name: &str) -> Result<ModList> {
    let dir = mods_dir(config)?;
    let presets = standard_mods_dir(config)?;
    let Some(payload) = find_standard_payload(&presets, name)? else {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("Standard mod payload not found for {name}"),
        )
        .into());
    };
    let file_name = payload
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| name.to_owned());
    if larp_modman::is_arabic_managed(&file_name) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("{file_name} is managed by Arabic Localization"),
        )
        .into());
    }
    let existing = larp_modman::list(&dir)?;
    if existing
        .iter()
        .any(|m| m.name.eq_ignore_ascii_case(&file_name))
    {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("{file_name} is already installed"),
        )
        .into());
    }
    larp_modman::ensure_writable_dir(&dir)?;
    let disabled_dir = dir.join(larp_modman::DISABLED_DIR);
    std::fs::create_dir_all(&disabled_dir)?;
    let dest = disabled_dir.join(&file_name);
    if dest.exists() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("{file_name} is already installed"),
        )
        .into());
    }
    if let Some(spec) = companion_spec(&file_name) {
        verify_companion_preset(&presets, spec)?;
    }
    let part = disabled_dir.join(format!("{file_name}.part"));
    std::fs::copy(&payload, &part)?;
    if let Err(err) = std::fs::rename(&part, &dest) {
        let _ = std::fs::remove_file(&part);
        return Err(err.into());
    }
    if let Err(err) = seed_companions_on_restore(&dir, &presets, &file_name) {
        let _ = std::fs::remove_file(&dest);
        return Err(err.into());
    }
    crate::arabic_mod::sync_mod_locales_for_mode(
        &dir,
        crate::arabic_mod::is_arabic_active(&dir),
    );
    snapshot(dir)
}

#[cfg(test)]
pub fn mods_restore_standard_mod(config: Config, name: String) -> Reply<ModList> {
    reply(restore_standard_mod_local(&config, &name))
}

#[tauri::command]
pub fn mods_disable(config: Config, name: String) -> Reply<ModList> {
    reply((|| {
        if HIDDEN_RUNTIME_DLLS
            .iter()
            .any(|entry| entry.eq_ignore_ascii_case(&name))
        {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!("{name} is managed automatically by the mod engine"),
            )
            .into());
        }
        let dir = mods_dir(&config)?;
        let presets = standard_mods_dir(&config)?;
        larp_modman::disable(&dir, &name)?;
        stash_companions_on_disable(&dir, &name)?;
        auto_manage_vise_host(&dir, &presets, false)?;
        snapshot(dir)
    })())
}

#[tauri::command]
pub fn mods_disable_many(config: Config, names: Vec<String>) -> Reply<ModList> {
    reply((|| {
        if let Some(protected) = names
            .iter()
            .find(|n| HIDDEN_RUNTIME_DLLS.iter().any(|e| e.eq_ignore_ascii_case(n)))
        {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!("{protected} is managed automatically by the mod engine"),
            )
            .into());
        }
        let dir = mods_dir(&config)?;
        let presets = standard_mods_dir(&config)?;
        let existing = larp_modman::list(&dir)?;
        for name in &names {
            if existing
                .iter()
                .any(|m| m.managed_by.is_none() && m.name.eq_ignore_ascii_case(name) && m.enabled)
            {
                larp_modman::disable(&dir, name)?;
            }
            stash_companions_on_disable(&dir, name)?;
        }
        auto_manage_vise_host(&dir, &presets, false)?;
        snapshot(dir)
    })())
}

/// Installs picked or dropped mod files, folders, or `.zip` archives into `mods\`.
/// Serialized with `STANDARD_MODS_MUTEX` and `CHANGES` so concurrent auto-recovery
/// and drag-and-drop installs never race.
#[tauri::command(async)]
pub fn mods_install(
    config: Config,
    sources: Vec<PathBuf>,
    overwrite: bool,
) -> Reply<InstallReport> {
    reply((|| {
        let _std_guard = STANDARD_MODS_MUTEX.lock().unwrap_or_else(|e| e.into_inner());
        let presets = standard_mods_dir(&config).ok();
        let (outcome, dir) = exclusive(&config, |dir| {
            let outcome = install::install(dir, &sources, overwrite)?;
            if outcome.conflicts.is_empty() && !outcome.installed.is_empty() {
                for installed_name in &outcome.installed {
                    if larp_modman::mod_kind(Path::new(installed_name)).is_some() {
                        disable_exclusive_peers(dir, installed_name)?;
                    }
                }
                if outcome.installed.iter().any(|name| is_asi_name(name))
                    && let Some(presets_dir) = presets.as_deref()
                {
                    auto_manage_vise_host(dir, presets_dir, true)?;
                }
                crate::arabic_mod::sync_mod_locales_for_mode(
                    dir,
                    crate::arabic_mod::is_arabic_active(dir),
                );
            }
            Ok(outcome)
        })?;
        Ok(InstallReport {
            list: snapshot(dir)?,
            installed: outcome.installed,
            conflicts: outcome.conflicts,
            notes: outcome.notes,
        })
    })())
}

fn parse_removed_rank(entry_name: &str, target_name: &str) -> Option<usize> {
    if entry_name.eq_ignore_ascii_case(target_name) {
        return Some(1);
    }
    let (t_stem, t_ext) = target_name.rsplit_once('.')?;
    let (e_stem, e_ext) = entry_name.rsplit_once('.')?;
    if !e_ext.eq_ignore_ascii_case(t_ext) {
        return None;
    }
    let rest = e_stem
        .get(..t_stem.len())
        .filter(|prefix| prefix.eq_ignore_ascii_case(t_stem))
        .and_then(|_| e_stem.get(t_stem.len()..))?;
    let num = rest.strip_prefix(" (")?.strip_suffix(')')?;
    num.parse::<usize>().ok().filter(|&n| n >= 2)
}

fn parse_removed_dir_rank(dir_name: &str, target_stem: &str) -> Option<usize> {
    if dir_name.eq_ignore_ascii_case(target_stem) {
        return Some(1);
    }
    let rest = dir_name
        .get(..target_stem.len())
        .filter(|prefix| prefix.eq_ignore_ascii_case(target_stem))
        .and_then(|_| dir_name.get(target_stem.len()..))?;
    let num = rest.strip_prefix(" (")?.strip_suffix(')')?;
    num.parse::<usize>().ok().filter(|&n| n >= 2)
}

/// Restores the most recently removed backup of `name` (and any companion settings/folder
/// moved with it) from `mods\removed\` back into `mods\`.
#[tauri::command]
pub fn mods_undo_remove(config: Config, name: String) -> Reply<ModList> {
    reply((|| {
        let _std_guard = STANDARD_MODS_MUTEX.lock().unwrap_or_else(|e| e.into_inner());
        let presets = standard_mods_dir(&config).ok();
        let ((), dir) = exclusive(&config, |dir| {
            let clean_name = name.trim();
            ensure!(
                !clean_name.is_empty()
                    && !clean_name.contains(['/', '\\', ':'])
                    && Path::new(clean_name).file_name() == Some(std::ffi::OsStr::new(clean_name))
                    && larp_modman::mod_kind(Path::new(clean_name)).is_some(),
                "{name} is not a valid mod file name"
            );
            ensure!(
                !is_protected_standard_file(clean_name)
                    && !larp_modman::is_arabic_managed(clean_name),
                "{clean_name} is managed automatically and cannot be restored here"
            );
            larp_modman::ensure_writable_dir(dir)?;
            check_not_symlink_path(dir)?;

            let existing = larp_modman::list(dir)?;
            ensure!(
                !existing
                    .iter()
                    .any(|m| m.name.eq_ignore_ascii_case(clean_name)),
                "{clean_name} is already installed"
            );

            let removed_dir = dir.join(larp_modman::REMOVED_DIR);
            check_not_symlink_path(&removed_dir)?;
            ensure!(
                removed_dir.is_dir(),
                "No removed backup found for {clean_name}"
            );

            let mut best_mod: Option<(usize, PathBuf)> = None;
            for entry in fs::read_dir(&removed_dir)?.flatten() {
                let path = entry.path();
                let Ok(meta) = fs::symlink_metadata(&path) else {
                    continue;
                };
                if is_reparse_or_symlink(&meta) || !meta.is_file() {
                    continue;
                }
                let fname = entry.file_name().to_string_lossy().into_owned();
                if let Some(rank) = parse_removed_rank(&fname, clean_name)
                    && best_mod.as_ref().is_none_or(|(r, _)| rank > *r)
                {
                    best_mod = Some((rank, path));
                }
            }
            let (_, archived_mod) = best_mod
                .with_context(|| format!("No removed backup found for {clean_name}"))?;
            let restore_dest = dir.join(clean_name);
            check_not_symlink_path(&restore_dest)?;
            fs::rename(&archived_mod, &restore_dest)
                .with_context(|| format!("Restoring {clean_name}"))?;

            // Restore companion settings files and `<stem>\` directory if no other mod shares the stem.
            let mod_stem = install::stem(clean_name);
            let shared_stem = existing.iter().any(|m| {
                !m.name.eq_ignore_ascii_case(clean_name)
                    && install::stem(&m.name).eq_ignore_ascii_case(mod_stem)
            });
            if !shared_stem && !install::is_reserved(mod_stem) {
                let mut best_settings: HashMap<String, (usize, String, PathBuf)> = HashMap::new();
                let mut best_dir: Option<(usize, PathBuf)> = None;
                for entry in fs::read_dir(&removed_dir)?.flatten() {
                    let path = entry.path();
                    let Ok(meta) = fs::symlink_metadata(&path) else {
                        continue;
                    };
                    if is_reparse_or_symlink(&meta) {
                        continue;
                    }
                    let fname = entry.file_name().to_string_lossy().into_owned();
                    if meta.is_dir() {
                        if let Some(rank) = parse_removed_dir_rank(&fname, mod_stem)
                            && best_dir.as_ref().is_none_or(|(r, _)| rank > *r)
                        {
                            best_dir = Some((rank, path));
                        }
                    } else if meta.is_file()
                        && let Some((_, ext)) = fname.rsplit_once('.')
                        && install::has_extension(&fname, install::SETTINGS)
                    {
                        let target_name = format!("{mod_stem}.{ext}");
                        if let Some(rank) = parse_removed_rank(&fname, &target_name) {
                            let ext_key = ext.to_ascii_lowercase();
                            if best_settings
                                .get(&ext_key)
                                .is_none_or(|(r, _, _)| rank > *r)
                            {
                                best_settings.insert(ext_key, (rank, target_name, path));
                            }
                        }
                    }
                }
                for (_, target_name, src_path) in best_settings.into_values() {
                    let dest = dir.join(&target_name);
                    if !install::is_reserved(&target_name)
                        && !install::is_protected_builtin_rel(&target_name)
                        && dest.symlink_metadata().is_err()
                    {
                        let _ = fs::rename(&src_path, &dest);
                    }
                }
                if let Some((_, src_dir)) = best_dir {
                    let dest = dir.join(mod_stem);
                    if !install::is_protected_builtin_rel(mod_stem)
                        && dest.symlink_metadata().is_err()
                    {
                        let _ = fs::rename(&src_dir, &dest);
                    }
                }
            }

            if !larp_modman::is_all_off(dir) {
                disable_exclusive_peers(dir, clean_name)?;
                if is_asi_name(clean_name)
                    && let Some(presets_dir) = presets.as_deref()
                {
                    auto_manage_vise_host(dir, presets_dir, true)?;
                }
            }
            Ok(())
        })?;
        snapshot(dir)
    })())
}

#[tauri::command]
pub fn mods_remove(config: Config, name: String) -> Reply<ModList> {
    reply((|| {
        if is_protected_standard_file(&name) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!("{name} is a built-in mod and cannot be removed"),
            )
            .into());
        }
        if larp_modman::is_arabic_managed(&name) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!("{name} is managed by Arabic Localization and cannot be removed"),
            )
            .into());
        }
        let _std_guard = STANDARD_MODS_MUTEX.lock().unwrap_or_else(|e| e.into_inner());
        let presets = standard_mods_dir(&config)?;
        let ((), dir) = exclusive(&config, |dir| {
            install::remove(dir, &name)?;
            stash_companions_on_disable(dir, &name)?;
            auto_manage_vise_host(dir, &presets, false)?;
            Ok(())
        })?;
        snapshot(dir)
    })())
}

#[tauri::command]
pub fn mods_remove_with_dependents(
    config: Config,
    name: String,
    dependents: Vec<String>,
) -> Reply<ModList> {
    reply((|| {
        if is_protected_standard_file(&name) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!("{name} is a built-in mod and cannot be removed"),
            )
            .into());
        }
        if larp_modman::is_arabic_managed(&name) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!("{name} is managed by Arabic Localization and cannot be removed"),
            )
            .into());
        }
        if dependents
            .iter()
            .any(|d| is_protected_standard_file(d) || larp_modman::is_arabic_managed(d))
        {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Built-in mods cannot be removed",
            )
            .into());
        }
        let _std_guard = STANDARD_MODS_MUTEX.lock().unwrap_or_else(|e| e.into_inner());
        let presets = standard_mods_dir(&config)?;
        let ((), dir) = exclusive(&config, |dir| {
            let existing = larp_modman::list(dir)?;
            let mut disabled_deps: Vec<String> = Vec::new();
            let mut stashed_deps: Vec<String> = Vec::new();

            let rollback = |dir: &Path, disabled: &[String], stashed: &[String]| {
                for dep in disabled.iter().rev() {
                    let _ = larp_modman::enable(dir, dep);
                }
                for dep in stashed.iter().rev() {
                    let _ = sync_companions_on_enable(dir, &presets, dep);
                }
            };

            for dep in &dependents {
                if existing
                    .iter()
                    .any(|m| m.managed_by.is_none() && m.name.eq_ignore_ascii_case(dep) && m.enabled)
                {
                    if let Err(err) = larp_modman::disable(dir, dep) {
                        rollback(dir, &disabled_deps, &stashed_deps);
                        return Err(anyhow::Error::new(err).context(format!("Disabling {dep}")));
                    }
                    disabled_deps.push(dep.clone());
                }
                if let Err(err) = stash_companions_on_disable(dir, dep) {
                    rollback(dir, &disabled_deps, &stashed_deps);
                    return Err(anyhow::Error::new(err)
                        .context(format!("Stashing companions for {dep}")));
                }
                stashed_deps.push(dep.clone());
            }

            if let Err(err) = install::remove(dir, &name) {
                rollback(dir, &disabled_deps, &stashed_deps);
                return Err(err.context(format!("Removing {name}")));
            }
            stash_companions_on_disable(dir, &name)?;
            auto_manage_vise_host(dir, &presets, false)?;
            Ok(())
        })?;
        snapshot(dir)
    })())
}

#[tauri::command]
pub fn mods_add(config: Config, source: PathBuf, overwrite: bool) -> Reply<ModList> {
    reply((|| {
        let dir = mods_dir(&config)?;
        let presets = standard_mods_dir(&config)?;
        if source
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("zip"))
        {
            add_zip_package(&dir, &presets, &source, overwrite)?;
        } else {
            if let Some(added_name) = source.file_name().map(|n| n.to_string_lossy().into_owned()) {
                if is_hidden_support_mod(&added_name) {
                    return Err(io::Error::new(
                        io::ErrorKind::PermissionDenied,
                        format!("{added_name} is managed automatically by the mod engine and cannot be overwritten"),
                    )
                    .into());
                }
            }
            larp_modman::add(&dir, &source, overwrite).map(drop)?;
            if let Some(added_name) = source.file_name().map(|n| n.to_string_lossy().into_owned()) {
                disable_exclusive_peers(&dir, &added_name)?;
                if is_asi_name(&added_name) {
                    auto_manage_vise_host(&dir, &presets, true)?;
                }
            }
        }
        snapshot(dir)
    })())
}

fn add_zip_package(
    dir: &Path,
    presets: &Path,
    archive_path: &Path,
    overwrite: bool,
) -> std::io::Result<()> {
    use std::io::{self, Read};
    const MAX_ENTRIES: usize = 4096;
    const MAX_ENTRY_BYTES: u64 = 128 * 1024 * 1024;
    const MAX_TOTAL_BYTES: u64 = 512 * 1024 * 1024;

    larp_modman::ensure_writable_dir(dir)?;
    let file = std::fs::File::open(archive_path)?;
    let mut archive = zip::ZipArchive::new(file)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, format!("Invalid ZIP archive: {e}")))?;
    if archive.len() > MAX_ENTRIES {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "Archive contains too many files"));
    }

    let mut raw_files: Vec<(usize, String)> = Vec::new();
    for i in 0..archive.len() {
        let entry = archive
            .by_index(i)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
        if entry.is_symlink() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "Symlinks inside mod archives are not allowed"));
        }
        let norm = entry.name().replace('\\', "/");
        if entry.is_dir() || norm.ends_with('/') {
            continue;
        }
        if norm.split('/').any(|p| p == "..") {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, format!("Path traversal in archive: {norm}")));
        }
        raw_files.push((i, norm));
    }

    let has_mods_prefix = raw_files.iter().any(|(_, name)| {
        name.split_once('/')
            .is_some_and(|(first, rest)| {
                first.eq_ignore_ascii_case("mods")
                    && !rest.contains('/')
                    && larp_modman::mod_kind(Path::new(rest)).is_some()
            })
    });

    let single_wrapper: Option<String> = if !has_mods_prefix && !raw_files.is_empty() {
        raw_files[0]
            .1
            .split_once('/')
            .map(|(a, _)| a.to_owned())
            .filter(|wrap| {
                raw_files
                    .iter()
                    .all(|(_, n)| n.split_once('/').is_some_and(|(a, _)| a.eq_ignore_ascii_case(wrap)))
            })
    } else {
        None
    };

    let mut planned: Vec<(usize, PathBuf, String)> = Vec::new();
    let mut seen_rel = std::collections::HashSet::new();
    for (idx, norm) in raw_files {
        let stripped = if has_mods_prefix {
            let Some((first, rest)) = norm.split_once('/') else {
                continue;
            };
            if !first.eq_ignore_ascii_case("mods") || rest.is_empty() {
                continue;
            }
            rest
        } else if single_wrapper.is_some() {
            let Some((_, rest)) = norm.split_once('/') else {
                continue;
            };
            if rest.is_empty() {
                continue;
            }
            rest
        } else {
            norm.as_str()
        };
        if stripped.rsplit('/').next().is_some_and(|f| f.starts_with("._")) {
            continue;
        }
        let clean_rel = larp_modman::validate_archive_rel_path(stripped)?;
        let clean_rel_norm = clean_rel.to_string_lossy().replace('\\', "/");
        if clean_rel.components().count() == 1 && is_hidden_support_mod(&clean_rel_norm) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!("{stripped} is managed automatically by the mod engine and cannot be overwritten"),
            ));
        }
        if is_managed_locale_rel_path(&clean_rel_norm) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!("{stripped} is a managed localization file and cannot be overwritten"),
            ));
        }
        if !seen_rel.insert(clean_rel_norm.to_ascii_lowercase()) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("Duplicate archive entry: {stripped}"),
            ));
        }
        planned.push((idx, clean_rel, stripped.to_owned()));
    }

    let top_mods: Vec<String> = planned
        .iter()
        .filter_map(|(_, rel, _)| {
            (rel.components().count() == 1 && larp_modman::mod_kind(rel).is_some())
                .then(|| rel.to_string_lossy().into_owned())
        })
        .collect();
    if top_mods.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "ZIP archive does not contain any .dll or .asi mod file",
        ));
    }

    if !overwrite {
        let existing = larp_modman::list(dir)?;
        if let Some(conflict) = top_mods.iter().find(|cand| {
            existing
                .iter()
                .any(|m| m.managed_by.is_none() && m.name.eq_ignore_ascii_case(cand))
        }) {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!("{conflict} is already installed"),
            ));
        }
        if let Some((_, _, norm_rel)) = planned.iter().find(|(_, rel, _)| {
            let is_companion = rel.components().count() > 1 || larp_modman::mod_kind(rel).is_none();
            is_companion && dir.join(rel).exists()
        }) {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!("{norm_rel} is already installed"),
            ));
        }
    }

    let stage = tempfile::Builder::new().prefix(".zip-stage-").tempdir_in(dir)?;
    let mut total_written = 0u64;
    for (idx, rel, _) in &planned {
        let mut entry = archive
            .by_index(*idx)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
        let staged_file = stage.path().join(rel);
        if let Some(parent) = staged_file.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut out = std::fs::File::create(&staged_file)?;
        let copied = io::copy(&mut entry.by_ref().take(MAX_ENTRY_BYTES + 1), &mut out)?;
        if copied > MAX_ENTRY_BYTES {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "Archive entry exceeds size limit"));
        }
        total_written = total_written.saturating_add(copied);
        if total_written > MAX_TOTAL_BYTES {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "Archive unpacked size exceeds limit"));
        }
    }

    let backup = tempfile::Builder::new().prefix(".zip-backup-").tempdir_in(dir)?;
    let mut backed_up: Vec<(PathBuf, PathBuf)> = Vec::new();
    let mut backup_idx: usize = 0;

    let backup_file = |src: &Path,
                       backed_up: &mut Vec<(PathBuf, PathBuf)>,
                       backup_idx: &mut usize|
     -> io::Result<()> {
        if !src.is_file() {
            return Ok(());
        }
        let bpath = backup.path().join(format!("{backup_idx}"));
        *backup_idx += 1;
        std::fs::rename(src, &bpath)?;
        backed_up.push((bpath, src.to_path_buf()));
        Ok(())
    };

    let restore_backup = |moved: &[PathBuf], backed_up: &[(PathBuf, PathBuf)]| {
        for path in moved.iter().rev() {
            let _ = std::fs::remove_file(path);
        }
        for (bpath, orig) in backed_up.iter().rev() {
            if let Some(parent) = orig.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let _ = std::fs::rename(bpath, orig);
        }
    };

    // Move any existing top-level mod files (enabled or disabled) into backup before replacing.
    let disabled_dir = dir.join(larp_modman::DISABLED_DIR);
    for mod_name in &top_mods {
        for search_dir in [dir, disabled_dir.as_path()] {
            if !search_dir.is_dir() {
                continue;
            }
            let entries = match std::fs::read_dir(search_dir) {
                Ok(e) => e,
                Err(err) => {
                    restore_backup(&[], &backed_up);
                    return Err(err);
                }
            };
            for entry in entries {
                let entry = match entry {
                    Ok(e) => e,
                    Err(err) => {
                        restore_backup(&[], &backed_up);
                        return Err(err);
                    }
                };
                let p = entry.path();
                if p.is_file()
                    && p.file_name()
                        .is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(mod_name))
                {
                    if let Err(err) = backup_file(&p, &mut backed_up, &mut backup_idx) {
                        restore_backup(&[], &backed_up);
                        return Err(err);
                    }
                }
            }
        }
    }

    let mut companions = Vec::new();
    let mut moved: Vec<PathBuf> = Vec::new();
    for (_, rel, norm_rel) in &planned {
        let dest = dir.join(rel);
        if let Some(parent) = dest.parent()
            && let Err(err) = std::fs::create_dir_all(parent)
        {
            restore_backup(&moved, &backed_up);
            return Err(err);
        }
        if dest.is_file()
            && let Err(err) = backup_file(&dest, &mut backed_up, &mut backup_idx)
        {
            restore_backup(&moved, &backed_up);
            return Err(err);
        }
        if let Err(err) = std::fs::rename(stage.path().join(rel), &dest) {
            restore_backup(&moved, &backed_up);
            return Err(err);
        }
        moved.push(dest);
        if rel.components().count() > 1 || larp_modman::mod_kind(rel).is_none() {
            companions.push(norm_rel.clone());
        }
    }
    if !companions.is_empty() {
        let manifests = dir.join(larp_modman::MANIFESTS_DIR);
        if let Err(err) = std::fs::create_dir_all(&manifests) {
            restore_backup(&moved, &backed_up);
            return Err(err);
        }
        let manifest_path = manifests.join(format!("{}.txt", top_mods[0].to_ascii_lowercase()));
        if let Err(err) = std::fs::write(manifest_path, companions.join("\r\n") + "\r\n") {
            restore_backup(&moved, &backed_up);
            return Err(err);
        }
    }
    if let Some(added_name) = top_mods
        .iter()
        .rev()
        .find(|name| !exclusive_peers(name).is_empty())
    {
        disable_exclusive_peers(dir, added_name)?;
    }
    if top_mods.iter().any(|name| is_asi_name(name)) {
        auto_manage_vise_host(dir, presets, true)?;
    }
    drop(backup);
    Ok(())
}

#[tauri::command]
pub fn mods_set_order(config: Config, name: String, position: usize) -> Reply<ModList> {
    reply(change(&config, |dir| {
        if is_hidden_support_mod(&name) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!("{name} is managed automatically by the mod engine"),
            ));
        }
        let entries = larp_modman::list(dir)?;
        let mut enabled: Vec<(usize, String)> = entries
            .into_iter()
            .filter(|m| m.managed_by.is_none() && m.enabled)
            .filter_map(|m| m.position.map(|p| (p, m.name)))
            .collect();
        enabled.sort_by_key(|(p, _)| *p);
        let visible_slots: Vec<usize> = enabled
            .iter()
            .filter(|(_, mname)| !is_hidden_support_mod(mname))
            .map(|(p, _)| *p)
            .collect();
        let target_pos = if visible_slots.is_empty() {
            position
        } else {
            let clamped = position.clamp(1, visible_slots.len());
            visible_slots[clamped - 1]
        };
        larp_modman::set_order(dir, &name, target_pos)
    }))
}

#[tauri::command]
pub fn mods_open_folder(config: Config) -> Reply<()> {
    reply((|| {
        let dir = folder_to_open(&config)?;
        let explorer = std::env::var_os("WINDIR")
            .map(PathBuf::from)
            .context("The Windows folder could not be located")?
            .join("explorer.exe");
        process::command(explorer)
            .arg(dir)
            .spawn()
            .context("Opening the mods folder")?;
        Ok(())
    })())
}

#[cfg(test)]
mod tests;

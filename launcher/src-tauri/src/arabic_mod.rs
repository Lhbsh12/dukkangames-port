use std::{
    fs,
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex},
    time::{Duration, Instant},
};

static INSTALL_MUTEX: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));

/// Returns `true` while an Arabic mod install or repair operation holds the lock.
pub fn is_busy() -> bool {
    INSTALL_MUTEX.try_lock().is_err()
}

use anyhow::{Context, Result, ensure};
use reqwest::blocking::Client;
use serde::Serialize;
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Emitter};
use tempfile::NamedTempFile;
use zip::ZipArchive;

use crate::settings;

pub const ARCHIVE_CDN_URL: &str =
    "https://cdn.dukkangames.com/mods/GTA6-Arabic-v0.8.3.zip";
pub const ARCHIVE_GITHUB_URL: &str =
    "https://github.com/Lhbsh12/dukkangames-port/releases/download/v0.8.3-dukkangames.1/GTA6-Arabic-v0.8.3.zip";
#[allow(dead_code)]
pub const ARCHIVE_URL: &str = ARCHIVE_CDN_URL;
pub const ARCHIVE_SHA256: &str =
    "de5b3bf096974ef144615eebaf5bc96a487e371d0fad7185beafaaf306ebfe0d";
const MAX_DOWNLOAD: u64 = 128 * 1024 * 1024;
const MAX_MEMBER: u64 = 96 * 1024 * 1024;

pub const MODE_OFF: &str = "off";
pub const MODE_SUBTITLES: &str = "subtitles";
pub const MODE_FULL: &str = "full";

pub const DEFAULT_FONT: &str = "ibm_plex";
pub const SUPPORTED_FONTS: &[&str] = &["ibm_plex", "thmanyah_sans", "thmanyah_serif", "tahoma"];

struct ModFileSpec {
    in_archive: &'static str,
    rel_dest: &'static str,
    legacy_rel: Option<&'static str>,
    bytes: u64,
    sha256: &'static str,
    allow_local_lar1: bool,
    legacy_bytes: &'static [u64],
}

const V1_STATE_REL: &str = "arabic_data/v1/arabic_v1.ini";
const LEGACY_ARCHIVE_DIR: &str = "arabic_data/legacy-v084";

const MOD_FILES: &[ModFileSpec] = &[
    ModFileSpec {
        in_archive: "mods/gta6_arabic_fr.dll",
        rel_dest: "arabic_data/gta6_arabic.dll.bin",
        legacy_rel: None,
        bytes: 183_808,
        sha256: "8696bb8869827b5781dc2e3aa6abd26ddfecb843ac5fe8ac9389d42b07d7f338",
        allow_local_lar1: false,
        legacy_bytes: &[],
    },
    ModFileSpec {
        in_archive: "mods/arabic_data/ar_strings_packed.bin",
        rel_dest: "arabic_data/v1/ar_strings_packed.bin",
        legacy_rel: Some("arabic_data/ar_strings_packed.bin"),
        bytes: 49_701_567,
        sha256: "75d39419896da0163bd0101f3d3d0a00e21f16bce574a3fece3b04f6c89cb9e6",
        allow_local_lar1: true,
        legacy_bytes: &[55_636_148, 49_729_793],
    },
    ModFileSpec {
        in_archive: "mods/arabic_data/ar_subtitles_only.bin",
        rel_dest: "arabic_data/v1/ar_subtitles_only.bin",
        legacy_rel: Some("arabic_data/ar_subtitles_only.bin"),
        bytes: 41_068_898,
        sha256: "473899e3a4b74c743a5fa0e175b5cd5390af0e9ab010f79edfcf5226a85aec1c",
        allow_local_lar1: true,
        legacy_bytes: &[24_697_249, 41_076_373],
    },
    ModFileSpec {
        in_archive: "mods/arabic_data/fonts/ar_font_ibm_plex.bin",
        rel_dest: "arabic_data/v1/fonts/ar_font_ibm_plex.bin",
        legacy_rel: Some("arabic_data/fonts/ar_font_ibm_plex.bin"),
        bytes: 926_819,
        sha256: "379b07b93e0c4aaa1a8d47758c1beb9cfec40e049f46514f53f7710ebff1116a",
        allow_local_lar1: false,
        legacy_bytes: &[],
    },
    ModFileSpec {
        in_archive: "mods/arabic_data/fonts/ar_font_tahoma.bin",
        rel_dest: "arabic_data/v1/fonts/ar_font_tahoma.bin",
        legacy_rel: Some("arabic_data/fonts/ar_font_tahoma.bin"),
        bytes: 926_819,
        sha256: "a6a39a6a3562b376766e7c7a856c55ae8d889a77a29bff923ded757b642ee433",
        allow_local_lar1: false,
        legacy_bytes: &[],
    },
    ModFileSpec {
        in_archive: "mods/arabic_data/fonts/ar_font_thmanyah_sans.bin",
        rel_dest: "arabic_data/v1/fonts/ar_font_thmanyah_sans.bin",
        legacy_rel: Some("arabic_data/fonts/ar_font_thmanyah_sans.bin"),
        bytes: 926_819,
        sha256: "04092d4fd769c5978a8f44ddf5a322ef2cae3637d73f25d9b9963f53dfb3b6b1",
        allow_local_lar1: false,
        legacy_bytes: &[],
    },
    ModFileSpec {
        in_archive: "mods/arabic_data/fonts/ar_font_thmanyah_serif.bin",
        rel_dest: "arabic_data/v1/fonts/ar_font_thmanyah_serif.bin",
        legacy_rel: Some("arabic_data/fonts/ar_font_thmanyah_serif.bin"),
        bytes: 926_819,
        sha256: "55389a562a1333f0386e6a6fda9ad76dc637c7e96c901ab43214987a240dcf62",
        allow_local_lar1: false,
        legacy_bytes: &[],
    },
];

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ArabicModStatus {
    pub installed: bool,
    pub active_mode: String,
    pub active_font: String,
    pub missing_count: usize,
    pub mods_dir: Option<PathBuf>,
    #[serde(default)]
    pub repaired: bool,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ArabicProgress<'a> {
    stage: &'a str,
    message: &'a str,
    bytes: u64,
    total: Option<u64>,
}

pub fn normalize_mode(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        MODE_SUBTITLES | "subs" => MODE_SUBTITLES.to_owned(),
        MODE_FULL | "ar" | "arabic" => MODE_FULL.to_owned(),
        _ => MODE_OFF.to_owned(),
    }
}

pub fn normalize_font(raw: &str) -> String {
    let clean = raw.trim().to_ascii_lowercase();
    if SUPPORTED_FONTS.contains(&clean.as_str()) {
        clean
    } else {
        DEFAULT_FONT.to_owned()
    }
}

fn emit_progress(
    app: &AppHandle,
    stage: &str,
    message: &str,
    bytes: u64,
    total: Option<u64>,
) {
    let _ = app.emit(
        "arabic-progress",
        ArabicProgress {
            stage,
            message,
            bytes,
            total,
        },
    );
}

fn hash_stream(source: impl Read, limit: u64) -> Result<String> {
    let mut hasher = Sha256::new();
    let mut limited = source.take(limit + 1);
    let copied = std::io::copy(&mut limited, &mut hasher)?;
    ensure!(copied <= limit, "File exceeds safety size limit");
    Ok(format!("{:x}", hasher.finalize()))
}

fn verify_hash(actual: &str, expected: &str, label: &str) -> Result<()> {
    ensure!(
        actual.eq_ignore_ascii_case(expected),
        "SHA-256 verification failed for {label}"
    );
    Ok(())
}

/// Resolves the active mods directory with priority:
/// `custom_mods_dir` > `LARP_MODS_DIR` > `<engine_root>/mods`.
pub fn resolve_mods_dir(
    engine_root: Option<&Path>,
    custom_mods_dir: Option<&Path>,
) -> Option<PathBuf> {
    if let Some(dir) = custom_mods_dir.filter(|p| !p.as_os_str().is_empty()) {
        return Some(dir.to_path_buf());
    }
    if let Ok(env_dir) = std::env::var("LARP_MODS_DIR") {
        let trimmed = env_dir.trim();
        if !trimmed.is_empty() {
            return Some(PathBuf::from(trimmed));
        }
    }
    engine_root
        .filter(|p| !p.as_os_str().is_empty())
        .map(|root| root.join("mods"))
}

/// Returns `true` if `path` is a regular file whose SHA-256 matches `expected_hex`.
#[allow(dead_code)]
pub fn file_matches_sha256(path: &Path, expected_hex: &str) -> bool {
    let Ok(file) = fs::File::open(path) else {
        return false;
    };
    let Ok(meta) = file.metadata() else {
        return false;
    };
    if !meta.is_file() || meta.len() > MAX_MEMBER {
        return false;
    }
    hash_stream(file, MAX_MEMBER)
        .map(|actual| actual.eq_ignore_ascii_case(expected_hex))
        .unwrap_or(false)
}

fn atomic_copy_verified(src: &Path, dest: &Path, expected_sha256: &str) -> Result<()> {
    let parent = dest
        .parent()
        .ok_or_else(|| anyhow::anyhow!("Destination has no parent directory: {}", dest.display()))?;
    fs::create_dir_all(parent)?;
    let mut reader = fs::File::open(src)
        .with_context(|| format!("Opening verified source {}", src.display()))?;
    let mut tmp = NamedTempFile::new_in(parent)?;
    let copied = std::io::copy(
        &mut std::io::Read::by_ref(&mut reader).take(MAX_MEMBER + 1),
        &mut tmp,
    )?;
    ensure!(
        copied <= MAX_MEMBER,
        "Source {} exceeds allowed size limit",
        src.display()
    );
    tmp.seek(SeekFrom::Start(0))?;
    verify_hash(
        &hash_stream(&mut tmp, MAX_MEMBER)?,
        expected_sha256,
        &dest.display().to_string(),
    )?;
    tmp.as_file().sync_all()?;
    tmp.persist(dest)
        .with_context(|| format!("Installing {}", dest.display()))?;
    Ok(())
}

fn atomic_copy_file(src: &Path, dest: &Path) -> Result<()> {
    let parent = dest
        .parent()
        .ok_or_else(|| anyhow::anyhow!("Destination has no parent directory: {}", dest.display()))?;
    fs::create_dir_all(parent)?;
    let mut reader = fs::File::open(src)
        .with_context(|| format!("Opening source {}", src.display()))?;
    let mut tmp = NamedTempFile::new_in(parent)?;
    let copied = std::io::copy(
        &mut std::io::Read::by_ref(&mut reader).take(MAX_MEMBER + 1),
        &mut tmp,
    )?;
    ensure!(
        copied <= MAX_MEMBER,
        "Source {} exceeds allowed size limit",
        src.display()
    );
    tmp.as_file().sync_all()?;
    tmp.persist(dest)
        .with_context(|| format!("Installing {}", dest.display()))?;
    Ok(())
}

/// Relocates any leftover `v0.8.4` `gta6_arabic_fr.{dll,ini}` or `gta6_arabic_subs.{dll,ini}`
/// out of active `mods/` (and `mods/disabled/`) into `arabic_data/legacy-v084/` so
/// `tequila-pc/src/mods.rs` keeps all 6 `JOB_HOOKS` enabled while preserving `v0.8.3`'s
/// `arabic_data/gta6_arabic.dll.bin` untouched for `v0.8.4` rollback.
pub fn retire_legacy_arabic_dlls(mods_dir: &Path) -> Result<bool> {
    if !mods_dir.is_dir() {
        return Ok(false);
    }

    let v1_state = mods_dir.join(V1_STATE_REL);
    if !v1_state.is_file() {
        let fr_dll = mods_dir.join("gta6_arabic_fr.dll");
        let subs_dll = mods_dir.join("gta6_arabic_subs.dll");
        if fr_dll.is_file() {
            let (enabled, font, subs_only) = read_ini_values(&mods_dir.join("gta6_arabic_fr.ini"));
            let _ = write_v1_state_ini(
                &v1_state,
                enabled.unwrap_or(true),
                subs_only.unwrap_or(false),
                font.as_deref().unwrap_or(DEFAULT_FONT),
            );
        } else if subs_dll.is_file() {
            let (enabled, font, subs_only) = read_ini_values(&mods_dir.join("gta6_arabic_subs.ini"));
            let _ = write_v1_state_ini(
                &v1_state,
                enabled.unwrap_or(true),
                subs_only.unwrap_or(true),
                font.as_deref().unwrap_or(DEFAULT_FONT),
            );
        }
    }

    let legacy_archive = mods_dir.join(LEGACY_ARCHIVE_DIR);
    let mut relocated = false;
    let disabled_dir = mods_dir.join(larp_modman::DISABLED_DIR);
    for folder in [mods_dir, disabled_dir.as_path()] {
        if !folder.is_dir() {
            continue;
        }
        let Ok(entries) = fs::read_dir(folder) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if !larp_modman::is_arabic_managed(name) {
                continue;
            }
            fs::create_dir_all(&legacy_archive)?;
            let dest = legacy_archive.join(name);
            if dest.exists() {
                let _ = fs::remove_file(&dest);
            }
            if fs::rename(&path, &dest).is_err() {
                atomic_copy_file(&path, &dest)?;
                fs::remove_file(&path)
                    .with_context(|| format!("Removing legacy Arabic file {}", path.display()))?;
            }
            relocated = true;
        }
    }
    Ok(relocated)
}

/// Seeds `arabic_data/v1/` locally from existing valid `v0.8.3` `arabic_data/` files
/// without modifying or removing the `v0.8.3` files needed for `v0.8.4` rollback.
pub fn seed_v1_from_legacy_arabic_data(mods_dir: &Path) -> Result<bool> {
    if !mods_dir.is_dir() {
        return Ok(false);
    }
    let mut seeded = false;
    for spec in MOD_FILES.iter().skip(1) {
        let v1_dest = mods_dir.join(spec.rel_dest);
        if spec_file_valid(spec, &v1_dest) {
            continue;
        }
        let Some(legacy_rel) = spec.legacy_rel else {
            continue;
        };
        let legacy_src = mods_dir.join(legacy_rel);
        if !spec_file_valid(spec, &legacy_src) {
            continue;
        }
        if spec.allow_local_lar1 {
            atomic_copy_file(&legacy_src, &v1_dest)?;
            seeded = true;
        } else if atomic_copy_verified(&legacy_src, &v1_dest, spec.sha256).is_ok() {
            seeded = true;
        }
    }
    Ok(seeded)
}

/// Migrates `v0.8.4` Arabic assets to `arabic_data/v1/` and retires leftover
/// `gta6_arabic*.dll` files from active `mods/` while preserving `v0.8.3` assets intact.
pub fn migrate_legacy_to_v1_if_present(mods_dir: &Path) -> Result<bool> {
    let retired = retire_legacy_arabic_dlls(mods_dir)?;
    let seeded = seed_v1_from_legacy_arabic_data(mods_dir)?;
    Ok(seeded || retired)
}

/// Deprecated in v1.0 (native Rust Arabic no longer loads `gta6_arabic*.dll`); retires any
/// leftover legacy DLLs instead of placing them into active `mods/`.
#[allow(dead_code)]
pub fn verify_or_repair_active_dll(mods_dir: &Path) -> Result<bool> {
    retire_legacy_arabic_dlls(mods_dir)
}

fn read_ini_values(path: &Path) -> (Option<bool>, Option<String>, Option<bool>) {
    let Ok(raw) = fs::read_to_string(path) else {
        return (None, None, None);
    };
    let mut enabled = None;
    let mut font = None;
    let mut subs_only = None;
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty()
            || trimmed.starts_with('#')
            || trimmed.starts_with(';')
            || trimmed.starts_with('[')
        {
            continue;
        }
        let Some((k, v)) = trimmed.split_once('=') else {
            continue;
        };
        let key = k.trim().to_ascii_lowercase();
        let val = v.split(['#', ';']).next().unwrap_or("").trim();
        match key.as_str() {
            "enabled" => {
                enabled = Some(!matches!(
                    val.to_ascii_lowercase().as_str(),
                    "0" | "false" | "off" | "no"
                ));
            }
            "subtitles_only" => {
                subs_only = Some(matches!(
                    val.to_ascii_lowercase().as_str(),
                    "1" | "true" | "on" | "yes"
                ));
            }
            "font" => {
                font = Some(normalize_font(val));
            }
            _ => {}
        }
    }
    (enabled, font, subs_only)
}

fn write_v1_state_ini(path: &Path, enabled: bool, subtitles_only: bool, font: &str) -> Result<()> {
    let normalized_font = normalize_font(font);
    let content = format!(
        "# Managed automatically by DukkanGames Port v1.0 (Native Arabic Localization)\r\n\
         [arabic]\r\n\
         enabled = {enabled}\r\n\
         target_language = all\r\n\
         subtitles_only = {subtitles_only}\r\n\
         font = {normalized_font}\r\n"
    );
    settings::atomic_write(path, content.as_bytes())
}

fn has_valid_lar1_header(path: &Path, file_len: u64) -> bool {
    let Ok(mut file) = fs::File::open(path) else {
        return false;
    };
    let mut hdr = [0u8; 16];
    if file.read_exact(&mut hdr).is_err() {
        return false;
    }
    if &hdr[0..4] != b"LAR1" {
        return false;
    }
    let version = u32::from_le_bytes([hdr[4], hdr[5], hdr[6], hdr[7]]);
    if version != 1 {
        return false;
    }
    let count = u32::from_le_bytes([hdr[8], hdr[9], hdr[10], hdr[11]]) as u64;
    if count == 0 {
        return false;
    }
    let flags = u32::from_le_bytes([hdr[12], hdr[13], hdr[14], hdr[15]]);
    if flags > 1 {
        return false;
    }
    let Some(blob_start) = count
        .checked_mul(12)
        .and_then(|table_bytes| table_bytes.checked_add(16))
    else {
        return false;
    };
    if file_len < blob_start {
        return false;
    }
    let blob_len = file_len - blob_start;
    let table_len = (blob_start - 16) as usize;
    let mut table = vec![0u8; table_len];
    if file.read_exact(&mut table).is_err() {
        return false;
    }
    let mut prev_hash: Option<u32> = None;
    let mut sample_byte = [0u8; 1];
    let mut check_nul_at: Vec<u64> = Vec::with_capacity(3);
    for (i, chunk) in table.chunks_exact(12).enumerate() {
        let h = u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
        let off = u32::from_le_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]) as u64;
        let ln = u32::from_le_bytes([chunk[8], chunk[9], chunk[10], chunk[11]]) as u64;
        if let Some(prev) = prev_hash {
            if h <= prev {
                return false;
            }
        }
        prev_hash = Some(h);
        let Some(end) = off.checked_add(ln) else {
            return false;
        };
        if end >= blob_len {
            return false;
        }
        if i == 0 || i == (count as usize) / 2 || i + 1 == count as usize {
            check_nul_at.push(blob_start + end);
        }
    }
    for pos in check_nul_at {
        if file.seek(SeekFrom::Start(pos)).is_err()
            || file.read_exact(&mut sample_byte).is_err()
            || sample_byte[0] != 0
        {
            return false;
        }
    }
    true
}

fn spec_file_valid(spec: &ModFileSpec, candidate: &Path) -> bool {
    fs::symlink_metadata(candidate)
        .map(|meta| {
            if !meta.file_type().is_file() {
                return false;
            }
            let len = meta.len();
            if spec.allow_local_lar1 {
                !spec.legacy_bytes.contains(&len)
                    && (16..=MAX_MEMBER).contains(&len)
                    && has_valid_lar1_header(candidate, len)
            } else {
                len == spec.bytes
            }
        })
        .unwrap_or(false)
}

fn fast_pack_present(mods_dir: &Path) -> (bool, usize) {
    let mut missing = 0usize;
    for spec in MOD_FILES.iter().skip(1) {
        let v1_ok = spec_file_valid(spec, &mods_dir.join(spec.rel_dest));
        if !v1_ok {
            missing += 1;
        }
    }
    (missing == 0, missing)
}

fn fast_pack_present_or_legacy(mods_dir: &Path) -> (bool, usize) {
    let (v1_ok, v1_missing) = fast_pack_present(mods_dir);
    if v1_ok {
        return (true, 0);
    }
    let mut missing = 0usize;
    for spec in MOD_FILES.iter().skip(1) {
        let ok = spec_file_valid(spec, &mods_dir.join(spec.rel_dest))
            || spec
                .legacy_rel
                .is_some_and(|rel| spec_file_valid(spec, &mods_dir.join(rel)));
        if !ok {
            missing += 1;
        }
    }
    if missing == 0 {
        (true, 0)
    } else {
        (false, v1_missing)
    }
}

fn inspect_in_dir_with_expected_sha(
    mods_dir: Option<&Path>,
    fallback_font: &str,
    _expected_dll_sha256: &str,
) -> ArabicModStatus {
    let Some(mods_dir) = mods_dir.filter(|p| !p.as_os_str().is_empty()) else {
        return ArabicModStatus {
            installed: false,
            active_mode: MODE_OFF.to_owned(),
            active_font: normalize_font(fallback_font),
            missing_count: MOD_FILES.len() - 1,
            mods_dir: None,
            repaired: false,
        };
    };
    let (installed, missing_count) = fast_pack_present_or_legacy(mods_dir);
    let v1_state = mods_dir.join(V1_STATE_REL);

    let mut active_mode = MODE_OFF.to_owned();
    let mut active_font = normalize_font(fallback_font);

    if installed && v1_state.is_file() {
        let (enabled, ini_font, subs_only) = read_ini_values(&v1_state);
        if enabled.unwrap_or(false) {
            active_mode = if subs_only.unwrap_or(false) {
                MODE_SUBTITLES.to_owned()
            } else {
                MODE_FULL.to_owned()
            };
        }
        if let Some(f) = ini_font {
            active_font = f;
        }
    } else if installed && mods_dir.join("gta6_arabic_fr.dll").is_file() {
        let (enabled, ini_font, subs_only) = read_ini_values(&mods_dir.join("gta6_arabic_fr.ini"));
        if enabled.unwrap_or(true) {
            active_mode = if subs_only.unwrap_or(false) {
                MODE_SUBTITLES.to_owned()
            } else {
                MODE_FULL.to_owned()
            };
        }
        if let Some(f) = ini_font {
            active_font = f;
        }
    } else if installed && mods_dir.join("gta6_arabic_subs.dll").is_file() {
        let (enabled, ini_font, subs_only) = read_ini_values(&mods_dir.join("gta6_arabic_subs.ini"));
        if enabled.unwrap_or(true) {
            active_mode = if subs_only.unwrap_or(true) {
                MODE_SUBTITLES.to_owned()
            } else {
                MODE_FULL.to_owned()
            };
        }
        if let Some(f) = ini_font {
            active_font = f;
        }
    }

    ArabicModStatus {
        installed,
        active_mode,
        active_font,
        missing_count,
        mods_dir: Some(mods_dir.to_path_buf()),
        repaired: false,
    }
}

/// Inspects the installed Arabic mod status and active mode in `mods_dir`.
pub fn inspect_in_dir(mods_dir: Option<&Path>, fallback_font: &str) -> ArabicModStatus {
    inspect_in_dir_with_expected_sha(mods_dir, fallback_font, MOD_FILES[0].sha256)
}

fn extract_verified_archive(mut archive_file: impl Read + Seek, mods_dir: &Path) -> Result<()> {
    verify_hash(
        &hash_stream(&mut archive_file, MAX_DOWNLOAD)?,
        ARCHIVE_SHA256,
        "GTA6-Arabic-v0.8.3.zip",
    )?;
    archive_file.seek(SeekFrom::Start(0))?;
    let mut archive =
        ZipArchive::new(archive_file).context("Opening Arabic localization archive")?;
    let mut staged: Vec<(&'static str, NamedTempFile)> = Vec::with_capacity(MOD_FILES.len());

    for spec in MOD_FILES {
        let mut entry = archive
            .by_name(spec.in_archive)
            .with_context(|| format!("Missing {} inside Arabic pack archive", spec.in_archive))?;
        let mut tmp = NamedTempFile::new_in(mods_dir)?;
        let copied = std::io::copy(&mut entry.by_ref().take(MAX_MEMBER + 1), &mut tmp)?;
        ensure!(
            copied <= MAX_MEMBER,
            "{} exceeds allowed size limit",
            spec.in_archive
        );
        tmp.seek(SeekFrom::Start(0))?;
        verify_hash(&hash_stream(&mut tmp, MAX_MEMBER)?, spec.sha256, spec.rel_dest)?;
        tmp.as_file().sync_all()?;
        staged.push((spec.rel_dest, tmp));
    }

    for (rel_dest, tmp) in staged {
        let dest = mods_dir.join(rel_dest);
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }
        tmp.persist(&dest)
            .with_context(|| format!("Installing {}", dest.display()))?;
    }
    Ok(())
}

fn download_and_extract_in_dir(
    app: &AppHandle,
    mods_dir: &Path,
    fast_preflight: bool,
) -> Result<()> {
    fs::create_dir_all(mods_dir).context("Creating mods directory")?;

    let timeout_secs = if fast_preflight { 20 } else { 120 };
    let client = Client::builder()
        .https_only(true)
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(timeout_secs))
        .user_agent(format!(
            "DukkanGames-Port-Launcher/{}",
            crate::updater::CURRENT_VERSION
        ))
        .build()?;

    let mut last_err: Option<anyhow::Error> = None;
    let mut response_opt = None;
    for url in [ARCHIVE_CDN_URL, ARCHIVE_GITHUB_URL] {
        match client.get(url).send().and_then(|r| r.error_for_status()) {
            Ok(resp) => {
                response_opt = Some(resp);
                break;
            }
            Err(err) => {
                last_err = Some(anyhow::Error::from(err).context(format!(
                    "Downloading GTA 6 Arabic localization pack from {url}"
                )));
            }
        }
    }
    let mut response = response_opt.ok_or_else(|| {
        last_err.unwrap_or_else(|| {
            anyhow::anyhow!("Downloading GTA 6 Arabic localization pack failed")
        })
    })?;
    let total = response.content_length();
    ensure!(
        total.is_none_or(|b| b <= MAX_DOWNLOAD),
        "Arabic localization archive exceeds download size limit"
    );

    let mut tmp_zip = NamedTempFile::new_in(mods_dir)?;
    let mut buf = vec![0u8; 128 * 1024];
    let mut downloaded = 0u64;
    let mut last_emit = Instant::now();
    emit_progress(
        app,
        "downloading",
        "Downloading Arabic localization pack",
        0,
        total,
    );
    loop {
        let n = response.read(&mut buf)?;
        if n == 0 {
            break;
        }
        downloaded += n as u64;
        ensure!(
            downloaded <= MAX_DOWNLOAD,
            "Arabic localization archive exceeded download limit"
        );
        tmp_zip.write_all(&buf[..n])?;
        if last_emit.elapsed() >= Duration::from_millis(90) {
            emit_progress(
                app,
                "downloading",
                "Downloading Arabic localization pack",
                downloaded,
                total,
            );
            last_emit = Instant::now();
        }
    }
    emit_progress(
        app,
        "verifying",
        "Verifying SHA-256 & installing Arabic fonts",
        downloaded,
        total,
    );
    tmp_zip.seek(SeekFrom::Start(0))?;
    extract_verified_archive(tmp_zip, mods_dir)?;
    emit_progress(app, "ready", "Arabic localization ready", downloaded, total);
    Ok(())
}

/// Ensures the Arabic localization pack is installed, verified, and configured in `mods_dir`
/// for the requested mode and font. When `arabic_mode` normalizes to `"off"`, leaves missing
/// directories untouched and retires any leftover legacy `gta6_arabic*.dll` files if present.
#[allow(dead_code)]
pub fn ensure_installed_for_mode(
    app: &AppHandle,
    mods_dir: &Path,
    arabic_mode: &str,
    arabic_font: &str,
    fast_preflight: bool,
) -> Result<ArabicModStatus> {
    ensure_installed_for_mode_for_engine(
        app,
        mods_dir,
        arabic_mode,
        arabic_font,
        fast_preflight,
        false,
    )
}

/// Engine-aware variant of [`ensure_installed_for_mode`]. When `preserve_classic_dlls` is
/// `true` and `arabic_mode` is not `"off"`, keeps Classic's staged `gta6_arabic_*.{dll,ini}`
/// intact in `mods_dir` instead of retiring them to `arabic_data/legacy-v084/`.
pub fn ensure_installed_for_mode_for_engine(
    app: &AppHandle,
    mods_dir: &Path,
    arabic_mode: &str,
    arabic_font: &str,
    fast_preflight: bool,
    preserve_classic_dlls: bool,
) -> Result<ArabicModStatus> {
    let mode = normalize_mode(arabic_mode);
    let font = normalize_font(arabic_font);
    if mode == MODE_OFF {
        if mods_dir.is_dir() {
            let _ = migrate_legacy_to_v1_if_present(mods_dir);
            let v1_state = mods_dir.join(V1_STATE_REL);
            if v1_state.is_file() {
                let _ = write_v1_state_ini(&v1_state, false, false, &font);
            }
            sync_mod_locales_for_mode(mods_dir, false);
        }
        return Ok(inspect_in_dir(Some(mods_dir), &font));
    }

    let _guard = INSTALL_MUTEX.lock().unwrap_or_else(|e| e.into_inner());
    let migrated = if preserve_classic_dlls {
        seed_v1_from_legacy_arabic_data(mods_dir)
    } else {
        migrate_legacy_to_v1_if_present(mods_dir)
    }
    .with_context(|| format!("Migrating Arabic localization in {}", mods_dir.display()))?;
    let (present, _) = fast_pack_present(mods_dir);
    if !present {
        download_and_extract_in_dir(app, mods_dir, fast_preflight)?;
    }

    let mut status = apply_mode_in_dir_with_expected_sha_for_engine(
        mods_dir,
        &mode,
        &font,
        MOD_FILES[0].sha256,
        preserve_classic_dlls,
    )?;
    status.repaired = migrated;
    Ok(status)
}

/// Returns `true` iff Arabic localization is enabled in either subtitles or full mode.
pub fn is_arabic_active(mods_dir: &Path) -> bool {
    let v1_state = mods_dir.join(V1_STATE_REL);
    if v1_state.is_file() {
        let (enabled, _, _) = read_ini_values(&v1_state);
        return enabled.unwrap_or(false);
    }
    if mods_dir.join("gta6_arabic_fr.dll").is_file() {
        let (enabled, _, _) = read_ini_values(&mods_dir.join("gta6_arabic_fr.ini"));
        return enabled.unwrap_or(true);
    }
    false
}

/// Returns `true` iff Full Arabic localization is active and not restricted to subtitles.
#[allow(dead_code)]
pub fn is_full_arabic_active(mods_dir: &Path) -> bool {
    let v1_state = mods_dir.join(V1_STATE_REL);
    if v1_state.is_file() {
        let (enabled, _, subs_only) = read_ini_values(&v1_state);
        return enabled.unwrap_or(false) && !subs_only.unwrap_or(false);
    }
    if mods_dir.join("gta6_arabic_fr.dll").is_file() {
        let (enabled, _, subs_only) = read_ini_values(&mods_dir.join("gta6_arabic_fr.ini"));
        return enabled.unwrap_or(true) && !subs_only.unwrap_or(false);
    }
    false
}

fn has_mod_file(folder: &Path, target: &str) -> bool {
    let Ok(entries) = fs::read_dir(folder) else {
        return false;
    };
    entries.flatten().any(|entry| {
        let p = entry.path();
        p.is_file()
            && p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.eq_ignore_ascii_case(target))
    })
}

fn sync_vise_menu_locale(mods_dir: &Path, is_full_arabic: bool) -> Result<()> {
    let vise_settings = mods_dir.join("vise-menu-settings.json");
    let lang = if is_full_arabic { "ar" } else { "en" };
    if !vise_settings.is_file() {
        let vise_installed = has_mod_file(mods_dir, "vise-menu.asi")
            || has_mod_file(&mods_dir.join(larp_modman::DISABLED_DIR), "vise-menu.asi");
        if !vise_installed {
            return Ok(());
        }
        let seeded = serde_json::json!({
            "version": 1,
            "ui": {
                "language": lang,
                "toggle_vk": 45,
                "gamepad_combo": 0,
                "gamepad_enabled": true
            }
        });
        let encoded = serde_json::to_vec_pretty(&seeded)?;
        settings::atomic_write(&vise_settings, &encoded)?;
        return Ok(());
    }
    let raw_full = fs::read_to_string(&vise_settings)?;
    let raw = raw_full.strip_prefix('\u{FEFF}').unwrap_or(&raw_full);
    let mut json: serde_json::Value = serde_json::from_str(raw)?;
    let Some(root) = json.as_object_mut() else {
        return Ok(());
    };
    let ui = root
        .entry("ui")
        .or_insert_with(|| serde_json::Value::Object(serde_json::Map::new()));
    let Some(ui_obj) = ui.as_object_mut() else {
        return Ok(());
    };
    ui_obj.insert(
        "language".to_owned(),
        serde_json::Value::String(lang.to_owned()),
    );
    let encoded = serde_json::to_vec_pretty(&json)?;
    settings::atomic_write(&vise_settings, &encoded)?;
    Ok(())
}

fn should_migrate_mango_pad(raw_val: &str) -> bool {
    let clean = raw_val.split(['#', ';']).next().unwrap_or("").trim();
    clean.is_empty()
        || clean.eq_ignore_ascii_case("auto")
        || clean.eq_ignore_ascii_case("RB+Left")
}

fn sync_mango_menu_locale(mods_dir: &Path, is_full_arabic: bool) -> Result<()> {
    let mango_dir = mods_dir.join("MangoMenu");
    if !mango_dir.is_dir() {
        return Ok(());
    }
    let ini_path = mango_dir.join("settings.ini");
    let lang_code = if is_full_arabic { "ar-SA" } else { "en-US" };
    if ini_path.is_file() {
        let raw_full = fs::read_to_string(&ini_path)?;
        let raw = raw_full.strip_prefix('\u{FEFF}').unwrap_or(&raw_full);
        let nl = if raw.contains("\r\n") { "\r\n" } else { "\n" };
        let mut updated_lang = false;
        let mut saw_menu_pad = false;
        let mut current_section: Option<String> = None;
        let mut first_section_idx: Option<usize> = None;
        let mut general_end_idx: Option<usize> = None;
        let mut lines: Vec<String> = Vec::new();
        for line in raw.lines() {
            let trimmed = line.trim();
            if trimmed.starts_with('[') && trimmed.ends_with(']') && trimmed.len() >= 2 {
                if first_section_idx.is_none() {
                    first_section_idx = Some(lines.len());
                }
                current_section = Some(trimmed[1..trimmed.len() - 1].trim().to_ascii_lowercase());
                lines.push(line.to_owned());
                if current_section.as_deref() == Some("general") {
                    general_end_idx = Some(lines.len());
                }
                continue;
            }
            let in_target_scope =
                current_section.is_none() || current_section.as_deref() == Some("general");
            if in_target_scope && !trimmed.starts_with('#') && !trimmed.starts_with(';') {
                if let Some((key, val)) = trimmed.split_once('=') {
                    let clean_key = key.trim();
                    if clean_key.eq_ignore_ascii_case("language") {
                        updated_lang = true;
                        lines.push(format!("language={lang_code}"));
                        if current_section.as_deref() == Some("general") {
                            general_end_idx = Some(lines.len());
                        }
                        continue;
                    } else if clean_key.eq_ignore_ascii_case("menu_pad") {
                        saw_menu_pad = true;
                        if should_migrate_mango_pad(val) {
                            lines.push("menu_pad=LB+RB+Down".to_owned());
                        } else {
                            lines.push(line.to_owned());
                        }
                        if current_section.as_deref() == Some("general") {
                            general_end_idx = Some(lines.len());
                        }
                        continue;
                    }
                }
            }
            lines.push(line.to_owned());
            if current_section.as_deref() == Some("general") && !trimmed.is_empty() {
                general_end_idx = Some(lines.len());
            }
        }
        let mut insert_at = general_end_idx.or(first_section_idx);
        if !updated_lang {
            let entry = format!("language={lang_code}");
            if let Some(pos) = insert_at {
                lines.insert(pos, entry);
                insert_at = Some(pos + 1);
            } else {
                lines.push(entry);
            }
        }
        if !saw_menu_pad {
            let entry = "menu_pad=LB+RB+Down".to_owned();
            if let Some(pos) = insert_at {
                lines.insert(pos, entry);
            } else {
                lines.push(entry);
            }
        }
        let mut out = lines.join(nl);
        if raw.ends_with('\n') || !updated_lang || !saw_menu_pad {
            out.push_str(nl);
        }
        settings::atomic_write(&ini_path, out.as_bytes())?;
    } else if has_mod_file(mods_dir, "MangoMenu.asi")
        || has_mod_file(&mods_dir.join(larp_modman::DISABLED_DIR), "MangoMenu.asi")
    {
        let content = format!("menu_key=F4\nmenu_pad=LB+RB+Down\nlanguage={lang_code}\n");
        settings::atomic_write(&ini_path, content.as_bytes())?;
    } else if is_full_arabic {
        let content = "language=ar-SA\n";
        settings::atomic_write(&ini_path, content.as_bytes())?;
    }
    Ok(())
}

/// Ensures `MangoMenu/settings.ini` uses the non-colliding `menu_pad=LB+RB+Down`
/// default when missing, empty, `auto`, or `RB+Left`.
#[allow(dead_code)]
pub fn ensure_mango_menu_pad_default(mods_dir: &Path) -> Result<()> {
    sync_mango_menu_locale(mods_dir, is_arabic_active(mods_dir))
}

/// Syncs `vise-menu-settings.json` and `MangoMenu/settings.ini` locales and controller
/// bindings independently.
pub fn sync_mod_locales_for_mode(mods_dir: &Path, is_full_arabic: bool) {
    if let Err(err) = sync_vise_menu_locale(mods_dir, is_full_arabic) {
        eprintln!("Failed to sync vise-menu locale: {err:#}");
    }
    if let Err(err) = sync_mango_menu_locale(mods_dir, is_full_arabic) {
        eprintln!("Failed to sync MangoMenu locale: {err:#}");
    }
}

fn apply_mode_in_dir_with_expected_sha(
    mods_dir: &Path,
    raw_mode: &str,
    raw_font: &str,
    expected_dll_sha256: &str,
) -> Result<ArabicModStatus> {
    apply_mode_in_dir_with_expected_sha_for_engine(
        mods_dir,
        raw_mode,
        raw_font,
        expected_dll_sha256,
        false,
    )
}

fn apply_mode_in_dir_with_expected_sha_for_engine(
    mods_dir: &Path,
    raw_mode: &str,
    raw_font: &str,
    expected_dll_sha256: &str,
    preserve_classic_dlls: bool,
) -> Result<ArabicModStatus> {
    let mode = normalize_mode(raw_mode);
    let font = normalize_font(raw_font);

    if mods_dir.is_dir() {
        if preserve_classic_dlls && mode != MODE_OFF {
            seed_v1_from_legacy_arabic_data(mods_dir)?;
        } else {
            migrate_legacy_to_v1_if_present(mods_dir)?;
        }
    }

    let v1_state = mods_dir.join(V1_STATE_REL);

    if mode == MODE_OFF {
        if mods_dir.is_dir() {
            if v1_state.is_file() || fast_pack_present(mods_dir).0 {
                write_v1_state_ini(&v1_state, false, false, &font)?;
            }
            sync_mod_locales_for_mode(mods_dir, false);
        }
        return Ok(inspect_in_dir_with_expected_sha(
            Some(mods_dir),
            &font,
            expected_dll_sha256,
        ));
    }

    let (installed, _) = fast_pack_present(mods_dir);
    ensure!(
        installed,
        "Arabic pack files are not installed in {}",
        mods_dir.display()
    );
    write_v1_state_ini(&v1_state, true, mode == MODE_SUBTITLES, &font)?;
    sync_mod_locales_for_mode(mods_dir, mode != MODE_OFF);
    Ok(inspect_in_dir_with_expected_sha(
        Some(mods_dir),
        &font,
        expected_dll_sha256,
    ))
}

/// Switches the active Arabic mode (`off` | `subtitles` | `full`) and font inside `mods_dir`.
pub fn apply_mode_in_dir(
    mods_dir: &Path,
    raw_mode: &str,
    raw_font: &str,
) -> Result<ArabicModStatus> {
    apply_mode_in_dir_with_expected_sha_for_engine(
        mods_dir,
        raw_mode,
        raw_font,
        MOD_FILES[0].sha256,
        false,
    )
}

/// Engine-aware variant of [`apply_mode_in_dir`]. When `preserve_classic_dlls` is `true` and
/// `raw_mode` is not `"off"`, keeps Classic's staged `gta6_arabic_*.{dll,ini}` in `mods_dir`.
pub fn apply_mode_in_dir_for_engine(
    mods_dir: &Path,
    raw_mode: &str,
    raw_font: &str,
    preserve_classic_dlls: bool,
) -> Result<ArabicModStatus> {
    apply_mode_in_dir_with_expected_sha_for_engine(
        mods_dir,
        raw_mode,
        raw_font,
        MOD_FILES[0].sha256,
        preserve_classic_dlls,
    )
}

fn stage_for_engine_with_expected_sha(
    mods_dir: &Path,
    engine: &str,
    raw_mode: &str,
    raw_font: &str,
    expected_dll_sha256: &str,
) -> Result<()> {
    let _guard = INSTALL_MUTEX.lock().unwrap_or_else(|e| e.into_inner());
    let mode = normalize_mode(raw_mode);
    let font = normalize_font(raw_font);

    if engine.eq_ignore_ascii_case("native") || mode == MODE_OFF {
        retire_legacy_arabic_dlls(mods_dir)?;
        return Ok(());
    }

    if !engine.eq_ignore_ascii_case("classic") {
        return Ok(());
    }

    // Seed missing Classic-layout data files from arabic_data/v1/ without touching v1/.
    for spec in MOD_FILES.iter().skip(1) {
        let Some(legacy_rel) = spec.legacy_rel else {
            continue;
        };
        let legacy_dest = mods_dir.join(legacy_rel);
        if spec_file_valid(spec, &legacy_dest) {
            continue;
        }
        let v1_src = mods_dir.join(spec.rel_dest);
        if !spec_file_valid(spec, &v1_src) {
            continue;
        }
        if spec.allow_local_lar1 || expected_dll_sha256 != MOD_FILES[0].sha256 {
            atomic_copy_file(&v1_src, &legacy_dest)?;
        } else {
            atomic_copy_verified(&v1_src, &legacy_dest, spec.sha256)?;
        }
    }

    let dll_src = mods_dir.join(MOD_FILES[0].rel_dest);
    ensure!(
        dll_src.is_file(),
        "Arabic Classic DLL source is missing at {}",
        dll_src.display()
    );

    let (active_dll, active_ini, stale_dll, stale_ini, subtitles_only) = if mode == MODE_FULL {
        (
            "gta6_arabic_fr.dll",
            "gta6_arabic_fr.ini",
            "gta6_arabic_subs.dll",
            "gta6_arabic_subs.ini",
            false,
        )
    } else {
        (
            "gta6_arabic_subs.dll",
            "gta6_arabic_subs.ini",
            "gta6_arabic_fr.dll",
            "gta6_arabic_fr.ini",
            true,
        )
    };

    for stale in [stale_dll, stale_ini] {
        let stale_path = mods_dir.join(stale);
        if stale_path.exists() {
            let _ = fs::remove_file(&stale_path);
        }
    }

    atomic_copy_verified(&dll_src, &mods_dir.join(active_dll), expected_dll_sha256)?;
    let ini_content = format!(
        "[arabic]\r\n\
         enabled = true\r\n\
         target_language = all\r\n\
         subtitles_only = {subtitles_only}\r\n\
         font = {font}\r\n"
    );
    settings::atomic_write(&mods_dir.join(active_ini), ini_content.as_bytes())?;
    Ok(())
}

/// Stages Arabic files in `mods_dir` for the selected engine (`"native"` or `"classic"`).
/// Preserves `arabic_data/gta6_arabic.dll.bin` and `arabic_data/v1/` intact.
pub fn stage_for_engine(
    mods_dir: &Path,
    engine: &str,
    mode: &str,
    font: &str,
) -> Result<()> {
    stage_for_engine_with_expected_sha(mods_dir, engine, mode, font, MOD_FILES[0].sha256)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seed_fake_arabic_pack(root: &Path) -> String {
        let mods = root.join("mods");
        let mut fake_dll_sha = String::new();
        for (idx, spec) in MOD_FILES.iter().enumerate() {
            let dest = mods.join(spec.rel_dest);
            fs::create_dir_all(dest.parent().unwrap()).unwrap();
            if spec.allow_local_lar1 {
                let mut bytes = make_lar1_bytes(b"LAR1", 1, 2, 1, 8);
                bytes.resize(spec.bytes as usize, 0);
                fs::write(&dest, &bytes).unwrap();
            } else {
                let file = std::fs::File::create(&dest).unwrap();
                file.set_len(spec.bytes).unwrap();
            }
            if idx == 0 {
                let reader = fs::File::open(&dest).unwrap();
                fake_dll_sha = hash_stream(reader, MAX_MEMBER).unwrap();
            }
        }
        fake_dll_sha
    }

    #[test]
    fn normalizes_modes_and_fonts_with_safe_defaults() {
        assert_eq!(normalize_mode("subtitles"), MODE_SUBTITLES);
        assert_eq!(normalize_mode("SUBS"), MODE_SUBTITLES);
        assert_eq!(normalize_mode("full"), MODE_FULL);
        assert_eq!(normalize_mode("unknown"), MODE_OFF);

        assert_eq!(normalize_font("ibm_plex"), "ibm_plex");
        assert_eq!(normalize_font("THMANYAH_SANS"), "thmanyah_sans");
        assert_eq!(normalize_font("tajawal_comfort"), DEFAULT_FONT);
    }

    #[test]
    fn switches_between_off_subtitles_and_full_arabic_cleanly() {
        let temp = tempfile::tempdir().unwrap();
        let fake_sha = seed_fake_arabic_pack(temp.path());
        let mods = temp.path().join("mods");

        let initial = inspect_in_dir_with_expected_sha(Some(&mods), DEFAULT_FONT, &fake_sha);
        assert!(initial.installed);
        assert_eq!(initial.active_mode, MODE_OFF);

        let subs =
            apply_mode_in_dir_with_expected_sha(&mods, MODE_SUBTITLES, "thmanyah_sans", &fake_sha)
                .unwrap();
        assert_eq!(subs.active_mode, MODE_SUBTITLES);
        assert_eq!(subs.active_font, "thmanyah_sans");
        assert!(!mods.join("gta6_arabic_subs.dll").exists());
        assert!(!mods.join("gta6_arabic_fr.dll").exists());
        let v1_ini = fs::read_to_string(mods.join(V1_STATE_REL)).unwrap();
        assert!(v1_ini.contains("enabled = true"));
        assert!(v1_ini.contains("target_language = all"));
        assert!(v1_ini.contains("subtitles_only = true"));
        assert!(v1_ini.contains("font = thmanyah_sans"));

        let full =
            apply_mode_in_dir_with_expected_sha(&mods, MODE_FULL, "tahoma", &fake_sha).unwrap();
        assert_eq!(full.active_mode, MODE_FULL);
        assert_eq!(full.active_font, "tahoma");
        assert!(!mods.join("gta6_arabic_fr.dll").exists());
        assert!(!mods.join("gta6_arabic_subs.dll").exists());
        assert!(is_full_arabic_active(&mods));
        let v1_ini = fs::read_to_string(mods.join(V1_STATE_REL)).unwrap();
        assert!(v1_ini.contains("enabled = true"));
        assert!(v1_ini.contains("target_language = all"));
        assert!(v1_ini.contains("subtitles_only = false"));
        assert!(v1_ini.contains("font = tahoma"));

        let off =
            apply_mode_in_dir_with_expected_sha(&mods, MODE_OFF, "tahoma", &fake_sha).unwrap();
        assert_eq!(off.active_mode, MODE_OFF);
        assert!(off.installed);
        assert!(!is_full_arabic_active(&mods));
        assert!(!mods.join("gta6_arabic_fr.dll").exists());
        assert!(!mods.join("gta6_arabic_subs.dll").exists());
        let v1_ini = fs::read_to_string(mods.join(V1_STATE_REL)).unwrap();
        assert!(v1_ini.contains("enabled = false"));
    }

    #[test]
    fn resolve_mods_dir_respects_priority() {
        let engine = Path::new("/engine");
        let custom = Path::new("/custom/mods");

        // Save and restore LARP_MODS_DIR to avoid leaking state across parallel tests.
        let prev = std::env::var_os("LARP_MODS_DIR");
        unsafe {
            std::env::set_var("LARP_MODS_DIR", "/env/mods");
        }
        assert_eq!(
            resolve_mods_dir(Some(engine), Some(custom)),
            Some(custom.to_path_buf())
        );
        assert_eq!(
            resolve_mods_dir(Some(engine), None),
            Some(PathBuf::from("/env/mods"))
        );
        unsafe {
            std::env::remove_var("LARP_MODS_DIR");
        }
        assert_eq!(
            resolve_mods_dir(Some(engine), None),
            Some(engine.join("mods"))
        );
        assert_eq!(resolve_mods_dir(None, None), None);
        if let Some(val) = prev {
            unsafe {
                std::env::set_var("LARP_MODS_DIR", val);
            }
        }
    }

    #[test]
    fn v1_migration_retires_legacy_dlls_and_preserves_v083_rollback_assets() {
        let temp = tempfile::tempdir().unwrap();
        let mods = temp.path().join("mods");

        // Seed a v0.8.4 layout: legacy arabic_data/* + active gta6_arabic_fr.{dll,ini}.
        for spec in MOD_FILES {
            let legacy_rel = spec.legacy_rel.unwrap_or(spec.rel_dest);
            let dest = mods.join(legacy_rel);
            fs::create_dir_all(dest.parent().unwrap()).unwrap();
            if spec.allow_local_lar1 {
                let mut bytes = make_lar1_bytes(b"LAR1", 1, 2, 1, 8);
                bytes.resize(spec.bytes as usize, 0);
                fs::write(&dest, &bytes).unwrap();
            } else {
                let file = std::fs::File::create(&dest).unwrap();
                file.set_len(spec.bytes).unwrap();
            }
        }
        fs::write(mods.join("gta6_arabic_fr.dll"), b"legacy-dll").unwrap();
        fs::write(
            mods.join("gta6_arabic_fr.ini"),
            "[arabic]\r\nenabled = true\r\nsubtitles_only = false\r\nfont = thmanyah_sans\r\n",
        )
        .unwrap();
        let disabled = mods.join(larp_modman::DISABLED_DIR);
        fs::create_dir_all(&disabled).unwrap();
        fs::write(disabled.join("gta6_arabic_subs.dll"), b"legacy-subs-dll").unwrap();

        let pre = inspect_in_dir(Some(&mods), DEFAULT_FONT);
        assert!(pre.installed);
        assert_eq!(pre.active_mode, MODE_FULL);
        assert_eq!(pre.active_font, "thmanyah_sans");

        assert!(migrate_legacy_to_v1_if_present(&mods).unwrap());
        assert!(!mods.join("gta6_arabic_fr.dll").exists());
        assert!(!mods.join("gta6_arabic_fr.ini").exists());
        assert!(!disabled.join("gta6_arabic_subs.dll").exists());
        assert!(mods.join("arabic_data/gta6_arabic.dll.bin").is_file());
        assert!(mods.join("arabic_data/ar_strings_packed.bin").is_file());
        assert!(mods.join(LEGACY_ARCHIVE_DIR).join("gta6_arabic_fr.dll").is_file());
        assert!(mods.join(V1_STATE_REL).is_file());
        assert!(is_full_arabic_active(&mods));

        // Ensure v1 migration seeded arabic_data/v1/*.bin (non-LAR1 sizes checked).
        assert!(mods.join("arabic_data/v1/ar_strings_packed.bin").is_file());
        assert!(mods.join("arabic_data/v1/ar_subtitles_only.bin").is_file());

        // Second pass is a no-op once retired.
        assert!(!retire_legacy_arabic_dlls(&mods).unwrap());
    }

    #[test]
    fn off_mode_leaves_directory_untouched() {
        let temp = tempfile::tempdir().unwrap();
        let missing_mods = temp.path().join("nonexistent_mods");

        let status = inspect_in_dir(Some(&missing_mods), DEFAULT_FONT);
        assert!(!status.installed);
        assert_eq!(status.active_mode, MODE_OFF);
        assert!(!status.repaired);
        assert!(!missing_mods.exists());

        let applied = apply_mode_in_dir(&missing_mods, MODE_OFF, DEFAULT_FONT).unwrap();
        assert_eq!(applied.active_mode, MODE_OFF);
        assert!(!missing_mods.exists());
    }

    #[test]
    fn sync_mod_locales_for_mode_flips_vise_and_mango_languages() {
        let temp = tempfile::tempdir().unwrap();
        let mods = temp.path().join("mods");
        let mango_dir = mods.join("MangoMenu");
        fs::create_dir_all(&mango_dir).unwrap();

        let vise_path = mods.join("vise-menu-settings.json");
        fs::write(
            &vise_path,
            r#"{"godmode":true,"ui":{"language":"en","scale":1.2}}"#,
        )
        .unwrap();

        sync_mod_locales_for_mode(&mods, true);
        let vise_ar: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&vise_path).unwrap()).unwrap();
        assert_eq!(vise_ar["ui"]["language"], "ar");
        assert_eq!(vise_ar["godmode"], true);
        assert_eq!(
            fs::read_to_string(mango_dir.join("settings.ini")).unwrap(),
            "language=ar-SA\n"
        );

        sync_mod_locales_for_mode(&mods, false);
        let vise_en: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&vise_path).unwrap()).unwrap();
        assert_eq!(vise_en["ui"]["language"], "en");
        assert_eq!(vise_en["godmode"], true);
        assert_eq!(
            fs::read_to_string(mango_dir.join("settings.ini")).unwrap(),
            "language=en-US\nmenu_pad=LB+RB+Down\n"
        );

        let v1_state = mods.join(V1_STATE_REL);
        write_v1_state_ini(&v1_state, true, true, DEFAULT_FONT).unwrap();
        assert!(is_arabic_active(&mods));
        write_v1_state_ini(&v1_state, false, false, DEFAULT_FONT).unwrap();
        assert!(!is_arabic_active(&mods));

        // Malformed vise-menu-settings.json must not abort MangoMenu/settings.ini sync,
        // and non-[general] section language keys must stay untouched.
        fs::write(&vise_path, b"{not valid json").unwrap();
        fs::write(
            mango_dir.join("settings.ini"),
            "[other]\r\nlanguage = fr-FR\r\n",
        )
        .unwrap();
        sync_mod_locales_for_mode(&mods, true);
        assert_eq!(
            fs::read_to_string(mango_dir.join("settings.ini")).unwrap(),
            "language=ar-SA\r\nmenu_pad=LB+RB+Down\r\n[other]\r\nlanguage = fr-FR\r\n"
        );
    }

    #[test]
    fn sync_vise_menu_locale_preserves_insert_and_gamepad_and_seeds_when_missing() {
        let temp = tempfile::tempdir().unwrap();
        let mods = temp.path().join("mods");
        fs::create_dir_all(&mods).unwrap();
        fs::write(mods.join("vise-menu.asi"), b"vise").unwrap();

        // Missing settings file is seeded with Insert (45) + gamepad_combo 0 + gamepad_enabled true.
        sync_vise_menu_locale(&mods, true).unwrap();
        let seeded: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(mods.join("vise-menu-settings.json")).unwrap())
                .unwrap();
        assert_eq!(seeded["version"], 1);
        assert_eq!(seeded["ui"]["language"], "ar");
        assert_eq!(seeded["ui"]["toggle_vk"], 45);
        assert_eq!(seeded["ui"]["gamepad_combo"], 0);
        assert_eq!(seeded["ui"]["gamepad_enabled"], true);

        // Flipping back to English updates ONLY ui.language and preserves toggle_vk & gamepad settings.
        sync_vise_menu_locale(&mods, false).unwrap();
        let flipped: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(mods.join("vise-menu-settings.json")).unwrap())
                .unwrap();
        assert_eq!(flipped["ui"]["language"], "en");
        assert_eq!(flipped["ui"]["toggle_vk"], 45);
        assert_eq!(flipped["ui"]["gamepad_combo"], 0);
        assert_eq!(flipped["ui"]["gamepad_enabled"], true);
    }

    #[test]
    fn sync_mango_menu_locale_migrates_menu_pad_and_preserves_f4_and_custom_binds() {
        let temp = tempfile::tempdir().unwrap();
        let mods = temp.path().join("mods");
        let mango_dir = mods.join("MangoMenu");
        fs::create_dir_all(&mango_dir).unwrap();
        let ini_path = mango_dir.join("settings.ini");

        // 1. Missing menu_pad -> inserts menu_pad=LB+RB+Down and preserves menu_key=F4.
        fs::write(&ini_path, "menu_key=F4\nlanguage=en-US\n").unwrap();
        sync_mango_menu_locale(&mods, true).unwrap();
        let text = fs::read_to_string(&ini_path).unwrap();
        assert!(text.contains("menu_key=F4"), "{text}");
        assert!(text.contains("language=ar-SA"), "{text}");
        assert!(text.contains("menu_pad=LB+RB+Down"), "{text}");

        // 2. Empty or auto menu_pad -> migrated to LB+RB+Down.
        for val in ["", "auto", "AUTO"] {
            fs::write(&ini_path, format!("menu_key=F4\nmenu_pad={val}\nlanguage=en-US\n")).unwrap();
            sync_mango_menu_locale(&mods, false).unwrap();
            let text = fs::read_to_string(&ini_path).unwrap();
            assert!(text.contains("menu_pad=LB+RB+Down"), "{val}: {text}");
            assert!(text.contains("menu_key=F4"), "{val}: {text}");
            assert!(text.contains("language=en-US"), "{val}: {text}");
        }

        // 3. RB+Left migrates unconditionally to LB+RB+Down (even when vise-menu.asi is disabled).
        for val in ["RB+Left", "rb+left"] {
            fs::write(&ini_path, format!("menu_key=F4\nmenu_pad={val}\nlanguage=en-US\n")).unwrap();
            sync_mango_menu_locale(&mods, true).unwrap();
            let text_migrated = fs::read_to_string(&ini_path).unwrap();
            assert!(text_migrated.contains("menu_pad=LB+RB+Down"), "{val}: {text_migrated}");
            assert!(text_migrated.contains("menu_key=F4"), "{val}: {text_migrated}");
            assert!(text_migrated.contains("language=ar-SA"), "{val}: {text_migrated}");
        }

        // 4. Explicit custom bind is preserved even when vise-menu.asi is enabled.
        fs::write(mods.join("vise-menu.asi"), b"vise").unwrap();
        fs::write(&ini_path, "menu_key=F4\nmenu_pad=LB+X\nlanguage=en-US\n").unwrap();
        sync_mango_menu_locale(&mods, true).unwrap();
        let text_custom = fs::read_to_string(&ini_path).unwrap();
        assert!(text_custom.contains("menu_pad=LB+X"), "{text_custom}");
        assert!(text_custom.contains("menu_key=F4"), "{text_custom}");
        assert!(text_custom.contains("language=ar-SA"), "{text_custom}");
    }

    fn make_lar1_bytes(magic: &[u8; 4], version: u32, count: u32, flags: u32, extra: usize) -> Vec<u8> {
        let mut pool = vec![0u8; extra.max(count as usize * 2)];
        let mut out = Vec::with_capacity(16 + (count as usize) * 12 + pool.len());
        out.extend_from_slice(magic);
        out.extend_from_slice(&version.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&flags.to_le_bytes());
        for i in 0..count {
            let h = i + 1;
            let off = (i as usize * 2) as u32;
            let ln = 1u32;
            pool[off as usize] = b'a';
            pool[off as usize + 1] = 0;
            out.extend_from_slice(&h.to_le_bytes());
            out.extend_from_slice(&off.to_le_bytes());
            out.extend_from_slice(&ln.to_le_bytes());
        }
        out.extend_from_slice(&pool);
        out
    }

    #[test]
    fn rebuilt_lar1_packs_pass_fast_pack_inspect_and_apply_without_overwrite() {
        let temp = tempfile::tempdir().unwrap();
        let fake_sha = seed_fake_arabic_pack(temp.path());
        let mods = temp.path().join("mods");

        let full_path = mods.join("arabic_data/v1/ar_strings_packed.bin");
        let subs_path = mods.join("arabic_data/v1/ar_subtitles_only.bin");
        let full_bytes = make_lar1_bytes(b"LAR1", 1, 3, 1, 24);
        let subs_bytes = make_lar1_bytes(b"LAR1", 1, 2, 0, 12);
        assert_ne!(full_bytes.len() as u64, MOD_FILES[1].bytes);
        assert_ne!(subs_bytes.len() as u64, MOD_FILES[2].bytes);
        fs::write(&full_path, &full_bytes).unwrap();
        fs::write(&subs_path, &subs_bytes).unwrap();

        let (present, missing) = fast_pack_present(&mods);
        assert!(present);
        assert_eq!(missing, 0);

        let inspected = inspect_in_dir_with_expected_sha(Some(&mods), DEFAULT_FONT, &fake_sha);
        assert!(inspected.installed);
        assert_eq!(inspected.missing_count, 0);

        let subs =
            apply_mode_in_dir_with_expected_sha(&mods, MODE_SUBTITLES, "ibm_plex", &fake_sha)
                .unwrap();
        assert!(subs.installed);
        assert_eq!(subs.active_mode, MODE_SUBTITLES);

        let full =
            apply_mode_in_dir_with_expected_sha(&mods, MODE_FULL, "thmanyah_sans", &fake_sha)
                .unwrap();
        assert!(full.installed);
        assert_eq!(full.active_mode, MODE_FULL);

        // Verify rebuilt LAR1 packs were not overwritten.
        assert_eq!(fs::read(&full_path).unwrap(), full_bytes);
        assert_eq!(fs::read(&subs_path).unwrap(), subs_bytes);
    }

    #[test]
    fn invalid_lar1_headers_and_wrong_sized_non_lar1_files_fail_fast_pack_present() {
        let temp = tempfile::tempdir().unwrap();
        let fake_sha = seed_fake_arabic_pack(temp.path());
        let mods = temp.path().join("mods");
        let full_path = mods.join("arabic_data/v1/ar_strings_packed.bin");
        let subs_path = mods.join("arabic_data/v1/ar_subtitles_only.bin");

        // Keep ar_subtitles_only.bin as valid rebuilt LAR1 throughout while mutating ar_strings_packed.bin.
        fs::write(&subs_path, make_lar1_bytes(b"LAR1", 1, 2, 1, 8)).unwrap();

        let invalid_cases: [(&str, Vec<u8>); 6] = [
            ("bad_magic", make_lar1_bytes(b"LAR2", 1, 2, 1, 8)),
            ("bad_version_0", make_lar1_bytes(b"LAR1", 0, 2, 1, 8)),
            ("bad_version_2", make_lar1_bytes(b"LAR1", 2, 2, 1, 8)),
            ("bad_flags_2", make_lar1_bytes(b"LAR1", 1, 2, 2, 8)),
            ("zero_count", make_lar1_bytes(b"LAR1", 1, 0, 1, 8)),
            ("truncated_table", make_lar1_bytes(b"LAR1", 1, 5, 1, 0)[..16 + 12].to_vec()),
        ];

        for (label, bytes) in invalid_cases {
            fs::write(&full_path, &bytes).unwrap();
            let (present, missing) = fast_pack_present(&mods);
            assert!(!present, "{label} should fail fast_pack_present");
            assert_eq!(missing, 1, "{label} missing_count");

            let status = inspect_in_dir_with_expected_sha(Some(&mods), DEFAULT_FONT, &fake_sha);
            assert!(!status.installed, "{label} should report installed=false");
            assert_eq!(status.missing_count, 1, "{label} status.missing_count");
        }

        // Too short (< 16 bytes) also fails.
        fs::write(&full_path, b"LAR1").unwrap();
        assert!(!fast_pack_present(&mods).0);

        // Non-LAR1 files (DLL and fonts) must still require exact byte length even with LAR1 header.
        fs::write(&full_path, make_lar1_bytes(b"LAR1", 1, 2, 1, 8)).unwrap();
        let font_path = mods.join("arabic_data/v1/fonts/ar_font_ibm_plex.bin");
        fs::write(&font_path, make_lar1_bytes(b"LAR1", 1, 2, 1, 8)).unwrap();
        let (present, missing) = fast_pack_present(&mods);
        assert!(!present, "font with arbitrary LAR1 size must not pass");
        assert_eq!(missing, 1);
    }

    #[test]
    fn invalid_lar1_truncated_body_and_exact_size_zeroes_rejected() {
        let temp = tempfile::tempdir().unwrap();
        let _fake_sha = seed_fake_arabic_pack(temp.path());
        let mods = temp.path().join("mods");
        let full_path = mods.join("arabic_data/v1/ar_strings_packed.bin");
        let subs_path = mods.join("arabic_data/v1/ar_subtitles_only.bin");
        fs::write(&subs_path, make_lar1_bytes(b"LAR1", 1, 2, 1, 8)).unwrap();

        // 28-byte fake header claiming 1 entry with zero payload bytes.
        let mut fake28 = Vec::new();
        fake28.extend_from_slice(b"LAR1");
        fake28.extend_from_slice(&1u32.to_le_bytes());
        fake28.extend_from_slice(&1u32.to_le_bytes());
        fake28.extend_from_slice(&1u32.to_le_bytes());
        fake28.extend_from_slice(&[0u8; 12]);
        fs::write(&full_path, &fake28).unwrap();
        assert!(!has_valid_lar1_header(&full_path, fake28.len() as u64));
        assert!(!fast_pack_present(&mods).0);

        // Exact-size file of zeroes must not bypass validation.
        fs::write(&full_path, vec![0u8; 4096]).unwrap();
        assert!(!has_valid_lar1_header(&full_path, 4096));
    }

    #[test]
    fn sync_mango_menu_locale_strips_bom_without_corrupting_other_section() {
        let temp = tempfile::tempdir().unwrap();
        let mods = temp.path().join("mods");
        let mango_dir = mods.join("MangoMenu");
        fs::create_dir_all(&mango_dir).unwrap();
        let ini_path = mango_dir.join("settings.ini");

        fs::write(&ini_path, "\u{FEFF}[Other]\nlanguage=fr-FR\n").unwrap();
        sync_mango_menu_locale(&mods, true).unwrap();
        let out = fs::read_to_string(&ini_path).unwrap();
        assert!(!out.starts_with('\u{FEFF}'));
        assert!(out.contains("[Other]\nlanguage=fr-FR"), "must preserve [Other] language: {out}");
        assert!(out.contains("language=ar-SA"), "{out}");

        fs::write(&ini_path, "\u{FEFF}language=en-US\nmenu_pad=LB+RB+Down\n").unwrap();
        sync_mango_menu_locale(&mods, true).unwrap();
        let out2 = fs::read_to_string(&ini_path).unwrap();
        assert_eq!(out2.matches("language=").count(), 1, "must not duplicate language=: {out2}");
        assert!(out2.contains("language=ar-SA"), "{out2}");
    }

    #[test]
    fn sync_vise_menu_locale_strips_bom_and_skips_non_object_json() {
        let temp = tempfile::tempdir().unwrap();
        let mods = temp.path().join("mods");
        fs::create_dir_all(&mods).unwrap();
        let settings_path = mods.join("vise-menu-settings.json");

        fs::write(&settings_path, "\u{FEFF}{\"version\":1,\"ui\":{\"language\":\"en\",\"toggle_vk\":45}}").unwrap();
        sync_vise_menu_locale(&mods, true).unwrap();
        let parsed: serde_json::Value = serde_json::from_slice(&fs::read(&settings_path).unwrap()).unwrap();
        assert_eq!(parsed["ui"]["language"], "ar");
        assert_eq!(parsed["ui"]["toggle_vk"], 45);

        for raw in ["[]", "{\"ui\":null}"] {
            fs::write(&settings_path, raw).unwrap();
            sync_vise_menu_locale(&mods, true).unwrap();
            assert_eq!(fs::read_to_string(&settings_path).unwrap(), raw);
        }
    }

    #[test]
    fn legacy_tetn5_v08_packs_fail_fast_pack_present_to_trigger_upgrade() {
        let temp = tempfile::tempdir().unwrap();
        let _fake_sha = seed_fake_arabic_pack(temp.path());
        let mods = temp.path().join("mods");
        let full_path = mods.join("arabic_data/v1/ar_strings_packed.bin");
        let subs_path = mods.join("arabic_data/v1/ar_subtitles_only.bin");

        // Current v0.8.3 packs pass.
        assert!(fast_pack_present(&mods).0);

        // Old Tetn5 v0.8 and v0.8.2 full pack sizes trigger auto-upgrade even with a valid LAR1 header.
        for legacy_len in [55_636_148_usize, 49_729_793_usize] {
            let mut legacy_full = make_lar1_bytes(b"LAR1", 1, 2, 1, 8);
            legacy_full.resize(legacy_len, 0);
            fs::write(&full_path, &legacy_full).unwrap();
            assert!(!fast_pack_present(&mods).0, "legacy full len={legacy_len}");
            assert_eq!(fast_pack_present(&mods).1, 1, "legacy full len={legacy_len}");
        }

        // Restore v0.8.3 full pack, replace subtitles with old Tetn5 v0.8 and v0.8.2 sizes -> also trigger auto-upgrade.
        let mut new_full = make_lar1_bytes(b"LAR1", 1, 2, 1, 8);
        new_full.resize(49_701_567, 0);
        fs::write(&full_path, &new_full).unwrap();
        for legacy_len in [24_697_249_usize, 41_076_373_usize] {
            let mut legacy_subs = make_lar1_bytes(b"LAR1", 1, 2, 1, 8);
            legacy_subs.resize(legacy_len, 0);
            fs::write(&subs_path, &legacy_subs).unwrap();
            assert!(!fast_pack_present(&mods).0, "legacy subs len={legacy_len}");
            assert_eq!(fast_pack_present(&mods).1, 1, "legacy subs len={legacy_len}");
        }
    }

    #[test]
    fn stage_for_engine_toggles_classic_dlls_and_retires_for_native_or_off() {
        let temp = tempfile::tempdir().unwrap();
        let fake_sha = seed_fake_arabic_pack(temp.path());
        let mods = temp.path().join("mods");

        // Classic full mode seeds legacy data files from v1/ and stages gta6_arabic_fr.{dll,ini}.
        stage_for_engine_with_expected_sha(&mods, "classic", MODE_FULL, "thmanyah_sans", &fake_sha)
            .unwrap();
        assert!(mods.join("gta6_arabic_fr.dll").is_file());
        assert!(mods.join("gta6_arabic_fr.ini").is_file());
        assert!(!mods.join("gta6_arabic_subs.dll").exists());
        assert!(mods.join("arabic_data/ar_strings_packed.bin").is_file());
        assert!(mods.join("arabic_data/v1/ar_strings_packed.bin").is_file());
        assert!(mods.join(MOD_FILES[0].rel_dest).is_file());
        let fr_ini = fs::read_to_string(mods.join("gta6_arabic_fr.ini")).unwrap();
        assert!(fr_ini.contains("enabled = true"));
        assert!(fr_ini.contains("subtitles_only = false"));
        assert!(fr_ini.contains("font = thmanyah_sans"));

        // Classic subtitles mode swaps to gta6_arabic_subs.{dll,ini}.
        stage_for_engine_with_expected_sha(&mods, "classic", MODE_SUBTITLES, "tahoma", &fake_sha)
            .unwrap();
        assert!(mods.join("gta6_arabic_subs.dll").is_file());
        assert!(mods.join("gta6_arabic_subs.ini").is_file());
        assert!(!mods.join("gta6_arabic_fr.dll").exists());
        assert!(!mods.join("gta6_arabic_fr.ini").exists());
        let subs_ini = fs::read_to_string(mods.join("gta6_arabic_subs.ini")).unwrap();
        assert!(subs_ini.contains("subtitles_only = true"));
        assert!(subs_ini.contains("font = tahoma"));

        // Native mode retires active DLLs while preserving arabic_data/gta6_arabic.dll.bin and v1/.
        stage_for_engine_with_expected_sha(&mods, "native", MODE_FULL, "tahoma", &fake_sha)
            .unwrap();
        assert!(!mods.join("gta6_arabic_fr.dll").exists());
        assert!(!mods.join("gta6_arabic_subs.dll").exists());
        assert!(mods.join(MOD_FILES[0].rel_dest).is_file());
        assert!(mods.join("arabic_data/v1/ar_strings_packed.bin").is_file());

        // Classic off mode also retires active DLLs.
        stage_for_engine_with_expected_sha(&mods, "classic", MODE_FULL, "ibm_plex", &fake_sha)
            .unwrap();
        assert!(mods.join("gta6_arabic_fr.dll").is_file());
        stage_for_engine_with_expected_sha(&mods, "classic", MODE_OFF, "ibm_plex", &fake_sha)
            .unwrap();
        assert!(!mods.join("gta6_arabic_fr.dll").exists());
        assert!(!mods.join("gta6_arabic_subs.dll").exists());
    }

    #[test]
    fn apply_mode_preserves_classic_dlls_when_requested_and_retires_for_off_or_native() {
        let temp = tempfile::tempdir().unwrap();
        let fake_sha = seed_fake_arabic_pack(temp.path());
        let mods = temp.path().join("mods");

        stage_for_engine_with_expected_sha(&mods, "classic", MODE_FULL, "ibm_plex", &fake_sha)
            .unwrap();
        assert!(mods.join("gta6_arabic_fr.dll").is_file());
        assert!(mods.join("gta6_arabic_fr.ini").is_file());

        // Classic + MODE_FULL preserves staged DLLs and INI.
        apply_mode_in_dir_with_expected_sha_for_engine(
            &mods,
            MODE_FULL,
            "ibm_plex",
            &fake_sha,
            true,
        )
        .unwrap();
        assert!(mods.join("gta6_arabic_fr.dll").is_file());
        assert!(mods.join("gta6_arabic_fr.ini").is_file());

        // Classic + MODE_OFF still retires staged DLLs to legacy-v084/.
        apply_mode_in_dir_with_expected_sha_for_engine(
            &mods,
            MODE_OFF,
            "ibm_plex",
            &fake_sha,
            true,
        )
        .unwrap();
        assert!(!mods.join("gta6_arabic_fr.dll").exists());
        assert!(!mods.join("gta6_arabic_fr.ini").exists());
        assert!(mods.join(LEGACY_ARCHIVE_DIR).join("gta6_arabic_fr.dll").is_file());

        // Native (preserve_classic_dlls = false) + MODE_FULL retires staged DLLs.
        stage_for_engine_with_expected_sha(&mods, "classic", MODE_FULL, "ibm_plex", &fake_sha)
            .unwrap();
        assert!(mods.join("gta6_arabic_fr.dll").is_file());
        apply_mode_in_dir_with_expected_sha_for_engine(
            &mods,
            MODE_FULL,
            "ibm_plex",
            &fake_sha,
            false,
        )
        .unwrap();
        assert!(!mods.join("gta6_arabic_fr.dll").exists());
        assert!(!mods.join("gta6_arabic_fr.ini").exists());
        assert!(mods.join(LEGACY_ARCHIVE_DIR).join("gta6_arabic_fr.dll").is_file());
    }
}

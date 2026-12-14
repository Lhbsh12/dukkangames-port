use std::{
    fs::{self, File},
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use anyhow::{Context, Result, ensure};
use reqwest::blocking::Client;
use serde::Serialize;
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Emitter};
use tempfile::NamedTempFile;
use zip::ZipArchive;

use crate::settings;

pub const ARCHIVE_CDN_URL: &str =
    "https://cdn.dukkangames.com/mods/GTA6-Arabic-v0.8.zip";
pub const ARCHIVE_GITHUB_URL: &str =
    "https://github.com/Tetn5/GTA6-Arabic/releases/download/v0.8/GTA6-Arabic-v0.8.zip";
#[allow(dead_code)]
pub const ARCHIVE_URL: &str = ARCHIVE_CDN_URL;
pub const ARCHIVE_SHA256: &str =
    "bdea2a9a2c2792ed7522e6519132589c8e8c04c6ba8347860b2092fed06645b9";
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
    bytes: u64,
    sha256: &'static str,
}

const MOD_FILES: &[ModFileSpec] = &[
    ModFileSpec {
        in_archive: "mods/gta6_arabic_fr.dll",
        rel_dest: "arabic_data/gta6_arabic.dll.bin",
        bytes: 183_808,
        sha256: "8696bb8869827b5781dc2e3aa6abd26ddfecb843ac5fe8ac9389d42b07d7f338",
    },
    ModFileSpec {
        in_archive: "mods/arabic_data/ar_strings_packed.bin",
        rel_dest: "arabic_data/ar_strings_packed.bin",
        bytes: 55_636_148,
        sha256: "b0c2dacedadf910fe2ae9e23b9b4c332d24d6d3cdb2ddc74aaa98cf4358d62a8",
    },
    ModFileSpec {
        in_archive: "mods/arabic_data/ar_subtitles_only.bin",
        rel_dest: "arabic_data/ar_subtitles_only.bin",
        bytes: 24_697_249,
        sha256: "3b4050dccf30d5c8835c094489b528bad00890aa5c43b195feee809ba63ecce2",
    },
    ModFileSpec {
        in_archive: "mods/arabic_data/fonts/ar_font_ibm_plex.bin",
        rel_dest: "arabic_data/fonts/ar_font_ibm_plex.bin",
        bytes: 926_819,
        sha256: "379b07b93e0c4aaa1a8d47758c1beb9cfec40e049f46514f53f7710ebff1116a",
    },
    ModFileSpec {
        in_archive: "mods/arabic_data/fonts/ar_font_tahoma.bin",
        rel_dest: "arabic_data/fonts/ar_font_tahoma.bin",
        bytes: 926_819,
        sha256: "a6a39a6a3562b376766e7c7a856c55ae8d889a77a29bff923ded757b642ee433",
    },
    ModFileSpec {
        in_archive: "mods/arabic_data/fonts/ar_font_thmanyah_sans.bin",
        rel_dest: "arabic_data/fonts/ar_font_thmanyah_sans.bin",
        bytes: 926_819,
        sha256: "04092d4fd769c5978a8f44ddf5a322ef2cae3637d73f25d9b9963f53dfb3b6b1",
    },
    ModFileSpec {
        in_archive: "mods/arabic_data/fonts/ar_font_thmanyah_serif.bin",
        rel_dest: "arabic_data/fonts/ar_font_thmanyah_serif.bin",
        bytes: 926_819,
        sha256: "55389a562a1333f0386e6a6fda9ad76dc637c7e96c901ab43214987a240dcf62",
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

fn write_mod_ini(path: &Path, subtitles_only: bool, font: &str) -> Result<()> {
    let normalized_font = normalize_font(font);
    let content = format!(
        "# Managed automatically by DukkanGames Port (Tetn5/GTA6-Arabic v0.8)\r\n\
         [arabic]\r\n\
         enabled = true\r\n\
         target_language = all\r\n\
         subtitles_only = {subtitles_only}\r\n\
         font = {normalized_font}\r\n"
    );
    settings::atomic_write(path, content.as_bytes())
}

fn fast_pack_present(mods_dir: &Path) -> (bool, usize) {
    let mut missing = 0usize;
    for spec in MOD_FILES {
        let candidate = mods_dir.join(spec.rel_dest);
        let ok = fs::metadata(&candidate)
            .map(|meta| meta.is_file() && meta.len() == spec.bytes)
            .unwrap_or(false);
        if !ok {
            missing += 1;
        }
    }
    (missing == 0, missing)
}

/// Inspects the installed Arabic mod status and active mode in `<engine_dir>/mods/`.
pub fn inspect(root: Option<&Path>, fallback_font: &str) -> ArabicModStatus {
    let Some(engine_root) = root.filter(|p| !p.as_os_str().is_empty()) else {
        return ArabicModStatus {
            installed: false,
            active_mode: MODE_OFF.to_owned(),
            active_font: normalize_font(fallback_font),
            missing_count: MOD_FILES.len(),
            mods_dir: None,
        };
    };
    let mods_dir = engine_root.join("mods");
    let (installed, missing_count) = fast_pack_present(&mods_dir);
    let fr_dll = mods_dir.join("gta6_arabic_fr.dll");
    let subs_dll = mods_dir.join("gta6_arabic_subs.dll");

    let mut active_mode = MODE_OFF.to_owned();
    let mut active_font = normalize_font(fallback_font);

    if installed && fr_dll.is_file() {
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
    } else if installed && subs_dll.is_file() {
        let (enabled, ini_font, subs_only) =
            read_ini_values(&mods_dir.join("gta6_arabic_subs.ini"));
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
        mods_dir: Some(mods_dir),
    }
}

fn extract_verified_archive(mut archive_file: impl Read + Seek, mods_dir: &Path) -> Result<()> {
    verify_hash(
        &hash_stream(&mut archive_file, MAX_DOWNLOAD)?,
        ARCHIVE_SHA256,
        "GTA6-Arabic-v0.8.zip",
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

/// Downloads and SHA-256 verifies the Tetn5/GTA6-Arabic pack into `<engine_root>/mods/arabic_data/`.
pub fn ensure_installed(app: &AppHandle, engine_root: &Path) -> Result<()> {
    let mods_dir = engine_root.join("mods");
    let (present, _) = fast_pack_present(&mods_dir);
    if present {
        return Ok(());
    }
    fs::create_dir_all(&mods_dir).context("Creating mods directory")?;

    let client = Client::builder()
        .https_only(true)
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(600))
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
                    "Downloading GTA VI Arabic localization pack from {url}"
                )));
            }
        }
    }
    let mut response = response_opt.ok_or_else(|| {
        last_err.unwrap_or_else(|| anyhow::anyhow!("Downloading GTA VI Arabic localization pack failed"))
    })?;
    let total = response.content_length();
    ensure!(
        total.is_none_or(|b| b <= MAX_DOWNLOAD),
        "Arabic localization archive exceeds download size limit"
    );

    let mut tmp_zip = NamedTempFile::new_in(&mods_dir)?;
    let mut buf = vec![0u8; 128 * 1024];
    let mut downloaded = 0u64;
    let mut last_emit = Instant::now();
    emit_progress(app, "downloading", "Downloading Arabic localization pack", 0, total);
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
    extract_verified_archive(tmp_zip, &mods_dir)?;
    emit_progress(app, "ready", "Arabic localization ready", downloaded, total);
    Ok(())
}

/// Switches the active Arabic mode (`off` | `subtitles` | `full`) and font inside `<engine_root>/mods/`.
pub fn apply_mode(engine_root: &Path, raw_mode: &str, raw_font: &str) -> Result<ArabicModStatus> {
    let mode = normalize_mode(raw_mode);
    let font = normalize_font(raw_font);
    let mods_dir = engine_root.join("mods");
    let fr_dll = mods_dir.join("gta6_arabic_fr.dll");
    let subs_dll = mods_dir.join("gta6_arabic_subs.dll");

    if mode == MODE_OFF {
        if fr_dll.is_file() {
            fs::remove_file(&fr_dll).with_context(|| format!("Disabling {}", fr_dll.display()))?;
        }
        if subs_dll.is_file() {
            fs::remove_file(&subs_dll)
                .with_context(|| format!("Disabling {}", subs_dll.display()))?;
        }
        return Ok(inspect(Some(engine_root), &font));
    }

    let (installed, _) = fast_pack_present(&mods_dir);
    ensure!(
        installed,
        "Arabic pack files are not installed in {}",
        mods_dir.display()
    );
    let base_dll = mods_dir.join("arabic_data/gta6_arabic.dll.bin");
    if mode == MODE_SUBTITLES {
        if fr_dll.is_file() {
            fs::remove_file(&fr_dll)?;
        }
        fs::copy(&base_dll, &subs_dll)
            .with_context(|| format!("Activating {}", subs_dll.display()))?;
        write_mod_ini(&mods_dir.join("gta6_arabic_subs.ini"), true, &font)?;
    } else {
        if subs_dll.is_file() {
            fs::remove_file(&subs_dll)?;
        }
        fs::copy(&base_dll, &fr_dll)
            .with_context(|| format!("Activating {}", fr_dll.display()))?;
        write_mod_ini(&mods_dir.join("gta6_arabic_fr.ini"), false, &font)?;
    }
    Ok(inspect(Some(engine_root), &font))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seed_fake_arabic_pack(root: &Path) {
        let mods = root.join("mods");
        for spec in MOD_FILES {
            let dest = mods.join(spec.rel_dest);
            fs::create_dir_all(dest.parent().unwrap()).unwrap();
            let file = File::create(&dest).unwrap();
            file.set_len(spec.bytes).unwrap();
        }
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
        seed_fake_arabic_pack(temp.path());

        let initial = inspect(Some(temp.path()), DEFAULT_FONT);
        assert!(initial.installed);
        assert_eq!(initial.active_mode, MODE_OFF);

        let subs = apply_mode(temp.path(), MODE_SUBTITLES, "thmanyah_sans").unwrap();
        assert_eq!(subs.active_mode, MODE_SUBTITLES);
        assert_eq!(subs.active_font, "thmanyah_sans");
        assert!(temp.path().join("mods/gta6_arabic_subs.dll").is_file());
        assert!(!temp.path().join("mods/gta6_arabic_fr.dll").exists());
        let subs_ini = fs::read_to_string(temp.path().join("mods/gta6_arabic_subs.ini")).unwrap();
        assert!(subs_ini.contains("target_language = all"));
        assert!(subs_ini.contains("subtitles_only = true"));
        assert!(subs_ini.contains("font = thmanyah_sans"));

        let full = apply_mode(temp.path(), MODE_FULL, "tahoma").unwrap();
        assert_eq!(full.active_mode, MODE_FULL);
        assert_eq!(full.active_font, "tahoma");
        assert!(temp.path().join("mods/gta6_arabic_fr.dll").is_file());
        assert!(!temp.path().join("mods/gta6_arabic_subs.dll").exists());
        let fr_ini = fs::read_to_string(temp.path().join("mods/gta6_arabic_fr.ini")).unwrap();
        assert!(fr_ini.contains("target_language = all"));
        assert!(fr_ini.contains("subtitles_only = false"));
        assert!(fr_ini.contains("font = tahoma"));

        let off = apply_mode(temp.path(), MODE_OFF, "tahoma").unwrap();
        assert_eq!(off.active_mode, MODE_OFF);
        assert!(off.installed);
        assert!(!temp.path().join("mods/gta6_arabic_fr.dll").exists());
        assert!(!temp.path().join("mods/gta6_arabic_subs.dll").exists());
    }
}

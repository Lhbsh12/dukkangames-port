//! Read-only discovery, staged replacement on the active save volume,
//! hardened ASAV inspection, and atomic DukkanGames save-profile management.
//! Adapted from Tequila v0.7.1 / VODKA v0.8.0 / larp-more-better v0.7.0, GPL-3.0-or-later.
//! The command layer serializes access and requires a stopped game for replacements.

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fs, io,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

const TITLE: &str = "7952987A";
const BACKUP: &str = "saves-backup-";
const SAVE_PROFILES_DIR: &str = "save-profiles";
const PROFILES_MANIFEST: &str = "profiles.json";
const DEFAULT_PROFILE_ID: &str = "default";
const DEFAULT_PROFILE_NAME: &str = "Main Save";

#[derive(Default, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Stats {
    story_slots: usize,
    total_files: usize,
    total_bytes: u64,
    newest_unix: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UniversalSaveSource {
    saves_dir: PathBuf,
    display_path: String,
    port_kind: &'static str,
    label: String,
    #[serde(flatten)]
    stats: Stats,
    has_existing_target_saves: bool,
}

#[derive(Serialize)]
pub struct Backup {
    name: String,
    #[serde(flatten)]
    stats: Stats,
}

#[derive(Serialize)]
pub struct Scan {
    active: Stats,
    sources: Vec<UniversalSaveSource>,
    // Let Browse highlight an already auto-detected source.
    selected: Vec<PathBuf>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveProfileInfo {
    pub id: String,
    pub name: String,
    pub active: bool,
    pub last_mission: String,
    pub story_percent: Option<f32>,
    pub is_autosave: bool,
    pub updated_unix: u64,
    pub slots: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AsavMetadata {
    pub timestamp_unix: u64,
    pub mission_title: String,
    pub is_autosave: bool,
    pub story_percent: Option<f32>,
    pub slot_index: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProfileEntry {
    id: String,
    name: String,
    created_unix: u64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProfilesManifest {
    active_id: String,
    profiles: Vec<ProfileEntry>,
}

fn unix(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn unix_now() -> u64 {
    unix(SystemTime::now())
}

pub(crate) fn linked(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & 0x400 != 0 || meta.file_type().is_symlink()
    }
    #[cfg(not(windows))]
    meta.is_symlink()
}

fn directory(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            ensure!(
                meta.is_dir() && !linked(&meta),
                "Expected a regular directory at {}",
                path.display()
            );
            Ok(true)
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
    }
}

fn walk(root: &Path, copy_to: Option<&Path>) -> Result<Stats> {
    let mut stats = Stats::default();
    let mut pending = vec![(root.to_owned(), copy_to.map(Path::to_owned))];
    while let Some((dir, dest)) = pending.pop() {
        for entry in fs::read_dir(&dir)? {
            let entry = entry?;
            let path = entry.path();
            let meta = fs::symlink_metadata(&path)?;
            ensure!(
                !linked(&meta),
                "Cannot import a linked save entry at {}",
                path.display()
            );
            let name = entry.file_name();
            if name
                .to_string_lossy()
                .get(..4)
                .is_some_and(|v| v.eq_ignore_ascii_case("SARC"))
            {
                stats.story_slots += 1;
            }
            let out = dest.as_ref().map(|d| d.join(&name));
            if meta.is_dir() {
                if let Some(out) = &out {
                    fs::create_dir(out)?;
                }
                pending.push((path, out));
            } else {
                ensure!(
                    meta.is_file(),
                    "Unsupported save entry at {}",
                    path.display()
                );
                if let Some(out) = out {
                    ensure!(
                        fs::copy(&path, out)? == meta.len(),
                        "Save changed during copy"
                    );
                }
                stats.total_files += 1;
                stats.total_bytes += meta.len();
                stats.newest_unix = stats.newest_unix.max(unix(meta.modified()?));
            }
        }
    }
    Ok(stats)
}

fn live(data: &Path) -> PathBuf {
    data.join(TITLE).join("saves")
}

fn configured(root: &Path) -> Option<PathBuf> {
    let file = fs::File::open(root.join("launcher-config.json")).ok()?;
    if file.metadata().ok()?.len() > 4 * 1024 * 1024 {
        return None;
    }
    let json: serde_json::Value = serde_json::from_reader(file).ok()?;
    let path = json
        .pointer("/paths/dataDir")
        .or_else(|| json.get("dataDir"))?
        .as_str()?;
    (!path.trim().is_empty()).then(|| root.join(path))
}

// Normalize wrapped exports for both discovery and import, including when
// Browse points to the parent of the wrapper. Never follow a linked save root.
fn source_root(mut path: PathBuf) -> Option<PathBuf> {
    while directory(&path).ok()? {
        let title = path.join(TITLE);
        if !directory(&title).ok()? || !directory(&title.join("saves")).ok()? {
            return Some(path);
        }
        path = title.join("saves");
    }
    None
}

fn candidates(path: &Path) -> impl Iterator<Item = PathBuf> {
    let paths = if path
        .file_name()
        .is_some_and(|n| n.eq_ignore_ascii_case("saves"))
    {
        vec![path.to_owned()]
    } else {
        let mut paths = Vec::with_capacity(4);
        if let Some(data) = configured(path) {
            paths.push(live(&data));
        }
        paths.extend([live(&path.join("data")), live(path), path.join("saves")]);
        paths
    };
    paths.into_iter().filter_map(source_root)
}

pub fn resolve_saves_dir(path: &Path) -> Result<PathBuf> {
    crate::config::absolute(path)?;
    candidates(path)
        .next()
        .context("Choose a port, data, 7952987A or saves folder containing saves")?
        .canonicalize()
        .context("Resolving the save folder")
}

fn display(path: &Path) -> String {
    let s = path.to_string_lossy();
    if let Some(unc) = s.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{unc}")
    } else {
        s.strip_prefix(r"\\?\").unwrap_or(&s).to_owned()
    }
}

fn kind(path: &Path) -> Option<&'static str> {
    let s = path.file_name()?.to_string_lossy().to_ascii_lowercase();
    if s.contains("dukkan") {
        Some("DukkanGames")
    } else if s.contains("vodka") {
        Some("VODKA")
    } else if s.contains("mandy") {
        Some("Mandy")
    } else if s.contains("whiskey") {
        Some("Whiskey")
    } else if s.contains("tequila") {
        Some("DukkanGames")
    } else if ["larp", "lmb", "americas", "gta"]
        .iter()
        .any(|k| s.contains(k))
    {
        Some("Other Port")
    } else {
        None
    }
}

fn children(root: &Path) -> impl Iterator<Item = PathBuf> {
    fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let m = fs::symlink_metadata(entry.path()).ok()?;
            (m.is_dir() && !linked(&m)).then(|| entry.path())
        })
}

pub fn scan_save_sources(current: &Path, exe: &Path, extra: &[PathBuf]) -> Result<Scan> {
    let roots = ["APPDATA", "LOCALAPPDATA"]
        .into_iter()
        .filter_map(std::env::var_os)
        .map(PathBuf::from);
    scan(current, exe, extra, roots)
}

fn scan(
    current: &Path,
    exe: &Path,
    extra: &[PathBuf],
    roots: impl IntoIterator<Item = PathBuf>,
) -> Result<Scan> {
    directory(&crate::config::data_dir(current)?.join(TITLE))?;
    let target = live(current);
    let resolved = prospective(&target)?;
    let mut seen = HashSet::new();
    let active = if directory(&target)? {
        walk(&target, None)?
    } else {
        Stats::default()
    };
    let mut sources = Vec::new();
    let mut selected = Vec::new();
    let mut add = |path: PathBuf, port_kind: &'static str, appdata: bool, picked: bool| {
        let Ok(dir) = path.canonicalize() else { return };
        if dir.starts_with(&resolved) || resolved.starts_with(&dir) {
            return;
        }
        if picked && !selected.contains(&dir) {
            selected.push(dir.clone());
        }
        if !seen.insert(dir.clone()) {
            return;
        }
        let Ok(stats) = walk(&dir, None) else { return };
        if stats.total_files == 0 {
            return;
        }
        sources.push(UniversalSaveSource {
            display_path: display(&dir),
            saves_dir: dir,
            port_kind,
            label: if appdata {
                format!("{port_kind} (AppData)")
            } else {
                port_kind.into()
            },
            stats,
            has_existing_target_saves: active.total_files != 0,
        });
    };
    for root in roots {
        for dir in children(&root) {
            let Some(port) = kind(&dir) else { continue };
            let mut pending = vec![(dir, 0)];
            while let Some((path, depth)) = pending.pop() {
                for candidate in candidates(&path) {
                    add(candidate, port, true, false);
                }
                if depth < 2 {
                    pending.extend(
                        children(&path)
                            .filter(|child| {
                                let name = child
                                    .file_name()
                                    .unwrap_or_default()
                                    .to_string_lossy()
                                    .to_ascii_lowercase();
                                !matches!(name.as_str(), "saves" | "7952987a" | "webview")
                                    && !name.starts_with(BACKUP)
                            })
                            .map(|p| (p, depth + 1)),
                    );
                }
            }
        }
    }
    for parent in [
        exe.parent(),
        current.parent(),
        current.parent().and_then(Path::parent),
    ]
    .into_iter()
    .flatten()
    {
        for sibling in children(parent) {
            if let Some(port) = kind(&sibling) {
                for path in candidates(&sibling) {
                    add(path, port, false, false);
                }
            } else if let Some(path) = source_root(live(&sibling.join("data"))) {
                add(path, "Port Folder", false, false);
            }
        }
    }
    for path in extra {
        crate::config::absolute(path)?;
        for candidate in candidates(path) {
            add(candidate, "Custom", false, true);
        }
    }
    sources.sort_by_key(|s| {
        (
            !selected.contains(&s.saves_dir),
            std::cmp::Reverse(s.stats.newest_unix),
        )
    });
    selected.retain(|p| sources.iter().any(|s| &s.saves_dir == p));
    Ok(Scan {
        active,
        sources,
        selected,
    })
}

fn valid_backup(name: &str) -> bool {
    name.strip_prefix(BACKUP).is_some_and(|suffix| {
        suffix
            .split('-')
            .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
    })
}

pub fn list_save_backups(data: &Path) -> Result<Vec<Backup>> {
    let title = crate::config::data_dir(data)?.join(TITLE);
    directory(&title)?;
    let mut backups = Vec::new();
    for path in children(&title) {
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        if valid_backup(&name)
            && let Ok(stats) = walk(&path, None)
        {
            backups.push(Backup { name, stats });
        }
    }
    backups.sort_by(|a, b| b.name.cmp(&a.name));
    Ok(backups)
}

fn backup_stamp() -> String {
    #[cfg(windows)]
    {
        // SAFETY: GetSystemTime returns the current UTC value by copy.
        let t = unsafe { windows::Win32::System::SystemInformation::GetSystemTime() };
        format!(
            "{:04}{:02}{:02}-{:02}{:02}{:02}",
            t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
        )
    }
    #[cfg(not(windows))]
    unix(SystemTime::now()).to_string()
}

fn backup_path(title: &Path) -> Result<PathBuf> {
    let stem = format!("{BACKUP}{}", backup_stamp());
    let mut dest = title.join(&stem);
    let mut n = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis();
    while dest.try_exists()? {
        dest = title.join(format!("{stem}-{n}"));
        n += 1;
    }
    Ok(dest)
}

// Resolve the nearest existing parent before creating anything. This catches an
// alias through a junction even when the destination does not exist yet.
fn prospective(path: &Path) -> Result<PathBuf> {
    let abs = std::path::absolute(path)?;
    let existing = abs
        .ancestors()
        .find(|p| p.exists())
        .context("Missing save drive")?;
    Ok(existing.canonicalize()?.join(abs.strip_prefix(existing)?))
}

fn replace(
    source: &Path,
    data: &Path,
    promote: impl FnOnce(&Path, &Path) -> io::Result<()>,
) -> Result<String> {
    let source = source.canonicalize()?;
    let title = crate::config::data_dir(data)?.join(TITLE);
    directory(&title)?;
    let target = title.join("saves");
    let existing = directory(&target)?;
    let resolved = prospective(&target)?;
    ensure!(
        !source.starts_with(&resolved)
            && !resolved.starts_with(&source)
            && !(existing && same_file::is_same_file(&source, &target)?),
        "The source and active saves overlap. Choose a different folder."
    );
    // A tree containing links or unreadable entries could be renamed, but
    // our restore path would reject it. Check before changing the live saves.
    if existing {
        walk(&target, None).context("Checking active saves before backup")?;
    }
    fs::create_dir_all(&title)?;
    let stage = tempfile::Builder::new()
        .prefix(&format!(
            ".saves-import-staging-{}-",
            unix(SystemTime::now())
        ))
        .tempdir_in(&title)?;
    let stats = walk(&source, Some(stage.path())).context("Staging save files")?;
    ensure!(
        stats.total_files > 0,
        "No files in the selected save folder"
    );
    let staged = walk(stage.path(), None)?;
    ensure!(
        staged.total_files == stats.total_files
            && staged.total_bytes == stats.total_bytes
            && staged.story_slots == stats.story_slots,
        "Staged saves failed verification"
    );
    let mut message = format!(
        "Imported {} files ({} story slots).",
        stats.total_files, stats.story_slots
    );
    let backup = if existing {
        let path = backup_path(&title)?;
        fs::rename(&target, &path).context("Backing up active saves")?;
        Some(path)
    } else {
        None
    };
    if let Err(error) = promote(stage.path(), &target) {
        if let Some(path) = backup {
            fs::rename(&path, &target).with_context(|| {
                format!(
                    "Import failed ({error}). Could not roll back. Original saves remain at {}",
                    path.display()
                )
            })?;
        }
        return Err(error).context("Installing staged saves");
    }
    let _ = stage.keep();
    if let Some(path) = backup {
        message.push_str(&format!(" Previous saves backed up to {}.", display(&path)));
    }
    Ok(message)
}

pub fn import_saves_universal(source: &Path, data: &Path) -> Result<String> {
    replace(&resolve_saves_dir(source)?, data, |from, to| {
        fs::rename(from, to)
    })
}

pub fn restore_save_backup(data: &Path, name: &str) -> Result<String> {
    ensure!(valid_backup(name), "Invalid save backup name");
    let path = data.join(TITLE).join(name);
    ensure!(directory(&path)?, "Backup not found");
    replace(&path, data, |from, to| fs::rename(from, to))
}

pub fn open_saves_folder(data: &Path) -> Result<()> {
    let data = crate::config::data_dir(data)?;
    directory(&data.join(TITLE))?;
    let path = live(&data);
    directory(&path)?;
    fs::create_dir_all(&path)?;
    let explorer = PathBuf::from(std::env::var_os("WINDIR").context("Windows folder not found")?)
        .join("explorer.exe");
    crate::process::command(explorer)
        .arg(display(&path.canonicalize()?))
        .spawn()?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Hardened ASAV header parser & DukkanGames Save Profiles (`save-profiles/<id>/`)
// ---------------------------------------------------------------------------

/// Escapes HTML metacharacters so untrusted save metadata cannot inject markup/XSS.
pub fn escape_html(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

/// Strips ASCII control characters and Unicode bidi/formatting controls from untrusted save text.
fn strip_control_chars(raw: &str) -> String {
    raw.chars()
        .filter(|&c| {
            !c.is_control()
                && !matches!(
                    c,
                    '\u{200E}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{FEFF}'
                )
        })
        .collect::<String>()
        .trim()
        .to_owned()
}

/// Parses an `ASAV` save blob header (`len >= 0x15c`, `magic == b"ASAV"`):
/// - `0x20..0x28`: `u64 LE` Unix timestamp
/// - `0x28..0x150`: UTF-16LE NUL-terminated mission title (control chars stripped)
/// - `0x150..0x154`: `u32 LE` flags (`0x10000` autosave, with `"(Autosave) "` prefix fallback)
/// - `0x158..0x15c`: `f32 LE` story completion percentage (`0.0..=100.0`)
/// - `0x15c..0x160`: optional `u32 LE` slot index
pub fn parse_asav_header(bytes: &[u8]) -> Option<AsavMetadata> {
    if bytes.len() < 0x15c || &bytes[0..4] != b"ASAV" {
        return None;
    }
    let timestamp_unix = u64::from_le_bytes(bytes[0x20..0x28].try_into().ok()?);

    let mut units = Vec::with_capacity((0x150 - 0x28) / 2);
    for chunk in bytes[0x28..0x150].chunks_exact(2) {
        let code = u16::from_le_bytes([chunk[0], chunk[1]]);
        if code == 0 {
            break;
        }
        units.push(code);
    }
    let decoded = String::from_utf16_lossy(&units);
    let mission_title = strip_control_chars(&decoded);

    let flags = u32::from_le_bytes(bytes[0x150..0x154].try_into().ok()?);
    let is_autosave = (flags & 0x10000) != 0 || mission_title.starts_with("(Autosave) ");

    let pct = f32::from_le_bytes(bytes[0x158..0x15c].try_into().ok()?);
    let story_percent = (pct.is_finite() && (0.0..=100.0).contains(&pct)).then_some(pct);

    let slot_index = if bytes.len() >= 0x160 {
        u32::from_le_bytes(bytes[0x15c..0x160].try_into().ok()?)
    } else {
        0
    };

    Some(AsavMetadata {
        timestamp_unix,
        mission_title,
        is_autosave,
        story_percent,
        slot_index,
    })
}

fn is_sarc_name(name: &str) -> bool {
    name.get(..4).is_some_and(|p| p.eq_ignore_ascii_case("SARC"))
}

fn is_settings_container_name(name: &str) -> bool {
    name.get(..23)
        .is_some_and(|p| p.eq_ignore_ascii_case("SettingsProfileSettings"))
}

fn parse_version_num(name: &str) -> Option<u64> {
    let digits = name.strip_prefix('v')?;
    if digits.is_empty() || digits.starts_with('0') || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

fn validate_container_version_dir(vdir: &Path, require_nonempty_blob0: bool) -> Result<Option<(Vec<String>, u64)>> {
    if !directory(vdir)? {
        return Ok(None);
    }
    let manifest_path = vdir.join("manifest");
    let Ok(manifest_meta) = fs::symlink_metadata(&manifest_path) else {
        return Ok(None);
    };
    if !manifest_meta.is_file() || linked(&manifest_meta) {
        return Ok(None);
    }
    let Ok(manifest_bytes) = fs::read(&manifest_path) else {
        return Ok(None);
    };
    let Some(names) = crate::pcsetup::parse_xbox_save_manifest(&manifest_bytes) else {
        return Ok(None);
    };
    let parts = &names[2..];
    let blobs_path = vdir.join("blobs");
    if let Ok(blobs_meta) = fs::symlink_metadata(&blobs_path) {
        if !blobs_meta.is_file() || linked(&blobs_meta) {
            return Ok(None);
        }
        let Ok(blobs_bytes) = fs::read(&blobs_path) else {
            return Ok(None);
        };
        let Ok(raw_count) = <[u8; 4]>::try_from(blobs_bytes.as_slice()) else {
            return Ok(None);
        };
        if u32::from_le_bytes(raw_count) as usize != parts.len() {
            return Ok(None);
        }
    }

    let mut newest_mtime = unix(manifest_meta.modified().unwrap_or(UNIX_EPOCH));
    let mut blob0_len = 0u64;
    for idx in 0..parts.len() {
        let part_path = vdir.join(idx.to_string());
        let Ok(part_meta) = fs::symlink_metadata(&part_path) else {
            return Ok(None);
        };
        if !part_meta.is_file() || linked(&part_meta) {
            return Ok(None);
        }
        if idx == 0 {
            blob0_len = part_meta.len();
        }
        newest_mtime = newest_mtime.max(unix(part_meta.modified().unwrap_or(UNIX_EPOCH)));
    }
    if require_nonempty_blob0 && (parts.is_empty() || blob0_len == 0) {
        return Ok(None);
    }
    Ok(Some((parts.to_vec(), newest_mtime)))
}

fn read_asav_from_version_dir(vdir: &Path, part_count: usize) -> Option<AsavMetadata> {
    for idx in 0..part_count {
        let path = vdir.join(idx.to_string());
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if !meta.is_file() || linked(&meta) || meta.len() < 0x15c {
            continue;
        }
        let Ok(mut file) = fs::File::open(&path) else {
            continue;
        };
        use std::io::Read as _;
        let mut head = [0u8; 0x160];
        let Ok(n) = file.read(&mut head) else {
            continue;
        };
        if let Some(parsed) = parse_asav_header(&head[..n]) {
            return Some(parsed);
        }
    }
    None
}

struct ContainerInspection {
    rev: u64,
    vdir: PathBuf,
    mtime_unix: u64,
    asav: Option<AsavMetadata>,
}

fn inspect_latest_valid_container(container_dir: &Path, require_nonempty_blob0: bool) -> Result<Option<ContainerInspection>> {
    if !directory(container_dir)? {
        return Ok(None);
    }
    let mut versions: Vec<(u64, PathBuf)> = Vec::new();
    for entry in fs::read_dir(container_dir)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with(".tmp-") || name.ends_with(".new") {
            continue;
        }
        let path = entry.path();
        let meta = fs::symlink_metadata(&path)?;
        ensure!(!linked(&meta), "Linked entry inside save container {}", path.display());
        if meta.is_dir()
            && let Some(rev) = parse_version_num(&name)
        {
            versions.push((rev, path));
        }
    }
    versions.sort_unstable_by(|a, b| b.0.cmp(&a.0));
    for (rev, vdir) in versions {
        if let Some((parts, mtime_unix)) = validate_container_version_dir(&vdir, require_nonempty_blob0)? {
            let asav = read_asav_from_version_dir(&vdir, parts.len());
            return Ok(Some(ContainerInspection {
                rev,
                vdir,
                mtime_unix,
                asav,
            }));
        }
    }
    Ok(None)
}

#[derive(Default)]
struct ProfileSummary {
    slots: usize,
    last_mission: String,
    story_percent: Option<f32>,
    is_autosave: bool,
    updated_unix: u64,
}

fn inspect_saves_summary(saves_dir: &Path) -> Result<ProfileSummary> {
    if !directory(saves_dir)? {
        return Ok(ProfileSummary::default());
    }
    let mut summary = ProfileSummary::default();
    let mut best_rank: Option<(u64, u64, u64)> = None;

    for profile in fs::read_dir(saves_dir)? {
        let profile = profile?;
        let p_name = profile.file_name().to_string_lossy().into_owned();
        if p_name.starts_with(".tmp-") || p_name.ends_with(".new") {
            continue;
        }
        let p_path = profile.path();
        let p_meta = fs::symlink_metadata(&p_path)?;
        if linked(&p_meta) || !p_meta.is_dir() {
            continue;
        }
        for title_entry in fs::read_dir(&p_path)? {
            let title_entry = title_entry?;
            let t_name = title_entry.file_name().to_string_lossy().into_owned();
            if t_name.starts_with(".tmp-") || t_name.ends_with(".new") {
                continue;
            }
            let t_path = title_entry.path();
            let t_meta = fs::symlink_metadata(&t_path)?;
            if linked(&t_meta) || !t_meta.is_dir() {
                continue;
            }
            let candidate_containers: Vec<(String, PathBuf)> = if is_sarc_name(&t_name) {
                vec![(t_name, t_path)]
            } else {
                fs::read_dir(&t_path)?
                    .flatten()
                    .filter_map(|e| {
                        let name = e.file_name().to_string_lossy().into_owned();
                        if name.starts_with(".tmp-") || name.ends_with(".new") {
                            return None;
                        }
                        let path = e.path();
                        let meta = fs::symlink_metadata(&path).ok()?;
                        (!linked(&meta) && meta.is_dir()).then_some((name, path))
                    })
                    .collect()
            };

            for (c_name, c_path) in candidate_containers {
                if !is_sarc_name(&c_name) {
                    continue;
                }
                if let Some(info) = inspect_latest_valid_container(&c_path, true)? {
                    summary.slots += 1;
                    let asav_ts = info.asav.as_ref().map_or(0, |a| a.timestamp_unix);
                    let effective_ts = asav_ts.max(info.mtime_unix);
                    summary.updated_unix = summary.updated_unix.max(effective_ts);
                    // Tie-break equal v<N> on ASAV 0x20 timestamp (and then mtime).
                    let rank = (asav_ts, info.rev, info.mtime_unix);
                    if best_rank.is_none_or(|best| rank > best) {
                        best_rank = Some(rank);
                        if let Some(asav) = info.asav {
                            summary.last_mission = asav.mission_title;
                            summary.story_percent = asav.story_percent;
                            summary.is_autosave = asav.is_autosave;
                        } else {
                            summary.last_mission = c_name;
                            summary.story_percent = None;
                            summary.is_autosave = false;
                        }
                    }
                }
            }
        }
    }
    Ok(summary)
}

pub(crate) fn copy_tree_checked(from: &Path, to: &Path) -> Result<u64> {
    let from_meta = fs::symlink_metadata(from)
        .with_context(|| format!("Reading {}", from.display()))?;
    ensure!(
        from_meta.is_dir() && !linked(&from_meta),
        "Refusing to copy non-directory or linked path {}",
        from.display()
    );
    fs::create_dir_all(to).with_context(|| format!("Creating {}", to.display()))?;
    let mut copied = 0u64;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let src = entry.path();
        let meta = fs::symlink_metadata(&src)?;
        ensure!(
            !linked(&meta),
            "Refusing to copy linked save entry {}",
            src.display()
        );
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if name_str.starts_with(".tmp-") || name_str.ends_with(".new") {
            continue;
        }
        let dst = to.join(&name);
        if meta.is_dir() {
            copied += copy_tree_checked(&src, &dst)?;
        } else {
            ensure!(meta.is_file(), "Unsupported save entry {}", src.display());
            ensure!(
                fs::copy(&src, &dst)? == meta.len(),
                "Save file changed while copying {}",
                src.display()
            );
            copied += 1;
        }
    }
    Ok(copied)
}

fn validate_profile_id(id: &str) -> Result<()> {
    ensure!(
        !id.is_empty()
            && id.len() <= 48
            && id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')),
        "Invalid save profile identifier"
    );
    Ok(())
}

fn sanitize_profile_name(raw: &str) -> Result<String> {
    let clean: String = strip_control_chars(raw).chars().take(40).collect();
    ensure!(!clean.is_empty(), "Enter a save profile name");
    Ok(clean)
}

fn make_profile_id(name: &str, existing: &[ProfileEntry]) -> String {
    let mut slug: String = name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '-' | '_'))
        .map(|c| if c == ' ' { '-' } else { c.to_ascii_lowercase() })
        .take(24)
        .collect();
    slug = slug.trim_matches('-').to_owned();
    if slug.is_empty() {
        slug = "save".to_owned();
    }
    let mut candidate = slug.clone();
    let mut n = 2u32;
    while existing.iter().any(|p| p.id.eq_ignore_ascii_case(&candidate)) {
        candidate = format!("{slug}-{n}");
        n += 1;
    }
    candidate
}

fn profiles_root(data_dir: &Path) -> PathBuf {
    data_dir.join(TITLE).join(SAVE_PROFILES_DIR)
}

fn manifest_path(data_dir: &Path) -> PathBuf {
    profiles_root(data_dir).join(PROFILES_MANIFEST)
}

pub fn has_active_save_profiles(data_dir: &Path) -> bool {
    !data_dir.as_os_str().is_empty() && manifest_path(data_dir).is_file()
}

fn load_profiles_manifest(data_dir: &Path) -> Result<Option<ProfilesManifest>> {
    let path = manifest_path(data_dir);
    match fs::read(&path) {
        Ok(bytes) => {
            let clean = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
            let parsed: ProfilesManifest = serde_json::from_slice(clean)
                .with_context(|| format!("Parsing {}", path.display()))?;
            for entry in &parsed.profiles {
                validate_profile_id(&entry.id)?;
            }
            Ok(Some(parsed))
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err).with_context(|| format!("Reading {}", path.display())),
    }
}

fn save_profiles_manifest(data_dir: &Path, manifest: &ProfilesManifest) -> Result<()> {
    let mut bytes = serde_json::to_vec_pretty(manifest)?;
    bytes.push(b'\n');
    crate::settings::atomic_write(&manifest_path(data_dir), &bytes)
}

fn ensure_initialized_manifest(data_dir: &Path) -> Result<ProfilesManifest> {
    if let Some(mut manifest) = load_profiles_manifest(data_dir)? {
        if manifest.profiles.is_empty() {
            manifest.profiles.push(ProfileEntry {
                id: DEFAULT_PROFILE_ID.to_owned(),
                name: DEFAULT_PROFILE_NAME.to_owned(),
                created_unix: unix_now(),
            });
            manifest.active_id = DEFAULT_PROFILE_ID.to_owned();
            save_profiles_manifest(data_dir, &manifest)?;
        }
        if !manifest.profiles.iter().any(|p| p.id == manifest.active_id) {
            manifest.active_id = manifest.profiles[0].id.clone();
            save_profiles_manifest(data_dir, &manifest)?;
        }
        return Ok(manifest);
    }
    let root = profiles_root(data_dir);
    fs::create_dir_all(root.join(DEFAULT_PROFILE_ID))?;
    let manifest = ProfilesManifest {
        active_id: DEFAULT_PROFILE_ID.to_owned(),
        profiles: vec![ProfileEntry {
            id: DEFAULT_PROFILE_ID.to_owned(),
            name: DEFAULT_PROFILE_NAME.to_owned(),
            created_unix: unix_now(),
        }],
    };
    save_profiles_manifest(data_dir, &manifest)?;
    Ok(manifest)
}

fn verify_game_unlocked(data_dir: &Path) -> Result<()> {
    ensure!(
        !crate::native::running(),
        "Close the game before changing save profiles."
    );
    crate::native::check_playing_lock(data_dir)
}

fn unique_stamp() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos())
}

fn copy_optional_subdir(src_parent: &Path, dst_parent: &Path, name: &str) -> Result<bool> {
    let src = src_parent.join(name);
    if !directory(&src)? {
        return Ok(false);
    }
    copy_tree_checked(&src, &dst_parent.join(name))?;
    Ok(true)
}

fn replace_dir_staged(staged_src: Option<&Path>, live_dst: &Path, scratch_parent: &Path, label: &str) -> Result<()> {
    let stamp = unique_stamp();
    let backup = scratch_parent.join(format!(".prev-{label}-{stamp}"));
    let had_live = match fs::symlink_metadata(live_dst) {
        Ok(meta) => {
            ensure!(!linked(&meta) && meta.is_dir(), "Invalid save folder {}", live_dst.display());
            fs::rename(live_dst, &backup)
                .with_context(|| format!("Moving {} to temporary backup {}", live_dst.display(), backup.display()))?;
            true
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => false,
        Err(err) => return Err(err.into()),
    };

    if let Some(src) = staged_src {
        if let Err(err) = fs::rename(src, live_dst) {
            if had_live {
                if let Err(rb_err) = fs::rename(&backup, live_dst) {
                    return Err(anyhow::anyhow!(
                        "Swap failed ({err}); rollback also failed ({rb_err}). Original {label} remains at {}",
                        backup.display()
                    ));
                }
            }
            return Err(err).with_context(|| format!("Activating {}", live_dst.display()));
        }
    }
    if had_live {
        let _ = fs::remove_dir_all(&backup);
    }
    Ok(())
}

/// Atomically swaps live `<data_dir>/7952987A/{saves, storage}` from `old_id` to `new_id`.
fn atomic_swap_live_trees(data_dir: &Path, old_id: &str, new_id: &str) -> Result<()> {
    let title = data_dir.join(TITLE);
    directory(&title)?;
    let root = profiles_root(data_dir);
    directory(&root)?;
    let old_dir = root.join(old_id);
    let new_dir = root.join(new_id);
    fs::create_dir_all(&old_dir)?;
    ensure!(directory(&new_dir)?, "Target save profile directory is missing");

    let stamp = unique_stamp();
    // 1. Stage snapshot of outgoing active live saves + storage into old_dir/.snapshot-<stamp>
    let old_stage = tempfile::Builder::new()
        .prefix(&format!(".snapshot-{stamp}-"))
        .tempdir_in(&old_dir)?;
    let old_has_saves = copy_optional_subdir(&title, old_stage.path(), "saves")?;
    let old_has_storage = copy_optional_subdir(&title, old_stage.path(), "storage")?;

    // 2. Stage incoming new profile saves + storage into title/.incoming-<stamp>
    let incoming_stage = tempfile::Builder::new()
        .prefix(&format!(".incoming-{stamp}-"))
        .tempdir_in(&title)?;
    let new_has_saves = copy_optional_subdir(&new_dir, incoming_stage.path(), "saves")?;
    let new_has_storage = copy_optional_subdir(&new_dir, incoming_stage.path(), "storage")?;

    // 3. Swap live saves & storage atomically with rollback protection
    let live_saves = title.join("saves");
    let live_storage = title.join("storage");
    let staged_saves = new_has_saves.then(|| incoming_stage.path().join("saves"));
    let staged_storage = new_has_storage.then(|| incoming_stage.path().join("storage"));

    let prev_saves_backup = title.join(format!(".swap-saves-{stamp}"));
    let prev_storage_backup = title.join(format!(".swap-storage-{stamp}"));
    let had_saves = directory(&live_saves)?;
    let had_storage = directory(&live_storage)?;

    if had_saves {
        fs::rename(&live_saves, &prev_saves_backup)
            .with_context(|| format!("Moving active saves to {}", prev_saves_backup.display()))?;
    }
    if had_storage {
        if let Err(err) = fs::rename(&live_storage, &prev_storage_backup) {
            if had_saves {
                if let Err(rb) = fs::rename(&prev_saves_backup, &live_saves) {
                    return Err(anyhow::anyhow!(
                        "Storage backup failed ({err}); saves rollback failed ({rb}). Original saves at {}",
                        prev_saves_backup.display()
                    ));
                }
            }
            return Err(err).with_context(|| format!("Moving active storage to {}", prev_storage_backup.display()));
        }
    }

    let activate_res = (|| -> Result<()> {
        if let Some(src) = staged_saves {
            fs::rename(&src, &live_saves)
                .with_context(|| format!("Installing saves for profile {new_id}"))?;
        }
        if let Some(src) = staged_storage {
            fs::rename(&src, &live_storage)
                .with_context(|| format!("Installing storage for profile {new_id}"))?;
        }
        Ok(())
    })();

    if let Err(err) = activate_res {
        let mut rollback_notes = Vec::new();
        if live_saves.exists() {
            let _ = fs::remove_dir_all(&live_saves);
        }
        if live_storage.exists() {
            let _ = fs::remove_dir_all(&live_storage);
        }
        if had_saves {
            if let Err(rb) = fs::rename(&prev_saves_backup, &live_saves) {
                rollback_notes.push(format!(
                    "saves rollback failed ({rb}); preserved at {}",
                    prev_saves_backup.display()
                ));
            }
        }
        if had_storage {
            if let Err(rb) = fs::rename(&prev_storage_backup, &live_storage) {
                rollback_notes.push(format!(
                    "storage rollback failed ({rb}); preserved at {}",
                    prev_storage_backup.display()
                ));
            }
        }
        if !rollback_notes.is_empty() {
            return Err(anyhow::anyhow!(
                "Profile swap failed ({err}); {}",
                rollback_notes.join("; ")
            ));
        }
        return Err(err);
    }

    // 4. Commit outgoing snapshot into save-profiles/<old_id>/{saves, storage}
    let committed_saves = old_has_saves.then(|| old_stage.path().join("saves"));
    let committed_storage = old_has_storage.then(|| old_stage.path().join("storage"));
    replace_dir_staged(committed_saves.as_deref(), &old_dir.join("saves"), &old_dir, "saves")?;
    replace_dir_staged(committed_storage.as_deref(), &old_dir.join("storage"), &old_dir, "storage")?;

    if had_saves {
        let _ = fs::remove_dir_all(&prev_saves_backup);
    }
    if had_storage {
        let _ = fs::remove_dir_all(&prev_storage_backup);
    }
    Ok(())
}

/// Copies the latest valid `SettingsProfileSettings*` `v<N>/` directory (including `blobs`)
/// from `src_saves` into `dst_saves`, preserving the `<xuid>/<scid>/<container>/v<N>/` path.
fn carry_over_settings_profile(src_saves: &Path, dst_saves: &Path) -> Result<()> {
    if !directory(src_saves)? {
        return Ok(());
    }
    let mut best: Option<(u64, PathBuf, PathBuf)> = None;
    for profile in fs::read_dir(src_saves)? {
        let profile = profile?;
        let p_path = profile.path();
        if !directory(&p_path).unwrap_or(false) {
            continue;
        }
        for title_entry in fs::read_dir(&p_path)? {
            let title_entry = title_entry?;
            let t_name = title_entry.file_name().to_string_lossy().into_owned();
            let t_path = title_entry.path();
            if !directory(&t_path).unwrap_or(false) {
                continue;
            }
            if is_settings_container_name(&t_name) {
                if let Some(info) = inspect_latest_valid_container(&t_path, false)? {
                    let rel = info.vdir.strip_prefix(src_saves)?.to_path_buf();
                    if best.as_ref().is_none_or(|(r, _, _)| info.rev > *r) {
                        best = Some((info.rev, info.vdir, rel));
                    }
                }
                continue;
            }
            for container in fs::read_dir(&t_path)? {
                let container = container?;
                let c_name = container.file_name().to_string_lossy().into_owned();
                if !is_settings_container_name(&c_name) {
                    continue;
                }
                let c_path = container.path();
                if !directory(&c_path).unwrap_or(false) {
                    continue;
                }
                if let Some(info) = inspect_latest_valid_container(&c_path, false)? {
                    let rel = info.vdir.strip_prefix(src_saves)?.to_path_buf();
                    if best.as_ref().is_none_or(|(r, _, _)| info.rev > *r) {
                        best = Some((info.rev, info.vdir, rel));
                    }
                }
            }
        }
    }
    if let Some((_, src_vdir, rel)) = best {
        copy_tree_checked(&src_vdir, &dst_saves.join(rel))?;
    }
    Ok(())
}

fn build_profile_info(entry: &ProfileEntry, active: bool, saves_dir: &Path) -> Result<SaveProfileInfo> {
    let summary = inspect_saves_summary(saves_dir)?;
    Ok(SaveProfileInfo {
        id: entry.id.clone(),
        name: entry.name.clone(),
        active,
        last_mission: summary.last_mission,
        story_percent: summary.story_percent,
        is_autosave: summary.is_autosave,
        updated_unix: summary.updated_unix.max(entry.created_unix),
        slots: summary.slots,
    })
}

pub fn list_save_profiles(data_dir: &Path) -> Result<Vec<SaveProfileInfo>> {
    let data = crate::config::data_dir(data_dir)?;
    let title = data.join(TITLE);
    directory(&title)?;
    let Some(manifest) = load_profiles_manifest(&data)? else {
        let entry = ProfileEntry {
            id: DEFAULT_PROFILE_ID.to_owned(),
            name: DEFAULT_PROFILE_NAME.to_owned(),
            created_unix: 0,
        };
        return Ok(vec![build_profile_info(&entry, true, &live(&data))?]);
    };
    let root = profiles_root(&data);
    let mut out = Vec::with_capacity(manifest.profiles.len());
    for entry in &manifest.profiles {
        let is_active = entry.id == manifest.active_id;
        let saves_dir = if is_active {
            live(&data)
        } else {
            root.join(&entry.id).join("saves")
        };
        out.push(build_profile_info(entry, is_active, &saves_dir)?);
    }
    Ok(out)
}

pub fn switch_save_profile(data_dir: &Path, id: &str) -> Result<Vec<SaveProfileInfo>> {
    validate_profile_id(id)?;
    let data = crate::config::data_dir(data_dir)?;
    verify_game_unlocked(&data)?;
    let mut manifest = ensure_initialized_manifest(&data)?;
    ensure!(
        manifest.profiles.iter().any(|p| p.id == id),
        "Save profile not found"
    );
    if manifest.active_id != id {
        let old_id = manifest.active_id.clone();
        atomic_swap_live_trees(&data, &old_id, id)?;
        manifest.active_id = id.to_owned();
        save_profiles_manifest(&data, &manifest)?;
    }
    list_save_profiles(&data)
}

pub fn create_save_profile(data_dir: &Path, name: &str, carry_settings: bool) -> Result<SaveProfileInfo> {
    let clean_name = sanitize_profile_name(name)?;
    let data = crate::config::data_dir(data_dir)?;
    verify_game_unlocked(&data)?;
    let mut manifest = ensure_initialized_manifest(&data)?;
    let new_id = make_profile_id(&clean_name, &manifest.profiles);
    let root = profiles_root(&data);
    let new_dir = root.join(&new_id);
    fs::create_dir_all(new_dir.join("saves"))?;
    fs::create_dir_all(new_dir.join("storage"))?;

    if carry_settings {
        if let Err(err) = carry_over_settings_profile(&live(&data), &new_dir.join("saves")) {
            let _ = fs::remove_dir_all(&new_dir);
            return Err(err).context("Copying SettingsProfileSettings into new save profile");
        }
    }

    let old_id = manifest.active_id.clone();
    if let Err(err) = atomic_swap_live_trees(&data, &old_id, &new_id) {
        let _ = fs::remove_dir_all(&new_dir);
        return Err(err);
    }

    let entry = ProfileEntry {
        id: new_id.clone(),
        name: clean_name,
        created_unix: unix_now(),
    };
    manifest.active_id = new_id;
    manifest.profiles.push(entry.clone());
    save_profiles_manifest(&data, &manifest)?;
    build_profile_info(&entry, true, &live(&data))
}

pub fn rename_save_profile(data_dir: &Path, id: &str, name: &str) -> Result<()> {
    validate_profile_id(id)?;
    let clean_name = sanitize_profile_name(name)?;
    let data = crate::config::data_dir(data_dir)?;
    let mut manifest = ensure_initialized_manifest(&data)?;
    let entry = manifest
        .profiles
        .iter_mut()
        .find(|p| p.id == id)
        .context("Save profile not found")?;
    entry.name = clean_name;
    save_profiles_manifest(&data, &manifest)
}

pub fn delete_save_profile(data_dir: &Path, id: &str) -> Result<()> {
    validate_profile_id(id)?;
    let data = crate::config::data_dir(data_dir)?;
    verify_game_unlocked(&data)?;
    let mut manifest = ensure_initialized_manifest(&data)?;
    ensure!(
        manifest.profiles.len() > 1,
        "Cannot delete the last remaining save profile"
    );
    let idx = manifest
        .profiles
        .iter()
        .position(|p| p.id == id)
        .context("Save profile not found")?;
    if manifest.active_id == id {
        let next_id = manifest
            .profiles
            .iter()
            .find(|p| p.id != id)
            .map(|p| p.id.clone())
            .context("No replacement save profile found")?;
        atomic_swap_live_trees(&data, id, &next_id)?;
        manifest.active_id = next_id;
    }
    manifest.profiles.remove(idx);
    save_profiles_manifest(&data, &manifest)?;

    let target = profiles_root(&data).join(id);
    if target.exists() {
        ensure!(directory(&target)?, "Refusing to delete linked save profile {}", target.display());
        fs::remove_dir_all(&target).with_context(|| format!("Removing {}", target.display()))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(data: &Path, bytes: &[u8]) -> PathBuf {
        let root = live(data);
        let slot = root.join("0009000000000001/t/SARC0001~x/v1");
        fs::create_dir_all(&slot).unwrap();
        fs::write(slot.join("0"), bytes).unwrap();
        fs::write(root.join("SARC2"), bytes).unwrap();
        root
    }

    fn make_asav(timestamp: u64, title: &str, flags: u32, pct: f32, slot_idx: u32) -> Vec<u8> {
        let mut buf = vec![0u8; 0x160];
        buf[0..4].copy_from_slice(b"ASAV");
        buf[0x10..0x14].copy_from_slice(&0x180u32.to_le_bytes());
        buf[0x20..0x28].copy_from_slice(&timestamp.to_le_bytes());
        for (i, unit) in title.encode_utf16().take((0x150 - 0x28) / 2 - 1).enumerate() {
            let off = 0x28 + i * 2;
            buf[off..off + 2].copy_from_slice(&unit.to_le_bytes());
        }
        buf[0x150..0x154].copy_from_slice(&flags.to_le_bytes());
        buf[0x158..0x15c].copy_from_slice(&pct.to_le_bytes());
        buf[0x15c..0x160].copy_from_slice(&slot_idx.to_le_bytes());
        buf
    }

    fn write_container_version(
        saves_root: &Path,
        xuid: &str,
        scid: &str,
        container: &str,
        rev: u64,
        blobs: &[(&str, &[u8])],
        blobs_count_override: Option<u32>,
    ) -> PathBuf {
        let vdir = saves_root.join(xuid).join(scid).join(container).join(format!("v{rev}"));
        fs::create_dir_all(&vdir).unwrap();
        let mut manifest = Vec::new();
        let push_str = |buf: &mut Vec<u8>, s: &str| {
            buf.extend_from_slice(&(s.len() as u32).to_le_bytes());
            buf.extend_from_slice(s.as_bytes());
        };
        push_str(&mut manifest, container);
        push_str(&mut manifest, container);
        for (name, _) in blobs {
            push_str(&mut manifest, name);
        }
        fs::write(vdir.join("manifest"), &manifest).unwrap();
        let count = blobs_count_override.unwrap_or(blobs.len() as u32);
        fs::write(vdir.join("blobs"), count.to_le_bytes()).unwrap();
        for (i, (_, data)) in blobs.iter().enumerate() {
            fs::write(vdir.join(i.to_string()), data).unwrap();
        }
        vdir
    }

    #[test]
    fn resolves_all_levels_and_relative_config() {
        let tmp = tempfile::tempdir().unwrap();
        let port = tmp.path().join("port");
        let root = fixture(&port.join("data"), b"save");
        for path in [
            &port,
            &port.join("data"),
            &port.join("data").join(TITLE),
            &root,
        ] {
            assert_eq!(
                resolve_saves_dir(path).unwrap(),
                root.canonicalize().unwrap()
            );
        }
        let wrapped = fixture(&tmp.path().join("saves"), b"wrapped");
        assert_eq!(
            resolve_saves_dir(&tmp.path().join("saves")).unwrap(),
            wrapped.canonicalize().unwrap()
        );
        let custom = fixture(&port.join("custom"), b"custom");
        fs::write(
            port.join("launcher-config.json"),
            r#"{"paths":{"dataDir":"custom"}}"#,
        )
        .unwrap();
        assert_eq!(
            resolve_saves_dir(&port).unwrap(),
            custom.canonicalize().unwrap()
        );
        assert!(resolve_saves_dir(&tmp.path().join("unknown")).is_err());
    }

    #[test]
    fn discovers_both_configured_and_portable_saves_once_and_excludes_active() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path();
        let roaming = base.join("roaming");
        let local = base.join("local");
        let current = base.join("ports/dukkan/data");
        let exe = base.join("ports/dukkan");
        let own = fixture(&current, b"old");
        let vodka = roaming.join("app.skuza.vodka");
        fixture(&vodka.join("data"), b"new");
        let configured = base.join("elsewhere");
        let duplicate = fixture(&configured, b"new");
        fs::write(
            vodka.join("launcher-config.json"),
            serde_json::json!({"paths":{"dataDir":configured}}).to_string(),
        )
        .unwrap();
        fixture(&local.join("some-Mandy/build/1/data"), b"new");
        fixture(&local.join("larp/data"), b"new");
        fixture(&roaming.join("whiskey/another/data"), b"new");
        fixture(&base.join("ports/other/data"), b"new");
        let custom = fixture(&base.join("manual/profile"), b"new");
        let result = scan(&current, &exe, &[custom, duplicate, own], [roaming, local]).unwrap();
        assert_eq!(result.active.total_bytes, 6);
        assert_eq!(result.selected.len(), 2);
        let mut kinds: Vec<_> = result.sources.iter().map(|s| s.port_kind).collect();
        kinds.sort();
        assert_eq!(
            kinds,
            [
                "Custom",
                "Mandy",
                "Other Port",
                "Port Folder",
                "VODKA",
                "VODKA",
                "Whiskey"
            ]
        );
        for s in result.sources {
            assert_eq!(
                (
                    s.stats.story_slots,
                    s.stats.total_files,
                    s.stats.total_bytes
                ),
                (2, 2, 6)
            );
            assert!(s.has_existing_target_saves && s.stats.newest_unix > 0);
        }
    }

    #[test]
    fn asav_parser_and_xss_escaping_handle_utf16_flags_and_bounds() {
        assert!(parse_asav_header(b"ASAVshort").is_none());
        let mut wrong_magic = make_asav(1796197371, "Ok", 0, 50.0, 1);
        wrong_magic[0] = b'X';
        assert!(parse_asav_header(&wrong_magic).is_none());

        let manual = make_asav(1796197371, "Недвижимость южной Леониды", 0x0, 62.37, 4);
        let parsed_m = parse_asav_header(&manual).unwrap();
        assert_eq!(parsed_m.timestamp_unix, 1796197371);
        assert_eq!(parsed_m.mission_title, "Недвижимость южной Леониды");
        assert!(!parsed_m.is_autosave);
        assert!((parsed_m.story_percent.unwrap() - 62.37).abs() < 1e-3);
        assert_eq!(parsed_m.slot_index, 4);

        let autosave = make_asav(1798325045, "(Autosave) Heavy Lifting", 0x10000, 69.30, 15);
        let parsed_a = parse_asav_header(&autosave).unwrap();
        assert!(parsed_a.is_autosave);
        assert!((parsed_a.story_percent.unwrap() - 69.30).abs() < 1e-3);

        // Fallback "(Autosave) " prefix when flags == 0
        let fallback_auto = make_asav(1798325045, "(Autosave) Street Meet", 0, 12.5, 2);
        assert!(parse_asav_header(&fallback_auto).unwrap().is_autosave);

        // Control chars stripped & XSS escaping helper escapes metacharacters
        let xss_raw = make_asav(1798000000, "\u{0007}<script>alert(\"x\" & 'y')</script>\u{202E}", 0, f32::NAN, 3);
        let parsed_xss = parse_asav_header(&xss_raw).unwrap();
        assert_eq!(parsed_xss.mission_title, "<script>alert(\"x\" & 'y')</script>");
        assert!(parsed_xss.story_percent.is_none());
        assert_eq!(
            escape_html(&parsed_xss.mission_title),
            "&lt;script&gt;alert(&quot;x&quot; &amp; &#39;y&#39;)&lt;/script&gt;"
        );
    }

    #[test]
    fn save_profiles_swap_saves_and_storage_atomically_with_blobs_and_tiebreak() {
        let tmp = tempfile::tempdir().unwrap();
        let data = tmp.path().join("data");
        let saves_root = live(&data);
        let storage_root = data.join(TITLE).join("storage");
        fs::create_dir_all(&storage_root).unwrap();
        fs::write(storage_root.join("cache.dat"), b"profile1-storage").unwrap();

        // Slot 1 at v9 (older timestamp) and Slot 2 at v9 (newer ASAV timestamp) + lowercase sarc + corrupt v10 blobs mismatch
        let asav1 = make_asav(1796000000, "First Job", 0, 15.5, 1);
        let asav2 = make_asav(1798325045, "(Autosave) Heavy Lifting", 0x10000, 69.3, 15);
        write_container_version(&saves_root, "0009000000000001", "scid", "SARC0001~a", 9, &[("Save Game Data", &asav1)], None);
        write_container_version(&saves_root, "0009000000000001", "scid", "sarc0015~b", 9, &[("Save Game Data", &asav2), ("Save Game Header", b"hdr")], None);
        // Invalid v10 with mismatched blobs count must be ignored in favor of valid v9
        let bad_asav = make_asav(1999999999, "Corrupt Future", 0, 99.0, 15);
        write_container_version(&saves_root, "0009000000000001", "scid", "sarc0015~b", 10, &[("Save Game Data", &bad_asav)], Some(9));
        // SettingsProfileSettings with blobs to carry over
        let settings_vdir = write_container_version(
            &saves_root,
            "0009000000000001",
            "scid",
            "SettingsProfileSettings~cfg",
            12,
            &[("Settings", b"subtitles-on")],
            None,
        );
        assert!(settings_vdir.join("blobs").is_file());

        let initial = list_save_profiles(&data).unwrap();
        assert_eq!(initial.len(), 1);
        assert!(initial[0].active);
        assert_eq!(initial[0].slots, 2);
        assert_eq!(initial[0].last_mission, "(Autosave) Heavy Lifting");
        assert!(initial[0].is_autosave);
        assert!((initial[0].story_percent.unwrap() - 69.3).abs() < 1e-3);

        // Create second profile carrying settings over (full v12 dir incl. blobs)
        let created = create_save_profile(&data, "Brother's Run", true).unwrap();
        assert!(created.active);
        assert_eq!(created.slots, 0);
        assert_eq!(created.name, "Brother's Run");
        assert!(has_active_save_profiles(&data));
        assert!(!storage_root.join("cache.dat").exists());
        let carried_vdir = saves_root.join("0009000000000001/scid/SettingsProfileSettings~cfg/v12");
        assert!(carried_vdir.join("blobs").is_file());
        assert_eq!(fs::read(carried_vdir.join("0")).unwrap(), b"subtitles-on");

        // Write distinct storage & save in profile 2, then switch back to default
        fs::write(storage_root.join("cache.dat"), b"profile2-storage").unwrap();
        let p2_asav = make_asav(1799000000, "Fresh Start", 0, 2.5, 1);
        write_container_version(&saves_root, "0009000000000001", "scid", "SARC0001~p2", 1, &[("Save Game Data", &p2_asav)], None);

        let switched_back = switch_save_profile(&data, "default").unwrap();
        assert_eq!(switched_back.len(), 2);
        assert_eq!(fs::read(storage_root.join("cache.dat")).unwrap(), b"profile1-storage");
        assert!(saves_root.join("0009000000000001/scid/sarc0015~b/v9/0").is_file());
        assert!(!saves_root.join("0009000000000001/scid/SARC0001~p2").exists());

        rename_save_profile(&data, &created.id, "New Game+").unwrap();
        let listed = list_save_profiles(&data).unwrap();
        assert_eq!(listed.iter().find(|p| p.id == created.id).unwrap().name, "New Game+");

        // Switch to profile 2 and verify its storage/save survived, then delete it (auto-switches back to default)
        switch_save_profile(&data, &created.id).unwrap();
        assert_eq!(fs::read(storage_root.join("cache.dat")).unwrap(), b"profile2-storage");
        assert!(saves_root.join("0009000000000001/scid/SARC0001~p2/v1/0").is_file());

        delete_save_profile(&data, &created.id).unwrap();
        let after_del = list_save_profiles(&data).unwrap();
        assert_eq!(after_del.len(), 1);
        assert_eq!(after_del[0].id, "default");
        assert!(after_del[0].active);
        assert_eq!(fs::read(storage_root.join("cache.dat")).unwrap(), b"profile1-storage");
        assert!(delete_save_profile(&data, "default").is_err());
    }

    #[cfg(windows)]
    #[test]
    fn copy_tree_checked_rejects_junctions() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src");
        let target = tmp.path().join("target");
        let dst = tmp.path().join("dst");
        fs::create_dir_all(&src).unwrap();
        fs::create_dir_all(&target).unwrap();
        fs::write(target.join("secret.txt"), b"x").unwrap();
        let junction = src.join("linked");
        let mk = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(&junction)
            .arg(&target)
            .output()
            .unwrap();
        assert!(mk.status.success(), "{mk:?}");
        assert!(copy_tree_checked(&src, &dst).is_err());
    }
}

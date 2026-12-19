use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};

use crate::{
    bindings,
    config::{Config, Theme},
    pcsetup::{GpuTier, classify_gpu_tier},
    settings,
};

pub const SCHEMA_VERSION: u32 = 1;
pub const MAX_IMPORT_BYTES: u64 = 512 * 1024;
pub const MAX_SLUG_LEN: usize = 64;
pub const UNDO_SNAPSHOT_ID: &str = "_last-before-switch";
pub const CHANNEL_BACKUP_ID: &str = "_last-before-channel-switch";
pub const OPTIMIZED_RTX_20_30_ID: &str = "optimized-rtx-20-30";
pub const OPTIMIZED_RTX_40_50_ID: &str = "optimized-rtx-40-50";
pub const LEGACY_OPTIMIZED_PROFILE_ID: &str = "optimized";
pub const LOCKED_PROFILE_IDS: &[&str] = &[OPTIMIZED_RTX_20_30_ID, OPTIMIZED_RTX_40_50_ID];
const OPTIMIZED_DELETED_TOMBSTONE: &str = ".optimized-deleted";
const FORBIDDEN_SETTINGS_KEYS: &[&str] = &["language", "overlay_style", "hdr"];

const OPTIMIZED_RTX_20_30_SETTINGS_INI: &str = "[picture]\n\
frame_rate = 40\n\
motion_blur = off\n\
draw_scale = 60%\n\
crowd_density = 50%\n\
traffic_density = 50%\n\
texture_detail = default\n\
upscaler = dlss\n\
upscaler_mode = balanced\n\
upscaler_sharpening = 0.2\n\
ray_reconstruction = off\n\
frame_warp = off\n\
frame_generation = 2x\n\
frame_generator = xess\n\
reflex = boost\n\
\n\
[untested]\n\
small_cull_threshold = 4\n\
bvh_quality = low\n";

const OPTIMIZED_RTX_40_50_SETTINGS_INI: &str = "[picture]\n\
frame_rate = 40\n\
motion_blur = off\n\
draw_scale = 60%\n\
crowd_density = 50%\n\
traffic_density = 50%\n\
texture_detail = default\n\
upscaler = dlss\n\
upscaler_mode = balanced\n\
upscaler_sharpening = 0.2\n\
ray_reconstruction = off\n\
frame_warp = off\n\
frame_generation = 2x\n\
frame_generator = mvfg\n\
reflex = boost\n\
\n\
[untested]\n\
small_cull_threshold = 4\n\
bvh_quality = low\n";

fn default_schema_version() -> u32 {
    SCHEMA_VERSION
}

fn default_track_hint() -> String {
    "stable".into()
}

fn default_true() -> bool {
    true
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ProfileLauncherSettings {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub console: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolution: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upscaler: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dlss_preset: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dlss_int8: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rt: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame_generator: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub use_mfg_unlocker: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subrender_workers: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub async_compute: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub simple_mode: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_tune_mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arabic_mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arabic_font: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub theme: Option<Theme>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

impl ProfileLauncherSettings {
    pub fn from_config(config: &Config, settings_ini: Option<&str>) -> Self {
        let upscaler = settings_ini.and_then(|text| settings::parse(text).get("upscaler").cloned());
        Self {
            console: Some(config.launch.console.clone()),
            resolution: Some(config.launch.resolution.clone()),
            upscaler,
            dlss_preset: Some(config.launch.dlss_preset.clone()),
            dlss_int8: None,
            rt: Some(config.launch.rt.clone()),
            frame_generator: Some(config.launch.frame_generator.clone()),
            use_mfg_unlocker: None,
            subrender_workers: Some(config.launch.subrender_workers),
            async_compute: Some(config.launch.async_compute),
            simple_mode: None,
            auto_tune_mode: Some(config.auto_tune_mode.clone()),
            arabic_mode: None,
            arabic_font: None,
            theme: None,
            extra: BTreeMap::new(),
        }
    }

    pub fn merge_into(&self, config: &mut Config) {
        if let Some(console) = &self.console
            && !console.is_empty()
        {
            config.launch.console = console.clone();
        }
        if let Some(resolution) = &self.resolution
            && !resolution.is_empty()
        {
            config.launch.resolution = resolution.clone();
        }
        if let Some(dlss_preset) = &self.dlss_preset
            && !dlss_preset.is_empty()
        {
            config.launch.dlss_preset = dlss_preset.clone();
        }
        if let Some(rt) = &self.rt
            && !rt.is_empty()
        {
            config.launch.rt = rt.clone();
        }
        if let Some(frame_generator) = &self.frame_generator
            && !frame_generator.is_empty()
        {
            config.launch.frame_generator = frame_generator.clone();
        }
        if let Some(workers) = self.subrender_workers
            && matches!(workers, 0 | 5..=8)
        {
            config.launch.subrender_workers = workers;
        }
        if let Some(async_compute) = self.async_compute {
            config.launch.async_compute = async_compute;
        }
        if let Some(auto_tune_mode) = &self.auto_tune_mode
            && !auto_tune_mode.is_empty()
        {
            config.auto_tune_mode = auto_tune_mode.clone();
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ProfileAppPrefs {
    pub language: Option<String>,
    pub audio_muted: Option<bool>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct UserProfile {
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    pub id: String,
    pub name: String,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default = "default_track_hint")]
    pub track_hint: String,
    #[serde(default = "default_true")]
    pub include_keybinds: bool,
    #[serde(default)]
    pub is_built_in: bool,
    #[serde(default)]
    pub read_only: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_profile: Option<String>,
    pub launcher: ProfileLauncherSettings,
    pub settings_ini: Option<String>,
    pub menu_style_ini: Option<String>,
    pub bindings_ini: Option<String>,
    pub app_prefs: Option<ProfileAppPrefs>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

impl Default for UserProfile {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            id: String::new(),
            name: String::new(),
            created_at: String::new(),
            updated_at: String::new(),
            track_hint: default_track_hint(),
            include_keybinds: true,
            is_built_in: false,
            read_only: false,
            active_profile: None,
            launcher: ProfileLauncherSettings::default(),
            settings_ini: None,
            menu_style_ini: None,
            bindings_ini: None,
            app_prefs: None,
            extra: BTreeMap::new(),
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileListResult {
    pub profiles: Vec<UserProfile>,
    pub active_profile: Option<String>,
    pub has_undo_snapshot: bool,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileApplyResult {
    pub profile: UserProfile,
    pub applied_keybinds: bool,
    pub warnings: Vec<String>,
}

fn profiles_dir(base: &Path) -> PathBuf {
    base.join("profiles")
}

fn profile_path(base: &Path, id: &str) -> PathBuf {
    profiles_dir(base).join(format!("{id}.json"))
}

pub fn is_locked_profile(id: &str) -> bool {
    LOCKED_PROFILE_IDS
        .iter()
        .any(|locked| id.eq_ignore_ascii_case(locked))
        || id.eq_ignore_ascii_case(LEGACY_OPTIMIZED_PROFILE_ID)
}

fn is_reserved_slug(id: &str) -> bool {
    id.eq_ignore_ascii_case(UNDO_SNAPSHOT_ID) || id.eq_ignore_ascii_case(CHANNEL_BACKUP_ID)
}

fn is_forbidden_settings_key(key: &str) -> bool {
    FORBIDDEN_SETTINGS_KEYS
        .iter()
        .any(|k| key.trim().eq_ignore_ascii_case(k))
}

fn filter_settings_ini(text: &str) -> String {
    let mut kept = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if !trimmed.starts_with(';')
            && !trimmed.starts_with('#')
            && !trimmed.starts_with('[')
            && let Some((key, _)) = trimmed.split_once('=')
            && is_forbidden_settings_key(key)
        {
            continue;
        }
        kept.push(line);
    }
    if kept.is_empty() {
        String::new()
    } else {
        let mut out = kept.join("\n");
        if text.ends_with('\n') {
            out.push('\n');
        }
        out
    }
}

pub fn validate_user_slug(id: &str) -> Result<String> {
    let trimmed = id.trim();
    ensure!(!trimmed.is_empty(), "Profile ID cannot be empty");
    ensure!(trimmed.len() <= MAX_SLUG_LEN, "Profile ID is too long");
    ensure!(
        trimmed != "." && trimmed != "..",
        "Profile ID cannot be '.' or '..'"
    );
    ensure!(
        !trimmed.contains('/') && !trimmed.contains('\\'),
        "Profile ID cannot contain path separators"
    );
    ensure!(
        !is_reserved_slug(trimmed),
        "Profile ID '{trimmed}' is reserved"
    );
    ensure!(
        trimmed
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_'),
        "Profile ID may only contain lowercase ASCII letters, digits, hyphens, and underscores"
    );
    Ok(trimmed.to_owned())
}

pub fn slugify_name(name: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in name.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if ch == '-' || ch == '_' || ch.is_whitespace() {
            if !out.is_empty() && !prev_dash {
                out.push('-');
                prev_dash = true;
            }
        }
        if out.len() >= MAX_SLUG_LEN {
            break;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    if out.is_empty() || out == "." || out == ".." || is_reserved_slug(&out) {
        let mut hash: u64 = 0xcbf29ce484222325;
        for b in name.as_bytes() {
            hash ^= u64::from(*b);
            hash = hash.wrapping_mul(0x100000001b3);
        }
        return format!("profile-{:08x}", (hash & 0xffff_ffff) as u32);
    }
    out
}

fn now_timestamp() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format!("{secs}")
}

fn atomic_write_bytes(path: &Path, bytes: &[u8]) -> Result<()> {
    use std::io::Write;
    let parent = path
        .parent()
        .context("Profile path has no parent directory")?;
    fs::create_dir_all(parent).with_context(|| format!("Creating {}", parent.display()))?;
    let mut tmp = tempfile::NamedTempFile::new_in(parent)
        .with_context(|| format!("Creating temp file in {}", parent.display()))?;
    tmp.write_all(bytes)
        .with_context(|| format!("Writing temp file for {}", path.display()))?;
    tmp.as_file()
        .sync_all()
        .with_context(|| format!("Syncing temp file for {}", path.display()))?;
    tmp.persist(path)
        .map_err(|e| anyhow::anyhow!("Renaming temp file to {}: {}", path.display(), e.error))?;
    Ok(())
}

fn parse_ini_sections(text: &str) -> (Vec<String>, BTreeMap<String, Vec<(String, String)>>) {
    let mut order = Vec::new();
    let mut sections: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
    let mut current = String::new();
    for raw in text.lines() {
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.starts_with(';') || trimmed.starts_with('#') {
            continue;
        }
        if let Some(name) = trimmed.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            current = name.trim().to_ascii_lowercase();
            if !sections.contains_key(&current) {
                order.push(current.clone());
                sections.insert(current.clone(), Vec::new());
            }
            continue;
        }
        if let Some((key, val)) = trimmed.split_once('=') {
            let k = key.trim().to_owned();
            let v = val.trim().to_owned();
            if !sections.contains_key(&current) {
                order.push(current.clone());
                sections.insert(current.clone(), Vec::new());
            }
            let entries = sections.get_mut(&current).unwrap();
            if let Some(existing) = entries.iter_mut().find(|(ek, _)| ek.eq_ignore_ascii_case(&k)) {
                existing.1 = v;
            } else {
                entries.push((k, v));
            }
        }
    }
    (order, sections)
}

fn merge_settings_ini(live_text: Option<&str>, profile_text: &str) -> String {
    let sanitized_profile = filter_settings_ini(profile_text);
    let (section_order, profile_sections) = parse_ini_sections(&sanitized_profile);
    let Some(live) = live_text else {
        return sanitized_profile;
    };

    let mut applied: std::collections::BTreeSet<(String, String)> =
        std::collections::BTreeSet::new();
    let mut out_lines: Vec<String> = Vec::new();
    let mut current = String::new();

    let flush_remaining = |sec: &str,
                           lines: &mut Vec<String>,
                           applied: &mut std::collections::BTreeSet<(String, String)>| {
        if let Some(entries) = profile_sections.get(sec) {
            for (k, v) in entries {
                let marker = (sec.to_owned(), k.to_ascii_lowercase());
                if applied.insert(marker) {
                    lines.push(format!("{k} = {v}"));
                }
            }
        }
    };

    for raw in live.lines() {
        let trimmed = raw.trim();
        if let Some(name) = trimmed.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            flush_remaining(&current, &mut out_lines, &mut applied);
            current = name.trim().to_ascii_lowercase();
            out_lines.push(raw.to_owned());
            continue;
        }
        if !trimmed.starts_with(';')
            && !trimmed.starts_with('#')
            && let Some((key, _)) = raw.split_once('=')
        {
            let k_trim = key.trim();
            let k_low = k_trim.to_ascii_lowercase();
            if let Some(entries) = profile_sections.get(&current)
                && let Some((_, new_val)) = entries
                    .iter()
                    .find(|(ek, _)| ek.eq_ignore_ascii_case(k_trim))
            {
                applied.insert((current.clone(), k_low));
                out_lines.push(format!("{k_trim} = {new_val}"));
                continue;
            }
        }
        out_lines.push(raw.to_owned());
    }
    flush_remaining(&current, &mut out_lines, &mut applied);

    for sec in section_order {
        let Some(entries) = profile_sections.get(&sec) else {
            continue;
        };
        let remaining: Vec<&(String, String)> = entries
            .iter()
            .filter(|(k, _)| !applied.contains(&(sec.clone(), k.to_ascii_lowercase())))
            .collect();
        if remaining.is_empty() {
            continue;
        }
        if !out_lines.is_empty() && !out_lines.last().is_some_and(|l| l.trim().is_empty()) {
            out_lines.push(String::new());
        }
        if !sec.is_empty() {
            out_lines.push(format!("[{sec}]"));
        }
        for (k, v) in remaining {
            applied.insert((sec.clone(), k.to_ascii_lowercase()));
            out_lines.push(format!("{k} = {v}"));
        }
    }

    let mut result = out_lines.join("\n");
    result.push('\n');
    result
}

fn canonical_optimized_profile(
    id: &str,
    name: &str,
    frame_generator: &str,
    settings_ini: &str,
    created_at: String,
    updated_at: String,
) -> UserProfile {
    UserProfile {
        schema_version: SCHEMA_VERSION,
        id: id.into(),
        name: name.into(),
        created_at,
        updated_at,
        track_hint: "experimental".into(),
        include_keybinds: false,
        is_built_in: true,
        read_only: true,
        active_profile: None,
        launcher: ProfileLauncherSettings {
            console: Some("series-s".into()),
            resolution: Some("1920x1080".into()),
            rt: Some("hardware".into()),
            frame_generator: Some(frame_generator.into()),
            dlss_preset: Some("default".into()),
            subrender_workers: Some(8),
            async_compute: Some(false),
            auto_tune_mode: Some("profile".into()),
            ..ProfileLauncherSettings::default()
        },
        settings_ini: Some(settings_ini.into()),
        menu_style_ini: None,
        bindings_ini: None,
        app_prefs: None,
        extra: BTreeMap::new(),
    }
}

fn matches_canonical_profile(existing: &UserProfile, canonical: &UserProfile) -> bool {
    existing.schema_version == canonical.schema_version
        && existing.id == canonical.id
        && existing.name == canonical.name
        && existing.track_hint == canonical.track_hint
        && existing.include_keybinds == canonical.include_keybinds
        && existing.is_built_in == canonical.is_built_in
        && existing.read_only == canonical.read_only
        && existing.active_profile == canonical.active_profile
        && existing.launcher == canonical.launcher
        && existing.settings_ini == canonical.settings_ini
        && existing.menu_style_ini == canonical.menu_style_ini
        && existing.bindings_ini == canonical.bindings_ini
        && existing.app_prefs == canonical.app_prefs
        && existing.extra == canonical.extra
}

pub fn ensure_optimized_profiles(base: &Path) {
    let dir = profiles_dir(base);
    let specs = [
        (
            OPTIMIZED_RTX_20_30_ID,
            "optimized (rtx 20/30)",
            "xess",
            OPTIMIZED_RTX_20_30_SETTINGS_INI,
        ),
        (
            OPTIMIZED_RTX_40_50_ID,
            "optimized (rtx 40/50)",
            "mvfg",
            OPTIMIZED_RTX_40_50_SETTINGS_INI,
        ),
    ];

    let now = now_timestamp();
    let mut all_ready = true;
    for (id, name, frame_gen, settings_ini) in specs {
        let path = profile_path(base, id);
        let existing = if path.is_file() {
            read_profile_file(&path).ok()
        } else {
            None
        };
        let created_at = existing
            .as_ref()
            .filter(|p| !p.created_at.is_empty())
            .map(|p| p.created_at.clone())
            .unwrap_or_else(|| now.clone());
        let canonical = canonical_optimized_profile(id, name, frame_gen, settings_ini, created_at, now.clone());
        let needs_write = match &existing {
            Some(p) => !matches_canonical_profile(p, &canonical),
            None => true,
        };
        if needs_write && write_profile_file(&path, &canonical).is_err() {
            all_ready = false;
        }
        if !path.is_file() {
            all_ready = false;
        }
    }

    if all_ready {
        let tombstone = dir.join(OPTIMIZED_DELETED_TOMBSTONE);
        if tombstone.is_file() {
            let _ = fs::remove_file(&tombstone);
        }
        let legacy_path = profile_path(base, LEGACY_OPTIMIZED_PROFILE_ID);
        if legacy_path.is_file() {
            let _ = fs::remove_file(&legacy_path);
        }
    }
}

pub fn seed_optimized_profile(base: &Path) {
    ensure_optimized_profiles(base);
}

pub fn remap_legacy_active_profile(config: &mut Config, gpu_name: Option<&str>) -> bool {
    let is_legacy = config
        .active_profile
        .as_deref()
        .is_some_and(|s| s.trim().eq_ignore_ascii_case(LEGACY_OPTIMIZED_PROFILE_ID));
    if !is_legacy {
        return false;
    }
    let is_rtx_40_50 = gpu_name.is_some_and(|name| {
        matches!(
            classify_gpu_tier(name),
            GpuTier::Rtx40 | GpuTier::Rtx50
        )
    });
    config.active_profile = Some(if is_rtx_40_50 {
        OPTIMIZED_RTX_40_50_ID.into()
    } else {
        OPTIMIZED_RTX_20_30_ID.into()
    });
    config.auto_tune_mode = "profile".into();
    true
}

fn write_profile_file(path: &Path, profile: &UserProfile) -> Result<()> {
    let mut bytes = serde_json::to_vec_pretty(profile)?;
    bytes.push(b'\n');
    atomic_write_bytes(path, &bytes)
}

fn read_profile_file(path: &Path) -> Result<UserProfile> {
    let meta = fs::metadata(path).with_context(|| format!("Reading {}", path.display()))?;
    ensure!(
        meta.len() <= MAX_IMPORT_BYTES,
        "Profile file exceeds 512 KB limit"
    );
    let bytes = fs::read(path).with_context(|| format!("Reading {}", path.display()))?;
    let json = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
    let profile: UserProfile =
        serde_json::from_slice(json).with_context(|| format!("Parsing {}", path.display()))?;
    Ok(profile)
}

fn read_optional_utf8(path: &Path) -> Option<String> {
    if !path.is_file() {
        return None;
    }
    let bytes = fs::read(path).ok()?;
    let stripped = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
    Some(String::from_utf8_lossy(stripped).into_owned())
}

fn capture_profile(
    base: &Path,
    config: &Config,
    id: String,
    name: String,
    created_at: String,
    include_keybinds: bool,
) -> UserProfile {
    let data_dir = &config.paths.data_dir;
    let settings_ini = if !data_dir.as_os_str().is_empty() {
        read_optional_utf8(&settings::path(data_dir)).map(|text| filter_settings_ini(&text))
    } else {
        None
    };
    let bindings_ini = if include_keybinds {
        let bindings_path = bindings::resolve_path_with_data(
            &config.paths.bindings,
            &config.paths.game_dir,
            data_dir,
            base,
        );
        read_optional_utf8(&bindings_path)
    } else {
        None
    };
    let launcher = ProfileLauncherSettings::from_config(config, settings_ini.as_deref());
    let updated_at = now_timestamp();
    UserProfile {
        schema_version: SCHEMA_VERSION,
        id,
        name,
        created_at,
        updated_at,
        track_hint: config.update_channel.clone(),
        include_keybinds,
        is_built_in: false,
        read_only: false,
        active_profile: None,
        launcher,
        settings_ini,
        menu_style_ini: None,
        bindings_ini,
        app_prefs: None,
        extra: BTreeMap::new(),
    }
}

pub fn backup_for_channel_switch(base: &Path, config: &Config) -> Result<()> {
    let snapshot = capture_profile(
        base,
        config,
        CHANNEL_BACKUP_ID.into(),
        "Backup before channel switch".into(),
        now_timestamp(),
        true,
    );
    write_profile_file(&profile_path(base, CHANNEL_BACKUP_ID), &snapshot)
}

pub fn list_profiles(base: &Path, config: &Config) -> Result<ProfileListResult> {
    ensure_optimized_profiles(base);
    let dir = profiles_dir(base);
    let mut profiles = Vec::new();
    if dir.is_dir() {
        for entry in fs::read_dir(&dir).with_context(|| format!("Reading {}", dir.display()))? {
            let entry = entry?;
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            if is_reserved_slug(stem) {
                continue;
            }
            if validate_user_slug(stem).is_err() {
                continue;
            }
            if let Ok(profile) = read_profile_file(&path) {
                profiles.push(profile);
            }
        }
    }
    profiles.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()).then_with(|| a.id.cmp(&b.id)));
    let has_undo_snapshot = profile_path(base, UNDO_SNAPSHOT_ID).is_file();
    Ok(ProfileListResult {
        profiles,
        active_profile: config.active_profile.clone(),
        has_undo_snapshot,
    })
}

fn deduplicate_slug(base: &Path, desired_id: &str) -> String {
    if !is_locked_profile(desired_id)
        && !is_reserved_slug(desired_id)
        && !profile_path(base, desired_id).is_file()
    {
        return desired_id.to_owned();
    }
    let mut suffix = 2u32;
    loop {
        let suffix_str = format!("-{suffix}");
        let max_base = MAX_SLUG_LEN.saturating_sub(suffix_str.len());
        let candidate = format!("{}{}", &desired_id[..desired_id.len().min(max_base)], suffix_str);
        if !is_locked_profile(&candidate)
            && !is_reserved_slug(&candidate)
            && !profile_path(base, &candidate).is_file()
        {
            return candidate;
        }
        suffix += 1;
    }
}

pub fn save_profile(
    base: &Path,
    config: &Config,
    name: &str,
    id_opt: Option<&str>,
    include_keybinds: bool,
) -> Result<UserProfile> {
    let trimmed_name = name.trim();
    ensure!(!trimmed_name.is_empty(), "Profile name cannot be empty");
    let id = match id_opt {
        Some(raw) if !raw.trim().is_empty() => {
            let trimmed = raw.trim();
            ensure!(
                !is_locked_profile(trimmed),
                "Built-in profile '{trimmed}' is read-only and cannot be overwritten"
            );
            validate_user_slug(trimmed)?
        }
        _ => deduplicate_slug(base, &slugify_name(trimmed_name)),
    };
    let path = profile_path(base, &id);
    let created_at = if path.is_file() {
        read_profile_file(&path)
            .map(|p| p.created_at)
            .unwrap_or_else(|_| now_timestamp())
    } else {
        now_timestamp()
    };
    let profile = capture_profile(base, config, id, trimmed_name.to_owned(), created_at, include_keybinds);
    write_profile_file(&path, &profile)?;
    Ok(profile)
}

enum ActiveProfileUpdate<'a> {
    Set(&'a str),
    Restore(Option<String>),
}

fn apply_snapshot(
    base: &Path,
    config: &Config,
    profile: &UserProfile,
    active_update: ActiveProfileUpdate<'_>,
) -> Result<ProfileApplyResult> {
    let mut live = Config::load(base).unwrap_or_else(|_| config.clone());
    profile.launcher.merge_into(&mut live);
    match active_update {
        ActiveProfileUpdate::Set(id) => {
            live.auto_tune_mode = "profile".into();
            live.active_profile = Some(id.to_owned());
        }
        ActiveProfileUpdate::Restore(prev_active) => {
            live.active_profile = prev_active;
        }
    }
    live.save(base)?;

    let mut warnings = Vec::new();
    let data_dir = &live.paths.data_dir;
    if !data_dir.as_os_str().is_empty() {
        if let Some(ini) = &profile.settings_ini {
            let target = settings::path(data_dir);
            let live_ini = read_optional_utf8(&target);
            let merged = merge_settings_ini(live_ini.as_deref(), ini);
            if let Err(err) = atomic_write_bytes(&target, merged.as_bytes()) {
                warnings.push(format!("Could not write settings.ini: {err}"));
            }
        }
    } else if profile.settings_ini.is_some() {
        warnings.push("Data directory is not configured; skipped writing INI files.".into());
    }

    let mut applied_keybinds = false;
    if profile.include_keybinds
        && let Some(bindings_text) = &profile.bindings_ini
    {
        let bindings_target = bindings::resolve_path_with_data(
            &live.paths.bindings,
            &live.paths.game_dir,
            data_dir,
            base,
        );
        match atomic_write_bytes(&bindings_target, bindings_text.as_bytes()) {
            Ok(()) => applied_keybinds = true,
            Err(err) => warnings.push(format!("Could not write bindings.ini: {err}")),
        }
    }

    Ok(ProfileApplyResult {
        profile: profile.clone(),
        applied_keybinds,
        warnings,
    })
}

pub fn apply_profile(base: &Path, config: &Config, id: &str) -> Result<ProfileApplyResult> {
    let valid_id = validate_user_slug(id)?;
    let path = profile_path(base, &valid_id);
    ensure!(path.is_file(), "Profile '{valid_id}' was not found");
    let target = read_profile_file(&path)?;

    let live = Config::load(base).unwrap_or_else(|_| config.clone());
    let mut undo = capture_profile(
        base,
        &live,
        UNDO_SNAPSHOT_ID.into(),
        "Before last profile switch".into(),
        now_timestamp(),
        true,
    );
    undo.active_profile = live.active_profile.clone();
    write_profile_file(&profile_path(base, UNDO_SNAPSHOT_ID), &undo)?;

    apply_snapshot(base, &live, &target, ActiveProfileUpdate::Set(&target.id))
}

pub fn rename_profile(base: &Path, id: &str, new_name: &str) -> Result<UserProfile> {
    let trimmed_id = id.trim();
    ensure!(
        !is_locked_profile(trimmed_id),
        "Built-in profile '{trimmed_id}' is read-only and cannot be renamed"
    );
    let valid_id = validate_user_slug(trimmed_id)?;
    let trimmed = new_name.trim();
    ensure!(!trimmed.is_empty(), "Profile name cannot be empty");
    let path = profile_path(base, &valid_id);
    ensure!(path.is_file(), "Profile '{valid_id}' was not found");
    let mut profile = read_profile_file(&path)?;
    profile.name = trimmed.to_owned();
    profile.updated_at = now_timestamp();
    write_profile_file(&path, &profile)?;
    Ok(profile)
}

pub fn delete_profile(base: &Path, config: &Config, id: &str) -> Result<()> {
    let trimmed_id = id.trim();
    ensure!(
        !is_locked_profile(trimmed_id),
        "Built-in profile '{trimmed_id}' is read-only and cannot be deleted"
    );
    let valid_id = validate_user_slug(trimmed_id)?;
    let path = profile_path(base, &valid_id);
    if path.is_file() {
        fs::remove_file(&path).with_context(|| format!("Deleting {}", path.display()))?;
    } else {
        bail!("Profile '{valid_id}' was not found");
    }
    if config.active_profile.as_deref() == Some(valid_id.as_str()) {
        let mut live = Config::load(base).unwrap_or_else(|_| config.clone());
        live.active_profile = None;
        let _ = live.save(base);
    }
    Ok(())
}

pub fn undo_last_switch(base: &Path, config: &Config) -> Result<ProfileApplyResult> {
    let undo_path = profile_path(base, UNDO_SNAPSHOT_ID);
    ensure!(undo_path.is_file(), "No previous profile switch to undo");
    let snapshot = read_profile_file(&undo_path)?;
    apply_snapshot(
        base,
        config,
        &snapshot,
        ActiveProfileUpdate::Restore(snapshot.active_profile.clone()),
    )
}

pub fn export_profile(base: &Path, id: &str, dest_path: &Path) -> Result<()> {
    let valid_id = validate_user_slug(id)?;
    let src = profile_path(base, &valid_id);
    ensure!(src.is_file(), "Profile '{valid_id}' was not found");
    let profile = read_profile_file(&src)?;
    write_profile_file(dest_path, &profile)
}

pub fn import_profile(base: &Path, src_path: &Path) -> Result<UserProfile> {
    ensure!(src_path.is_file(), "Import file does not exist");
    let mut profile = read_profile_file(src_path)?;
    let trimmed_name = profile.name.trim();
    ensure!(!trimmed_name.is_empty(), "Imported profile has an empty name");
    let desired_id = if validate_user_slug(&profile.id).is_ok() {
        profile.id.clone()
    } else {
        slugify_name(trimmed_name)
    };
    let id = deduplicate_slug(base, &desired_id);
    profile.is_built_in = false;
    profile.read_only = false;
    profile.active_profile = None;
    profile.id = id.clone();
    profile.schema_version = SCHEMA_VERSION;
    if profile.created_at.is_empty() {
        profile.created_at = now_timestamp();
    }
    profile.updated_at = now_timestamp();
    write_profile_file(&profile_path(base, &id), &profile)?;
    Ok(profile)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

    struct TempDir(PathBuf);
    impl TempDir {
        fn new(label: &str) -> Self {
            let n = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "dukkan-profiles-test-{}-{}-{}",
                std::process::id(),
                n,
                label
            ));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
        fn path(&self) -> &Path {
            &self.0
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn setup_config(base: &Path) -> Config {
        let data_dir = base.join("data");
        let game_dir = base.join("game");
        fs::create_dir_all(data_dir.join("7952987A")).unwrap();
        fs::create_dir_all(&game_dir).unwrap();
        fs::write(data_dir.join("7952987A").join("settings.ini"), "upscaler = dlss\n").unwrap();
        fs::write(data_dir.join("7952987A").join("menu_style.ini"), "style = dark\n").unwrap();
        fs::write(game_dir.join("bindings.ini"), "MoveForward = W\n").unwrap();

        let mut cfg = Config::initial(base);
        cfg.paths.data_dir = data_dir;
        cfg.paths.game_dir = game_dir;
        cfg.paths.cache_dir = base.join("cache-v06");
        cfg.update_channel = "experimental".into();
        cfg.auto_tuned_signature = "sig-original".into();
        cfg.launch.console = "series-x".into();
        cfg.launch.resolution = "2560x1440".into();
        cfg.save(base).unwrap();
        cfg
    }

    #[test]
    fn slug_validation_and_arabic_slugify() {
        assert!(validate_user_slug("my-profile_1").is_ok());
        assert!(validate_user_slug("").is_err());
        assert!(validate_user_slug(".").is_err());
        assert!(validate_user_slug("..").is_err());
        assert!(validate_user_slug("a/b").is_err());
        assert!(validate_user_slug("a\\b").is_err());
        assert!(validate_user_slug("Upper").is_err());
        assert!(validate_user_slug(UNDO_SNAPSHOT_ID).is_err());
        assert!(validate_user_slug(CHANNEL_BACKUP_ID).is_err());
        assert!(validate_user_slug(&"a".repeat(65)).is_err());

        let ar_slug = slugify_name("اعدادات الاداء العالي");
        assert!(validate_user_slug(&ar_slug).is_ok());
        assert!(ar_slug.starts_with("profile-"));
    }

    #[test]
    fn create_list_switch_undo_rename_delete_lifecycle() {
        let tmp = TempDir::new("lifecycle");
        let base = tmp.path();
        let cfg = setup_config(base);

        let p1 = save_profile(base, &cfg, "High Quality", None, true).unwrap();
        assert_eq!(p1.id, "high-quality");
        assert_eq!(p1.launcher.upscaler.as_deref(), Some("dlss"));
        assert!(p1.bindings_ini.is_some());

        let mut cfg2 = cfg.clone();
        cfg2.launch.console = "series-s".into();
        cfg2.launch.resolution = "1920x1080".into();
        cfg2.save(base).unwrap();
        fs::write(cfg2.paths.game_dir.join("bindings.ini"), "MoveForward = Up\n").unwrap();
        let p2 = save_profile(base, &cfg2, "Performance No Keys", None, false).unwrap();
        assert!(p2.bindings_ini.is_none());

        let listed = list_profiles(base, &cfg2).unwrap();
        let user_profiles: Vec<_> = listed
            .profiles
            .iter()
            .filter(|p| !is_locked_profile(&p.id))
            .collect();
        assert_eq!(user_profiles.len(), 2);
        assert!(!listed.has_undo_snapshot);

        // Apply p1 (with keybinds)
        let applied1 = apply_profile(base, &cfg2, &p1.id).unwrap();
        assert!(applied1.applied_keybinds);
        assert_eq!(
            fs::read_to_string(cfg2.paths.game_dir.join("bindings.ini")).unwrap(),
            "MoveForward = W\n"
        );
        let reloaded = Config::load(base).unwrap();
        assert_eq!(reloaded.active_profile.as_deref(), Some("high-quality"));
        assert_eq!(reloaded.auto_tune_mode, "profile");
        assert_eq!(reloaded.launch.console, "series-x");
        // Preserved protected fields
        assert_eq!(reloaded.paths.data_dir, cfg.paths.data_dir);
        assert_eq!(reloaded.update_channel, "experimental");
        assert_eq!(reloaded.auto_tuned_signature, "sig-original");

        // Undo restores series-s, Up keybind, and clears active_profile back to None
        let undone = undo_last_switch(base, &reloaded).unwrap();
        assert!(undone.applied_keybinds);
        let after_undo = Config::load(base).unwrap();
        assert_eq!(after_undo.launch.console, "series-s");
        assert!(after_undo.active_profile.is_none());
        assert_eq!(
            fs::read_to_string(cfg2.paths.game_dir.join("bindings.ini")).unwrap(),
            "MoveForward = Up\n"
        );

        // Apply p2 (without keybinds) leaves bindings untouched
        let applied2 = apply_profile(base, &after_undo, &p2.id).unwrap();
        assert!(!applied2.applied_keybinds);
        assert_eq!(
            fs::read_to_string(cfg2.paths.game_dir.join("bindings.ini")).unwrap(),
            "MoveForward = Up\n"
        );

        // Rename & delete
        let renamed = rename_profile(base, &p1.id, "Ultra Quality").unwrap();
        assert_eq!(renamed.name, "Ultra Quality");
        delete_profile(base, &after_undo, &p2.id).unwrap();
        assert_eq!(
            list_profiles(base, &after_undo)
                .unwrap()
                .profiles
                .iter()
                .filter(|p| !is_locked_profile(&p.id))
                .count(),
            1
        );
    }

    #[test]
    fn export_import_and_oversized_rejection() {
        let tmp = TempDir::new("export-import");
        let base = tmp.path();
        let cfg = setup_config(base);

        let p = save_profile(base, &cfg, "Daily", None, true).unwrap();
        let export_file = base.join("daily-export.json");
        export_profile(base, &p.id, &export_file).unwrap();

        let imported = import_profile(base, &export_file).unwrap();
        assert_eq!(imported.id, "daily-2");
        assert_eq!(imported.name, "Daily");

        // Importing a profile whose ID collides with a built-in or legacy ID deduplicates
        let _ = list_profiles(base, &cfg).unwrap();
        let colliding = base.join("colliding.json");
        let mut fake_builtin = p.clone();
        fake_builtin.id = OPTIMIZED_RTX_20_30_ID.into();
        write_profile_file(&colliding, &fake_builtin).unwrap();
        let deduped = import_profile(base, &colliding).unwrap();
        assert_eq!(deduped.id, "optimized-rtx-20-30-2");
        assert!(!deduped.is_built_in);
        assert!(!deduped.read_only);

        let legacy_colliding = base.join("legacy-colliding.json");
        fake_builtin.id = LEGACY_OPTIMIZED_PROFILE_ID.into();
        write_profile_file(&legacy_colliding, &fake_builtin).unwrap();
        let deduped_legacy = import_profile(base, &legacy_colliding).unwrap();
        assert_eq!(deduped_legacy.id, "optimized-2");

        let big_file = base.join("oversized.json");
        fs::write(&big_file, vec![b' '; (MAX_IMPORT_BYTES + 1) as usize]).unwrap();
        assert!(import_profile(base, &big_file).is_err());
    }

    #[test]
    fn channel_backup_writes_reserved_snapshot_excluded_from_list() {
        let tmp = TempDir::new("channel-backup");
        let base = tmp.path();
        let cfg = setup_config(base);
        backup_for_channel_switch(base, &cfg).unwrap();
        assert!(profile_path(base, CHANNEL_BACKUP_ID).is_file());
        let listed = list_profiles(base, &cfg).unwrap();
        assert!(listed.profiles.iter().all(|p| p.id != CHANNEL_BACKUP_ID));
        assert_eq!(listed.profiles.len(), 2);
        assert!(listed.profiles.iter().any(|p| p.id == OPTIMIZED_RTX_20_30_ID));
        assert!(listed.profiles.iter().any(|p| p.id == OPTIMIZED_RTX_40_50_ID));
    }

    #[test]
    fn dual_optimized_profiles_seed_repair_retire_legacy_and_are_read_only() {
        let tmp = TempDir::new("optimized-dual");
        let base = tmp.path();
        let cfg = setup_config(base);

        // Pre-populate legacy tombstone and legacy optimized.json
        let dir = profiles_dir(base);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(OPTIMIZED_DELETED_TOMBSTONE), b"1").unwrap();
        fs::write(profile_path(base, LEGACY_OPTIMIZED_PROFILE_ID), b"{}").unwrap();
        // Pre-populate drifted/polluted optimized-rtx-20-30.json
        fs::write(profile_path(base, OPTIMIZED_RTX_20_30_ID), b"{bad json").unwrap();

        let listed = list_profiles(base, &cfg).unwrap();
        assert_eq!(listed.profiles.len(), 2);
        assert!(!dir.join(OPTIMIZED_DELETED_TOMBSTONE).exists());
        assert!(!profile_path(base, LEGACY_OPTIMIZED_PROFILE_ID).exists());

        let p2030 = listed
            .profiles
            .iter()
            .find(|p| p.id == OPTIMIZED_RTX_20_30_ID)
            .unwrap();
        let p4050 = listed
            .profiles
            .iter()
            .find(|p| p.id == OPTIMIZED_RTX_40_50_ID)
            .unwrap();
        assert!(p2030.is_built_in && p2030.read_only);
        assert!(p4050.is_built_in && p4050.read_only);
        assert_eq!(p2030.launcher.frame_generator.as_deref(), Some("xess"));
        assert_eq!(p4050.launcher.frame_generator.as_deref(), Some("mvfg"));
        assert_eq!(p2030.launcher.auto_tune_mode.as_deref(), Some("profile"));
        assert_eq!(p4050.launcher.auto_tune_mode.as_deref(), Some("profile"));

        // Verify ONLY frame_generator differs between settings_ini payloads
        let ini_2030 = p2030.settings_ini.as_deref().unwrap();
        let ini_4050 = p4050.settings_ini.as_deref().unwrap();
        assert_eq!(
            ini_2030.replace("frame_generator = xess", "frame_generator = mvfg"),
            ini_4050
        );

        // Read-only rejection (case-insensitive)
        assert!(save_profile(base, &cfg, "Hack", Some(OPTIMIZED_RTX_20_30_ID), false).is_err());
        assert!(save_profile(base, &cfg, "Hack", Some("OPTIMIZED-RTX-40-50"), false).is_err());
        assert!(save_profile(base, &cfg, "Hack", Some("Optimized"), false).is_err());
        assert!(rename_profile(base, OPTIMIZED_RTX_20_30_ID, "New Name").is_err());
        assert!(rename_profile(base, "OPTIMIZED-RTX-40-50", "New Name").is_err());
        assert!(delete_profile(base, &cfg, OPTIMIZED_RTX_20_30_ID).is_err());
        assert!(delete_profile(base, &cfg, "OPTIMIZED-RTX-40-50").is_err());
        assert!(delete_profile(base, &cfg, "optimized").is_err());
    }

    #[test]
    fn remap_legacy_active_profile_selects_gpu_tier() {
        let mut cfg = Config::default();
        cfg.active_profile = Some("optimized".into());
        assert!(remap_legacy_active_profile(&mut cfg, Some("NVIDIA GeForce RTX 4070 Ti")));
        assert_eq!(cfg.active_profile.as_deref(), Some(OPTIMIZED_RTX_40_50_ID));
        assert_eq!(cfg.auto_tune_mode, "profile");

        cfg.active_profile = Some("Optimized".into());
        assert!(remap_legacy_active_profile(&mut cfg, Some("NVIDIA GeForce RTX 3060")));
        assert_eq!(cfg.active_profile.as_deref(), Some(OPTIMIZED_RTX_20_30_ID));
        assert_eq!(cfg.auto_tune_mode, "profile");

        cfg.active_profile = Some("custom-user".into());
        assert!(!remap_legacy_active_profile(&mut cfg, Some("NVIDIA GeForce RTX 5090")));
        assert_eq!(cfg.active_profile.as_deref(), Some("custom-user"));
    }

    #[test]
    fn apply_optimized_merges_ini_preserves_forbidden_keys_and_undoes_active_profile() {
        let tmp = TempDir::new("optimized-apply");
        let base = tmp.path();
        let mut cfg = setup_config(base);
        cfg.launch.subrender_workers = 0;
        cfg.launch.async_compute = true;
        cfg.launch.use_mfg_unlocker = true;
        cfg.launch.dlss_int8 = "auto-performance".into();
        cfg.arabic_mode = "full".into();
        cfg.arabic_font = "tahoma".into();
        cfg.simple_mode = true;
        cfg.theme.preset = "vice-dusk".into();
        cfg.auto_tune_mode = "dukkan-enhanced".into();
        cfg.active_profile = Some("previous-custom".into());
        cfg.save(base).unwrap();

        let ini_path = settings::path(&cfg.paths.data_dir);
        fs::write(
            &ini_path,
            "[picture]\nlanguage = ar\noverlay_style = mini\nhdr = on\nframe_rate = 60\n",
        )
        .unwrap();
        fs::write(cfg.paths.game_dir.join("bindings.ini"), "Jump = Space\n").unwrap();

        let _ = list_profiles(base, &cfg).unwrap();
        let applied = apply_profile(base, &cfg, OPTIMIZED_RTX_20_30_ID).unwrap();
        assert!(!applied.applied_keybinds);

        let after = Config::load(base).unwrap();
        assert_eq!(after.active_profile.as_deref(), Some(OPTIMIZED_RTX_20_30_ID));
        assert_eq!(after.auto_tune_mode, "profile");
        assert_eq!(after.launch.console, "series-s");
        assert_eq!(after.launch.resolution, "1920x1080");
        assert_eq!(after.launch.frame_generator, "xess");
        assert_eq!(after.launch.subrender_workers, 8);
        assert!(!after.launch.async_compute);
        assert!(after.launch.use_mfg_unlocker);
        assert_eq!(after.launch.dlss_int8, "auto-performance");
        assert_eq!(after.arabic_mode, "full");
        assert_eq!(after.arabic_font, "tahoma");
        assert!(after.simple_mode);
        assert_eq!(after.theme.preset, "vice-dusk");

        let merged_ini = fs::read_to_string(&ini_path).unwrap();
        assert!(merged_ini.contains("language = ar"));
        assert!(merged_ini.contains("overlay_style = mini"));
        assert!(merged_ini.contains("hdr = on"));
        assert!(merged_ini.contains("frame_rate = 40"));
        assert!(merged_ini.contains("frame_generator = xess"));
        assert!(merged_ini.contains("[untested]"));
        assert!(merged_ini.contains("small_cull_threshold = 4"));
        assert!(merged_ini.contains("bvh_quality = low"));
        assert_eq!(
            fs::read_to_string(cfg.paths.game_dir.join("bindings.ini")).unwrap(),
            "Jump = Space\n"
        );

        let _ = undo_last_switch(base, &after).unwrap();
        let restored = Config::load(base).unwrap();
        assert_eq!(restored.active_profile.as_deref(), Some("previous-custom"));
        assert_eq!(restored.auto_tune_mode, "dukkan-enhanced");
        assert_eq!(restored.launch.console, "series-x");
        assert_eq!(restored.launch.subrender_workers, 0);
        assert!(restored.launch.async_compute);
        let restored_ini = fs::read_to_string(&ini_path).unwrap();
        assert!(restored_ini.contains("frame_rate = 60"));
        assert!(restored_ini.contains("language = ar"));
    }
}
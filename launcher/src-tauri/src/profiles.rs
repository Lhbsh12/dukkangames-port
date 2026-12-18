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
    dukkan_config,
    settings,
};

pub const SCHEMA_VERSION: u32 = 1;
pub const MAX_IMPORT_BYTES: u64 = 512 * 1024;
pub const MAX_SLUG_LEN: usize = 64;
pub const UNDO_SNAPSHOT_ID: &str = "_last-before-switch";
pub const CHANNEL_BACKUP_ID: &str = "_last-before-channel-switch";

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
    pub console: String,
    pub resolution: String,
    pub upscaler: Option<String>,
    pub dlss_preset: String,
    pub dlss_int8: String,
    pub rt: String,
    pub frame_generator: String,
    pub use_mfg_unlocker: bool,
    pub simple_mode: bool,
    pub auto_tune_mode: String,
    pub arabic_mode: String,
    pub arabic_font: String,
    pub theme: Option<Theme>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

impl ProfileLauncherSettings {
    pub fn from_config(config: &Config, settings_ini: Option<&str>) -> Self {
        let upscaler = settings_ini.and_then(|text| {
            settings::parse(text).get("upscaler").cloned()
        });
        Self {
            console: config.launch.console.clone(),
            resolution: config.launch.resolution.clone(),
            upscaler,
            dlss_preset: config.launch.dlss_preset.clone(),
            dlss_int8: config.launch.dlss_int8.clone(),
            rt: config.launch.rt.clone(),
            frame_generator: config.launch.frame_generator.clone(),
            use_mfg_unlocker: config.launch.use_mfg_unlocker,
            simple_mode: config.simple_mode,
            auto_tune_mode: config.auto_tune_mode.clone(),
            arabic_mode: config.arabic_mode.clone(),
            arabic_font: config.arabic_font.clone(),
            theme: Some(config.theme.clone()),
            extra: BTreeMap::new(),
        }
    }

    pub fn merge_into(&self, config: &mut Config) {
        if !self.console.is_empty() {
            config.launch.console = self.console.clone();
        }
        if !self.resolution.is_empty() {
            config.launch.resolution = self.resolution.clone();
        }
        if !self.dlss_preset.is_empty() {
            config.launch.dlss_preset = self.dlss_preset.clone();
        }
        if !self.dlss_int8.is_empty() {
            config.launch.dlss_int8 = self.dlss_int8.clone();
        }
        if !self.rt.is_empty() {
            config.launch.rt = self.rt.clone();
        }
        if !self.frame_generator.is_empty() {
            config.launch.frame_generator = self.frame_generator.clone();
        }
        config.launch.use_mfg_unlocker = self.use_mfg_unlocker;
        config.simple_mode = self.simple_mode;
        if !self.auto_tune_mode.is_empty() {
            config.auto_tune_mode = self.auto_tune_mode.clone();
        }
        if !self.arabic_mode.is_empty() {
            config.arabic_mode = self.arabic_mode.clone();
        }
        if !self.arabic_font.is_empty() {
            config.arabic_font = self.arabic_font.clone();
        }
        if let Some(theme) = &self.theme {
            config.theme = theme.clone();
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

fn is_reserved_slug(id: &str) -> bool {
    id == UNDO_SNAPSHOT_ID || id == CHANNEL_BACKUP_ID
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
    let parent = path
        .parent()
        .context("Profile path has no parent directory")?;
    fs::create_dir_all(parent).with_context(|| format!("Creating {}", parent.display()))?;
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, bytes).with_context(|| format!("Writing {}", tmp.display()))?;
    if fs::rename(&tmp, path).is_err() {
        if path.exists() {
            let _ = fs::remove_file(path);
        }
        fs::rename(&tmp, path)
            .with_context(|| format!("Renaming {} to {}", tmp.display(), path.display()))?;
    }
    Ok(())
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
        read_optional_utf8(&settings::path(data_dir))
    } else {
        None
    };
    let menu_style_ini = if !data_dir.as_os_str().is_empty() {
        read_optional_utf8(&data_dir.join("7952987A").join("menu_style.ini"))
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
    let dukkan = dukkan_config::load_default();
    let app_prefs = Some(ProfileAppPrefs {
        language: Some(dukkan.language),
        audio_muted: Some(dukkan.audio_muted),
    });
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
        launcher,
        settings_ini,
        menu_style_ini,
        bindings_ini,
        app_prefs,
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
    if !profile_path(base, desired_id).is_file() {
        return desired_id.to_owned();
    }
    let mut suffix = 2u32;
    loop {
        let suffix_str = format!("-{suffix}");
        let max_base = MAX_SLUG_LEN.saturating_sub(suffix_str.len());
        let candidate = format!("{}{}", &desired_id[..desired_id.len().min(max_base)], suffix_str);
        if !profile_path(base, &candidate).is_file() {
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
        Some(raw) if !raw.trim().is_empty() => validate_user_slug(raw)?,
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

fn apply_snapshot(
    base: &Path,
    config: &Config,
    profile: &UserProfile,
    set_active: bool,
) -> Result<ProfileApplyResult> {
    let mut live = Config::load(base).unwrap_or_else(|_| config.clone());
    profile.launcher.merge_into(&mut live);
    if set_active {
        live.active_profile = Some(profile.id.clone());
    }
    live.save(base)?;

    let mut warnings = Vec::new();
    let data_dir = &live.paths.data_dir;
    if !data_dir.as_os_str().is_empty() {
        if let Some(ini) = &profile.settings_ini {
            let target = settings::path(data_dir);
            if let Err(err) = atomic_write_bytes(&target, ini.as_bytes()) {
                warnings.push(format!("Could not write settings.ini: {err}"));
            }
        }
        if let Some(menu) = &profile.menu_style_ini {
            let target = data_dir.join("7952987A").join("menu_style.ini");
            if let Err(err) = atomic_write_bytes(&target, menu.as_bytes()) {
                warnings.push(format!("Could not write menu_style.ini: {err}"));
            }
        }
    } else if profile.settings_ini.is_some() || profile.menu_style_ini.is_some() {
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

    if let Some(prefs) = &profile.app_prefs
        && (!cfg!(test) || std::env::var_os("DUKKAN_PORT_CONFIG").is_some())
    {
        if let Some(lang) = &prefs.language {
            let _ = dukkan_config::update_language_default(lang);
        }
        if let Some(muted) = prefs.audio_muted {
            let _ = dukkan_config::update_audio_muted_default(muted);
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
    let undo = capture_profile(
        base,
        &live,
        UNDO_SNAPSHOT_ID.into(),
        "Before last profile switch".into(),
        now_timestamp(),
        true,
    );
    write_profile_file(&profile_path(base, UNDO_SNAPSHOT_ID), &undo)?;

    apply_snapshot(base, &live, &target, true)
}

pub fn rename_profile(base: &Path, id: &str, new_name: &str) -> Result<UserProfile> {
    let valid_id = validate_user_slug(id)?;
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
    let valid_id = validate_user_slug(id)?;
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
    apply_snapshot(base, config, &snapshot, false)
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
        assert_eq!(listed.profiles.len(), 2);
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
        assert_eq!(reloaded.launch.console, "series-x");
        // Preserved protected fields
        assert_eq!(reloaded.paths.data_dir, cfg.paths.data_dir);
        assert_eq!(reloaded.update_channel, "experimental");
        assert_eq!(reloaded.auto_tuned_signature, "sig-original");

        // Undo restores series-s & Up keybind
        let undone = undo_last_switch(base, &reloaded).unwrap();
        assert!(undone.applied_keybinds);
        let after_undo = Config::load(base).unwrap();
        assert_eq!(after_undo.launch.console, "series-s");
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
        assert_eq!(list_profiles(base, &after_undo).unwrap().profiles.len(), 1);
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
        assert!(listed.profiles.is_empty());
    }
}
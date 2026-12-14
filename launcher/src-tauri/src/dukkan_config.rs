use std::{
    env, fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::settings;

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct DukkanConfig {
    pub language: String,
    pub game_path: String,
}

impl Default for DukkanConfig {
    fn default() -> Self {
        Self {
            language: "en".to_owned(),
            game_path: String::new(),
        }
    }
}

pub fn normalize_language(raw: &str) -> String {
    let lower = raw.trim().to_ascii_lowercase();
    if lower.starts_with("ar") {
        "ar".to_owned()
    } else {
        "en".to_owned()
    }
}

pub fn default_config_path() -> Option<PathBuf> {
    if let Some(override_path) = env::var_os("DUKKAN_PORT_CONFIG")
        .or_else(|| env::var_os("DUKKAN_WHISKEY_CONFIG"))
        .filter(|v| !v.is_empty())
    {
        return Some(PathBuf::from(override_path));
    }
    env::var_os("LOCALAPPDATA")
        .filter(|v| !v.is_empty())
        .map(|base| {
            PathBuf::from(base)
                .join("DukkanGames")
                .join("Port")
                .join("config.json")
        })
}

fn legacy_whiskey_config_path() -> Option<PathBuf> {
    env::var_os("LOCALAPPDATA")
        .filter(|v| !v.is_empty())
        .map(|base| {
            PathBuf::from(base)
                .join("DukkanGames")
                .join("Whiskey")
                .join("config.json")
        })
}

pub fn load_from_path(path: &Path) -> Result<DukkanConfig> {
    match fs::read(path) {
        Ok(bytes) => {
            let mut parsed: DukkanConfig = serde_json::from_slice(&bytes)
                .with_context(|| format!("Parsing {}", path.display()))?;
            parsed.language = normalize_language(&parsed.language);
            Ok(parsed)
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(DukkanConfig::default()),
        Err(err) => Err(err).with_context(|| format!("Reading {}", path.display())),
    }
}

pub fn save_to_path(path: &Path, cfg: &DukkanConfig) -> Result<()> {
    let normalized = DukkanConfig {
        language: normalize_language(&cfg.language),
        game_path: cfg.game_path.clone(),
    };
    let mut bytes = serde_json::to_vec_pretty(&normalized)?;
    bytes.push(b'\n');
    settings::atomic_write(path, &bytes)
}

fn effective_legacy_config_path() -> Option<PathBuf> {
    if env::var_os("DUKKAN_PORT_CONFIG").is_none()
        && env::var_os("DUKKAN_WHISKEY_CONFIG").is_none()
    {
        legacy_whiskey_config_path()
    } else {
        None
    }
}

fn load_from_paths(primary: Option<&Path>, legacy: Option<&Path>) -> DukkanConfig {
    if let Some(path) = primary {
        if path.is_file()
            && let Ok(mut cfg) = load_from_path(path)
        {
            if cfg.game_path.trim().is_empty()
                && let Some(legacy_path) = legacy.filter(|p| p.is_file())
                && let Ok(legacy_cfg) = load_from_path(legacy_path)
                && !legacy_cfg.game_path.trim().is_empty()
            {
                cfg.game_path = legacy_cfg.game_path;
            }
            return cfg;
        }
        // Seamless one-way read fallback from legacy DukkanGames\Whiskey\config.json
        if let Some(legacy_path) = legacy.filter(|p| p.is_file())
            && let Ok(cfg) = load_from_path(legacy_path)
        {
            return cfg;
        }
    }
    DukkanConfig::default()
}

pub fn load_default() -> DukkanConfig {
    load_from_paths(
        default_config_path().as_deref(),
        effective_legacy_config_path().as_deref(),
    )
}

pub fn saved_language_default() -> Option<String> {
    let primary = default_config_path();
    let legacy = effective_legacy_config_path();
    if let Some(path) = primary.as_deref()
        && path.is_file()
        && let Ok(cfg) = load_from_path(path)
    {
        return Some(cfg.language);
    }
    if let Some(path) = legacy.as_deref()
        && path.is_file()
        && let Ok(cfg) = load_from_path(path)
    {
        return Some(cfg.language);
    }
    None
}

fn load_or_init_for_update(primary: &Path, legacy: Option<&Path>) -> Result<DukkanConfig> {
    if primary.is_file() {
        let mut cfg = load_from_path(primary)?;
        if cfg.game_path.trim().is_empty()
            && let Some(legacy_path) = legacy.filter(|p| p.is_file())
            && let Ok(legacy_cfg) = load_from_path(legacy_path)
            && !legacy_cfg.game_path.trim().is_empty()
        {
            cfg.game_path = legacy_cfg.game_path;
        }
        return Ok(cfg);
    }
    if let Some(legacy_path) = legacy.filter(|p| p.is_file())
        && let Ok(cfg) = load_from_path(legacy_path)
    {
        return Ok(cfg);
    }
    Ok(DukkanConfig::default())
}

fn update_language_at(primary: Option<&Path>, legacy: Option<&Path>, lang: &str) -> Result<String> {
    let normalized = normalize_language(lang);
    if let Some(path) = primary {
        let mut cfg = load_or_init_for_update(path, legacy)?;
        cfg.language = normalized.clone();
        save_to_path(path, &cfg)?;
    }
    Ok(normalized)
}

pub fn update_language_default(lang: &str) -> Result<String> {
    update_language_at(
        default_config_path().as_deref(),
        effective_legacy_config_path().as_deref(),
        lang,
    )
}

fn sync_game_path_at(primary: Option<&Path>, legacy: Option<&Path>, game_dir: &Path) -> Result<()> {
    if game_dir.as_os_str().is_empty() {
        return Ok(());
    }
    if let Some(path) = primary {
        let mut cfg = load_or_init_for_update(path, legacy)?;
        let next = game_dir.to_string_lossy().into_owned();
        if cfg.game_path != next || !path.is_file() {
            cfg.game_path = next;
            save_to_path(path, &cfg)?;
        }
    }
    Ok(())
}

pub fn sync_game_path_default(game_dir: &Path) -> Result<()> {
    sync_game_path_at(
        default_config_path().as_deref(),
        effective_legacy_config_path().as_deref(),
        game_dir,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_dukkan_config_with_language_normalization() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("DukkanGames").join("Port").join("config.json");

        // Missing file defaults cleanly
        let initial = load_from_path(&path).unwrap();
        assert_eq!(initial.language, "en");
        assert_eq!(initial.game_path, "");

        // Setup wizard writes ar + gamePath
        save_to_path(
            &path,
            &DukkanConfig {
                language: "ar-JO".into(),
                game_path: r"C:\Games\DukkanTitle".into(),
            },
        )
        .unwrap();

        let loaded = load_from_path(&path).unwrap();
        assert_eq!(loaded.language, "ar");
        assert_eq!(loaded.game_path, r"C:\Games\DukkanTitle");
    }

    #[test]
    fn updating_language_preserves_existing_game_path() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        save_to_path(
            &path,
            &DukkanConfig {
                language: "ar".into(),
                game_path: r"D:\Games\MyFolder".into(),
            },
        )
        .unwrap();

        let mut cfg = load_from_path(&path).unwrap();
        cfg.language = normalize_language("EN");
        save_to_path(&path, &cfg).unwrap();

        let reloaded = load_from_path(&path).unwrap();
        assert_eq!(reloaded.language, "en");
        assert_eq!(reloaded.game_path, r"D:\Games\MyFolder");
    }

    #[test]
    fn toggling_language_after_legacy_whiskey_migration_preserves_game_path() {
        let dir = tempfile::tempdir().unwrap();
        let legacy = dir
            .path()
            .join("DukkanGames")
            .join("Whiskey")
            .join("config.json");
        let primary = dir
            .path()
            .join("DukkanGames")
            .join("Port")
            .join("config.json");

        save_to_path(
            &legacy,
            &DukkanConfig {
                language: "en".into(),
                game_path: r"E:\Games\LegacyMigratedTitle".into(),
            },
        )
        .unwrap();
        assert!(!primary.exists());

        let updated_lang = update_language_at(Some(&primary), Some(&legacy), "ar").unwrap();
        assert_eq!(updated_lang, "ar");
        assert!(primary.is_file());

        let migrated = load_from_path(&primary).unwrap();
        assert_eq!(migrated.language, "ar");
        assert_eq!(migrated.game_path, r"E:\Games\LegacyMigratedTitle");

        // Also verify syncing game_path from legacy preserves language
        let primary2 = dir
            .path()
            .join("DukkanGames")
            .join("Port2")
            .join("config.json");
        save_to_path(
            &legacy,
            &DukkanConfig {
                language: "ar".into(),
                game_path: r"E:\Games\Old".into(),
            },
        )
        .unwrap();
        sync_game_path_at(Some(&primary2), Some(&legacy), Path::new(r"F:\Games\New")).unwrap();
        let migrated2 = load_from_path(&primary2).unwrap();
        assert_eq!(migrated2.language, "ar");
        assert_eq!(migrated2.game_path, r"F:\Games\New");

        // Partial migration: primary exists with empty gamePath -> inherits legacy gamePath
        let primary3 = dir
            .path()
            .join("DukkanGames")
            .join("Port3")
            .join("config.json");
        save_to_path(
            &primary3,
            &DukkanConfig {
                language: "en".into(),
                game_path: String::new(),
            },
        )
        .unwrap();
        let merged = load_from_paths(Some(&primary3), Some(&legacy));
        assert_eq!(merged.language, "en");
        assert_eq!(merged.game_path, r"E:\Games\Old");
    }
}

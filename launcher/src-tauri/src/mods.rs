//! Tauri commands for the Launcher's Mods tab, backed by `larp-modman`.
//!
//! Operates on `<engine_dir>\mods\` beside `DukkanGamesEngine.exe`. Active
//! Arabic localization DLLs (`gta6_arabic_fr.dll`, `gta6_arabic_subs.dll`) are
//! exposed read-only with `managedBy: "arabic_localization"` and every
//! mutating operation refuses them with `PermissionDenied`.

use std::{
    io,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};
use serde::Serialize;

use crate::{config::Config, process};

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
    pub managed_by: Option<&'static str>,
}

fn mods_dir(config: &Config) -> Result<PathBuf> {
    if !config.paths.mods_dir.as_os_str().is_empty() {
        return Ok(config.paths.mods_dir.clone());
    }
    Ok(process::runtime_dir(&config.paths.larp_exe)?.join("mods"))
}

const COMPANIONS_STASH_DIR: &str = ".companions";

struct StandardCompanionSpec {
    mod_name: &'static str,
    companion_dir: &'static str,
    /// Relative paths (DLLs or profile data) that must only sit in `mods\` while `mod_name` is enabled.
    runtime_files: &'static [&'static str],
    /// Config files copied once on enable if missing (preserving user edits).
    seed_files: &'static [&'static str],
}

const STANDARD_COMPANIONS: &[StandardCompanionSpec] = &[
    StandardCompanionSpec {
        mod_name: "xinput1_4.dll",
        companion_dir: "vise-host",
        runtime_files: &[
            "ViceHook.dll",
            "vise_core.dll",
            "profiles/1.0.2.1.json",
            "profiles/natives.1.0.2.1.json",
        ],
        seed_files: &["vise.ini"],
    },
    StandardCompanionSpec {
        mod_name: "NativeFirstPerson.asi",
        companion_dir: "native-first-person",
        runtime_files: &[],
        seed_files: &["NativeFirstPerson.ini"],
    },
    StandardCompanionSpec {
        mod_name: "vise-menu.asi",
        companion_dir: "vise-menu",
        runtime_files: &[],
        seed_files: &["locales/ar.json"],
    },
    StandardCompanionSpec {
        mod_name: "MangoMenu.asi",
        companion_dir: "mango-menu",
        runtime_files: &[],
        seed_files: &[],
    },
];

const EXCLUSIVE_MOD_MENUS: &[&str] = &["vise-menu.asi", "MangoMenu.asi"];

fn exclusive_peers(name: &str) -> Vec<&'static str> {
    if !EXCLUSIVE_MOD_MENUS
        .iter()
        .any(|entry| entry.eq_ignore_ascii_case(name))
    {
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

fn copy_dir_missing_files(src_dir: &Path, dst_dir: &Path) -> io::Result<()> {
    if !src_dir.is_dir() {
        return Ok(());
    }
    for entry in std::fs::read_dir(src_dir)? {
        let entry = entry?;
        let src_path = entry.path();
        if std::fs::symlink_metadata(&src_path)?
            .file_type()
            .is_symlink()
        {
            continue;
        }
        let dst_path = dst_dir.join(entry.file_name());
        if src_path.is_dir() {
            copy_dir_missing_files(&src_path, &dst_path)?;
        } else if src_path.is_file() && !dst_path.exists() {
            copy_file_atomic(&src_path, &dst_path)?;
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
    if let Some(parent) = dst.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp_name = format!(
        "{}.part",
        dst.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "companion".into())
    );
    let tmp = dst.with_file_name(tmp_name);
    std::fs::copy(src, &tmp)?;
    if let Err(err) = std::fs::rename(&tmp, dst) {
        let _ = std::fs::remove_file(&tmp);
        return Err(err);
    }
    Ok(())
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
    if spec.runtime_files.is_empty() && spec.seed_files.is_empty() && master.is_dir() {
        copy_dir_missing_files(&master, dir)?;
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
            if let Some(parent) = active.parent() {
                if parent != dir {
                    let _ = std::fs::remove_dir(parent);
                }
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
    if spec.runtime_files.is_empty() && spec.seed_files.is_empty() && master.is_dir() {
        copy_dir_missing_files(&master, dir)?;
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

fn snapshot(dir: PathBuf) -> Result<ModList> {
    let mods = larp_modman::list(&dir)
        .with_context(|| format!("Reading {}", dir.display()))?
        .into_iter()
        .map(|entry| ModRow {
            kind: entry.kind.as_str(),
            name: entry.name,
            path: entry.path,
            size: entry.size,
            enabled: entry.enabled,
            position: entry.position,
            managed_by: entry.managed_by.map(larp_modman::ManagedOwner::as_str),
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
                let is_exclusive = EXCLUSIVE_MOD_MENUS
                    .iter()
                    .any(|entry| entry.eq_ignore_ascii_case(&m.name));
                if is_exclusive {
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
        }
        snapshot(dir)
    })())
}

#[tauri::command]
pub fn mods_enable(config: Config, name: String) -> Reply<ModList> {
    reply((|| {
        let dir = mods_dir(&config)?;
        let presets = standard_mods_dir(&config)?;
        let existing = larp_modman::list(&dir)?;
        let was_enabled = existing
            .iter()
            .any(|m| m.managed_by.is_none() && m.name.eq_ignore_ascii_case(&name) && m.enabled);
        let enabled_ok = if !was_enabled {
            larp_modman::enable(&dir, &name)?;
            vec![name.clone()]
        } else {
            Vec::new()
        };
        let mut newly_synced: Vec<String> = Vec::new();
        if let Err(err) = sync_companions_on_enable(&dir, &presets, &name) {
            rollback_enabled(&dir, &enabled_ok, &newly_synced, &[]);
            return Err(anyhow::Error::new(err)
                .context(format!("Syncing companions for {name}")));
        }
        if !was_enabled {
            newly_synced.push(name.clone());
        }
        crate::arabic_mod::sync_mod_locales_for_mode(
            &dir,
            crate::arabic_mod::is_full_arabic_active(&dir),
        );
        if let Err(err) = disable_exclusive_peers(&dir, &name) {
            rollback_enabled(&dir, &enabled_ok, &newly_synced, &[]);
            return Err(anyhow::Error::new(err)
                .context(format!("Disabling conflicting mod menu for {name}")));
        }
        snapshot(dir)
    })())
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
        for name in effective {
            let was_enabled = existing
                .iter()
                .any(|m| m.managed_by.is_none() && m.name.eq_ignore_ascii_case(name) && m.enabled);
            if !was_enabled {
                if let Err(err) = larp_modman::enable(&dir, name) {
                    rollback_enabled(&dir, &enabled_ok, &newly_synced, &disabled_peers);
                    return Err(anyhow::Error::new(err).context(format!("Enabling {name}")));
                }
                enabled_ok.push(name.clone());
            }
            if let Err(err) = sync_companions_on_enable(&dir, &presets, name) {
                rollback_enabled(&dir, &enabled_ok, &newly_synced, &disabled_peers);
                return Err(anyhow::Error::new(err)
                    .context(format!("Syncing companions for {name}")));
            }
            if !was_enabled {
                newly_synced.push(name.clone());
            }
            crate::arabic_mod::sync_mod_locales_for_mode(
                &dir,
                crate::arabic_mod::is_full_arabic_active(&dir),
            );
            match disable_exclusive_peers(&dir, name) {
                Ok(peers) => disabled_peers.extend(peers),
                Err(err) => {
                    rollback_enabled(&dir, &enabled_ok, &newly_synced, &disabled_peers);
                    return Err(anyhow::Error::new(err)
                        .context(format!("Disabling conflicting mod menu for {name}")));
                }
            }
        }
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
            if path.is_file() && larp_modman::mod_kind(&path).is_some() {
                if let Some(name) = path.file_name() {
                    names.push(name.to_string_lossy().into_owned());
                }
            }
        }
        names.sort_by_key(|n| n.to_ascii_lowercase());
        Ok(names)
    })())
}

#[tauri::command]
pub fn mods_restore_standard_mod(config: Config, name: String) -> Reply<ModList> {
    reply((|| {
        let dir = mods_dir(&config)?;
        let presets = standard_mods_dir(&config)?;
        let Some(payload) = find_standard_payload(&presets, &name)? else {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!("Standard mod payload not found for {name}"),
            )
            .into());
        };
        let file_name = payload
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| name.clone());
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
            crate::arabic_mod::is_full_arabic_active(&dir),
        );
        snapshot(dir)
    })())
}

#[tauri::command]
pub fn mods_disable(config: Config, name: String) -> Reply<ModList> {
    reply(change(&config, |dir| {
        larp_modman::disable(dir, &name)?;
        stash_companions_on_disable(dir, &name)
    }))
}

#[tauri::command]
pub fn mods_disable_many(config: Config, names: Vec<String>) -> Reply<ModList> {
    reply(change(&config, |dir| {
        let existing = larp_modman::list(dir)?;
        for name in &names {
            if existing
                .iter()
                .any(|m| m.managed_by.is_none() && m.name.eq_ignore_ascii_case(name) && m.enabled)
            {
                larp_modman::disable(dir, name)?;
            }
            stash_companions_on_disable(dir, name)?;
        }
        Ok(())
    }))
}

#[tauri::command]
pub fn mods_remove(config: Config, name: String) -> Reply<ModList> {
    reply(change(&config, |dir| {
        larp_modman::remove(dir, &name)?;
        stash_companions_on_disable(dir, &name)
    }))
}

#[tauri::command]
pub fn mods_remove_with_dependents(
    config: Config,
    name: String,
    dependents: Vec<String>,
) -> Reply<ModList> {
    reply((|| {
        let dir = mods_dir(&config)?;
        let presets = standard_mods_dir(&config)?;
        let existing = larp_modman::list(&dir)?;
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
                if let Err(err) = larp_modman::disable(&dir, dep) {
                    rollback(&dir, &disabled_deps, &stashed_deps);
                    return Err(anyhow::Error::new(err).context(format!("Disabling {dep}")));
                }
                disabled_deps.push(dep.clone());
            }
            if let Err(err) = stash_companions_on_disable(&dir, dep) {
                rollback(&dir, &disabled_deps, &stashed_deps);
                return Err(anyhow::Error::new(err)
                    .context(format!("Stashing companions for {dep}")));
            }
            stashed_deps.push(dep.clone());
        }

        if let Err(err) = larp_modman::remove(&dir, &name) {
            rollback(&dir, &disabled_deps, &stashed_deps);
            return Err(anyhow::Error::new(err).context(format!("Removing {name}")));
        }
        stash_companions_on_disable(&dir, &name)?;
        snapshot(dir)
    })())
}

#[tauri::command]
pub fn mods_add(config: Config, source: PathBuf, overwrite: bool) -> Reply<ModList> {
    reply(change(&config, |dir| {
        if source
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("zip"))
        {
            add_zip_package(dir, &source, overwrite)
        } else {
            larp_modman::add(dir, &source, overwrite).map(drop)?;
            if let Some(added_name) = source.file_name().map(|n| n.to_string_lossy()) {
                disable_exclusive_peers(dir, &added_name)?;
            }
            Ok(())
        }
    }))
}

fn add_zip_package(dir: &Path, archive_path: &Path, overwrite: bool) -> std::io::Result<()> {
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
        if !seen_rel.insert(clean_rel.to_string_lossy().to_ascii_lowercase()) {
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
        if let Some(parent) = dest.parent() {
            if let Err(err) = std::fs::create_dir_all(parent) {
                restore_backup(&moved, &backed_up);
                return Err(err);
            }
        }
        if dest.is_file() {
            if let Err(err) = backup_file(&dest, &mut backed_up, &mut backup_idx) {
                restore_backup(&moved, &backed_up);
                return Err(err);
            }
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
    drop(backup);
    Ok(())
}

#[tauri::command]
pub fn mods_set_order(config: Config, name: String, position: usize) -> Reply<ModList> {
    reply(change(&config, |dir| {
        larp_modman::set_order(dir, &name, position)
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
mod tests {
    use super::*;
    use std::fs;

    fn setup(root: &Path) -> (Config, PathBuf) {
        let mut config = Config::default();
        config.paths.larp_exe = root.join("DukkanGamesEngine.exe");
        fs::write(&config.paths.larp_exe, b"exe").unwrap();
        let source = root.join("One.dll");
        fs::write(&source, b"mod").unwrap();
        (config, source)
    }

    fn names(list: &ModList) -> Vec<(&str, Option<usize>, Option<&str>)> {
        list.mods
            .iter()
            .map(|row| (row.name.as_str(), row.position, row.managed_by))
            .collect()
    }

    #[test]
    fn commands_manage_user_mods_and_protect_arabic_boundary() {
        let root = tempfile::tempdir().unwrap();
        let (config, source) = setup(root.path());
        let dir = root.path().join("mods");

        let empty = mods_list(config.clone()).unwrap();
        assert_eq!(empty.dir, dir);
        assert!(empty.mods.is_empty());
        assert!(!dir.exists(), "listing must not create the folder");

        mods_add(config.clone(), source.clone(), false).unwrap();
        assert!(mods_add(config.clone(), source.clone(), false).is_err());
        mods_add(config.clone(), source, true).unwrap();

        let second = root.path().join("two.asi");
        fs::write(&second, b"mod").unwrap();
        mods_add(config.clone(), second, false).unwrap();

        let moved = mods_set_order(config.clone(), "two.asi".into(), 1).unwrap();
        assert_eq!(
            names(&moved),
            [
                ("two.asi", Some(1), None),
                ("One.dll", Some(2), None),
            ]
        );

        let disabled = mods_disable(config.clone(), "two.asi".into()).unwrap();
        assert_eq!(
            names(&disabled),
            [
                ("One.dll", Some(1), None),
                ("two.asi", None, None),
            ]
        );

        let reenabled = mods_enable(config.clone(), "two.asi".into()).unwrap();
        assert_eq!(
            names(&reenabled),
            [
                ("two.asi", Some(1), None),
                ("One.dll", Some(2), None),
            ]
        );

        assert!(mods_set_all_off(config.clone(), true).unwrap().all_off);
        assert!(!mods_set_all_off(config.clone(), false).unwrap().all_off);

        // Seed Arabic localization files; they appear pinned read-only and refuse mutation.
        fs::create_dir_all(dir.join("arabic_data")).unwrap();
        fs::write(dir.join("arabic_data").join("ar_strings_packed.bin"), b"ar").unwrap();
        fs::write(dir.join("gta6_arabic_fr.dll"), b"arabic").unwrap();
        fs::write(dir.join("gta6_arabic_fr.ini"), b"[arabic]\n").unwrap();

        let listed = mods_list(config.clone()).unwrap();
        assert_eq!(
            names(&listed),
            [
                ("gta6_arabic_fr.dll", None, Some("arabic_localization")),
                ("two.asi", Some(1), None),
                ("One.dll", Some(2), None),
            ]
        );
        assert!(mods_disable(config.clone(), "gta6_arabic_fr.dll".into()).is_err());
        assert!(mods_enable(config.clone(), "gta6_arabic_fr.dll".into()).is_err());
        assert!(mods_remove(config.clone(), "gta6_arabic_fr.dll".into()).is_err());
        assert!(mods_set_order(config.clone(), "gta6_arabic_fr.dll".into(), 1).is_err());
        let spoof = root.path().join("gta6_arabic_fr.dll");
        fs::write(&spoof, b"spoof").unwrap();
        assert!(mods_add(config.clone(), spoof, true).is_err());
        assert_eq!(fs::read(dir.join("gta6_arabic_fr.dll")).unwrap(), b"arabic");

        let left = mods_remove(config.clone(), "One.dll".into()).unwrap();
        assert_eq!(
            names(&left),
            [
                ("gta6_arabic_fr.dll", None, Some("arabic_localization")),
                ("two.asi", Some(1), None),
            ]
        );
        assert!(dir.join("removed").join("One.dll").is_file());

        assert!(mods_remove(config, r"..\DukkanGamesEngine.exe".into()).is_err());
        assert!(root.path().join("DukkanGamesEngine.exe").is_file());
    }

    #[test]
    fn nothing_works_until_engine_exe_is_chosen() {
        let config = Config::default();
        assert!(mods_list(config.clone()).is_err());
        assert!(mods_set_all_off(config.clone(), true).is_err());
        assert!(folder_to_open(&config).is_err());
    }

    #[test]
    fn nothing_is_written_when_engine_sits_in_game_folder() {
        let root = tempfile::tempdir().unwrap();
        let (config, source) = setup(root.path());
        fs::write(root.path().join(larp_modman::GAME_EXE), b"game").unwrap();

        assert!(mods_list(config.clone()).unwrap().game_folder.is_some());
        assert!(mods_add(config.clone(), source, false).is_err());
        assert!(mods_set_all_off(config.clone(), true).is_err());
        assert!(folder_to_open(&config).is_err());
        assert!(!root.path().join("mods").exists());
    }

    fn write_test_zip(path: &Path, entries: &[(&str, &[u8])]) {
        use std::io::Write;
        let file = fs::File::create(path).unwrap();
        let mut writer = zip::ZipWriter::new(file);
        let opts = zip::write::SimpleFileOptions::default();
        for (name, data) in entries {
            writer.start_file(*name, opts).unwrap();
            writer.write_all(data).unwrap();
        }
        writer.finish().unwrap();
    }

    #[test]
    fn adds_pandamart_style_zip_stripping_mods_prefix_and_ignoring_root_docs() {
        let root = tempfile::tempdir().unwrap();
        let (config, _) = setup(root.path());
        let zip_path = root.path().join("PandaMart-v6.zip");
        write_test_zip(
            &zip_path,
            &[
                ("README.txt", b"docs"),
                ("LICENSE-GPL-3.0.txt", b"gpl"),
                ("source.zip", b"src"),
                ("mods/phonemod-v6.dll", b"dll-bytes"),
                ("mods/pandamart.ini", b"[pm]\nkey=value\n"),
                ("mods/catalog/buildings/a.png", b"png-data"),
            ],
        );

        let listed = mods_add(config.clone(), zip_path.clone(), false).unwrap();
        assert_eq!(listed.mods.len(), 1);
        assert_eq!(listed.mods[0].name, "phonemod-v6.dll");

        let mods_dir = root.path().join("mods");
        assert!(mods_dir.join("phonemod-v6.dll").is_file());
        assert!(mods_dir.join("pandamart.ini").is_file());
        assert!(mods_dir.join("catalog").join("buildings").join("a.png").is_file());
        assert!(!mods_dir.join("README.txt").exists());
        assert!(!mods_dir.join("source.zip").exists());

        // Overwrite protection rejects duplicate install cleanly.
        let err = mods_add(config.clone(), zip_path.clone(), false).unwrap_err();
        assert!(err.contains("already installed"), "{err}");

        // Disabling preserves companion assets; removing cleans them up safely.
        mods_disable(config.clone(), "phonemod-v6.dll".into()).unwrap();
        assert!(mods_dir.join("pandamart.ini").is_file());
        mods_enable(config.clone(), "phonemod-v6.dll".into()).unwrap();
        mods_remove(config, "phonemod-v6.dll".into()).unwrap();
        assert!(!mods_dir.join("phonemod-v6.dll").exists());
        assert!(!mods_dir.join("pandamart.ini").exists());
        assert!(!mods_dir.join("catalog").join("buildings").join("a.png").exists());
        assert!(mods_dir.join("removed").join("phonemod-v6.dll").is_file());
        assert!(mods_dir.join("removed").join("pandamart.ini").is_file());
        assert!(mods_dir.join("removed").join("a.png").is_file());
    }

    #[test]
    fn zip_slip_and_missing_binary_archives_are_rejected_atomically() {
        let root = tempfile::tempdir().unwrap();
        let (config, _) = setup(root.path());
        let bad_zip = root.path().join("evil.zip");
        write_test_zip(&bad_zip, &[("../outside.dll", b"evil")]);
        assert!(mods_add(config.clone(), bad_zip, false).is_err());
        assert!(!root.path().join("outside.dll").exists());

        let no_bin = root.path().join("docs-only.zip");
        write_test_zip(&no_bin, &[("README.txt", b"only-docs")]);
        assert!(mods_add(config.clone(), no_bin, false).is_err());

        let dup_zip = root.path().join("dup.zip");
        write_test_zip(&dup_zip, &[("mods/a.dll", b"one"), ("mods/A.dll", b"two")]);
        assert!(mods_add(config, dup_zip, false).is_err());
    }

    #[test]
    fn mods_dir_prefers_custom_config_path() {
        let root = tempfile::tempdir().unwrap();
        let (mut config, _) = setup(root.path());
        let custom = root.path().join("custom-mods");
        config.paths.mods_dir = custom.clone();
        assert_eq!(mods_dir(&config).unwrap(), custom);
    }

    #[test]
    fn zip_rejects_companion_collision_when_not_overwriting() {
        let root = tempfile::tempdir().unwrap();
        let (config, _) = setup(root.path());
        let dir = root.path().join("mods");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("shared.ini"), b"existing").unwrap();

        let zip_path = root.path().join("pkg.zip");
        write_test_zip(
            &zip_path,
            &[("mods/newmod.dll", b"dll"), ("mods/shared.ini", b"new")],
        );
        let err = mods_add(config, zip_path, false).unwrap_err();
        assert!(err.contains("already installed"), "{err}");
        assert_eq!(fs::read(dir.join("shared.ini")).unwrap(), b"existing");
        assert!(!dir.join("newmod.dll").exists());
    }

    #[test]
    fn enable_many_enables_host_and_plugin_and_ignores_already_enabled() {
        let root = tempfile::tempdir().unwrap();
        let (config, source) = setup(root.path());
        let plugin = root.path().join("plugin.asi");
        fs::write(&plugin, b"asi").unwrap();
        mods_add(config.clone(), source, false).unwrap();
        mods_add(config.clone(), plugin, false).unwrap();
        mods_disable(config.clone(), "One.dll".into()).unwrap();
        mods_disable(config.clone(), "plugin.asi".into()).unwrap();

        let enabled = mods_enable_many(
            config.clone(),
            vec!["One.dll".into(), "plugin.asi".into()],
        )
        .unwrap();
        assert!(enabled.mods.iter().all(|m| m.enabled));

        let idempotent = mods_enable_many(
            config,
            vec!["One.dll".into(), "plugin.asi".into()],
        )
        .unwrap();
        assert!(idempotent.mods.iter().all(|m| m.enabled));
    }

    #[test]
    fn vise_host_companions_follow_enable_disable_and_preserve_user_ini() {
        let root = tempfile::tempdir().unwrap();
        let (config, _) = setup(root.path());
        let mods_dir = root.path().join("mods");
        let disabled_dir = mods_dir.join(larp_modman::DISABLED_DIR);
        let presets_dir = root
            .path()
            .join("presets")
            .join("standard-mods")
            .join("companions")
            .join("vise-host");
        fs::create_dir_all(&disabled_dir).unwrap();
        fs::create_dir_all(presets_dir.join("profiles")).unwrap();
        fs::write(disabled_dir.join("xinput1_4.dll"), b"proxy").unwrap();
        fs::write(presets_dir.join("ViceHook.dll"), b"vh").unwrap();
        fs::write(presets_dir.join("vise_core.dll"), b"vc").unwrap();
        fs::write(presets_dir.join("profiles").join("1.0.2.1.json"), b"{}").unwrap();
        fs::write(presets_dir.join("profiles").join("natives.1.0.2.1.json"), b"{}").unwrap();
        fs::write(presets_dir.join("vise.ini"), b"[vise]\nplugins_dir = .\n").unwrap();

        let enabled = mods_enable(config.clone(), "xinput1_4.dll".into()).unwrap();
        assert!(enabled.mods.iter().any(|m| m.name == "xinput1_4.dll" && m.enabled));
        assert!(mods_dir.join("ViceHook.dll").is_file());
        assert!(mods_dir.join("vise_core.dll").is_file());
        assert!(mods_dir.join("profiles").join("1.0.2.1.json").is_file());
        assert!(mods_dir.join("profiles").join("natives.1.0.2.1.json").is_file());
        assert!(mods_dir.join("vise.ini").is_file());

        // User edits to vise.ini survive disable + re-enable; runtime files and empty profiles dir are stashed.
        fs::write(mods_dir.join("vise.ini"), b"[vise]\nplugins_dir = .\ncustom = 1\n").unwrap();
        let disabled = mods_disable(config.clone(), "xinput1_4.dll".into()).unwrap();
        assert_eq!(disabled.mods.len(), 1);
        assert!(!disabled.mods[0].enabled);
        assert!(!mods_dir.join("ViceHook.dll").exists());
        assert!(!mods_dir.join("vise_core.dll").exists());
        assert!(!mods_dir.join("profiles").exists());
        assert!(mods_dir.join("vise.ini").is_file());

        mods_enable_many(config.clone(), vec!["xinput1_4.dll".into()]).unwrap();
        assert!(mods_dir.join("ViceHook.dll").is_file());
        assert!(mods_dir.join("vise_core.dll").is_file());
        assert!(mods_dir.join("profiles").join("1.0.2.1.json").is_file());
        assert!(mods_dir.join("profiles").join("natives.1.0.2.1.json").is_file());
        assert!(fs::read_to_string(mods_dir.join("vise.ini")).unwrap().contains("custom = 1"));

        // disable_many disables dependent plugins and stashes host runtime files idempotently.
        fs::write(mods_dir.join("vise-menu.asi"), b"menu").unwrap();
        let after_many = mods_disable_many(
            config.clone(),
            vec!["vise-menu.asi".into(), "xinput1_4.dll".into()],
        )
        .unwrap();
        assert!(after_many.mods.iter().all(|m| !m.enabled));
        assert!(!mods_dir.join("ViceHook.dll").exists());
        assert!(!mods_dir.join("profiles").exists());
        let idempotent = mods_disable_many(
            config.clone(),
            vec!["vise-menu.asi".into(), "xinput1_4.dll".into()],
        )
        .unwrap();
        assert!(idempotent.mods.iter().all(|m| !m.enabled));

        mods_enable(config.clone(), "xinput1_4.dll".into()).unwrap();
        mods_remove(config, "xinput1_4.dll".into()).unwrap();
        assert!(!mods_dir.join("ViceHook.dll").exists());
        assert!(!mods_dir.join("vise_core.dll").exists());
        assert!(!mods_dir.join("profiles").exists());
    }

    #[test]
    fn restore_standard_mod_verifies_and_seeds_companions_preserving_user_ini() {
        let root = tempfile::tempdir().unwrap();
        let (config, _) = setup(root.path());
        let mods_dir = root.path().join("mods");
        let standard = root.path().join("presets").join("standard-mods");
        let comp = standard.join("companions").join("vise-host");
        fs::create_dir_all(comp.join("profiles")).unwrap();
        fs::write(standard.join("xinput1_4.dll"), b"proxy").unwrap();
        // Missing runtime companions must fail cleanly without leaving primary payload.
        let err = mods_restore_standard_mod(config.clone(), "xinput1_4.dll".into()).unwrap_err();
        assert!(err.contains("ViceHook.dll"), "{err}");
        assert!(!mods_dir.join(larp_modman::DISABLED_DIR).join("xinput1_4.dll").exists());

        fs::write(comp.join("ViceHook.dll"), b"vh").unwrap();
        fs::write(comp.join("vise_core.dll"), b"vc").unwrap();
        fs::write(comp.join("profiles").join("1.0.2.1.json"), b"{}").unwrap();
        fs::write(comp.join("profiles").join("natives.1.0.2.1.json"), b"{}").unwrap();
        fs::write(comp.join("vise.ini"), b"[vise]\ndefault = 1\n").unwrap();

        fs::create_dir_all(&mods_dir).unwrap();
        fs::write(mods_dir.join("vise.ini"), b"[vise]\nuser = 1\n").unwrap();

        let restored = mods_restore_standard_mod(config, "xinput1_4.dll".into()).unwrap();
        assert!(restored.mods.iter().any(|m| m.name == "xinput1_4.dll" && !m.enabled));
        let stash = mods_dir
            .join(larp_modman::DISABLED_DIR)
            .join(COMPANIONS_STASH_DIR)
            .join("vise-host");
        assert!(stash.join("ViceHook.dll").is_file());
        assert!(stash.join("vise_core.dll").is_file());
        assert!(stash.join("profiles").join("1.0.2.1.json").is_file());
        assert!(stash.join("profiles").join("natives.1.0.2.1.json").is_file());
        assert!(fs::read_to_string(mods_dir.join("vise.ini")).unwrap().contains("user = 1"));
    }

    #[test]
    fn enable_many_rolls_back_on_error() {
        let root = tempfile::tempdir().unwrap();
        let (config, _) = setup(root.path());
        let mods_dir = root.path().join("mods");
        let disabled = mods_dir.join(larp_modman::DISABLED_DIR);
        let comp = root
            .path()
            .join("presets")
            .join("standard-mods")
            .join("companions")
            .join("vise-host");
        fs::create_dir_all(&disabled).unwrap();
        fs::create_dir_all(comp.join("profiles")).unwrap();
        fs::write(disabled.join("xinput1_4.dll"), b"proxy").unwrap();
        fs::write(comp.join("ViceHook.dll"), b"vh").unwrap();
        fs::write(comp.join("vise_core.dll"), b"vc").unwrap();
        fs::write(comp.join("profiles").join("1.0.2.1.json"), b"{}").unwrap();
        fs::write(comp.join("profiles").join("natives.1.0.2.1.json"), b"{}").unwrap();

        let err = mods_enable_many(
            config.clone(),
            vec!["xinput1_4.dll".into(), "missing-mod.asi".into()],
        )
        .unwrap_err();
        assert!(err.contains("missing-mod.asi"), "{err}");

        let list = mods_list(config).unwrap();
        assert!(list.mods.iter().all(|m| !m.enabled));
        assert!(!mods_dir.join("ViceHook.dll").exists());
        assert!(!mods_dir.join("vise_core.dll").exists());
        assert!(!mods_dir.join("profiles").exists());
    }

    #[test]
    fn set_all_off_stashes_and_restores_companions() {
        let root = tempfile::tempdir().unwrap();
        let (config, _) = setup(root.path());
        let mods_dir = root.path().join("mods");
        let disabled = mods_dir.join(larp_modman::DISABLED_DIR);
        let comp = root
            .path()
            .join("presets")
            .join("standard-mods")
            .join("companions")
            .join("vise-host");
        fs::create_dir_all(&disabled).unwrap();
        fs::create_dir_all(comp.join("profiles")).unwrap();
        fs::write(disabled.join("xinput1_4.dll"), b"proxy").unwrap();
        fs::write(comp.join("ViceHook.dll"), b"vh").unwrap();
        fs::write(comp.join("vise_core.dll"), b"vc").unwrap();
        fs::write(comp.join("profiles").join("1.0.2.1.json"), b"{}").unwrap();
        fs::write(comp.join("profiles").join("natives.1.0.2.1.json"), b"{}").unwrap();
        fs::write(comp.join("vise.ini"), b"[vise]\nkeep = 1\n").unwrap();

        mods_enable(config.clone(), "xinput1_4.dll".into()).unwrap();
        assert!(mods_dir.join("ViceHook.dll").is_file());

        let off = mods_set_all_off(config.clone(), true).unwrap();
        assert!(off.all_off);
        assert!(!mods_dir.join("ViceHook.dll").exists());
        assert!(!mods_dir.join("vise_core.dll").exists());
        assert!(!mods_dir.join("profiles").exists());
        assert!(mods_dir.join("vise.ini").is_file());

        let on = mods_set_all_off(config, false).unwrap();
        assert!(!on.all_off);
        assert!(mods_dir.join("ViceHook.dll").is_file());
        assert!(mods_dir.join("vise_core.dll").is_file());
        assert!(mods_dir.join("profiles").join("1.0.2.1.json").is_file());
        assert!(mods_dir.join("profiles").join("natives.1.0.2.1.json").is_file());
    }

    #[test]
    fn zip_overwrite_replaces_existing_mod_atomically_via_backup() {
        let root = tempfile::tempdir().unwrap();
        let (config, _) = setup(root.path());
        let mods_dir = root.path().join("mods");
        let v1 = root.path().join("mod-v1.zip");
        write_test_zip(
            &v1,
            &[("mods/pkg.dll", b"v1"), ("mods/pkg.ini", b"v1-ini")],
        );
        mods_add(config.clone(), v1, false).unwrap();
        assert_eq!(fs::read(mods_dir.join("pkg.dll")).unwrap(), b"v1");

        let v2 = root.path().join("mod-v2.zip");
        write_test_zip(
            &v2,
            &[("mods/pkg.dll", b"v2"), ("mods/pkg.ini", b"v2-ini")],
        );
        mods_add(config, v2, true).unwrap();
        assert_eq!(fs::read(mods_dir.join("pkg.dll")).unwrap(), b"v2");
        assert_eq!(fs::read(mods_dir.join("pkg.ini")).unwrap(), b"v2-ini");
        let leftovers = fs::read_dir(&mods_dir)
            .unwrap()
            .filter_map(Result::ok)
            .any(|e| e.file_name().to_string_lossy().starts_with(".zip-backup-"));
        assert!(!leftovers);
    }

    #[test]
    fn remove_with_dependents_rolls_back_when_host_remove_fails() {
        let root = tempfile::tempdir().unwrap();
        let (config, _) = setup(root.path());
        let mods_dir = root.path().join("mods");
        fs::create_dir_all(&mods_dir).unwrap();
        fs::write(mods_dir.join("vise-menu.asi"), b"menu").unwrap();
        fs::write(mods_dir.join("gta6_arabic_fr.dll"), b"arabic").unwrap();

        let err = mods_remove_with_dependents(
            config.clone(),
            "gta6_arabic_fr.dll".into(),
            vec!["vise-menu.asi".into()],
        )
        .unwrap_err();
        assert!(!err.is_empty());

        let list = mods_list(config).unwrap();
        assert!(list.mods.iter().any(|m| m.name == "vise-menu.asi" && m.enabled));
    }

    #[test]
    fn enabling_one_mod_menu_disables_the_other() {
        let root = tempfile::tempdir().unwrap();
        let (config, _) = setup(root.path());
        let mods_dir = root.path().join("mods");
        let disabled = mods_dir.join(larp_modman::DISABLED_DIR);
        fs::create_dir_all(&disabled).unwrap();
        fs::write(disabled.join("vise-menu.asi"), b"vise").unwrap();
        fs::write(disabled.join("MangoMenu.asi"), b"mango").unwrap();

        let after_vise = mods_enable(config.clone(), "vise-menu.asi".into()).unwrap();
        assert!(after_vise.mods.iter().any(|m| m.name == "vise-menu.asi" && m.enabled));
        assert!(after_vise.mods.iter().any(|m| m.name == "MangoMenu.asi" && !m.enabled));

        let after_mango = mods_enable(config.clone(), "MangoMenu.asi".into()).unwrap();
        assert!(after_mango.mods.iter().any(|m| m.name == "MangoMenu.asi" && m.enabled));
        assert!(after_mango.mods.iter().any(|m| m.name == "vise-menu.asi" && !m.enabled));

        let after_back = mods_enable(config.clone(), "vise-menu.asi".into()).unwrap();
        assert!(after_back.mods.iter().any(|m| m.name == "vise-menu.asi" && m.enabled));
        assert!(after_back.mods.iter().any(|m| m.name == "MangoMenu.asi" && !m.enabled));

        let after_many = mods_enable_many(
            config,
            vec!["vise-menu.asi".into(), "MangoMenu.asi".into()],
        )
        .unwrap();
        assert!(after_many.mods.iter().any(|m| m.name == "MangoMenu.asi" && m.enabled));
        assert!(after_many.mods.iter().any(|m| m.name == "vise-menu.asi" && !m.enabled));
    }

    #[test]
    fn set_all_on_keeps_only_one_exclusive_mod_menu_enabled() {
        let root = tempfile::tempdir().unwrap();
        let (config, _) = setup(root.path());
        let mods_dir = root.path().join("mods");
        fs::create_dir_all(&mods_dir).unwrap();
        fs::write(mods_dir.join("vise-menu.asi"), b"vise").unwrap();
        fs::write(mods_dir.join("MangoMenu.asi"), b"mango").unwrap();
        larp_modman::set_all_off(&mods_dir, true).unwrap();

        let list = mods_set_all_off(config, false).unwrap();
        let enabled_menus: Vec<&str> = list
            .mods
            .iter()
            .filter(|m| {
                m.enabled
                    && EXCLUSIVE_MOD_MENUS
                        .iter()
                        .any(|entry| entry.eq_ignore_ascii_case(&m.name))
            })
            .map(|m| m.name.as_str())
            .collect();
        assert_eq!(enabled_menus.len(), 1);
    }
}

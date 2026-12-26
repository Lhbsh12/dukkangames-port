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
use serde::{Deserialize, Serialize};
use tauri::State;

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

pub(crate) fn mods_dir(config: &Config) -> Result<PathBuf> {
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
    /// Relative destination subdirectory under `mods\` for `seed_files` (`""` for root).
    seed_dest_dir: &'static str,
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
        seed_dest_dir: "",
    },
    StandardCompanionSpec {
        mod_name: "vise-menu.asi",
        companion_dir: "vise-menu",
        runtime_files: &[],
        seed_files: &["locales/ar.json"],
        seed_dest_dir: "plugins",
    },
    StandardCompanionSpec {
        mod_name: "MangoMenu.asi",
        companion_dir: "mango-menu",
        runtime_files: &[],
        seed_files: &[],
        seed_dest_dir: "",
    },
];

const EXCLUSIVE_MOD_MENUS: &[&str] = &["vise-menu.asi", "MangoMenu.asi"];

pub struct BuiltinMenuSpec {
    pub id: &'static str,
    pub display_name: &'static str,
    pub asi_name: &'static str,
    /// Relative directory under `mods/` where the live `.asi` lives (`""` for root, `"plugins"` for `mods/plugins/`).
    pub live_dir_rel: &'static str,
    /// Relative path under `presets/standard-mods/` to the bundled `.asi`.
    pub payload_rel: &'static str,
    /// Relative directory under `presets/standard-mods/companions/`.
    pub companions_dir_rel: &'static str,
    /// Relative target directory under `mods/` for companion files (`""` for root, `"plugins"` for `mods/plugins/`).
    pub companion_target_rel: &'static str,
    /// Relative stash directory under `mods/disabled/`.
    pub stash_dir_rel: &'static str,
    pub hotkey: &'static str,
    pub requires_vise_host: bool,
}

pub const BUILTIN_MENUS: &[BuiltinMenuSpec] = &[
    BuiltinMenuSpec {
        id: "mango-menu",
        display_name: "MangoMenu",
        asi_name: "MangoMenu.asi",
        live_dir_rel: "",
        payload_rel: "builtin-menus/mango-menu/MangoMenu.asi",
        companions_dir_rel: "mango-menu",
        companion_target_rel: "",
        stash_dir_rel: ".builtin-companions/mango-menu",
        hotkey: "F4 / L1+R1+↓",
        requires_vise_host: true,
    },
    BuiltinMenuSpec {
        id: "vise-menu",
        display_name: "VISE Menu",
        asi_name: "vise-menu.asi",
        live_dir_rel: "plugins",
        payload_rel: "builtin-menus/vise-menu/vise-menu.asi",
        companions_dir_rel: "vise-menu",
        companion_target_rel: "plugins",
        stash_dir_rel: ".builtin-companions/vise-menu",
        hotkey: "F4 / L1+R1+↓",
        requires_vise_host: true,
    },
];

const BUILTIN_MENU_USER_CONFIGS: &[&str] = &[
    "MangoMenu/settings.ini",
    "MangoMenu/vehicles.txt",
    "MangoMenu/peds.txt",
    "MangoMenu/locations.txt",
    "vise-menu-settings.json",
];

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BuiltinMenuStatus {
    pub id: &'static str,
    pub display_name: &'static str,
    pub asi_name: &'static str,
    pub hotkey: &'static str,
    pub available: bool,
    pub installed: bool,
    pub enabled: bool,
    pub sha256_ok: bool,
    pub conflict_group: &'static str,
    pub arabic_status: &'static str,
    pub requires_vise_host: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BuiltinMenuSetResult {
    pub menus: Vec<BuiltinMenuStatus>,
    pub conflict_switched: Option<String>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct BuiltinMenuManifest {
    #[allow(dead_code)]
    #[serde(rename = "schemaVersion")]
    schema_version: Option<u32>,
    files: std::collections::HashMap<String, BuiltinMenuManifestFile>,
}

#[derive(Debug, Deserialize)]
struct BuiltinMenuManifestFile {
    sha256: String,
    #[serde(rename = "sizeBytes")]
    size_bytes: Option<u64>,
}

fn acquire_mutation_guard(state: &crate::Launcher) -> Reply<std::sync::MutexGuard<'_, ()>> {
    let guard = state
        .operations
        .try_lock()
        .map_err(|_| "LAUNCHER_BUSY".to_string())?;
    if state.runner.busy() {
        return Err("GAME_RUNNING".to_string());
    }
    Ok(guard)
}

fn load_builtin_menu_manifest(presets_dir: &Path) -> Option<BuiltinMenuManifest> {
    let path = presets_dir.join("builtin-menus").join("manifest.json");
    let raw = std::fs::read_to_string(&path).ok()?;
    serde_json::from_str(&raw).ok()
}

fn builtin_live_path(mods_dir: &Path, spec: &BuiltinMenuSpec) -> PathBuf {
    if spec.live_dir_rel.is_empty() {
        mods_dir.join(spec.asi_name)
    } else {
        mods_dir.join(spec.live_dir_rel).join(spec.asi_name)
    }
}

fn builtin_companion_target(mods_dir: &Path, spec: &BuiltinMenuSpec) -> PathBuf {
    if spec.companion_target_rel.is_empty() {
        mods_dir.to_path_buf()
    } else {
        mods_dir.join(spec.companion_target_rel)
    }
}

fn is_preserved_user_config(rel_norm: &str) -> bool {
    BUILTIN_MENU_USER_CONFIGS
        .iter()
        .any(|cfg| rel_norm.eq_ignore_ascii_case(cfg))
}

fn copy_dir_missing_preserving_user(
    src_dir: &Path,
    dst_dir: &Path,
    rel_prefix: &str,
    copied: &mut Vec<PathBuf>,
) -> io::Result<()> {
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
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        let rel = if rel_prefix.is_empty() {
            name_str.into_owned()
        } else {
            format!("{rel_prefix}/{name_str}")
        };
        let dst_path = dst_dir.join(&name);
        if src_path.is_dir() {
            copy_dir_missing_preserving_user(&src_path, &dst_path, &rel, copied)?;
        } else if src_path.is_file() && !(is_preserved_user_config(&rel) && dst_path.exists()) && !dst_path.exists() {
            copy_file_atomic(&src_path, &dst_path)?;
            copied.push(dst_path);
        }
    }
    Ok(())
}

fn stash_builtin_companions(
    mods_dir: &Path,
    target_dir: &Path,
    stash_dir: &Path,
    rel_prefix: &str,
    src_dir: &Path,
) -> io::Result<()> {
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
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        let rel = if rel_prefix.is_empty() {
            name_str.into_owned()
        } else {
            format!("{rel_prefix}/{name_str}")
        };
        if src_path.is_dir() {
            stash_builtin_companions(mods_dir, target_dir, stash_dir, &rel, &src_path)?;
            let active_sub = target_dir.join(&rel);
            if active_sub.is_dir() && active_sub != mods_dir {
                let _ = std::fs::remove_dir(&active_sub);
            }
        } else if src_path.is_file() && !is_preserved_user_config(&rel) {
            let active = target_dir.join(&rel);
            if active.is_file() {
                move_file_replace(&active, &stash_dir.join(&rel))?;
            }
        }
    }
    Ok(())
}

fn restore_builtin_companions_from_stash(
    stash_dir: &Path,
    target_dir: &Path,
    rel_prefix: &str,
    restored: &mut Vec<(PathBuf, PathBuf)>,
) -> io::Result<()> {
    if !stash_dir.is_dir() {
        return Ok(());
    }
    for entry in std::fs::read_dir(stash_dir)? {
        let entry = entry?;
        let src_path = entry.path();
        if std::fs::symlink_metadata(&src_path)?
            .file_type()
            .is_symlink()
        {
            continue;
        }
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        let rel = if rel_prefix.is_empty() {
            name_str.into_owned()
        } else {
            format!("{rel_prefix}/{name_str}")
        };
        if src_path.is_dir() {
            restore_builtin_companions_from_stash(&src_path, target_dir, &rel, restored)?;
            let _ = std::fs::remove_dir(&src_path);
        } else if src_path.is_file() {
            let active = target_dir.join(&rel);
            if !active.exists() {
                move_file_replace(&src_path, &active)?;
                restored.push((active, src_path));
            }
        }
    }
    Ok(())
}

fn find_active_builtin_menu_paths(mods_dir: &Path, spec: &BuiltinMenuSpec) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for candidate in [
        builtin_live_path(mods_dir, spec),
        mods_dir.join(spec.asi_name),
        mods_dir.join("plugins").join(spec.asi_name),
    ] {
        if candidate.is_file() && !found.contains(&candidate) {
            found.push(candidate);
        }
    }
    found
}

/// Disables any active built-in/exclusive mod menu other than `keep_asi`,
/// moving its live `.asi` (root or `plugins/`) to `mods/disabled/` and stashing
/// non-user-config companion assets. Rolls back on error.
pub fn disable_other_exclusive_menus(
    mods_dir: &Path,
    keep_asi: &str,
) -> std::result::Result<Vec<String>, String> {
    let mut disabled_names = Vec::new();
    let mut moved_back: Vec<(PathBuf, PathBuf)> = Vec::new();
    let disabled_dir = mods_dir.join(larp_modman::DISABLED_DIR);

    for spec in BUILTIN_MENUS {
        if spec.asi_name.eq_ignore_ascii_case(keep_asi) {
            continue;
        }
        let active_paths = find_active_builtin_menu_paths(mods_dir, spec);
        if active_paths.is_empty() {
            continue;
        }
        let dest = disabled_dir.join(spec.asi_name);
        for active in active_paths {
            if let Err(err) = move_file_replace(&active, &dest) {
                let mut rollback_errs = Vec::new();
                for (from, to) in moved_back.iter().rev() {
                    if let Err(rb_err) = move_file_replace(from, to) {
                        let msg = format!("rollback {} -> {}: {rb_err}", from.display(), to.display());
                        eprintln!("disable_other_exclusive_menus: {msg}");
                        rollback_errs.push(msg);
                    }
                }
                let mut full = format!("Failed to disable {}: {err}", spec.asi_name);
                if !rollback_errs.is_empty() {
                    full.push_str(&format!(" (rollback errors: {})", rollback_errs.join("; ")));
                }
                return Err(full);
            }
            moved_back.push((dest.clone(), active));
        }
        let stash_dir = disabled_dir.join(spec.stash_dir_rel);
        let target_dir = builtin_companion_target(mods_dir, spec);
        if let Some(presets_dir) = mods_dir
            .parent()
            .map(|p| p.join("presets").join("standard-mods"))
        {
            let master = presets_dir.join("companions").join(spec.companions_dir_rel);
            if let Err(err) = stash_builtin_companions(mods_dir, &target_dir, &stash_dir, "", &master)
            {
                let mut rollback_errs = Vec::new();
                for (from, to) in moved_back.iter().rev() {
                    if let Err(rb_err) = move_file_replace(from, to) {
                        let msg = format!("rollback {} -> {}: {rb_err}", from.display(), to.display());
                        eprintln!("disable_other_exclusive_menus: {msg}");
                        rollback_errs.push(msg);
                    }
                }
                let mut full = format!("Failed to stash companions for {}: {err}", spec.asi_name);
                if !rollback_errs.is_empty() {
                    full.push_str(&format!(" (rollback errors: {})", rollback_errs.join("; ")));
                }
                return Err(full);
            }
        }
        disabled_names.push(spec.asi_name.to_owned());
    }
    Ok(disabled_names)
}

fn builtin_menu_status_for(
    spec: &BuiltinMenuSpec,
    mods_dir: &Path,
    presets_dir: &Path,
    manifest: Option<&BuiltinMenuManifest>,
) -> BuiltinMenuStatus {
    let payload = presets_dir.join(spec.payload_rel);
    let available = payload.is_file();
    let expected_sha = manifest
        .and_then(|m| m.files.get(spec.payload_rel))
        .map(|f| f.sha256.as_str());
    let active_paths = find_active_builtin_menu_paths(mods_dir, spec);
    let enabled = !active_paths.is_empty();
    let disabled_path = mods_dir.join(larp_modman::DISABLED_DIR).join(spec.asi_name);
    let installed = enabled || disabled_path.is_file();
    let sha256_ok = match (active_paths.first(), expected_sha) {
        (Some(active), Some(sha)) => crate::arabic_mod::file_matches_sha256(active, sha),
        (None, Some(sha)) if disabled_path.is_file() => {
            crate::arabic_mod::file_matches_sha256(&disabled_path, sha)
        }
        (_, Some(sha)) if available => crate::arabic_mod::file_matches_sha256(&payload, sha),
        _ => available,
    };
    BuiltinMenuStatus {
        id: spec.id,
        display_name: spec.display_name,
        asi_name: spec.asi_name,
        hotkey: spec.hotkey,
        available,
        installed,
        enabled,
        sha256_ok,
        conflict_group: "mod-menu",
        arabic_status: "ready",
        requires_vise_host: spec.requires_vise_host,
    }
}

pub fn builtin_menu_status_list_with_presets(
    mods_dir: &Path,
    presets_dir: &Path,
) -> Vec<BuiltinMenuStatus> {
    let manifest = load_builtin_menu_manifest(presets_dir);
    BUILTIN_MENUS
        .iter()
        .map(|spec| builtin_menu_status_for(spec, mods_dir, presets_dir, manifest.as_ref()))
        .collect()
}

pub fn builtin_menu_status_list(mods_dir: &Path) -> Vec<BuiltinMenuStatus> {
    let presets_dir = mods_dir
        .parent()
        .map(|p| p.join("presets").join("standard-mods"))
        .unwrap_or_default();
    builtin_menu_status_list_with_presets(mods_dir, &presets_dir)
}

#[tauri::command]
pub fn builtin_menus_list(
    state: State<'_, crate::Launcher>,
    config: Config,
) -> Reply<Vec<BuiltinMenuStatus>> {
    let _ = state;
    reply((|| {
        let dir = mods_dir(&config)?;
        let presets = standard_mods_dir(&config)?;
        Ok(builtin_menu_status_list_with_presets(&dir, &presets))
    })())
}

fn builtin_menu_set_enabled_inner(
    mods_dir: &Path,
    presets_dir: &Path,
    id: &str,
    enabled: bool,
) -> Result<BuiltinMenuSetResult> {
    let spec = BUILTIN_MENUS
        .iter()
        .find(|s| s.id.eq_ignore_ascii_case(id))
        .with_context(|| format!("Unknown built-in mod menu '{id}'"))?;
    let disabled_dir = mods_dir.join(larp_modman::DISABLED_DIR);
    let stash_dir = disabled_dir.join(spec.stash_dir_rel);
    let target_dir = builtin_companion_target(mods_dir, spec);
    let master_companions = presets_dir.join("companions").join(spec.companions_dir_rel);
    let live_path = builtin_live_path(mods_dir, spec);

    if !enabled {
        let mut warnings = Vec::new();
        for active in find_active_builtin_menu_paths(mods_dir, spec) {
            move_file_replace(&active, &disabled_dir.join(spec.asi_name))
                .with_context(|| format!("Disabling {}", active.display()))?;
        }
        stash_builtin_companions(mods_dir, &target_dir, &stash_dir, "", &master_companions)
            .with_context(|| format!("Stashing companions for {}", spec.display_name))?;
        if let Err(err) = crate::mod_catalog::reconcile_engines(mods_dir, presets_dir) {
            let msg = format!("Failed to reconcile mod engines: {err:#}");
            eprintln!("{msg}");
            warnings.push(msg);
        }
        return Ok(BuiltinMenuSetResult {
            menus: builtin_menu_status_list_with_presets(mods_dir, presets_dir),
            conflict_switched: None,
            warnings,
        });
    }

    let was_all_off = larp_modman::is_all_off(mods_dir);
    if was_all_off {
        larp_modman::set_all_off(mods_dir, false)
            .context("Clearing all-off.txt to enable built-in mod menu")?;
    }

    // 1. Disable conflicting peer FIRST (propagating errors before touching target).
    let disabled_peers = match disable_other_exclusive_menus(mods_dir, spec.asi_name) {
        Ok(peers) => peers,
        Err(msg) => {
            if was_all_off {
                let _ = larp_modman::set_all_off(mods_dir, true);
            }
            return Err(anyhow::Error::msg(msg));
        }
    };
    let conflict_switched = disabled_peers.first().cloned();

    let rollback_peers = |peers: &[String]| -> Vec<String> {
        let mut errs = Vec::new();
        for peer_asi in peers.iter().rev() {
            let Some(peer_spec) = BUILTIN_MENUS
                .iter()
                .find(|s| s.asi_name.eq_ignore_ascii_case(peer_asi))
            else {
                continue;
            };
            let peer_disabled = disabled_dir.join(peer_spec.asi_name);
            let peer_live = builtin_live_path(mods_dir, peer_spec);
            if peer_disabled.is_file() {
                if let Err(err) = move_file_replace(&peer_disabled, &peer_live) {
                    let msg = format!("Failed to rollback peer {}: {err}", peer_spec.asi_name);
                    eprintln!("{msg}");
                    errs.push(msg);
                }
            }
            let peer_stash = disabled_dir.join(peer_spec.stash_dir_rel);
            let peer_target = builtin_companion_target(mods_dir, peer_spec);
            if let Err(err) =
                restore_builtin_companions_from_stash(&peer_stash, &peer_target, "", &mut Vec::new())
            {
                let msg = format!(
                    "Failed to restore companions for peer {}: {err}",
                    peer_spec.asi_name
                );
                eprintln!("{msg}");
                errs.push(msg);
            }
        }
        if was_all_off {
            if let Err(rb_err) = larp_modman::set_all_off(mods_dir, true) {
                errs.push(format!("Failed to restore all-off.txt: {rb_err}"));
            }
        }
        errs
    };

    // 2. Verify bundled payload exists and matches manifest (fail-closed), then copy atomically.
    let fail_with_rollback = |mut msg: String| -> anyhow::Error {
        let rb = rollback_peers(&disabled_peers);
        if !rb.is_empty() {
            msg.push_str(&format!(" (rollback errors: {})", rb.join("; ")));
        }
        anyhow::anyhow!(msg)
    };
    let payload = presets_dir.join(spec.payload_rel);
    if !payload.is_file() {
        return Err(fail_with_rollback(format!(
            "Bundled payload missing for {}: {}",
            spec.display_name,
            payload.display()
        )));
    }
    let manifest_path = presets_dir.join("builtin-menus").join("manifest.json");
    let manifest_raw = std::fs::read_to_string(&manifest_path).map_err(|err| {
        fail_with_rollback(format!(
            "Built-in menu manifest missing or unreadable at {}: {err}",
            manifest_path.display()
        ))
    })?;
    let manifest: BuiltinMenuManifest = serde_json::from_str(&manifest_raw).map_err(|err| {
        fail_with_rollback(format!(
            "Built-in menu manifest invalid JSON at {}: {err}",
            manifest_path.display()
        ))
    })?;
    let entry = manifest.files.get(spec.payload_rel).ok_or_else(|| {
        fail_with_rollback(format!(
            "Built-in menu manifest missing entry '{}' at {}",
            spec.payload_rel,
            manifest_path.display()
        ))
    })?;
    if let Some(expected_size) = entry.size_bytes {
        let actual_size = std::fs::metadata(&payload)
            .map_err(|err| {
                fail_with_rollback(format!(
                    "Failed to stat bundled payload {}: {err}",
                    payload.display()
                ))
            })?
            .len();
        if actual_size != expected_size {
            return Err(fail_with_rollback(format!(
                "Size mismatch for bundled payload {} (expected {expected_size}, got {actual_size})",
                payload.display()
            )));
        }
    }
    if !crate::arabic_mod::file_matches_sha256(&payload, &entry.sha256) {
        return Err(fail_with_rollback(format!(
            "SHA-256 mismatch for bundled payload {}",
            payload.display()
        )));
    }
    if let Err(err) = copy_file_atomic(&payload, &live_path) {
        let rb = rollback_peers(&disabled_peers);
        let mut ctx = format!("Copying {} to {}", spec.asi_name, live_path.display());
        if !rb.is_empty() {
            ctx.push_str(&format!(" (rollback errors: {})", rb.join("; ")));
        }
        return Err(anyhow::Error::new(err).context(ctx));
    }
    let stale_disabled = disabled_dir.join(spec.asi_name);
    if stale_disabled.is_file() {
        if let Err(err) = std::fs::remove_file(&stale_disabled) {
            eprintln!(
                "Failed to remove stale disabled {}: {err}",
                stale_disabled.display()
            );
        }
    }

    // 4. Restore stashed companions and seed missing preset companions (never overwriting user configs).
    let mut restored_companions: Vec<(PathBuf, PathBuf)> = Vec::new();
    let mut copied_companions: Vec<PathBuf> = Vec::new();
    let rollback_companions = |copied: &[PathBuf], restored: &[(PathBuf, PathBuf)]| {
        for path in copied {
            if let Err(rm_err) = std::fs::remove_file(path) {
                if rm_err.kind() != io::ErrorKind::NotFound {
                    eprintln!(
                        "Rollback failed to remove companion {}: {rm_err}",
                        path.display()
                    );
                }
            }
        }
        for (active, stash) in restored {
            if active.is_file() {
                if let Err(mv_err) = move_file_replace(active, stash) {
                    eprintln!(
                        "Rollback failed to re-stash companion {}: {mv_err}",
                        active.display()
                    );
                }
            }
        }
    };
    if let Err(err) = restore_builtin_companions_from_stash(
        &stash_dir,
        &target_dir,
        "",
        &mut restored_companions,
    )
    .and_then(|()| {
        copy_dir_missing_preserving_user(
            &master_companions,
            &target_dir,
            "",
            &mut copied_companions,
        )
    }) {
        rollback_companions(&copied_companions, &restored_companions);
        if let Err(rm_err) = std::fs::remove_file(&live_path) {
            eprintln!(
                "Rollback failed to remove {}: {rm_err}",
                live_path.display()
            );
        }
        let rb = rollback_peers(&disabled_peers);
        let mut ctx = format!("Installing companions for {}", spec.display_name);
        if !rb.is_empty() {
            ctx.push_str(&format!(" (rollback errors: {})", rb.join("; ")));
        }
        return Err(anyhow::Error::new(err).context(ctx));
    }

    // 5. Reconcile mod engines now that the active plugin is in place.
    let mut warnings = Vec::new();
    if let Err(err) = crate::mod_catalog::reconcile_engines(mods_dir, presets_dir) {
        if spec.requires_vise_host {
            rollback_companions(&copied_companions, &restored_companions);
            if let Err(rm_err) = std::fs::remove_file(&live_path) {
                eprintln!(
                    "Rollback failed to remove {}: {rm_err}",
                    live_path.display()
                );
            }
            let rb = rollback_peers(&disabled_peers);
            let mut ctx = format!("Ensuring VISE host runtime for {}", spec.display_name);
            if !rb.is_empty() {
                ctx.push_str(&format!(" (rollback errors: {})", rb.join("; ")));
            }
            return Err(err.context(ctx));
        }
        let msg = format!("Failed to reconcile mod engines: {err:#}");
        eprintln!("{msg}");
        warnings.push(msg);
    }

    // 6. Sync Arabic locales cleanly.
    if let Err(err) = upgrade_bundled_arabic_locales(mods_dir, presets_dir) {
        let msg = format!("Failed to upgrade bundled Arabic locales: {err:#}");
        eprintln!("{msg}");
        warnings.push(msg);
    }
    match crate::arabic_mod::sync_mod_locales_for_mode_name(
        mods_dir,
        crate::arabic_mod::active_mode_name(mods_dir),
    ) {
        Ok(locale_warnings) => warnings.extend(locale_warnings),
        Err(err) => {
            let msg = format!("Failed to sync mod locales: {err}");
            eprintln!("{msg}");
            warnings.push(msg);
        }
    }

    Ok(BuiltinMenuSetResult {
        menus: builtin_menu_status_list_with_presets(mods_dir, presets_dir),
        conflict_switched,
        warnings,
    })
}

#[tauri::command]
pub fn builtin_menu_set_enabled(
    state: State<'_, crate::Launcher>,
    config: Config,
    id: String,
    enabled: bool,
) -> Reply<BuiltinMenuSetResult> {
    let _op_guard = acquire_mutation_guard(&state)?;
    reply((|| {
        let dir = mods_dir(&config)?;
        let presets = standard_mods_dir(&config)?;
        builtin_menu_set_enabled_inner(&dir, &presets, &id, enabled)
    })())
}

/// Startup upgrade migration for bundled built-in mod menus.
///
/// - Deletes stale `mods/removed/MangoMenu.asi` and `mods/removed/vise-menu.asi`.
/// - Upgrades existing copies in `mods/`, `mods/plugins/`, or `mods/disabled/`
///   in place when their SHA-256 differs from `manifest.json`, respecting `all_off`.
/// - Relocates an active root `mods/vise-menu.asi` into `mods/plugins/vise-menu.asi`
///   when `vise.ini` configures `plugins_dir = plugins` (unless `all_off`).
/// - Preserves user config files untouched.
pub fn migrate_legacy_builtin_menus(
    mods_dir: &Path,
    preset_dir: &Path,
    all_off: bool,
) -> std::result::Result<Vec<String>, String> {
    let Some(manifest) = load_builtin_menu_manifest(preset_dir) else {
        return Ok(Vec::new());
    };
    let mut actions = Vec::new();
    let removed_dir = mods_dir.join("removed");
    let disabled_dir = mods_dir.join(larp_modman::DISABLED_DIR);
    let plugins_dir = mods_dir.join("plugins");

    // 1. Delete stale copies inside mods/removed/.
    for spec in BUILTIN_MENUS {
        let stale = removed_dir.join(spec.asi_name);
        if stale.is_file() {
            std::fs::remove_file(&stale)
                .map_err(|e| format!("Failed to delete stale {}: {e}", stale.display()))?;
            actions.push(format!("deleted {}", stale.display()));
        }
    }

    // 2. Check whether vise.ini uses plugins_dir = plugins.
    let vise_uses_plugins = std::fs::read_to_string(mods_dir.join("vise.ini"))
        .map(|raw| {
            raw.lines().any(|line| {
                let trimmed = line.trim();
                if let Some((k, v)) = trimmed.split_once('=') {
                    k.trim().eq_ignore_ascii_case("plugins_dir")
                        && v.trim().trim_matches('"').eq_ignore_ascii_case("plugins")
                } else {
                    false
                }
            })
        })
        .unwrap_or(false);

    // 3. Upgrade existing copies in place and optionally relocate vise-menu.asi.
    for spec in BUILTIN_MENUS {
        let Some(expected_sha) = manifest
            .files
            .get(spec.payload_rel)
            .map(|f| f.sha256.as_str())
        else {
            continue;
        };
        let payload = preset_dir.join(spec.payload_rel);
        if !payload.is_file() {
            continue;
        }
        for candidate in [
            mods_dir.join(spec.asi_name),
            plugins_dir.join(spec.asi_name),
            disabled_dir.join(spec.asi_name),
        ] {
            if candidate.is_file()
                && !crate::arabic_mod::file_matches_sha256(&candidate, expected_sha)
            {
                copy_file_atomic(&payload, &candidate)
                    .map_err(|e| format!("Failed to upgrade {}: {e}", candidate.display()))?;
                actions.push(format!("upgraded {}", candidate.display()));
            }
        }
        if !all_off && spec.id == "vise-menu" && vise_uses_plugins {
            let root_vise = mods_dir.join("vise-menu.asi");
            let plugin_vise = plugins_dir.join("vise-menu.asi");
            if root_vise.is_file() && !plugin_vise.is_file() {
                move_file_replace(&root_vise, &plugin_vise).map_err(|e| {
                    format!(
                        "Failed to relocate {} to {}: {e}",
                        root_vise.display(),
                        plugin_vise.display()
                    )
                })?;
                actions.push(format!("relocated {} -> {}", root_vise.display(), plugin_vise.display()));
            }
        }
    }

    Ok(actions)
}

struct BundledLocaleUpgrade {
    companion_rel: &'static str,
    dest_rel: &'static str,
    prior_sha256: &'static str,
}

const BUNDLED_LOCALE_UPGRADES: &[BundledLocaleUpgrade] = &[
    BundledLocaleUpgrade {
        companion_rel: "vise-menu/locales/ar.json",
        dest_rel: "plugins/locales/ar.json",
        prior_sha256: "14a1c7e0659794abec328391925000141f562f9a49118432b238d932f42a45aa",
    },
    BundledLocaleUpgrade {
        companion_rel: "mango-menu/MangoMenu/locales/ar-SA.ini",
        dest_rel: "MangoMenu/locales/ar-SA.ini",
        prior_sha256: "9c877df8755c396854efbe4f18ba8ba3b9eb0b96bb1c2231c33716c4dc96011e",
    },
];

fn upgrade_bundled_arabic_locales_with_specs(
    dir: &Path,
    presets_dir: &Path,
    specs: &[BundledLocaleUpgrade],
) -> io::Result<()> {
    let companions = presets_dir.join("companions");
    for spec in specs {
        let src = companions.join(spec.companion_rel);
        if !src.is_file() {
            continue;
        }
        let dst = dir.join(spec.dest_rel);
        if !dst.exists()
            || crate::arabic_mod::file_matches_sha256(&dst, spec.prior_sha256)
        {
            copy_file_atomic(&src, &dst)?;
        }
    }
    Ok(())
}

fn upgrade_bundled_arabic_locales(dir: &Path, presets_dir: &Path) -> io::Result<()> {
    upgrade_bundled_arabic_locales_with_specs(dir, presets_dir, BUNDLED_LOCALE_UPGRADES)
}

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
                    let mut rollback_errs = Vec::new();
                    if let Err(rb_err) = larp_modman::enable(dir, peer) {
                        let msg = format!("re-enable {peer}: {rb_err}");
                        eprintln!("disable_exclusive_peers rollback failed: {msg}");
                        rollback_errs.push(msg);
                    }
                    for prev in disabled.iter().rev() {
                        if let Err(rb_err) = larp_modman::enable(dir, prev) {
                            let msg = format!("re-enable {prev}: {rb_err}");
                            eprintln!("disable_exclusive_peers rollback failed: {msg}");
                            rollback_errs.push(msg);
                        }
                    }
                    if !rollback_errs.is_empty() {
                        return Err(io::Error::new(
                            err.kind(),
                            format!(
                                "{err} (rollback errors: {})",
                                rollback_errs.join("; ")
                            ),
                        ));
                    }
                    return Err(err);
                }
                disabled.push(peer.to_owned());
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => {
                let mut rollback_errs = Vec::new();
                for prev in disabled.iter().rev() {
                    if let Err(rb_err) = larp_modman::enable(dir, prev) {
                        let msg = format!("re-enable {prev}: {rb_err}");
                        eprintln!("disable_exclusive_peers rollback failed: {msg}");
                        rollback_errs.push(msg);
                    }
                }
                if !rollback_errs.is_empty() {
                    return Err(io::Error::new(
                        err.kind(),
                        format!(
                            "{err} (rollback errors: {})",
                            rollback_errs.join("; ")
                        ),
                    ));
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
        let active = if spec.seed_dest_dir.is_empty() {
            dir.join(cfg)
        } else {
            dir.join(spec.seed_dest_dir).join(cfg)
        };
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
        let active = if spec.seed_dest_dir.is_empty() {
            dir.join(cfg)
        } else {
            dir.join(spec.seed_dest_dir).join(cfg)
        };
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
) -> Vec<String> {
    let mut errors = Vec::new();
    for prev in newly_synced.iter().rev() {
        if let Err(err) = stash_companions_on_disable(dir, prev) {
            let msg = format!("stash companions for {prev}: {err}");
            eprintln!("rollback_enabled failed: {msg}");
            errors.push(msg);
        }
    }
    for prev in enabled_ok.iter().rev() {
        if let Err(err) = larp_modman::disable(dir, prev) {
            let msg = format!("disable {prev}: {err}");
            eprintln!("rollback_enabled failed: {msg}");
            errors.push(msg);
        }
    }
    for peer in disabled_peers.iter().rev() {
        if let Err(err) = larp_modman::enable(dir, peer) {
            let msg = format!("re-enable peer {peer}: {err}");
            eprintln!("rollback_enabled failed: {msg}");
            errors.push(msg);
        }
    }
    errors
}

pub(crate) fn standard_mods_dir(config: &Config) -> Result<PathBuf> {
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

fn ensure_not_engine_managed(name: &str) -> io::Result<()> {
    if crate::mod_catalog::is_hidden_engine(name) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("{name} is managed automatically by the mod engine"),
        ));
    }
    Ok(())
}

fn reconcile_best_effort(config: &Config, dir: &Path) {
    if let Ok(presets) = standard_mods_dir(config) {
        let _ = crate::mod_catalog::reconcile_engines(dir, &presets);
    }
}

fn snapshot(dir: PathBuf) -> Result<ModList> {
    let mods = larp_modman::list(&dir)
        .with_context(|| format!("Reading {}", dir.display()))?
        .into_iter()
        .map(|entry| {
            let managed_by = if crate::mod_catalog::is_hidden_engine(&entry.name) {
                Some("mod_engine")
            } else {
                entry.managed_by.map(larp_modman::ManagedOwner::as_str)
            };
            ModRow {
                kind: entry.kind.as_str(),
                name: entry.name,
                path: entry.path,
                size: entry.size,
                enabled: entry.enabled,
                position: entry.position,
                managed_by,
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

fn change(config: &Config, operation: impl FnOnce(&Path) -> io::Result<()>) -> Result<ModList> {
    let dir = mods_dir(config)?;
    operation(&dir)?;
    reconcile_best_effort(config, &dir);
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

fn mods_set_all_off_inner(config: Config, off: bool) -> Reply<ModList> {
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
            let rollback_all_off = |synced: &[String], peers: &[String]| -> Vec<String> {
                let mut errs = rollback_enabled(&dir, &[], synced, peers);
                if let Err(rb_err) = larp_modman::set_all_off(&dir, true) {
                    let msg = format!("restore all_off: {rb_err}");
                    eprintln!("mods_set_all_off rollback failed: {msg}");
                    errs.push(msg);
                }
                errs
            };
            for m in existing.iter().filter(|m| m.managed_by.is_none() && m.enabled) {
                let is_exclusive = EXCLUSIVE_MOD_MENUS
                    .iter()
                    .any(|entry| entry.eq_ignore_ascii_case(&m.name));
                if is_exclusive {
                    if kept_exclusive_menu {
                        if let Err(err) = larp_modman::disable(&dir, &m.name)
                            .and_then(|()| stash_companions_on_disable(&dir, &m.name))
                        {
                            let rb = rollback_all_off(&synced_companions, &disabled_peers);
                            let mut ctx = format!("Disabling conflicting mod menu {}", m.name);
                            if !rb.is_empty() {
                                ctx.push_str(&format!(" (rollback errors: {})", rb.join("; ")));
                            }
                            return Err(anyhow::Error::new(err).context(ctx));
                        }
                        disabled_peers.push(m.name.clone());
                        continue;
                    }
                    kept_exclusive_menu = true;
                }
                if companion_spec(&m.name).is_some() {
                    if let Err(err) = sync_companions_on_enable(&dir, &presets, &m.name) {
                        let rb = rollback_all_off(&synced_companions, &disabled_peers);
                        let mut ctx = format!("Syncing companions for {}", m.name);
                        if !rb.is_empty() {
                            ctx.push_str(&format!(" (rollback errors: {})", rb.join("; ")));
                        }
                        return Err(anyhow::Error::new(err).context(ctx));
                    }
                    synced_companions.push(m.name.clone());
                }
            }
        }
        reconcile_best_effort(&config, &dir);
        snapshot(dir)
    })())
}

#[tauri::command]
pub fn mods_set_all_off(
    state: State<'_, crate::Launcher>,
    config: Config,
    off: bool,
) -> Reply<ModList> {
    let _op_guard = acquire_mutation_guard(&state)?;
    mods_set_all_off_inner(config, off)
}

fn mods_enable_inner(config: Config, name: String) -> Reply<ModList> {
    reply((|| {
        ensure_not_engine_managed(&name)?;
        let dir = mods_dir(&config)?;
        let presets = standard_mods_dir(&config)?;
        let was_all_off = larp_modman::is_all_off(&dir);
        if was_all_off {
            larp_modman::set_all_off(&dir, false)?;
        }
        let existing = larp_modman::list(&dir)?;
        let was_enabled = existing
            .iter()
            .any(|m| m.managed_by.is_none() && m.name.eq_ignore_ascii_case(&name) && m.enabled);
        let enabled_ok = if !was_enabled {
            if let Err(err) = larp_modman::enable(&dir, &name) {
                if was_all_off {
                    let _ = larp_modman::set_all_off(&dir, true);
                }
                return Err(err.into());
            }
            vec![name.clone()]
        } else {
            Vec::new()
        };
        let mut newly_synced: Vec<String> = Vec::new();
        if let Err(err) = sync_companions_on_enable(&dir, &presets, &name) {
            let mut rb = rollback_enabled(&dir, &enabled_ok, &newly_synced, &[]);
            if was_all_off {
                if let Err(rb_err) = larp_modman::set_all_off(&dir, true) {
                    rb.push(format!("restore all_off: {rb_err}"));
                }
            }
            let mut ctx = format!("Syncing companions for {name}");
            if !rb.is_empty() {
                ctx.push_str(&format!(" (rollback errors: {})", rb.join("; ")));
            }
            return Err(anyhow::Error::new(err).context(ctx));
        }
        if !was_enabled {
            newly_synced.push(name.clone());
        }
        if let Err(err) = disable_exclusive_peers(&dir, &name) {
            let mut rb = rollback_enabled(&dir, &enabled_ok, &newly_synced, &[]);
            if was_all_off {
                if let Err(rb_err) = larp_modman::set_all_off(&dir, true) {
                    rb.push(format!("restore all_off: {rb_err}"));
                }
            }
            let mut ctx = format!("Disabling conflicting mod menu for {name}");
            if !rb.is_empty() {
                ctx.push_str(&format!(" (rollback errors: {})", rb.join("; ")));
            }
            return Err(anyhow::Error::new(err).context(ctx));
        }
        if !exclusive_peers(&name).is_empty() {
            if let Err(err) = upgrade_bundled_arabic_locales(&dir, &presets) {
                eprintln!("Failed to upgrade bundled Arabic locales: {err:#}");
            }
            let _ = crate::arabic_mod::sync_mod_locales_for_mode_name(
                &dir,
                crate::arabic_mod::active_mode_name(&dir),
            );
        }
        reconcile_best_effort(&config, &dir);
        snapshot(dir)
    })())
}

#[tauri::command]
pub fn mods_enable(
    state: State<'_, crate::Launcher>,
    config: Config,
    name: String,
) -> Reply<ModList> {
    let _op_guard = acquire_mutation_guard(&state)?;
    mods_enable_inner(config, name)
}

fn mods_enable_many_inner(config: Config, names: Vec<String>) -> Reply<ModList> {
    reply((|| {
        for name in &names {
            ensure_not_engine_managed(name)?;
        }
        let dir = mods_dir(&config)?;
        let presets = standard_mods_dir(&config)?;
        let was_all_off = larp_modman::is_all_off(&dir);
        if was_all_off {
            larp_modman::set_all_off(&dir, false)?;
        }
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
                    let mut rb = rollback_enabled(&dir, &enabled_ok, &newly_synced, &disabled_peers);
                    if was_all_off {
                        if let Err(rb_err) = larp_modman::set_all_off(&dir, true) {
                            rb.push(format!("restore all_off: {rb_err}"));
                        }
                    }
                    let mut ctx = format!("Enabling {name}");
                    if !rb.is_empty() {
                        ctx.push_str(&format!(" (rollback errors: {})", rb.join("; ")));
                    }
                    return Err(anyhow::Error::new(err).context(ctx));
                }
                enabled_ok.push(name.clone());
            }
            if let Err(err) = sync_companions_on_enable(&dir, &presets, name) {
                let mut rb = rollback_enabled(&dir, &enabled_ok, &newly_synced, &disabled_peers);
                if was_all_off {
                    if let Err(rb_err) = larp_modman::set_all_off(&dir, true) {
                        rb.push(format!("restore all_off: {rb_err}"));
                    }
                }
                let mut ctx = format!("Syncing companions for {name}");
                if !rb.is_empty() {
                    ctx.push_str(&format!(" (rollback errors: {})", rb.join("; ")));
                }
                return Err(anyhow::Error::new(err).context(ctx));
            }
            if !was_enabled {
                newly_synced.push(name.clone());
            }
            match disable_exclusive_peers(&dir, name) {
                Ok(peers) => disabled_peers.extend(peers),
                Err(err) => {
                    let mut rb = rollback_enabled(&dir, &enabled_ok, &newly_synced, &disabled_peers);
                    if was_all_off {
                        if let Err(rb_err) = larp_modman::set_all_off(&dir, true) {
                            rb.push(format!("restore all_off: {rb_err}"));
                        }
                    }
                    let mut ctx = format!("Disabling conflicting mod menu for {name}");
                    if !rb.is_empty() {
                        ctx.push_str(&format!(" (rollback errors: {})", rb.join("; ")));
                    }
                    return Err(anyhow::Error::new(err).context(ctx));
                }
            }
            if !exclusive_peers(name).is_empty() {
                if let Err(err) = upgrade_bundled_arabic_locales(&dir, &presets) {
                    eprintln!("Failed to upgrade bundled Arabic locales: {err:#}");
                }
                let _ = crate::arabic_mod::sync_mod_locales_for_mode_name(
                    &dir,
                    crate::arabic_mod::active_mode_name(&dir),
                );
            }
        }
        reconcile_best_effort(&config, &dir);
        snapshot(dir)
    })())
}

#[tauri::command]
pub fn mods_enable_many(
    state: State<'_, crate::Launcher>,
    config: Config,
    names: Vec<String>,
) -> Reply<ModList> {
    let _op_guard = acquire_mutation_guard(&state)?;
    mods_enable_many_inner(config, names)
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

fn mods_restore_standard_mod_inner(config: Config, name: String) -> Reply<ModList> {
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
            if let Err(rm_err) = std::fs::remove_file(&dest) {
                eprintln!(
                    "mods_restore_standard_mod rollback failed to remove {}: {rm_err}",
                    dest.display()
                );
            }
            return Err(err.into());
        }
        if let Err(err) = upgrade_bundled_arabic_locales(&dir, &presets) {
            eprintln!("Failed to upgrade bundled Arabic locales: {err:#}");
        }
        let _ = crate::arabic_mod::sync_mod_locales_for_mode_name(
            &dir,
            crate::arabic_mod::active_mode_name(&dir),
        );
        reconcile_best_effort(&config, &dir);
        snapshot(dir)
    })())
}

#[tauri::command]
pub fn mods_restore_standard_mod(
    state: State<'_, crate::Launcher>,
    config: Config,
    name: String,
) -> Reply<ModList> {
    let _op_guard = acquire_mutation_guard(&state)?;
    mods_restore_standard_mod_inner(config, name)
}

fn mods_disable_inner(config: Config, name: String) -> Reply<ModList> {
    reply(change(&config, |dir| {
        ensure_not_engine_managed(&name)?;
        larp_modman::disable(dir, &name)?;
        stash_companions_on_disable(dir, &name)
    }))
}

#[tauri::command]
pub fn mods_disable(
    state: State<'_, crate::Launcher>,
    config: Config,
    name: String,
) -> Reply<ModList> {
    let _op_guard = acquire_mutation_guard(&state)?;
    mods_disable_inner(config, name)
}

fn mods_disable_many_inner(config: Config, names: Vec<String>) -> Reply<ModList> {
    reply(change(&config, |dir| {
        let existing = larp_modman::list(dir)?;
        for name in &names {
            ensure_not_engine_managed(name)?;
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
pub fn mods_disable_many(
    state: State<'_, crate::Launcher>,
    config: Config,
    names: Vec<String>,
) -> Reply<ModList> {
    let _op_guard = acquire_mutation_guard(&state)?;
    mods_disable_many_inner(config, names)
}

fn mods_remove_inner(config: Config, name: String) -> Reply<ModList> {
    reply(change(&config, |dir| {
        ensure_not_engine_managed(&name)?;
        larp_modman::remove(dir, &name)?;
        stash_companions_on_disable(dir, &name)
    }))
}

#[tauri::command]
pub fn mods_remove(
    state: State<'_, crate::Launcher>,
    config: Config,
    name: String,
) -> Reply<ModList> {
    let _op_guard = acquire_mutation_guard(&state)?;
    mods_remove_inner(config, name)
}

fn mods_remove_with_dependents_inner(
    config: Config,
    name: String,
    dependents: Vec<String>,
) -> Reply<ModList> {
    reply((|| {
        ensure_not_engine_managed(&name)?;
        for dep in &dependents {
            ensure_not_engine_managed(dep)?;
        }
        let dir = mods_dir(&config)?;
        let presets = standard_mods_dir(&config)?;
        let existing = larp_modman::list(&dir)?;
        let mut disabled_deps: Vec<String> = Vec::new();
        let mut stashed_deps: Vec<String> = Vec::new();

        let rollback = |dir: &Path, disabled: &[String], stashed: &[String]| -> Vec<String> {
            let mut errs = Vec::new();
            for dep in disabled.iter().rev() {
                if let Err(rb_err) = larp_modman::enable(dir, dep) {
                    let msg = format!("re-enable {dep}: {rb_err}");
                    eprintln!("mods_remove_with_dependents rollback failed: {msg}");
                    errs.push(msg);
                }
            }
            for dep in stashed.iter().rev() {
                if let Err(rb_err) = sync_companions_on_enable(dir, &presets, dep) {
                    let msg = format!("restore companions for {dep}: {rb_err}");
                    eprintln!("mods_remove_with_dependents rollback failed: {msg}");
                    errs.push(msg);
                }
            }
            errs
        };

        for dep in &dependents {
            if existing
                .iter()
                .any(|m| m.managed_by.is_none() && m.name.eq_ignore_ascii_case(dep) && m.enabled)
            {
                if let Err(err) = larp_modman::disable(&dir, dep) {
                    let rb = rollback(&dir, &disabled_deps, &stashed_deps);
                    let mut ctx = format!("Disabling {dep}");
                    if !rb.is_empty() {
                        ctx.push_str(&format!(" (rollback errors: {})", rb.join("; ")));
                    }
                    return Err(anyhow::Error::new(err).context(ctx));
                }
                disabled_deps.push(dep.clone());
            }
            if let Err(err) = stash_companions_on_disable(&dir, dep) {
                let rb = rollback(&dir, &disabled_deps, &stashed_deps);
                let mut ctx = format!("Stashing companions for {dep}");
                if !rb.is_empty() {
                    ctx.push_str(&format!(" (rollback errors: {})", rb.join("; ")));
                }
                return Err(anyhow::Error::new(err).context(ctx));
            }
            stashed_deps.push(dep.clone());
        }

        if let Err(err) = larp_modman::remove(&dir, &name) {
            let rb = rollback(&dir, &disabled_deps, &stashed_deps);
            let mut ctx = format!("Removing {name}");
            if !rb.is_empty() {
                ctx.push_str(&format!(" (rollback errors: {})", rb.join("; ")));
            }
            return Err(anyhow::Error::new(err).context(ctx));
        }
        stash_companions_on_disable(&dir, &name)?;
        reconcile_best_effort(&config, &dir);
        snapshot(dir)
    })())
}

#[tauri::command]
pub fn mods_remove_with_dependents(
    state: State<'_, crate::Launcher>,
    config: Config,
    name: String,
    dependents: Vec<String>,
) -> Reply<ModList> {
    let _op_guard = acquire_mutation_guard(&state)?;
    mods_remove_with_dependents_inner(config, name, dependents)
}

fn mods_add_inner(config: Config, source: PathBuf, overwrite: bool) -> Reply<ModList> {
    reply(change(&config, |dir| {
        let was_all_off = larp_modman::is_all_off(dir);
        if was_all_off {
            larp_modman::set_all_off(dir, false)?;
        }
        let res = if source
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
        };
        if res.is_err() && was_all_off {
            let _ = larp_modman::set_all_off(dir, true);
        }
        res
    }))
}

#[tauri::command]
pub fn mods_add(
    state: State<'_, crate::Launcher>,
    config: Config,
    source: PathBuf,
    overwrite: bool,
) -> Reply<ModList> {
    let _op_guard = acquire_mutation_guard(&state)?;
    mods_add_inner(config, source, overwrite)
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
    let mut manifest_path: Option<PathBuf> = None;
    if !companions.is_empty() {
        let manifests = dir.join(larp_modman::MANIFESTS_DIR);
        if let Err(err) = std::fs::create_dir_all(&manifests) {
            restore_backup(&moved, &backed_up);
            return Err(err);
        }
        let path = manifests.join(format!("{}.txt", top_mods[0].to_ascii_lowercase()));
        if let Err(err) = std::fs::write(&path, companions.join("\r\n") + "\r\n") {
            restore_backup(&moved, &backed_up);
            return Err(err);
        }
        manifest_path = Some(path);
    }
    if let Some(added_name) = top_mods
        .iter()
        .rev()
        .find(|name| !exclusive_peers(name).is_empty())
    {
        if let Err(err) = disable_exclusive_peers(dir, added_name) {
            if let Some(path) = manifest_path.as_deref() {
                let _ = std::fs::remove_file(path);
            }
            restore_backup(&moved, &backed_up);
            return Err(err);
        }
    }
    drop(backup);
    Ok(())
}

fn mods_set_order_inner(config: Config, name: String, position: usize) -> Reply<ModList> {
    reply(change(&config, |dir| {
        ensure_not_engine_managed(&name)?;
        larp_modman::set_order(dir, &name, position)
    }))
}

#[tauri::command]
pub fn mods_set_order(
    state: State<'_, crate::Launcher>,
    config: Config,
    name: String,
    position: usize,
) -> Reply<ModList> {
    let _op_guard = acquire_mutation_guard(&state)?;
    mods_set_order_inner(config, name, position)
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

        mods_add_inner(config.clone(), source.clone(), false).unwrap();
        assert!(mods_add_inner(config.clone(), source.clone(), false).is_err());
        mods_add_inner(config.clone(), source, true).unwrap();

        let second = root.path().join("two.asi");
        fs::write(&second, b"mod").unwrap();
        mods_add_inner(config.clone(), second, false).unwrap();

        let moved = mods_set_order_inner(config.clone(), "two.asi".into(), 1).unwrap();
        assert_eq!(
            names(&moved),
            [
                ("two.asi", Some(1), None),
                ("One.dll", Some(2), None),
            ]
        );

        let disabled = mods_disable_inner(config.clone(), "two.asi".into()).unwrap();
        assert_eq!(
            names(&disabled),
            [
                ("One.dll", Some(1), None),
                ("two.asi", None, None),
            ]
        );

        let reenabled = mods_enable_inner(config.clone(), "two.asi".into()).unwrap();
        assert_eq!(
            names(&reenabled),
            [
                ("two.asi", Some(1), None),
                ("One.dll", Some(2), None),
            ]
        );

        assert!(mods_set_all_off_inner(config.clone(), true).unwrap().all_off);
        assert!(!mods_set_all_off_inner(config.clone(), false).unwrap().all_off);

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
        assert!(mods_disable_inner(config.clone(), "gta6_arabic_fr.dll".into()).is_err());
        assert!(mods_enable_inner(config.clone(), "gta6_arabic_fr.dll".into()).is_err());
        assert!(mods_remove_inner(config.clone(), "gta6_arabic_fr.dll".into()).is_err());
        assert!(mods_set_order_inner(config.clone(), "gta6_arabic_fr.dll".into(), 1).is_err());
        let spoof = root.path().join("gta6_arabic_fr.dll");
        fs::write(&spoof, b"spoof").unwrap();
        assert!(mods_add_inner(config.clone(), spoof, true).is_err());
        assert_eq!(fs::read(dir.join("gta6_arabic_fr.dll")).unwrap(), b"arabic");

        let left = mods_remove_inner(config.clone(), "One.dll".into()).unwrap();
        assert_eq!(
            names(&left),
            [
                ("gta6_arabic_fr.dll", None, Some("arabic_localization")),
                ("two.asi", Some(1), None),
            ]
        );
        assert!(dir.join("removed").join("One.dll").is_file());

        assert!(mods_remove_inner(config, r"..\DukkanGamesEngine.exe".into()).is_err());
        assert!(root.path().join("DukkanGamesEngine.exe").is_file());
    }

    #[test]
    fn nothing_works_until_engine_exe_is_chosen() {
        let config = Config::default();
        assert!(mods_list(config.clone()).is_err());
        assert!(mods_set_all_off_inner(config.clone(), true).is_err());
        assert!(folder_to_open(&config).is_err());
    }

    #[test]
    fn nothing_is_written_when_engine_sits_in_game_folder() {
        let root = tempfile::tempdir().unwrap();
        let (config, source) = setup(root.path());
        fs::write(root.path().join(larp_modman::GAME_EXE), b"game").unwrap();

        assert!(mods_list(config.clone()).unwrap().game_folder.is_some());
        assert!(mods_add_inner(config.clone(), source, false).is_err());
        assert!(mods_set_all_off_inner(config.clone(), true).is_err());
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

        let listed = mods_add_inner(config.clone(), zip_path.clone(), false).unwrap();
        assert_eq!(listed.mods.len(), 1);
        assert_eq!(listed.mods[0].name, "phonemod-v6.dll");

        let mods_dir = root.path().join("mods");
        assert!(mods_dir.join("phonemod-v6.dll").is_file());
        assert!(mods_dir.join("pandamart.ini").is_file());
        assert!(mods_dir.join("catalog").join("buildings").join("a.png").is_file());
        assert!(!mods_dir.join("README.txt").exists());
        assert!(!mods_dir.join("source.zip").exists());

        // Overwrite protection rejects duplicate install cleanly.
        let err = mods_add_inner(config.clone(), zip_path.clone(), false).unwrap_err();
        assert!(err.contains("already installed"), "{err}");

        // Disabling preserves companion assets; removing cleans them up safely.
        mods_disable_inner(config.clone(), "phonemod-v6.dll".into()).unwrap();
        assert!(mods_dir.join("pandamart.ini").is_file());
        mods_enable_inner(config.clone(), "phonemod-v6.dll".into()).unwrap();
        mods_remove_inner(config, "phonemod-v6.dll".into()).unwrap();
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
        assert!(mods_add_inner(config.clone(), bad_zip, false).is_err());
        assert!(!root.path().join("outside.dll").exists());

        let no_bin = root.path().join("docs-only.zip");
        write_test_zip(&no_bin, &[("README.txt", b"only-docs")]);
        assert!(mods_add_inner(config.clone(), no_bin, false).is_err());

        let dup_zip = root.path().join("dup.zip");
        write_test_zip(&dup_zip, &[("mods/a.dll", b"one"), ("mods/A.dll", b"two")]);
        assert!(mods_add_inner(config, dup_zip, false).is_err());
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
        let err = mods_add_inner(config, zip_path, false).unwrap_err();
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
        mods_add_inner(config.clone(), source, false).unwrap();
        mods_add_inner(config.clone(), plugin, false).unwrap();
        mods_disable_inner(config.clone(), "One.dll".into()).unwrap();
        mods_disable_inner(config.clone(), "plugin.asi".into()).unwrap();

        let enabled = mods_enable_many_inner(
            config.clone(),
            vec!["One.dll".into(), "plugin.asi".into()],
        )
        .unwrap();
        assert!(enabled.mods.iter().all(|m| m.enabled));

        let idempotent = mods_enable_many_inner(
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
        let standard_dir = root.path().join("presets").join("standard-mods");
        let presets_dir = standard_dir.join("companions").join("vise-host");
        fs::create_dir_all(&disabled_dir).unwrap();
        fs::create_dir_all(presets_dir.join("profiles")).unwrap();
        fs::write(standard_dir.join("xinput1_4.dll"), b"proxy").unwrap();
        fs::write(presets_dir.join("ViceHook.dll"), b"vh").unwrap();
        fs::write(presets_dir.join("vise_core.dll"), b"vc").unwrap();
        fs::write(presets_dir.join("profiles").join("1.0.2.1.json"), b"{}").unwrap();
        fs::write(presets_dir.join("profiles").join("natives.1.0.2.1.json"), b"{}").unwrap();
        fs::write(presets_dir.join("vise.ini"), b"[vise]\nplugins_dir = .\n").unwrap();
        fs::write(disabled_dir.join("demo.asi"), b"demo").unwrap();

        // Hidden mod engine rejects manual toggle/remove calls.
        assert!(mods_enable_inner(config.clone(), "xinput1_4.dll".into())
            .unwrap_err()
            .contains("managed automatically"));
        assert!(mods_disable_inner(config.clone(), "xinput1_4.dll".into())
            .unwrap_err()
            .contains("managed automatically"));
        assert!(mods_remove_inner(config.clone(), "xinput1_4.dll".into())
            .unwrap_err()
            .contains("managed automatically"));

        // Enabling a real plugin automatically activates vise-host runtime files.
        let enabled = mods_enable_inner(config.clone(), "demo.asi".into()).unwrap();
        assert!(enabled.mods.iter().any(|m| m.name == "demo.asi" && m.enabled));
        assert!(enabled
            .mods
            .iter()
            .any(|m| m.name == "xinput1_4.dll" && m.managed_by == Some("mod_engine")));
        assert!(mods_dir.join("ViceHook.dll").is_file());
        assert!(mods_dir.join("vise_core.dll").is_file());
        assert!(mods_dir.join("profiles").join("1.0.2.1.json").is_file());
        assert!(mods_dir.join("profiles").join("natives.1.0.2.1.json").is_file());
        assert!(mods_dir.join("vise.ini").is_file());

        // User edits to vise.ini survive disable + re-enable; runtime files and empty profiles dir are stashed.
        fs::write(mods_dir.join("vise.ini"), b"[vise]\nplugins_dir = .\ncustom = 1\n").unwrap();
        let disabled = mods_disable_inner(config.clone(), "demo.asi".into()).unwrap();
        assert!(disabled.mods.iter().any(|m| m.name == "demo.asi" && !m.enabled));
        assert!(!mods_dir.join("xinput1_4.dll").exists());
        assert!(!mods_dir.join("ViceHook.dll").exists());
        assert!(!mods_dir.join("vise_core.dll").exists());
        assert!(!mods_dir.join("profiles").exists());
        assert!(mods_dir.join("vise.ini").is_file());

        mods_enable_many_inner(config.clone(), vec!["demo.asi".into()]).unwrap();
        assert!(mods_dir.join("ViceHook.dll").is_file());
        assert!(mods_dir.join("vise_core.dll").is_file());
        assert!(mods_dir.join("profiles").join("1.0.2.1.json").is_file());
        assert!(mods_dir.join("profiles").join("natives.1.0.2.1.json").is_file());
        assert!(fs::read_to_string(mods_dir.join("vise.ini")).unwrap().contains("custom = 1"));

        // disable_many disables dependent plugins and stashes host runtime files idempotently.
        fs::write(mods_dir.join("vise-menu.asi"), b"menu").unwrap();
        let after_many = mods_disable_many_inner(
            config.clone(),
            vec!["vise-menu.asi".into(), "demo.asi".into()],
        )
        .unwrap();
        assert!(after_many.mods.iter().all(|m| !m.enabled));
        assert!(!mods_dir.join("ViceHook.dll").exists());
        assert!(!mods_dir.join("profiles").exists());
        let idempotent = mods_disable_many_inner(
            config.clone(),
            vec!["vise-menu.asi".into(), "demo.asi".into()],
        )
        .unwrap();
        assert!(idempotent.mods.iter().all(|m| !m.enabled));

        mods_enable_inner(config.clone(), "demo.asi".into()).unwrap();
        mods_remove_inner(config, "demo.asi".into()).unwrap();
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
        let err = mods_restore_standard_mod_inner(config.clone(), "xinput1_4.dll".into()).unwrap_err();
        assert!(err.contains("ViceHook.dll"), "{err}");
        assert!(!mods_dir.join(larp_modman::DISABLED_DIR).join("xinput1_4.dll").exists());

        fs::write(comp.join("ViceHook.dll"), b"vh").unwrap();
        fs::write(comp.join("vise_core.dll"), b"vc").unwrap();
        fs::write(comp.join("profiles").join("1.0.2.1.json"), b"{}").unwrap();
        fs::write(comp.join("profiles").join("natives.1.0.2.1.json"), b"{}").unwrap();
        fs::write(comp.join("vise.ini"), b"[vise]\ndefault = 1\n").unwrap();

        fs::create_dir_all(&mods_dir).unwrap();
        fs::write(mods_dir.join("vise.ini"), b"[vise]\nuser = 1\n").unwrap();

        let restored = mods_restore_standard_mod_inner(config, "xinput1_4.dll".into()).unwrap();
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
        let standard_dir = root.path().join("presets").join("standard-mods");
        let comp = standard_dir.join("companions").join("vise-host");
        fs::create_dir_all(&disabled).unwrap();
        fs::create_dir_all(comp.join("profiles")).unwrap();
        fs::write(disabled.join("demo.asi"), b"demo").unwrap();
        fs::write(standard_dir.join("xinput1_4.dll"), b"proxy").unwrap();
        fs::write(comp.join("ViceHook.dll"), b"vh").unwrap();
        fs::write(comp.join("vise_core.dll"), b"vc").unwrap();
        fs::write(comp.join("profiles").join("1.0.2.1.json"), b"{}").unwrap();
        fs::write(comp.join("profiles").join("natives.1.0.2.1.json"), b"{}").unwrap();

        let err = mods_enable_many_inner(
            config.clone(),
            vec!["demo.asi".into(), "missing-mod.asi".into()],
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
        let standard_dir = root.path().join("presets").join("standard-mods");
        let comp = standard_dir.join("companions").join("vise-host");
        fs::create_dir_all(&disabled).unwrap();
        fs::create_dir_all(comp.join("profiles")).unwrap();
        fs::write(disabled.join("demo.asi"), b"demo").unwrap();
        fs::write(standard_dir.join("xinput1_4.dll"), b"proxy").unwrap();
        fs::write(comp.join("ViceHook.dll"), b"vh").unwrap();
        fs::write(comp.join("vise_core.dll"), b"vc").unwrap();
        fs::write(comp.join("profiles").join("1.0.2.1.json"), b"{}").unwrap();
        fs::write(comp.join("profiles").join("natives.1.0.2.1.json"), b"{}").unwrap();
        fs::write(comp.join("vise.ini"), b"[vise]\nkeep = 1\n").unwrap();

        mods_enable_inner(config.clone(), "demo.asi".into()).unwrap();
        assert!(mods_dir.join("ViceHook.dll").is_file());

        let off = mods_set_all_off_inner(config.clone(), true).unwrap();
        assert!(off.all_off);
        assert!(!mods_dir.join("xinput1_4.dll").exists());
        assert!(!mods_dir.join("ViceHook.dll").exists());
        assert!(!mods_dir.join("vise_core.dll").exists());
        assert!(!mods_dir.join("profiles").exists());
        assert!(mods_dir.join("vise.ini").is_file());

        let on = mods_set_all_off_inner(config, false).unwrap();
        assert!(!on.all_off);
        assert!(mods_dir.join("xinput1_4.dll").is_file());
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
        mods_add_inner(config.clone(), v1, false).unwrap();
        assert_eq!(fs::read(mods_dir.join("pkg.dll")).unwrap(), b"v1");

        let v2 = root.path().join("mod-v2.zip");
        write_test_zip(
            &v2,
            &[("mods/pkg.dll", b"v2"), ("mods/pkg.ini", b"v2-ini")],
        );
        mods_add_inner(config, v2, true).unwrap();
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

        let err = mods_remove_with_dependents_inner(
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

        let after_vise = mods_enable_inner(config.clone(), "vise-menu.asi".into()).unwrap();
        assert!(after_vise.mods.iter().any(|m| m.name == "vise-menu.asi" && m.enabled));
        assert!(after_vise.mods.iter().any(|m| m.name == "MangoMenu.asi" && !m.enabled));

        let after_mango = mods_enable_inner(config.clone(), "MangoMenu.asi".into()).unwrap();
        assert!(after_mango.mods.iter().any(|m| m.name == "MangoMenu.asi" && m.enabled));
        assert!(after_mango.mods.iter().any(|m| m.name == "vise-menu.asi" && !m.enabled));

        let after_back = mods_enable_inner(config.clone(), "vise-menu.asi".into()).unwrap();
        assert!(after_back.mods.iter().any(|m| m.name == "vise-menu.asi" && m.enabled));
        assert!(after_back.mods.iter().any(|m| m.name == "MangoMenu.asi" && !m.enabled));

        let after_many = mods_enable_many_inner(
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

        let list = mods_set_all_off_inner(config, false).unwrap();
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

    #[test]
    fn bundled_locale_upgrade_replaces_prior_hash_and_preserves_user_edits() {
        let root = tempfile::tempdir().unwrap();
        let mods_dir = root.path().join("mods");
        let presets_dir = root.path().join("presets").join("standard-mods");
        let src_vise = presets_dir.join("companions/vise-menu/locales/ar.json");
        let src_mango = presets_dir.join("companions/mango-menu/MangoMenu/locales/ar-SA.ini");
        fs::create_dir_all(src_vise.parent().unwrap()).unwrap();
        fs::create_dir_all(src_mango.parent().unwrap()).unwrap();
        fs::write(&src_vise, b"{\"new\":\"vise\"}").unwrap();
        fs::write(&src_mango, b"new=mango\n").unwrap();

        // Missing files get installed.
        upgrade_bundled_arabic_locales(&mods_dir, &presets_dir).unwrap();
        assert_eq!(
            fs::read_to_string(mods_dir.join("plugins/locales/ar.json")).unwrap(),
            "{\"new\":\"vise\"}"
        );
        assert!(!mods_dir.join("locales/ar.json").exists());
        assert_eq!(
            fs::read_to_string(mods_dir.join("MangoMenu/locales/ar-SA.ini")).unwrap(),
            "new=mango\n"
        );

        // User-modified files are preserved.
        fs::write(
            mods_dir.join("plugins/locales/ar.json"),
            b"{\"user\":\"custom\"}",
        )
        .unwrap();
        fs::write(mods_dir.join("MangoMenu/locales/ar-SA.ini"), b"user=custom\n").unwrap();
        upgrade_bundled_arabic_locales(&mods_dir, &presets_dir).unwrap();
        assert_eq!(
            fs::read_to_string(mods_dir.join("plugins/locales/ar.json")).unwrap(),
            "{\"user\":\"custom\"}"
        );
        assert_eq!(
            fs::read_to_string(mods_dir.join("MangoMenu/locales/ar-SA.ini")).unwrap(),
            "user=custom\n"
        );

        // Files matching prior_sha256 are replaced with the bundled copy.
        let prior_spec = [BundledLocaleUpgrade {
            companion_rel: "vise-menu/locales/ar.json",
            dest_rel: "plugins/locales/ar.json",
            prior_sha256: "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
        }];
        fs::write(mods_dir.join("plugins/locales/ar.json"), b"").unwrap();
        upgrade_bundled_arabic_locales_with_specs(&mods_dir, &presets_dir, &prior_spec).unwrap();
        assert_eq!(
            fs::read_to_string(mods_dir.join("plugins/locales/ar.json")).unwrap(),
            "{\"new\":\"vise\"}"
        );
    }

    #[test]
    fn builtin_menu_peer_first_disable_and_rollback_on_bad_sha() {
        use sha2::{Digest, Sha256};

        let sha_hex = |data: &[u8]| -> String {
            let digest = Sha256::digest(data);
            digest.iter().map(|b| format!("{b:02x}")).collect()
        };

        let root = tempfile::tempdir().unwrap();
        let mods_dir = root.path().join("mods");
        let presets = root.path().join("presets").join("standard-mods");
        let mango_bytes = b"mango-v2";
        let vise_bytes = b"vise-v2";

        fs::create_dir_all(presets.join("builtin-menus/mango-menu")).unwrap();
        fs::create_dir_all(presets.join("builtin-menus/vise-menu")).unwrap();
        fs::create_dir_all(presets.join("companions/mango-menu/MangoMenu/locales")).unwrap();
        fs::create_dir_all(presets.join("companions/vise-menu/locales")).unwrap();
        fs::create_dir_all(presets.join("companions/vise-host/plugins")).unwrap();
        fs::write(presets.join("builtin-menus/mango-menu/MangoMenu.asi"), mango_bytes).unwrap();
        fs::write(presets.join("builtin-menus/vise-menu/vise-menu.asi"), vise_bytes).unwrap();
        fs::write(
            presets.join("companions/mango-menu/MangoMenu/locales/ar-SA.ini"),
            b"k=v\n",
        )
        .unwrap();
        fs::write(
            presets.join("companions/vise-menu/locales/ar.json"),
            b"{\"a\":\"b\"}",
        )
        .unwrap();
        fs::write(presets.join("xinput1_4.dll"), b"proxy").unwrap();
        fs::write(presets.join("companions/vise-host/ViceHook.dll"), b"vh").unwrap();
        fs::write(presets.join("companions/vise-host/vise_core.dll"), b"vc").unwrap();
        fs::write(presets.join("companions/vise-host/vise-bundle.json"), b"{}").unwrap();
        fs::write(
            presets.join("companions/vise-host/vise.ini"),
            b"[vise]\nplugins_dir = plugins\n",
        )
        .unwrap();
        fs::write(
            presets.join("companions/vise-host/plugins/vise-luau.asi"),
            b"luau",
        )
        .unwrap();

        let manifest = serde_json::json!({
            "schemaVersion": 1,
            "files": {
                "builtin-menus/mango-menu/MangoMenu.asi": { "sha256": sha_hex(mango_bytes), "sizeBytes": mango_bytes.len() },
                "builtin-menus/vise-menu/vise-menu.asi": { "sha256": sha_hex(vise_bytes), "sizeBytes": vise_bytes.len() },
            }
        });
        fs::write(
            presets.join("builtin-menus/manifest.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();

        // Enable MangoMenu and add a user config file that must survive switching.
        let r1 = builtin_menu_set_enabled_inner(&mods_dir, &presets, "mango-menu", true).unwrap();
        assert!(r1.conflict_switched.is_none());
        assert!(mods_dir.join("MangoMenu.asi").is_file());
        assert!(mods_dir.join("MangoMenu/locales/ar-SA.ini").is_file());
        fs::write(mods_dir.join("MangoMenu/settings.ini"), b"user=keep\n").unwrap();

        // Switch to VISE Menu: MangoMenu disabled first, companions stashed, user config kept.
        let r2 = builtin_menu_set_enabled_inner(&mods_dir, &presets, "vise-menu", true).unwrap();
        assert_eq!(r2.conflict_switched.as_deref(), Some("MangoMenu.asi"));
        assert!(!mods_dir.join("MangoMenu.asi").exists());
        assert!(mods_dir.join("disabled/MangoMenu.asi").is_file());
        assert!(mods_dir
            .join("disabled/.builtin-companions/mango-menu/MangoMenu/locales/ar-SA.ini")
            .is_file());
        let mango_ini = fs::read_to_string(mods_dir.join("MangoMenu/settings.ini")).unwrap();
        assert!(mango_ini.contains("user=keep\n"), "{mango_ini}");
        assert!(mods_dir.join("plugins/vise-menu.asi").is_file());
        assert!(mods_dir.join("plugins/locales/ar.json").is_file());
        assert!(mods_dir.join("xinput1_4.dll").is_file());

        // Corrupt mango-menu payload SHA-256 (same size) and attempt switch back: VISE Menu must be rolled back to enabled.
        fs::write(presets.join("builtin-menus/mango-menu/MangoMenu.asi"), b"corrupt!").unwrap();
        let err = builtin_menu_set_enabled_inner(&mods_dir, &presets, "mango-menu", true)
            .unwrap_err()
            .to_string();
        assert!(err.contains("SHA-256 mismatch"), "{err}");
        assert!(mods_dir.join("plugins/vise-menu.asi").is_file());
        assert!(mods_dir.join("plugins/locales/ar.json").is_file());
        assert!(!mods_dir.join("MangoMenu.asi").exists());
    }

    #[test]
    fn migrate_legacy_builtin_menus_upgrades_cleans_removed_and_respects_all_off() {
        use sha2::{Digest, Sha256};

        let sha_hex = |data: &[u8]| -> String {
            let digest = Sha256::digest(data);
            digest.iter().map(|b| format!("{b:02x}")).collect()
        };

        let root = tempfile::tempdir().unwrap();
        let mods_dir = root.path().join("mods");
        let presets = root.path().join("presets").join("standard-mods");
        let mango_new = b"mango-new-binary";
        let vise_new = b"vise-new-binary";

        fs::create_dir_all(presets.join("builtin-menus/mango-menu")).unwrap();
        fs::create_dir_all(presets.join("builtin-menus/vise-menu")).unwrap();
        fs::write(presets.join("builtin-menus/mango-menu/MangoMenu.asi"), mango_new).unwrap();
        fs::write(presets.join("builtin-menus/vise-menu/vise-menu.asi"), vise_new).unwrap();
        let manifest = serde_json::json!({
            "schemaVersion": 1,
            "files": {
                "builtin-menus/mango-menu/MangoMenu.asi": { "sha256": sha_hex(mango_new) },
                "builtin-menus/vise-menu/vise-menu.asi": { "sha256": sha_hex(vise_new) },
            }
        });
        fs::write(
            presets.join("builtin-menus/manifest.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();

        fs::create_dir_all(mods_dir.join("removed")).unwrap();
        fs::create_dir_all(mods_dir.join("disabled")).unwrap();
        fs::create_dir_all(mods_dir.join("MangoMenu")).unwrap();
        fs::write(mods_dir.join("removed/MangoMenu.asi"), b"old-removed-mango").unwrap();
        fs::write(mods_dir.join("removed/vise-menu.asi"), b"old-removed-vise").unwrap();
        fs::write(mods_dir.join("disabled/MangoMenu.asi"), b"old-disabled-mango").unwrap();
        fs::write(mods_dir.join("vise-menu.asi"), b"old-root-vise").unwrap();
        fs::write(mods_dir.join("vise.ini"), b"[vise]\nplugins_dir = plugins\n").unwrap();
        fs::write(mods_dir.join("MangoMenu/settings.ini"), b"keep=1\n").unwrap();

        // With all_off = true: deletes removed/, upgrades in place, does NOT relocate root vise-menu.asi or enable disabled MangoMenu.
        let actions = migrate_legacy_builtin_menus(&mods_dir, &presets, true).unwrap();
        assert!(!actions.is_empty());
        assert!(!mods_dir.join("removed/MangoMenu.asi").exists());
        assert!(!mods_dir.join("removed/vise-menu.asi").exists());
        assert_eq!(fs::read(mods_dir.join("disabled/MangoMenu.asi")).unwrap(), mango_new);
        assert!(!mods_dir.join("MangoMenu.asi").exists());
        assert_eq!(fs::read(mods_dir.join("vise-menu.asi")).unwrap(), vise_new);
        assert!(!mods_dir.join("plugins/vise-menu.asi").exists());
        assert_eq!(
            fs::read_to_string(mods_dir.join("MangoMenu/settings.ini")).unwrap(),
            "keep=1\n"
        );

        // With all_off = false: relocates root vise-menu.asi into plugins/.
        migrate_legacy_builtin_menus(&mods_dir, &presets, false).unwrap();
        assert!(!mods_dir.join("vise-menu.asi").exists());
        assert_eq!(fs::read(mods_dir.join("plugins/vise-menu.asi")).unwrap(), vise_new);
    }
}

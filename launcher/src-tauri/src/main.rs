#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod arabic_mod;
mod bindings;
mod budget;
mod config;
mod cpu;
mod diagnostics;
mod dukkan_config;
mod hardware;
mod mods;
mod pcsetup;
mod process;
mod receipt_gate;
mod runtimes;
mod settings;
mod shader_prep;
mod updater;

use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use anyhow::{Context, Result, ensure};
use config::{Config, LaunchOptions, validate_path};
use serde::Serialize;
use settings::Values;
use tauri::{AppHandle, Emitter, Manager, State, WindowEvent, async_runtime};

#[derive(Clone)]
struct Launcher {
    base: PathBuf,
    operations: Arc<Mutex<()>>,
    settings_io: Arc<Mutex<()>>,
    runner: process::Runner,
}

type Reply<T> = std::result::Result<T, String>;

fn reply<T>(result: Result<T>) -> Reply<T> {
    result.map_err(|error| format!("{error:#}"))
}

fn lock_unpoisoned<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Bootstrap {
    app_version: String,
    updates_enabled: bool,
    language: Option<String>,
    audio_muted: bool,
    has_saved_config: bool,
    from_v1_rollback: bool,
    config: Config,
    config_path: PathBuf,
    default_launch: LaunchOptions,
    definitions: Vec<settings::Definition>,
    notice: Option<String>,
    saves_recovered: usize,
}

fn bootstrap_with_options(
    base: &Path,
    fallback_game_override: Option<PathBuf>,
    allow_global_io: bool,
    allow_config_save: bool,
) -> Bootstrap {
    let has_saved_config = Config::read_saved(base).ok().flatten().is_some();
    let dukkan_cfg = if allow_global_io {
        dukkan_config::load_default()
    } else {
        dukkan_config::DukkanConfig::default()
    };
    let saved_language = if allow_global_io {
        dukkan_config::saved_language_default()
    } else {
        None
    };
    let (mut config, notice) = match Config::load(base) {
        Ok(config) => (config, None),
        Err(error) => (Config::initial(base), Some(format!("{error:#}"))),
    };
    let beside_game = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().and_then(Path::parent).map(|p| p.join("Game Files")));
    let current_valid = !config.paths.game_dir.as_os_str().is_empty()
        && config.paths.game_dir.join(config::GAME_EXE).is_file();
    if config.paths.game_dir.as_os_str().is_empty() || !current_valid {
        let dukkan_game_dir = PathBuf::from(dukkan_cfg.game_path.trim());
        let fallback_game_dir = fallback_game_override
            .filter(|d| d.join(config::GAME_EXE).is_file())
            .or_else(|| {
                if !dukkan_game_dir.as_os_str().is_empty()
                    && dukkan_game_dir.join(config::GAME_EXE).is_file()
                {
                    Some(dukkan_game_dir)
                } else {
                    beside_game
                        .filter(|d| d.join(config::GAME_EXE).is_file())
                        .or_else(|| {
                            if !allow_global_io || cfg!(test) {
                                None
                            } else {
                                pcsetup::auto_find_game_dir(Some(base))
                            }
                        })
                }
            });
        if let Some(found_game_dir) = fallback_game_dir {
            config.paths.game_dir = found_game_dir.clone();
            if allow_global_io && !cfg!(test) {
                let _ = dukkan_config::sync_game_path_default(&found_game_dir);
            }
            let game_data = found_game_dir.join("data");
            let current_has_saves = pcsetup::has_saved_game_data(&config.paths.data_dir);
            let game_has_saves = pcsetup::has_saved_game_data(&game_data);
            if !current_has_saves
                && game_has_saves
                && (config.paths.data_dir.as_os_str().is_empty()
                    || config.paths.data_dir == base.join("data"))
                && game_data.is_dir()
            {
                config.paths.data_dir = game_data;
            }
            let game_bindings = found_game_dir.join("bindings.ini");
            if config.paths.bindings.as_os_str().is_empty() && game_bindings.is_file() {
                config.paths.bindings = game_bindings;
            }
            if allow_config_save && !config.paths.data_dir.as_os_str().is_empty() {
                let _ = config.save(base);
            }
        }
    }
    let saves_recovered = if allow_global_io && !config.paths.data_dir.as_os_str().is_empty() {
        let recovery_sources = [
            base.join("data"),
            config.paths.game_dir.join("data"),
            base.to_path_buf(),
        ];
        let restored = pcsetup::auto_recover_saves_from_vault(&config.paths.data_dir, &recovery_sources)
            .unwrap_or(0);
        let _ = pcsetup::sync_saves_to_vault(&config.paths.data_dir);
        restored
    } else {
        0
    };
    let from_v1_rollback = std::env::args().any(|a| a == "--from-v1-rollback")
        || {
            let marker = base.join(".from-v1-rollback");
            if marker.is_file() {
                let _ = fs::remove_file(&marker);
                true
            } else {
                false
            }
        };
    Bootstrap {
        app_version: updater::CURRENT_VERSION.to_owned(),
        updates_enabled: !updater::REPO.is_empty(),
        language: saved_language,
        audio_muted: dukkan_cfg.audio_muted,
        has_saved_config,
        from_v1_rollback,
        config,
        config_path: base.join("launcher-config.json"),
        default_launch: LaunchOptions::default(),
        definitions: settings::definitions(),
        notice,
        saves_recovered,
    }
}

#[tauri::command]
fn bootstrap(state: State<'_, Launcher>) -> Bootstrap {
    bootstrap_with_options(&state.base, None, !cfg!(test), !cfg!(test))
}

#[tauri::command]
fn set_language(state: State<'_, Launcher>, language: String) -> Reply<String> {
    let _lock = lock_unpoisoned(&state.settings_io);
    reply(dukkan_config::update_language_default(&language))
}

#[tauri::command]
fn get_audio_muted() -> bool {
    dukkan_config::saved_audio_muted_default()
}

#[tauri::command]
fn set_audio_muted(state: State<'_, Launcher>, muted: bool) -> Reply<bool> {
    let _lock = lock_unpoisoned(&state.settings_io);
    reply(dukkan_config::update_audio_muted_default(muted))
}

#[tauri::command]
async fn hardware_info() -> Reply<hardware::Hardware> {
    async_runtime::spawn_blocking(hardware::detect)
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
fn recommend_hardware_profile(
    gpu: Option<String>,
    vram_bytes: Option<u64>,
    logical_cores: Option<usize>,
    cpu: Option<String>,
    mode: Option<String>,
) -> pcsetup::HardwareProfile {
    let vram_gb = vram_bytes.unwrap_or(0) as f64 / (1u64 << 30) as f64;
    let cores = logical_cores.unwrap_or_else(|| std::thread::available_parallelism().map_or(1, usize::from));
    pcsetup::recommend_hardware_profile(
        gpu.as_deref().unwrap_or(""),
        vram_gb,
        cores,
        cpu.as_deref().unwrap_or(""),
        mode.as_deref().unwrap_or("dukkan-enhanced"),
    )
}

#[tauri::command]
fn auto_find_game_dir(state: State<'_, Launcher>) -> Option<PathBuf> {
    pcsetup::auto_find_game_dir(Some(&state.base))
}

#[tauri::command]
fn check_path(key: String, path: PathBuf) -> Reply<()> {
    let result = validate_path(&key, &path);
    if result.is_ok() && key == "gameDir" && !cfg!(test) {
        let _ = dukkan_config::sync_game_path_default(&path);
    }
    reply(result)
}

#[tauri::command]
fn save_config(state: State<'_, Launcher>, config: Config) -> Reply<()> {
    let _lock = lock_unpoisoned(&state.settings_io);
    reply((|| {
        config.save(&state.base)?;
        let _ = dukkan_config::sync_game_path_default(&config.paths.game_dir);
        Ok(())
    })())
}

#[tauri::command]
fn load_settings(state: State<'_, Launcher>, data_dir: PathBuf) -> Reply<Values> {
    let _lock = lock_unpoisoned(&state.settings_io);
    reply(config::data_dir(&data_dir).and_then(|dir| settings::load(&dir)))
}

#[tauri::command]
fn save_settings(state: State<'_, Launcher>, data_dir: PathBuf, changes: Values) -> Reply<Values> {
    let _lock = lock_unpoisoned(&state.settings_io);
    reply(config::data_dir(&data_dir).and_then(|dir| settings::save(&dir, &changes)))
}

#[tauri::command]
fn load_bindings(
    state: State<'_, Launcher>,
    bindings_path: PathBuf,
    game_dir: PathBuf,
) -> Reply<bindings::BindingsPayload> {
    let _lock = lock_unpoisoned(&state.settings_io);
    let target = bindings::resolve_path(&bindings_path, &game_dir, &state.base);
    reply(bindings::load(&target))
}

#[tauri::command]
fn save_bindings(
    state: State<'_, Launcher>,
    bindings_path: PathBuf,
    game_dir: PathBuf,
    bindings: bindings::Bindings,
) -> Reply<bindings::BindingsPayload> {
    let _lock = lock_unpoisoned(&state.settings_io);
    let target = bindings::resolve_path(&bindings_path, &game_dir, &state.base);
    reply(bindings::save(&target, bindings))
}

#[tauri::command]
fn reset_bindings(
    state: State<'_, Launcher>,
    bindings_path: PathBuf,
    game_dir: PathBuf,
) -> Reply<bindings::BindingsPayload> {
    let _lock = lock_unpoisoned(&state.settings_io);
    let target = bindings::resolve_path(&bindings_path, &game_dir, &state.base);
    reply(bindings::reset(&target))
}

#[tauri::command]
async fn shader_prep_status(
    state: State<'_, Launcher>,
    config: Config,
) -> Reply<shader_prep::ShaderPrepStatus> {
    let base = state.base.clone();
    let root = runtime_root(&state, &config);
    async_runtime::spawn_blocking(move || shader_prep::check(&base, &config, &root))
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
fn start_process(
    app: AppHandle,
    state: State<'_, Launcher>,
    config: Config,
    kind: process::Kind,
    changes: Values,
) -> Reply<()> {
    let _operation = state
        .operations
        .try_lock()
        .map_err(|_| "Another installation or update is in progress".to_owned())?;
    let _settings = lock_unpoisoned(&state.settings_io);
    reply((|| {
        if kind == process::Kind::Play {
            let act = receipt_gate::verify_local_receipt(Some(&state.base));
            ensure!(
                act.valid,
                if act.reason == "pc_mismatch" {
                    "ACTIVATION_PC_MISMATCH"
                } else {
                    "ACTIVATION_REQUIRED"
                }
            );
            let root = process::runtime_dir(&config.paths.larp_exe)?;
            let shader_status = shader_prep::check(&state.base, &config, &root);
            ensure!(shader_status.verified, "SHADER_PREP_REQUIRED");
        } else if kind == process::Kind::Shaders {
            let root = process::runtime_dir(&config.paths.larp_exe)?;
            let shader_status = shader_prep::check(&state.base, &config, &root);
            if !shader_status.verified && !shader_status.space_ok {
                anyhow::bail!(
                    "SHADER_DISK_SPACE_LOW|{}|{}|{}|{}",
                    shader_status.space_drive.unwrap_or_default(),
                    shader_status.space_free_bytes.unwrap_or(0),
                    shader_status.space_required_bytes.unwrap_or(0),
                    shader_status.space_shortage_bytes.unwrap_or(0),
                );
            }
        }
        state.runner.start(
            app,
            &state.base,
            config,
            kind,
            changes,
            Arc::clone(&state.settings_io),
        )
    })())
}

#[tauri::command]
fn stop_process(state: State<'_, Launcher>) -> Reply<()> {
    reply(state.runner.stop())
}

#[tauri::command]
async fn runtime_status(larp_exe: PathBuf) -> Reply<Vec<runtimes::Status>> {
    async_runtime::spawn_blocking(move || {
        let root = process::runtime_dir(&larp_exe).ok();
        runtimes::list(root.as_deref())
    })
    .await
    .map_err(|error| error.to_string())
}

fn runtime_operation(
    state: &Launcher,
    exe: &Path,
    action: impl FnOnce(&Path) -> Result<()>,
) -> Result<Vec<runtimes::Status>> {
    let _operation = state
        .operations
        .try_lock()
        .map_err(|_| anyhow::anyhow!("Another installation or update is in progress"))?;
    ensure!(
        !state.runner.busy(),
        "Stop the current DukkanGames Port operation before installing runtimes"
    );
    let root = process::runtime_dir(exe)?;
    action(&root)?;
    Ok(runtimes::list(Some(&root)))
}

#[tauri::command]
async fn install_runtimes(
    app: AppHandle,
    state: State<'_, Launcher>,
    larp_exe: PathBuf,
    id: Option<String>,
) -> Reply<Vec<runtimes::Status>> {
    let state = state.inner().clone();
    async_runtime::spawn_blocking(move || {
        reply(runtime_operation(&state, &larp_exe, |root| {
            runtimes::install(&app, root, id.as_deref())
        }))
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn arabic_mod_status(
    state: State<'_, Launcher>,
    larp_exe: PathBuf,
    fallback_font: Option<String>,
) -> Reply<arabic_mod::ArabicModStatus> {
    let base = state.base.clone();
    async_runtime::spawn_blocking(move || {
        let root = process::runtime_dir(&larp_exe).ok();
        let cfg = Config::load(&base).unwrap_or_else(|_| Config::initial(&base));
        let custom_mods = (!cfg.paths.mods_dir.as_os_str().is_empty())
            .then_some(cfg.paths.mods_dir.as_path());
        let mods_dir = arabic_mod::resolve_mods_dir(root.as_deref(), custom_mods);
        Ok(arabic_mod::inspect_in_dir(
            mods_dir.as_deref(),
            fallback_font.as_deref().unwrap_or(arabic_mod::DEFAULT_FONT),
        ))
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn set_arabic_mod(
    app: AppHandle,
    state: State<'_, Launcher>,
    larp_exe: PathBuf,
    mode: String,
    font: Option<String>,
    download_if_missing: Option<bool>,
) -> Reply<arabic_mod::ArabicModStatus> {
    let state = state.inner().clone();
    async_runtime::spawn_blocking(move || {
        reply((|| {
            let _operation = state
                .operations
                .try_lock()
                .map_err(|_| anyhow::anyhow!("Another installation or mod setup is in progress"))?;
            ensure!(
                !state.runner.busy(),
                "Stop GTA VI before changing the Arabic localization mod"
            );
            let root = process::runtime_dir(&larp_exe)?;
            let current_cfg =
                Config::load(&state.base).unwrap_or_else(|_| Config::initial(&state.base));
            let custom_mods = (!current_cfg.paths.mods_dir.as_os_str().is_empty())
                .then_some(current_cfg.paths.mods_dir.as_path());
            let mods_dir = arabic_mod::resolve_mods_dir(Some(&root), custom_mods)
                .unwrap_or_else(|| root.join("mods"));
            if let Err(err) = mods::upgrade_installed_companion_locales(
                &mods_dir,
                &root.join("presets").join("standard-mods"),
            ) {
                eprintln!("Companion locale upgrade warning: {err}");
            }
            let target_mode = arabic_mod::normalize_mode(&mode);
            let target_font = arabic_mod::normalize_font(
                font.as_deref().unwrap_or(arabic_mod::DEFAULT_FONT),
            );
            let status = if target_mode != arabic_mod::MODE_OFF && download_if_missing.unwrap_or(true)
            {
                arabic_mod::ensure_installed_for_mode(
                    &app,
                    &mods_dir,
                    &target_mode,
                    &target_font,
                    false,
                )?
            } else {
                arabic_mod::apply_mode_in_dir(&mods_dir, &target_mode, &target_font)?
            };
            let _lock = lock_unpoisoned(&state.settings_io);
            let mut cfg = Config::load(&state.base).unwrap_or_else(|_| Config::initial(&state.base));
            cfg.arabic_mode = status.active_mode.clone();
            cfg.arabic_font = status.active_font.clone();
            let _ = cfg.save(&state.base);
            Ok(status)
        })())
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn import_runtime(
    app: AppHandle,
    state: State<'_, Launcher>,
    larp_exe: PathBuf,
    id: String,
    files: Vec<PathBuf>,
) -> Reply<Vec<runtimes::Status>> {
    let state = state.inner().clone();
    async_runtime::spawn_blocking(move || {
        reply(runtime_operation(&state, &larp_exe, |root| {
            runtimes::import(&app, root, &id, &files)
        }))
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn check_update(state: State<'_, Launcher>) -> Reply<updater::UpdateInfo> {
    let base = state.base.clone();
    async_runtime::spawn_blocking(move || reply(updater::check_for_base(&base)))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
fn check_update_space(
    state: State<'_, Launcher>,
    asset_size: Option<u64>,
    v1_bridge: Option<bool>,
) -> pcsetup::SpacePreflight {
    if v1_bridge.unwrap_or(false) {
        updater::check_v1_bridge_space(&state.base)
    } else {
        updater::check_space_for_update(&state.base, asset_size, true)
    }
}

#[tauri::command]
fn check_update_disk_preflight(state: State<'_, Launcher>) -> updater::UpdateDiskPreflight {
    let install_dir = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| state.base.clone());
    let probe = hardware::native_rebar_status();
    updater::check_update_disk_preflight(&install_dir, &probe)
}

#[tauri::command]
fn native_rebar_status() -> hardware::NativeRebarStatus {
    hardware::native_rebar_status()
}

#[tauri::command]
async fn auto_enable_rebar(_larp_exe: Option<PathBuf>) -> Reply<hardware::NativeRebarStatus> {
    async_runtime::spawn_blocking(move || {
        reply((|| {
            let before = hardware::native_rebar_status();
            if before.needs_dev_mode && !before.dev_mode_enabled {
                let _ = process::run_enable_dev_mode_elevated();
            }
            Ok(hardware::native_rebar_status())
        })())
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
fn open_windows_developer_settings() -> Reply<()> {
    #[cfg(windows)]
    {
        reply(
            process::command("explorer.exe")
                .arg("ms-settings:developers")
                .spawn()
                .map(|_| ())
                .context("Opening Windows Developer Settings"),
        )
    }
    #[cfg(not(windows))]
    {
        Ok(())
    }
}

#[tauri::command]
async fn install_update(
    app: AppHandle,
    state: State<'_, Launcher>,
    larp_exe: PathBuf,
    allow_delete_old_cache: Option<bool>,
) -> Reply<updater::UpdateInfo> {
    let state = state.inner().clone();
    async_runtime::spawn_blocking(move || {
        reply((|| {
            let _operation = state
                .operations
                .try_lock()
                .map_err(|_| anyhow::anyhow!("Another installation or update is already in progress"))?;
            ensure!(
                !state.runner.busy(),
                "Stop GTA VI before installing an update so your saves finish cleanly."
            );
            let mut extra_data_dirs = vec![state.base.join("data")];
            if let Ok(Some(saved)) = Config::read_saved(&state.base) {
                if !saved.paths.data_dir.as_os_str().is_empty() {
                    extra_data_dirs.push(saved.paths.data_dir);
                }
                if !saved.paths.game_dir.as_os_str().is_empty() {
                    extra_data_dirs.push(saved.paths.game_dir.join("data"));
                }
            }
            updater::install_and_restart_with_data_dirs_and_options(
                &app,
                &larp_exe,
                &extra_data_dirs,
                allow_delete_old_cache.unwrap_or(false),
            )
        })())
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
fn previous_update_status(state: State<'_, Launcher>) -> updater::PreviousUpdateStatus {
    updater::previous_update_status(&state.base)
}

#[tauri::command]
async fn rollback_to_previous_update(
    app: AppHandle,
    state: State<'_, Launcher>,
    larp_exe: PathBuf,
) -> Reply<updater::UpdateInfo> {
    let state = state.inner().clone();
    async_runtime::spawn_blocking(move || {
        reply((|| {
            let _operation = state
                .operations
                .try_lock()
                .map_err(|_| anyhow::anyhow!("Another installation or update is already in progress"))?;
            ensure!(
                !state.runner.busy(),
                "Stop GTA VI before rolling back to the previous update so your saves finish cleanly."
            );
            let mut extra_data_dirs = vec![state.base.join("data")];
            if let Ok(Some(saved)) = Config::read_saved(&state.base) {
                if !saved.paths.data_dir.as_os_str().is_empty() {
                    extra_data_dirs.push(saved.paths.data_dir);
                }
                if !saved.paths.game_dir.as_os_str().is_empty() {
                    extra_data_dirs.push(saved.paths.game_dir.join("data"));
                }
            }
            updater::rollback_to_previous_update(&app, &state.base, &larp_exe, &extra_data_dirs)
        })())
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
fn classic_rollback_status(state: State<'_, Launcher>) -> updater::ClassicRollbackStatus {
    updater::classic_rollback_status(&state.base)
}

#[tauri::command]
fn confirm_new_port_upgrade(state: State<'_, Launcher>) -> Reply<()> {
    let _lock = lock_unpoisoned(&state.settings_io);
    reply(updater::confirm_new_port_upgrade(&state.base))
}

#[tauri::command]
async fn rollback_to_classic_port(
    app: AppHandle,
    state: State<'_, Launcher>,
    larp_exe: PathBuf,
) -> Reply<updater::UpdateInfo> {
    let state = state.inner().clone();
    async_runtime::spawn_blocking(move || {
        reply((|| {
            let _operation = state
                .operations
                .try_lock()
                .map_err(|_| anyhow::anyhow!("Another installation or update is already in progress"))?;
            ensure!(
                !state.runner.busy(),
                "Stop GTA VI before switching back to Classic Port so your saves finish cleanly."
            );
            let mut extra_data_dirs = vec![state.base.join("data")];
            if let Ok(Some(saved)) = Config::read_saved(&state.base) {
                if !saved.paths.data_dir.as_os_str().is_empty() {
                    extra_data_dirs.push(saved.paths.data_dir);
                }
                if !saved.paths.game_dir.as_os_str().is_empty() {
                    extra_data_dirs.push(saved.paths.game_dir.join("data"));
                }
            }
            updater::rollback_to_classic_port(&app, &state.base, &larp_exe, &extra_data_dirs)
        })())
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
fn is_experimental_unlocked(state: State<'_, Launcher>) -> bool {
    let cfg = Config::load(&state.base).unwrap_or_else(|_| Config::initial(&state.base));
    updater::is_experimental_unlocked(&state.base, &cfg.update_channel)
}

#[tauri::command]
async fn check_channel_release(
    state: State<'_, Launcher>,
    channel: String,
) -> Reply<updater::ChannelReleaseInfo> {
    let base = state.base.clone();
    async_runtime::spawn_blocking(move || reply(updater::check_channel_release_for_base(&base, &channel)))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn switch_release_channel(
    app: AppHandle,
    state: State<'_, Launcher>,
    larp_exe: PathBuf,
    channel: String,
    expected_tag: String,
) -> Reply<updater::UpdateInfo> {
    let state = state.inner().clone();
    async_runtime::spawn_blocking(move || {
        reply((|| {
            let _operation = state
                .operations
                .try_lock()
                .map_err(|_| anyhow::anyhow!("Another installation or update is already in progress"))?;
            ensure!(
                !state.runner.busy(),
                "Stop GTA VI before switching release channels so your saves finish cleanly."
            );
            let mut extra_data_dirs = vec![state.base.join("data")];
            if let Ok(Some(saved)) = Config::read_saved(&state.base) {
                if !saved.paths.data_dir.as_os_str().is_empty() {
                    extra_data_dirs.push(saved.paths.data_dir);
                }
                if !saved.paths.game_dir.as_os_str().is_empty() {
                    extra_data_dirs.push(saved.paths.game_dir.join("data"));
                }
            }
            updater::switch_release_channel_with_data_dirs(
                &app,
                &larp_exe,
                &extra_data_dirs,
                &channel,
                &expected_tag,
            )
        })())
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn ensure_arabic_mod(
    app: AppHandle,
    state: State<'_, Launcher>,
    fast_preflight: Option<bool>,
) -> Reply<arabic_mod::ArabicModStatus> {
    let state = state.inner().clone();
    async_runtime::spawn_blocking(move || {
        reply((|| {
            let cfg = Config::load(&state.base).unwrap_or_else(|_| Config::initial(&state.base));
            let root = process::runtime_dir(&cfg.paths.larp_exe)
                .unwrap_or_else(|_| state.base.clone());
            let custom_mods = (!cfg.paths.mods_dir.as_os_str().is_empty())
                .then_some(cfg.paths.mods_dir.as_path());
            let mods_dir = arabic_mod::resolve_mods_dir(Some(&root), custom_mods)
                .unwrap_or_else(|| root.join("mods"));
            if let Err(err) = mods::upgrade_installed_companion_locales(
                &mods_dir,
                &root.join("presets").join("standard-mods"),
            ) {
                eprintln!("Companion locale upgrade warning: {err}");
            }
            arabic_mod::ensure_installed_for_mode(
                &app,
                &mods_dir,
                &cfg.arabic_mode,
                &cfg.arabic_font,
                fast_preflight.unwrap_or(false),
            )
        })())
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
fn arabic_mod_busy() -> bool {
    arabic_mod::is_busy()
}

#[tauri::command]
fn mods_standard_busy() -> bool {
    mods::is_standard_mods_busy()
}

#[tauri::command]
async fn mods_enable(app: AppHandle, config: Config, name: String) -> Reply<mods::ModList> {
    async_runtime::spawn_blocking(move || {
        reply(mods::enable_mod_with_recovery(Some(&app), &config, &name))
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn mods_restore_standard_mod(
    app: AppHandle,
    config: Config,
    name: String,
) -> Reply<mods::ModList> {
    async_runtime::spawn_blocking(move || {
        reply(mods::restore_standard_mod_with_recovery(
            Some(&app),
            &config,
            &name,
        ))
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn mods_ensure_standard_mods(
    app: AppHandle,
    state: State<'_, Launcher>,
    config: Config,
) -> Reply<mods::ModList> {
    let state = state.inner().clone();
    async_runtime::spawn_blocking(move || {
        reply((|| {
            ensure!(
                !state.runner.busy(),
                "Stop GTA VI before restoring built-in mods"
            );
            let list = mods::ensure_all_standard_mods_for_config(Some(&app), &config)?;
            let cfg = Config::load(&state.base).unwrap_or_else(|_| Config::initial(&state.base));
            if cfg.arabic_mode != arabic_mod::MODE_OFF {
                let status = arabic_mod::inspect_in_dir(Some(&list.dir), &cfg.arabic_font);
                let expected = arabic_mod::normalize_mode(&cfg.arabic_mode);
                if !status.installed || status.active_mode != expected {
                    let _ = arabic_mod::ensure_installed_for_mode(
                        &app,
                        &list.dir,
                        &cfg.arabic_mode,
                        &cfg.arabic_font,
                        false,
                    );
                }
            }
            let _ = app.emit("standard-mods-updated", ());
            mods::mods_list(config).map_err(anyhow::Error::msg)
        })())
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn check_game_update(game_dir: PathBuf) -> Reply<updater::GameUpdateStatus> {
    async_runtime::spawn_blocking(move || reply(updater::check_game_update(&game_dir)))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
fn launch_setup_updater(game_dir: PathBuf) -> Reply<bool> {
    reply((|| {
        let Some(setup_exe) = updater::find_setup_executable(&game_dir) else {
            return Ok(false);
        };
        process::command(&setup_exe)
            .spawn()
            .with_context(|| format!("Launching {}", setup_exe.display()))?;
        Ok(true)
    })())
}

/// External setup links the launcher may open. Only these fixed URLs are accepted.
const COMMUNITY_LINKS: &[(&str, &str)] = &[
    ("dukkan-home", "https://dukkangames.com/"),
    ("dukkan-support", "https://dukkangames.com/launcher-guide"),
    ("dukkan-whatsapp", "https://wa.me/962776473265"),
    ("spotify-radio", "https://github.com/alexguale0508/LARP-SpotifyRadio/releases/tag/v2.0.1"),
    ("nvidia-driver", "https://www.nvidia.com/en-us/geforce/drivers/"),
];

/// The folder `DukkanGamesEngine.exe` runs from (its runtimes, the MFG ini), or the
/// launcher's own folder when DukkanGamesEngine.exe is not chosen yet.
fn runtime_root(state: &Launcher, config: &Config) -> PathBuf {
    process::runtime_dir(&config.paths.larp_exe).unwrap_or_else(|_| state.base.clone())
}

#[tauri::command]
async fn pc_checks(state: State<'_, Launcher>, config: Config, console: String, texture: String) -> Reply<Vec<pcsetup::Check>> {
    let root = runtime_root(&state, &config);
    async_runtime::spawn_blocking(move || pcsetup::run_checks(&config, &root, &console, &texture))
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
async fn pc_fix(state: State<'_, Launcher>, config: Config, id: String) -> Reply<String> {
    let base = state.base.clone();
    let settings_io = Arc::clone(&state.settings_io);
    let root = runtime_root(&state, &config);
    let result = async_runtime::spawn_blocking(move || {
        let out = pcsetup::apply(&id, &config, &root)?;
        if id == "shaders" && out.starts_with("Removed ") {
            let _guard = lock_unpoisoned(&settings_io);
            shader_prep::clear_receipt(&base);
        }
        Ok::<_, anyhow::Error>(out)
    })
    .await
    .map_err(|error| error.to_string())?;
    reply(result)
}

#[tauri::command]
async fn pc_fix_batch(
    state: State<'_, Launcher>,
    config: Config,
    ids: Vec<String>,
) -> Reply<pcsetup::BatchFixReport> {
    let base = state.base.clone();
    let settings_io = Arc::clone(&state.settings_io);
    let root = runtime_root(&state, &config);
    async_runtime::spawn_blocking(move || {
        let report = pcsetup::apply_batch(&ids, &config, &root);
        if report
            .messages
            .get("shaders")
            .is_some_and(|m| m.starts_with("Removed "))
        {
            let _guard = lock_unpoisoned(&settings_io);
            shader_prep::clear_receipt(&base);
        }
        report
    })
    .await
    .map_err(|error| error.to_string())
}

#[tauri::command]
async fn find_saves(data_dir: PathBuf, extra: Option<PathBuf>) -> Reply<Vec<pcsetup::SaveSource>> {
    async_runtime::spawn_blocking(move || pcsetup::find_saves(&data_dir, extra.as_deref()))
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
async fn import_saves(state: State<'_, Launcher>, source: PathBuf, data_dir: PathBuf) -> Reply<String> {
    let state = state.inner().clone();
    async_runtime::spawn_blocking(move || {
        let _settings = lock_unpoisoned(&state.settings_io);
        reply(pcsetup::import_saves(&source, &data_dir))
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn activation_status(state: State<'_, Launcher>) -> Reply<receipt_gate::ActivationStatus> {
    let base = state.base.clone();
    async_runtime::spawn_blocking(move || receipt_gate::verify_local_receipt(Some(&base)))
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
async fn activate_code(state: State<'_, Launcher>, code: String) -> Reply<receipt_gate::PortActivationResult> {
    let base = state.base.clone();
    async_runtime::spawn_blocking(move || reply(receipt_gate::activate_local_code(Some(&base), &code)))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
fn open_whatsapp_reset(code_prefix: Option<String>) -> Reply<()> {
    reply((|| {
        let clean_prefix: Option<String> = code_prefix
            .as_deref()
            .map(|s| {
                s.chars()
                    .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
                    .take(16)
                    .collect::<String>()
            })
            .filter(|s| !s.is_empty());
        let url = match clean_prefix {
            Some(prefix) => receipt_gate::build_whatsapp_support_url(&prefix),
            None => "https://wa.me/962776473265".to_owned(),
        };
        let explorer = std::env::var_os("WINDIR")
            .map(PathBuf::from)
            .context("The Windows folder could not be located")?
            .join("explorer.exe");
        process::command(explorer)
            .arg(url)
            .spawn()
            .context("Opening WhatsApp support in your browser")?;
        Ok(())
    })())
}

#[tauri::command]
async fn backup_saves(
    state: State<'_, Launcher>,
    data_dir: PathBuf,
    dest_zip: PathBuf,
) -> Reply<String> {
    let state = state.inner().clone();
    async_runtime::spawn_blocking(move || {
        let _settings = lock_unpoisoned(&state.settings_io);
        reply(pcsetup::backup_saves_zip(&data_dir, &dest_zip))
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn restore_saves(
    state: State<'_, Launcher>,
    src_zip: PathBuf,
    data_dir: PathBuf,
) -> Reply<String> {
    let state = state.inner().clone();
    async_runtime::spawn_blocking(move || {
        let _settings = lock_unpoisoned(&state.settings_io);
        reply(pcsetup::restore_saves_zip(&src_zip, &data_dir))
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
fn open_runtime_folder(state: State<'_, Launcher>, larp_exe: PathBuf, folder: PathBuf) -> Reply<()> {
    reply((|| {
        let root = process::runtime_dir(&larp_exe).unwrap_or_else(|_| state.base.clone());
        let canon_root = fs::canonicalize(&root).context("Resolving runtime root folder")?;
        let canon_folder = fs::canonicalize(&folder).with_context(|| format!("Opening {}", folder.display()))?;
        ensure!(canon_folder.is_dir(), "Runtime folder does not exist");
        ensure!(canon_folder.starts_with(&canon_root), "Folder is outside the DukkanGames Port runtime directory");
        let explorer = std::env::var_os("WINDIR")
            .map(PathBuf::from)
            .context("The Windows folder could not be located")?
            .join("explorer.exe");
        process::command(explorer)
            .arg(canon_folder)
            .spawn()
            .context("Opening the runtime folder")?;
        Ok(())
    })())
}

#[tauri::command]
fn open_link(name: String) -> Reply<()> {
    reply((|| {
        let url = COMMUNITY_LINKS
            .iter()
            .find(|(key, _)| *key == name)
            .map(|(_, url)| *url)
            .context("Unknown link")?;
        let explorer = std::env::var_os("WINDIR")
            .map(PathBuf::from)
            .context("The Windows folder could not be located")?
            .join("explorer.exe");
        process::command(explorer)
            .arg(url)
            .spawn()
            .context("Opening the link in your browser")?;
        Ok(())
    })())
}

#[tauri::command]
fn open_logs(state: State<'_, Launcher>) -> Reply<()> {
    reply((|| {
        let logs = state.base.join("logs");
        fs::create_dir_all(&logs).context("Creating the logs folder")?;
        let explorer = std::env::var_os("WINDIR")
            .map(PathBuf::from)
            .context("The Windows folder could not be located")?
            .join("explorer.exe");
        process::command(explorer)
            .arg(logs)
            .spawn()
            .context("Opening the logs folder")?;
        Ok(())
    })())
}

#[cfg(any(windows, test))]
fn build_windows_webview<T, E: std::fmt::Display>(
    mut build: impl FnMut(bool) -> std::result::Result<T, E>,
    main_exists: impl FnOnce() -> bool,
) -> std::result::Result<T, E> {
    match build(false) {
        Err(error) if !main_exists() => {
            eprintln!("Creating the hidden launcher window failed, retrying visible: {error}");
            build(true)
        }
        result => result,
    }
}

/// The build's identity (`build.rs`), kept in the executable as
/// `DUKKAN-PORT-BUILD-ID:<id>;` for scripts/build-release.ps1 to check.
#[used]
static BUILD_ID: &str = concat!("DUKKAN-PORT-BUILD-ID:", env!("DUKKAN_PORT_BUILD_ID"), ";");

fn main() {
    std::hint::black_box(BUILD_ID);
    if let Some(ms) = std::env::args()
        .skip_while(|a| a != "--wait-ms")
        .nth(1)
        .and_then(|v| v.parse::<u64>().ok())
    {
        std::thread::sleep(std::time::Duration::from_millis(ms.min(2000)));
    }
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            updater::cleanup_old_launcher();
            let beside = std::env::current_exe()
                .ok()
                .and_then(|exe| exe.parent().map(Path::to_owned));
            let portable = beside.filter(|dir| {
                dir.join("launcher-config.json").is_file()
                    || dir
                        .parent()
                        .is_some_and(|p| p.join("Game Files").join(config::GAME_EXE).is_file())
            });
            let base = if let Some(dir) = portable {
                dir
            } else if let Some(dir) = std::env::var_os("DUKKAN_PORT_APP_CONFIG_DIR")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
            {
                dir
            } else {
                app.path().app_config_dir()?
            };
            let _ = updater::capture_classic_snapshot(&base);
            updater::sweep_previous_update_temp_dirs(&base);
            let _ = updater::retire_legacy_shaders_on_boot(&base);
            let webview_data = base.join("webview");
            fs::create_dir_all(&webview_data)?;
            app.manage(Launcher {
                base,
                operations: Arc::default(),
                settings_io: Arc::default(),
                runner: process::Runner::default(),
            });
            {
                let bg_app = app.handle().clone();
                let bg_base = app.state::<Launcher>().base.clone();
                std::thread::spawn(move || {
                    let cfg = Config::load(&bg_base).unwrap_or_else(|_| Config::initial(&bg_base));
                    let root = process::runtime_dir(&cfg.paths.larp_exe)
                        .unwrap_or_else(|_| bg_base.clone());
                    let custom_mods = (!cfg.paths.mods_dir.as_os_str().is_empty())
                        .then_some(cfg.paths.mods_dir.as_path());
                    let mods_dir = arabic_mod::resolve_mods_dir(Some(&root), custom_mods)
                        .unwrap_or_else(|| root.join("mods"));
                    if let Err(err) =
                        mods::ensure_standard_mods(Some(&bg_app), &root, &mods_dir, false)
                    {
                        eprintln!("Built-in mods self-healing warning: {err:#}");
                        if let Err(loc_err) = mods::upgrade_installed_companion_locales(
                            &mods_dir,
                            &root.join("presets").join("standard-mods"),
                        ) {
                            eprintln!("Companion locale upgrade warning: {loc_err}");
                        }
                    }
                    if cfg.arabic_mode != arabic_mod::MODE_OFF {
                        if let Ok(_) = arabic_mod::ensure_installed_for_mode(
                            &bg_app,
                            &mods_dir,
                            &cfg.arabic_mode,
                            &cfg.arabic_font,
                            false,
                        ) {
                            let _ = bg_app.emit("standard-mods-updated", ());
                        }
                    }
                });
            }
            let (mut target_w, mut target_h) = (1360.0_f64, 880.0_f64);
            if let Ok(Some(mon)) = app.primary_monitor() {
                let scale = mon.scale_factor().max(1.0);
                let logical_w = mon.size().width as f64 / scale;
                let logical_h = mon.size().height as f64 / scale;
                target_w = target_w.min((logical_w - 32.0).max(960.0));
                target_h = target_h.min((logical_h - 48.0).max(660.0));
            }
            let window = &app.config().app.windows[0];
            let build_window = |visible: bool| -> tauri::Result<tauri::WebviewWindow> {
                #[allow(unused_mut)]
                let mut builder = tauri::WebviewWindowBuilder::from_config(app, window)?
                    .resizable(false)
                    .maximizable(false)
                    .inner_size(target_w, target_h)
                    .center()
                    .zoom_hotkeys_enabled(false)
                    .visible(visible)
                    .data_directory(webview_data.clone());
                #[cfg(windows)]
                {
                    builder = builder.additional_browser_args(
                        "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection --autoplay-policy=no-user-gesture-required",
                    );
                }
                builder.build()
            };
            #[cfg(windows)]
            let built = build_windows_webview(build_window, || app.get_webview_window("main").is_some())?;
            #[cfg(not(windows))]
            let built = build_window(false)?;
            let _ = built.show();
            let _ = built.set_zoom(1.0);
            Ok(())
        })
        .on_window_event(|window, event| {
            if matches!(event, WindowEvent::CloseRequested { .. }) {
                let _ = window.state::<Launcher>().runner.stop();
            }
        })
        .invoke_handler(tauri::generate_handler![
            bootstrap,
            set_language,
            get_audio_muted,
            set_audio_muted,
            hardware_info,
            recommend_hardware_profile,
            auto_find_game_dir,
            check_path,
            save_config,
            load_settings,
            save_settings,
            load_bindings,
            save_bindings,
            reset_bindings,
            start_process,
            stop_process,
            shader_prep_status,
            runtime_status,
            install_runtimes,
            import_runtime,
            arabic_mod_status,
            set_arabic_mod,
            ensure_arabic_mod,
            arabic_mod_busy,
            is_experimental_unlocked,
            check_channel_release,
            switch_release_channel,
            check_update,
            check_update_space,
            check_update_disk_preflight,
            install_update,
            native_rebar_status,
            auto_enable_rebar,
            open_windows_developer_settings,
            previous_update_status,
            rollback_to_previous_update,
            classic_rollback_status,
            confirm_new_port_upgrade,
            rollback_to_classic_port,
            check_game_update,
            launch_setup_updater,
            open_logs,
            diagnostics::build_diagnostics,
            open_link,
            open_runtime_folder,
            pc_checks,
            pc_fix,
            pc_fix_batch,
            find_saves,
            import_saves,
            activation_status,
            activate_code,
            open_whatsapp_reset,
            backup_saves,
            restore_saves,
            mods::mods_list,
            mods::mods_set_all_off,
            mods_enable,
            mods::mods_enable_many,
            mods::mods_disable,
            mods::mods_disable_many,
            mods::mods_remove,
            mods::mods_remove_with_dependents,
            mods::mods_add,
            mods::mods_set_order,
            mods::mods_open_folder,
            mods::mods_standard_available,
            mods_restore_standard_mod,
            mods_ensure_standard_mods,
            mods_standard_busy,
        ])
        .run(tauri::generate_context!())
        .expect("DukkanGames Port failed to start");
}

#[cfg(test)]
mod webview_tests {
    use super::build_windows_webview;

    #[test]
    fn hidden_success_never_attempts_a_visible_window() {
        let window = build_windows_webview(
            |visible| {
                assert!(!visible);
                Ok::<_, &str>(42)
            },
            || panic!("only check for a partial window after failure"),
        );
        assert_eq!(window, Ok(42));
    }

    #[test]
    fn failed_hidden_creation_retries_once_only_without_a_main_window() {
        for (exists, persistent, expected) in [
            (true, false, Err("hidden")),
            (false, true, Err("visible")),
            (false, false, Ok(42)),
        ] {
            let mut attempts = Vec::new();
            let result = build_windows_webview(
                |visible| {
                    attempts.push(visible);
                    if !visible {
                        Err("hidden")
                    } else if persistent {
                        Err("visible")
                    } else {
                        Ok(42)
                    }
                },
                || exists,
            );
            assert_eq!(result, expected);
            assert_eq!(attempts, if exists { vec![false] } else { vec![false, true] });
        }
    }

    #[test]
    fn bootstrap_records_has_saved_config_before_fallback_game_dir_save() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().join("base");
        let game_dir = dir.path().join("game");
        std::fs::create_dir_all(&base).unwrap();
        std::fs::create_dir_all(&game_dir).unwrap();
        std::fs::write(game_dir.join(super::config::GAME_EXE), b"MZ-game").unwrap();

        let boot = super::bootstrap_with_options(&base, Some(game_dir.clone()), false, true);
        assert!(
            !boot.has_saved_config,
            "fresh base must report has_saved_config == false even when fallback discovery saves launcher-config.json"
        );
        assert_eq!(boot.config.paths.game_dir, game_dir);
        assert!(
            base.join("launcher-config.json").is_file(),
            "fallback discovery should have written launcher-config.json"
        );

        let boot_existing = super::bootstrap_with_options(&base, Some(game_dir), false, true);
        assert!(
            boot_existing.has_saved_config,
            "subsequent bootstrap with existing launcher-config.json must report has_saved_config == true"
        );
    }
}

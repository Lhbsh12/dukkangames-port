#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod arabic_mod;
mod bindings;
mod budget;
mod config;
mod cpu;
mod cpu_profile;
mod diagnostics;
mod discord_rpc;
mod dukkan_config;
mod foreground;
mod game_state;
mod hardware;
mod mods;
mod native;
mod pcsetup;
#[cfg(windows)]
mod platform {
    pub(crate) mod windows;
    pub(crate) use windows::dll_search;
}
mod process;
mod receipt_gate;
mod runtimes;
mod saves;
mod settings;
mod shader_prep;
mod share;
mod shortcuts;
mod support;
mod system_state;
mod updater;

use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

use anyhow::{Context, Result, ensure};
use config::{Config, LaunchOptions, validate_path};
use serde::Serialize;
use settings::Values;
use tauri::{AppHandle, Emitter, Manager, State, WindowEvent, async_runtime};

const QUICK_PLAY_W: f64 = 780.0;
const QUICK_PLAY_H: f64 = 500.0;
const FULL_WINDOW_W: f64 = 1360.0;
const FULL_WINDOW_H: f64 = 880.0;

#[derive(Clone)]
struct Launcher {
    base: PathBuf,
    operations: Arc<Mutex<()>>,
    settings_io: Arc<Mutex<()>>,
    runner: process::Runner,
    discord: discord_rpc::DiscordRpcService,
    quick_play: Arc<AtomicBool>,
    shortcuts_done: Arc<AtomicBool>,
}

type Reply<T> = std::result::Result<T, String>;

fn reply<T>(result: Result<T>) -> Reply<T> {
    result.map_err(|error| format!("{error:#}"))
}

fn lock_unpoisoned<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
struct LaunchMode {
    quick_play: bool,
}

fn window_size_for_mode(quick_play: bool, monitor_logical: Option<(f64, f64)>) -> (f64, f64) {
    if quick_play {
        return (QUICK_PLAY_W, QUICK_PLAY_H);
    }
    let mut target_w = FULL_WINDOW_W;
    let mut target_h = FULL_WINDOW_H;
    if let Some((logical_w, logical_h)) = monitor_logical {
        target_w = target_w.min((logical_w - 32.0).max(960.0));
        target_h = target_h.min((logical_h - 48.0).max(660.0));
    }
    (target_w, target_h)
}

fn apply_window_mode(app: &AppHandle, quick_play: bool) -> Result<()> {
    app.state::<Launcher>()
        .quick_play
        .store(quick_play, Ordering::Relaxed);
    if let Some(win) = app.get_webview_window("main") {
        let monitor = win
            .current_monitor()
            .ok()
            .flatten()
            .or_else(|| app.primary_monitor().ok().flatten())
            .map(|mon| {
                let scale = mon.scale_factor().max(1.0);
                (
                    mon.size().width as f64 / scale,
                    mon.size().height as f64 / scale,
                )
            });
        let (w, h) = window_size_for_mode(quick_play, monitor);
        let _ = win.set_resizable(false);
        let _ = win.set_maximizable(false);
        let _ = win.set_size(tauri::LogicalSize::new(w, h));
        let _ = win.set_zoom(1.0);
        let _ = win.center();
        let _ = win.unminimize();
        let _ = win.show();
        let _ = win.set_focus();
    }
    let _ = app.emit("launch-mode-changed", LaunchMode { quick_play });
    Ok(())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Bootstrap {
    app_version: String,
    updates_enabled: bool,
    language: Option<String>,
    audio_muted: bool,
    has_saved_config: bool,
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
    if !has_saved_config {
        let vram_gb = if allow_global_io && !cfg!(test) {
            hardware::detect_gpu_driver().vram_bytes as f64 / (1024.0 * 1024.0 * 1024.0)
        } else {
            0.0
        };
        config.auto_tune_mode = if vram_gb <= 0.0 {
            "6gb-vram".to_owned()
        } else {
            pcsetup::vram_card_for_gb(vram_gb).to_owned()
        };
    }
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
            let save_profiles_active = saves::has_active_save_profiles(&config.paths.data_dir);
            let game_data = found_game_dir.join("data");
            let current_has_saves = pcsetup::has_saved_game_data(&config.paths.data_dir);
            let game_has_saves = pcsetup::has_saved_game_data(&game_data);
            if !save_profiles_active
                && !current_has_saves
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
    // P0-2: Disable/scope vault auto-recovery and sync when save-profiles/ is active or game is locked.
    let saves_recovered = if allow_global_io
        && !config.paths.data_dir.as_os_str().is_empty()
        && !saves::has_active_save_profiles(&config.paths.data_dir)
        && native::check_playing_lock(&config.paths.data_dir).is_ok()
    {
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
    Bootstrap {
        app_version: updater::CURRENT_VERSION.to_owned(),
        updates_enabled: !updater::REPO.is_empty(),
        language: saved_language,
        audio_muted: dukkan_cfg.audio_muted,
        has_saved_config,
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
fn create_desktop_shortcuts(state: State<'_, Launcher>) -> Result<Vec<String>, String> {
    let exe = std::env::current_exe().map_err(|e| format!("{e:#}"))?;
    let created = shortcuts::create_windows_shortcuts(&exe).map_err(|e| format!("{e:#}"))?;
    if !created.is_empty() {
        state.shortcuts_done.store(true, Ordering::Relaxed);
        let mut cfg = Config::load(&state.base).unwrap_or_else(|_| Config::initial(&state.base));
        if !cfg.desktop_shortcuts_initialized {
            cfg.desktop_shortcuts_initialized = true;
            let _ = cfg.save(&state.base);
        }
    }
    Ok(created)
}

#[tauri::command]
fn get_launch_mode(state: State<'_, Launcher>) -> LaunchMode {
    LaunchMode {
        quick_play: state.quick_play.load(Ordering::Relaxed),
    }
}

#[tauri::command]
fn set_full_window_mode(app: AppHandle) -> Reply<()> {
    reply(apply_window_mode(&app, false))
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
async fn hardware_info(state: State<'_, Launcher>) -> Reply<hardware::Hardware> {
    let base = state.base.clone();
    let settings_io = Arc::clone(&state.settings_io);
    async_runtime::spawn_blocking(move || {
        let mut hw = hardware::detect();
        let _lock = lock_unpoisoned(&settings_io);
        let config = Config::read_saved(&base)
            .ok()
            .flatten()
            .unwrap_or_else(|| Config::initial(&base));
        if config.paths.data_dir.is_absolute() {
            let values = settings::load(&config.paths.data_dir).unwrap_or_default();
            hw.estimated_vram_mib = Some(budget::estimate(&hw, &config, &values));
        }
        hw
    })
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
    variant: Option<String>,
    engine: Option<String>,
    display_width: Option<u32>,
    display_height: Option<u32>,
) -> pcsetup::HardwareProfile {
    let vram_gb = vram_bytes.unwrap_or(0) as f64 / (1u64 << 30) as f64;
    let cores =
        logical_cores.unwrap_or_else(|| std::thread::available_parallelism().map_or(1, usize::from));
    let eng = engine.as_deref().unwrap_or("native");
    let card = mode.as_deref().unwrap_or("6gb-vram");
    if let (Some(w), Some(h)) = (display_width, display_height)
        && w > 0
        && h > 0
    {
        pcsetup::recommend_hardware_profile_for_monitor_and_engine(
            gpu.as_deref().unwrap_or(""),
            vram_gb,
            cores,
            cpu.as_deref().unwrap_or(""),
            card,
            variant,
            Some((w, h)),
            eng,
        )
    } else {
        pcsetup::recommend_hardware_profile_for_engine(
            gpu.as_deref().unwrap_or(""),
            vram_gb,
            cores,
            cpu.as_deref().unwrap_or(""),
            card,
            variant,
            eng,
        )
    }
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
fn save_config(state: State<'_, Launcher>, mut config: Config) -> Reply<()> {
    let _lock = lock_unpoisoned(&state.settings_io);
    if state.shortcuts_done.load(Ordering::Relaxed) {
        config.desktop_shortcuts_initialized = true;
    }
    reply((|| {
        config.save(&state.base)?;
        let _ = dukkan_config::sync_game_path_default(&config.paths.game_dir);
        state.discord.update_config(config.discord);
        Ok(())
    })())
}

#[tauri::command]
fn discord_rpc_status(state: State<'_, Launcher>) -> discord_rpc::RpcStatus {
    state.discord.status()
}

#[tauri::command]
fn open_discord_regions(state: State<'_, Launcher>) -> Reply<()> {
    reply((|| {
        let path = state.base.join("discord-regions.json");
        if !path.is_file() {
            let template = "[\n  {\n    \"name\": \"Example District\",\n    \"parent\": \"Vice City\",\n    \"rect\": [-500.0, -500.0, 500.0, 500.0]\n  }\n]\n";
            fs::write(&path, template).context("Creating discord-regions.json")?;
        }
        let explorer = std::env::var_os("WINDIR")
            .map(PathBuf::from)
            .context("The Windows folder could not be located")?
            .join("explorer.exe");
        process::command(explorer)
            .arg(format!("/select,{}", path.display()))
            .spawn()
            .context("Opening discord-regions.json")?;
        Ok(())
    })())
}

#[tauri::command(async)]
fn ps5_pro_preset_values() -> Reply<Values> {
    reply(settings::ps5_pro_preset_values())
}

#[tauri::command(async)]
fn export_settings(
    state: State<'_, Launcher>,
    path: PathBuf,
    data_dir: PathBuf,
    launch: LaunchOptions,
) -> Reply<()> {
    let _lock = lock_unpoisoned(&state.settings_io);
    reply(config::data_dir(&data_dir).and_then(|dir| share::export(&path, &dir, &launch)))
}

#[tauri::command(async)]
fn import_settings(
    state: State<'_, Launcher>,
    path: PathBuf,
    data_dir: PathBuf,
    config: Config,
) -> Reply<share::Imported> {
    let _lock = lock_unpoisoned(&state.settings_io);
    reply(config::data_dir(&data_dir).and_then(|dir| share::import(&state.base, &path, &dir, config)))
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

#[tauri::command(async)]
fn has_settings_backup(state: State<'_, Launcher>, data_dir: PathBuf) -> Reply<bool> {
    let _lock = lock_unpoisoned(&state.settings_io);
    reply(config::data_dir(&data_dir).and_then(|dir| settings::has_settings_backup(&dir)))
}

#[tauri::command(async)]
fn apply_ps5_pro_preset(state: State<'_, Launcher>, data_dir: PathBuf) -> Reply<Values> {
    let _lock = lock_unpoisoned(&state.settings_io);
    reply(config::data_dir(&data_dir).and_then(|dir| settings::apply_ps5_pro_preset(&dir)))
}

#[tauri::command(async)]
fn apply_console_preset(
    state: State<'_, Launcher>,
    data_dir: PathBuf,
    console: String,
) -> Reply<Values> {
    let _lock = lock_unpoisoned(&state.settings_io);
    reply(config::data_dir(&data_dir).and_then(|dir| settings::apply_console_preset(&dir, &console)))
}

#[tauri::command(async)]
fn restore_settings_backup(state: State<'_, Launcher>, data_dir: PathBuf) -> Reply<Values> {
    let _lock = lock_unpoisoned(&state.settings_io);
    reply(config::data_dir(&data_dir).and_then(|dir| settings::restore_settings_backup(&dir)))
}

#[tauri::command]
fn load_bindings(
    state: State<'_, Launcher>,
    bindings_path: PathBuf,
    game_dir: PathBuf,
) -> Reply<bindings::BindingsPayload> {
    let _lock = lock_unpoisoned(&state.settings_io);
    let target = bindings::resolve_path(&bindings_path, &game_dir, &state.base);
    reply(bindings::load(&target, config::third_party_bindings()))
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
    let res = bindings::save(&target, bindings);
    if let Ok(payload) = &res
        && let Err(err) = process::sync_jf_native_controls(&state.base, Some(&payload.bindings))
    {
        eprintln!("launcher: failed to sync JF native controls after save_bindings: {err}");
    }
    reply(res)
}

#[tauri::command]
fn reset_bindings(
    state: State<'_, Launcher>,
    bindings_path: PathBuf,
    game_dir: PathBuf,
) -> Reply<bindings::BindingsPayload> {
    let _lock = lock_unpoisoned(&state.settings_io);
    let target = bindings::resolve_path(&bindings_path, &game_dir, &state.base);
    let res = bindings::reset(&target);
    if let Ok(payload) = &res
        && let Err(err) = process::reset_jf_native_controls(&state.base, Some(&payload.bindings))
    {
        eprintln!("launcher: failed to reset JF native controls after reset_bindings: {err}");
    }
    reply(res)
}

#[tauri::command]
async fn shader_prep_status(
    config: Config,
) -> Reply<shader_prep::ShaderPrepStatus> {
    async_runtime::spawn_blocking(move || shader_prep::status(&config))
        .await
        .map_err(|error| error.to_string())
}

fn validate_start_request(
    base: &Path,
    config: &Config,
    kind: process::Kind,
    force_engine: Option<&str>,
) -> Result<()> {
    ensure!(
        kind != process::Kind::Shaders,
        "Classic shader preparation is disabled in v1.0 Native-only mode"
    );
    if kind == process::Kind::Play {
        let act = receipt_gate::verify_local_receipt(Some(base));
        ensure!(
            act.valid,
            if act.reason == "pc_mismatch" {
                "ACTIVATION_PC_MISMATCH"
            } else {
                "ACTIVATION_REQUIRED"
            }
        );
        let probe = hardware::native_rebar_status();
        let requested = force_engine.unwrap_or(&config.launch.engine);
        let mut resolved = hardware::resolve_active_engine(requested, &probe);
        if force_engine == Some("native") {
            ensure!(
                probe.is_eligible(),
                "REBAR_REQUIRED|{}|{}",
                probe.status,
                probe.reason
            );
        }
        let root = process::runtime_dir(&config.paths.larp_exe)
            .unwrap_or_else(|_| base.to_path_buf());
        if force_engine.is_none()
            && resolved.requested == "auto"
            && resolved.active == "native"
            && !native::state(config).map(|s| s.ready).unwrap_or(false)
        {
            let classic_cache =
                config::map_cache_dir_for_engine(&config.paths.cache_dir, "classic");
            if shader_prep::read_classic_receipt(&root).is_some()
                && shader_prep::classic_cache_has_files(&classic_cache)
            {
                resolved.active = "classic".to_owned();
            }
        }
        if resolved.active == "classic" {
            let classic_exe = updater::materialize_classic_engine(&root)?
                .unwrap_or_else(|| root.join(updater::CLASSIC_ENGINE_NAME));
            ensure!(
                classic_exe.is_file(),
                "Missing Classic engine runtime ({}). Verify or reinstall DukkanGames Port.",
                updater::CLASSIC_ENGINE_NAME
            );
            let classic_cache =
                config::map_cache_dir_for_engine(&config.paths.cache_dir, "classic");
            let classic_ready = shader_prep::read_classic_receipt(&root).is_some()
                && shader_prep::classic_cache_has_files(&classic_cache);
            ensure!(
                classic_ready,
                "CLASSIC_SHADERS_NOT_READY|Classic shaders must finish preparing before launching the game."
            );
        } else {
            ensure!(
                probe.is_eligible(),
                "REBAR_REQUIRED|{}|{}",
                probe.status,
                probe.reason
            );
            let st = native::state(config)?;
            ensure!(
                st.missing.is_empty(),
                "Missing Native engine runtime files ({}). Verify or reinstall DukkanGames Port.",
                st.missing.join(", ")
            );
            if !st.ready
                && let Some((free, needed)) = st.lacks_room()
            {
                anyhow::bail!(
                    "NATIVE_DISK_SPACE_LOW|{}|{}|{}|{}",
                    pcsetup::drive_label(&config.paths.cache_dir),
                    free,
                    needed,
                    needed.saturating_sub(free),
                );
            }
        }
    }
    Ok(())
}

#[tauri::command]
fn start_process(
    app: AppHandle,
    state: State<'_, Launcher>,
    config: Config,
    kind: process::Kind,
    changes: Values,
    force_engine: Option<String>,
) -> Reply<()> {
    let _operation = state
        .operations
        .try_lock()
        .map_err(|_| "Another installation or update is in progress".to_owned())?;
    let _settings = lock_unpoisoned(&state.settings_io);
    reply((|| {
        validate_start_request(&state.base, &config, kind, force_engine.as_deref())?;
        state.runner.start_with_engine(
            app,
            &state.base,
            config,
            kind,
            changes,
            force_engine.as_deref(),
        )
    })())
}

#[tauri::command]
fn stop_process(state: State<'_, Launcher>) -> Reply<()> {
    reply(state.runner.stop())
}

#[tauri::command]
fn native_progress_action(state: State<'_, Launcher>, action: String) -> Reply<()> {
    reply(state.runner.native_progress_action(&action))
}

#[tauri::command]
async fn native_state(config: Config) -> Reply<native::State> {
    async_runtime::spawn_blocking(move || reply(native::state(&config)))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn get_dual_engine_status(
    state: State<'_, Launcher>,
) -> Reply<shader_prep::DualEngineStatus> {
    let base = state.base.clone();
    async_runtime::spawn_blocking(move || {
        let cfg = Config::load(&base).unwrap_or_else(|_| Config::initial(&base));
        let probe = hardware::native_rebar_status();
        shader_prep::dual_engine_status(&cfg, &probe)
    })
    .await
    .map_err(|error| error.to_string())
}

#[tauri::command]
async fn free_unused_engine_cache(
    state: State<'_, Launcher>,
    target: String,
) -> Reply<u64> {
    let state = state.inner().clone();
    async_runtime::spawn_blocking(move || {
        reply((|| {
            let busy = state.runner.busy() || native::running() || process::classic_prep_running();
            let cfg = Config::load(&state.base).unwrap_or_else(|_| Config::initial(&state.base));
            let probe = hardware::native_rebar_status();
            let resolved = hardware::resolve_active_engine(&cfg.launch.engine, &probe);
            shader_prep::free_unused_engine_cache(&cfg, &resolved.active, &target, busy)
        })())
    })
    .await
    .map_err(|error| error.to_string())?
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
struct ShaderDiskPreflight {
    ok: bool,
    engine: String,
    drive: String,
    free_bytes: u64,
    required_bytes: u64,
    shortage_bytes: u64,
}

const NATIVE_SHADER_HEADROOM_BYTES: u64 = 6_500_000_000;
const CLASSIC_SHADER_HEADROOM_BYTES: u64 = 3_500_000_000;

fn evaluate_shader_disk_preflight(
    engine: &str,
    drive: String,
    free_bytes: u64,
) -> ShaderDiskPreflight {
    let normalized = if engine.eq_ignore_ascii_case("classic") {
        "classic"
    } else {
        "native"
    };
    let required_bytes = if normalized == "classic" {
        CLASSIC_SHADER_HEADROOM_BYTES
    } else {
        NATIVE_SHADER_HEADROOM_BYTES
    };
    let shortage_bytes = required_bytes.saturating_sub(free_bytes);
    ShaderDiskPreflight {
        ok: shortage_bytes == 0,
        engine: normalized.to_owned(),
        drive,
        free_bytes,
        required_bytes,
        shortage_bytes,
    }
}

#[tauri::command]
fn get_reboot_status() -> system_state::RebootStatus {
    system_state::current_reboot_status()
}

#[tauri::command]
fn restart_pc_now() -> Reply<()> {
    #[cfg(all(windows, not(test)))]
    {
        reply(
            process::command("shutdown.exe")
                .args(["/r", "/t", "0"])
                .spawn()
                .map(|_| ())
                .context("Starting Windows restart"),
        )
    }
    #[cfg(not(all(windows, not(test))))]
    {
        Ok(())
    }
}

#[tauri::command]
async fn restore_default_pagefile() -> Reply<system_state::RebootStatus> {
    async_runtime::spawn_blocking(move || {
        reply((|| {
            pcsetup::restore_default_pagefile()?;
            let _ = system_state::record_reboot_reasons(&["pagefile"]);
            Ok(system_state::current_reboot_status())
        })())
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn check_shader_disk_space(
    state: State<'_, Launcher>,
    target_engine: String,
) -> Reply<ShaderDiskPreflight> {
    let base = state.base.clone();
    async_runtime::spawn_blocking(move || {
        let cfg = Config::load(&base).unwrap_or_else(|_| Config::initial(&base));
        let root = process::runtime_dir(&cfg.paths.larp_exe).unwrap_or_else(|_| base.clone());
        let is_classic = target_engine.eq_ignore_ascii_case("classic");
        let engine = if is_classic { "classic" } else { "native" };
        let target_cache = config::map_cache_dir_for_engine(&cfg.paths.cache_dir, engine);
        let drive = pcsetup::drive_label(&target_cache);
        let free = pcsetup::free_bytes(&target_cache)
            .or_else(|| pcsetup::free_bytes(&base))
            .unwrap_or(u64::MAX);
        let already_ready = if is_classic {
            shader_prep::read_classic_receipt(&root).is_some()
                && shader_prep::classic_cache_has_files(&target_cache)
        } else {
            native::state(&cfg).map(|s| s.ready).unwrap_or(false)
        };
        if already_ready {
            return ShaderDiskPreflight {
                ok: true,
                engine: engine.to_owned(),
                drive,
                free_bytes: free,
                required_bytes: 0,
                shortage_bytes: 0,
            };
        }
        evaluate_shader_disk_preflight(engine, drive, free)
    })
    .await
    .map_err(|error| error.to_string())
}

#[tauri::command]
async fn apply_single_uac_setup(
    state: State<'_, Launcher>,
    config: Config,
    include_dev_mode: Option<bool>,
) -> Reply<pcsetup::SingleUacOutcome> {
    let root = runtime_root(&state, &config);
    async_runtime::spawn_blocking(move || {
        reply(pcsetup::run_single_uac_setup(
            &config,
            &root,
            include_dev_mode.unwrap_or(false),
        ))
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn prepare_classic_shaders(app: AppHandle, state: tauri::State<'_, Launcher>) -> Result<(), String> {
    let state = state.inner().clone();
    async_runtime::spawn_blocking(move || {
        let _operation = state
            .operations
            .try_lock()
            .map_err(|_| "Another installation or update is in progress".to_owned())?;
        let act = receipt_gate::verify_local_receipt(Some(&state.base));
        if !act.valid {
            return Err(if act.reason == "pc_mismatch" {
                "ACTIVATION_PC_MISMATCH".to_owned()
            } else {
                "ACTIVATION_REQUIRED".to_owned()
            });
        }
        let cfg = Config::load(&state.base).unwrap_or_else(|_| Config::initial(&state.base));
        let root = process::runtime_dir(&cfg.paths.larp_exe)
            .unwrap_or_else(|_| state.base.clone());
        let classic_cache = config::map_cache_dir_for_engine(&cfg.paths.cache_dir, "classic");
        let classic_ready = shader_prep::read_classic_receipt(&root).is_some()
            && shader_prep::classic_cache_has_files(&classic_cache);
        if !classic_ready {
            if let Some(free) = pcsetup::free_bytes(&classic_cache)
                .or_else(|| pcsetup::free_bytes(&state.base))
            {
                let preflight = evaluate_shader_disk_preflight(
                    "classic",
                    pcsetup::drive_label(&classic_cache),
                    free,
                );
                if !preflight.ok {
                    return Err(format!(
                        "CLASSIC_DISK_SPACE_LOW|{}|{}|{}|{}",
                        preflight.drive,
                        preflight.free_bytes,
                        preflight.required_bytes,
                        preflight.shortage_bytes,
                    ));
                }
            }
        }
        process::start_classic_shader_prep(app, &state.runner, &cfg)
            .map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn clean_native(state: State<'_, Launcher>, config: Config) -> Reply<u64> {
    let state = state.inner().clone();
    async_runtime::spawn_blocking(move || {
        reply((|| {
            let _operation = state
                .operations
                .try_lock()
                .map_err(|_| anyhow::anyhow!("Another installation or update is in progress"))?;
            ensure!(
                !state.runner.busy() && !process::classic_prep_running(),
                "Stop DukkanGames Port before deleting Native engine files"
            );
            ensure!(!native::any_engine_running(), native::RUNNING);
            native::clean(&config)
        })())
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command(async)]
fn game_running(state: State<'_, Launcher>) -> bool {
    match state.runner.kind() {
        Some(process::Kind::Play) => true,
        Some(_) => native::any_engine_running(),
        None => native::any_engine_running() || game_state::sample(None, None).is_some(),
    }
}

#[tauri::command(async)]
fn mfg_status(config: Config) -> process::MfgStatus {
    process::mfg_status(&config)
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
        !state.runner.busy() && !process::classic_prep_running(),
        "Stop the current DukkanGames Port operation before installing runtimes"
    );
    ensure!(!native::any_engine_running(), native::RUNNING);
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

fn is_classic_active(cfg: &Config) -> bool {
    cfg.last_active_engine
        .as_deref()
        .is_some_and(|e| e.eq_ignore_ascii_case("classic"))
        || (cfg.last_active_engine.is_none() && cfg.launch.engine.eq_ignore_ascii_case("classic"))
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
                !state.runner.busy() && !process::classic_prep_running(),
                "Stop GTA 6 before changing the Arabic localization mod"
            );
            ensure!(!native::any_engine_running(), native::RUNNING);
            let root = process::runtime_dir(&larp_exe)?;
            let current_cfg =
                Config::load(&state.base).unwrap_or_else(|_| Config::initial(&state.base));
            let classic_active = is_classic_active(&current_cfg);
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
            let status =
                if target_mode != arabic_mod::MODE_OFF && download_if_missing.unwrap_or(true) {
                    arabic_mod::ensure_installed_for_mode_for_engine(
                        &app,
                        &mods_dir,
                        &target_mode,
                        &target_font,
                        false,
                        classic_active,
                    )?
                } else {
                    arabic_mod::apply_mode_in_dir_for_engine(
                        &mods_dir,
                        &target_mode,
                        &target_font,
                        classic_active,
                    )?
                };
            if classic_active && status.active_mode != arabic_mod::MODE_OFF {
                arabic_mod::stage_for_engine(
                    &mods_dir,
                    "classic",
                    &status.active_mode,
                    &status.active_font,
                )?;
            }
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
) -> pcsetup::SpacePreflight {
    updater::check_space_for_update(&state.base, asset_size, true)
}

fn ensure_native_stopped_for_maintenance(larp_exe: &Path) -> Result<()> {
    ensure!(
        !native::any_engine_running() && !process::classic_prep_running(),
        native::RUNNING
    );
    if let Some(folder) = native::folder(larp_exe) {
        native::stop_later(&folder)?;
    }
    ensure!(
        !native::any_engine_running() && !process::classic_prep_running(),
        native::RUNNING
    );
    Ok(())
}

fn collect_extra_data_dirs(base: &Path) -> Vec<PathBuf> {
    let mut extra_data_dirs = vec![base.join("data")];
    if let Ok(Some(saved)) = Config::read_saved(base) {
        if !saved.paths.data_dir.as_os_str().is_empty() {
            extra_data_dirs.push(saved.paths.data_dir);
        }
        if !saved.paths.game_dir.as_os_str().is_empty() {
            extra_data_dirs.push(saved.paths.game_dir.join("data"));
        }
    }
    extra_data_dirs
}

#[tauri::command]
async fn install_update(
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
                !state.runner.busy() && !process::classic_prep_running(),
                "Stop GTA 6 before installing an update so your saves finish cleanly."
            );
            ensure_native_stopped_for_maintenance(&larp_exe)?;
            let extra_data_dirs = collect_extra_data_dirs(&state.base);
            updater::install_and_restart_with_data_dirs(&app, &larp_exe, &extra_data_dirs)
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
                !state.runner.busy() && !process::classic_prep_running(),
                "Stop GTA 6 before rolling back to the previous update so your saves finish cleanly."
            );
            ensure_native_stopped_for_maintenance(&larp_exe)?;
            let extra_data_dirs = collect_extra_data_dirs(&state.base);
            updater::rollback_to_previous_update(&app, &state.base, &larp_exe, &extra_data_dirs)
        })())
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn switch_to_legacy_v084(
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
                !state.runner.busy() && !process::classic_prep_running(),
                "Stop GTA 6 before switching to DukkanGames Port v0.8.4 so your saves finish cleanly."
            );
            ensure_native_stopped_for_maintenance(&larp_exe)?;
            let extra_data_dirs = collect_extra_data_dirs(&state.base);
            updater::switch_to_legacy_v084(&app, &state.base, &larp_exe, &extra_data_dirs)
        })())
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
fn native_rebar_status() -> hardware::NativeRebarStatus {
    hardware::native_rebar_status()
}

/// Applies software prerequisites in a single UAC elevation:
/// 1) Windows Developer Mode (`AllowDevelopmentWithoutDevLicense = 1`) when needed.
/// 2) NVIDIA DRS rBAR flags + 2048 MiB shader heap (`DukkanGamesEngine.exe nv-profile --mb 2048`).
/// Re-probes afterward via a fresh `DukkanGamesEngine.exe native-card --json` child process.
#[tauri::command]
async fn auto_enable_rebar(larp_exe: Option<PathBuf>) -> Reply<hardware::NativeRebarStatus> {
    async_runtime::spawn_blocking(move || {
        reply((|| {
            if let Some(exe) = larp_exe.as_deref()
                && exe.is_file()
                && let Ok(root) = process::runtime_dir(exe)
            {
                let mut cfg = Config::default();
                cfg.paths.larp_exe = exe.to_path_buf();
                let outcome = crate::pcsetup::run_single_uac_setup(&cfg, &root, true)?;
                return Ok(outcome.probe.unwrap_or_else(hardware::native_rebar_status));
            }
            let before = hardware::native_rebar_status();
            let enable_dev_mode = before.needs_dev_mode && !before.dev_mode_enabled;
            if enable_dev_mode {
                let _ = process::run_enable_native_prereqs_elevated(None, None, true);
            }
            Ok(hardware::native_rebar_status())
        })())
    })
    .await
    .map_err(|error| error.to_string())?
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct NativeControlsInfo {
    version: &'static str,
    installed: bool,
    menu_key: String,
    path: String,
}

fn read_native_controls_menu_key(ini_path: &Path) -> String {
    let Ok(text) = fs::read_to_string(ini_path) else {
        return "F5".to_owned();
    };
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with(';') {
            continue;
        }
        if let Some((k, v)) = trimmed.split_once('=')
            && k.trim().eq_ignore_ascii_case("MenuKey")
        {
            let value = v.trim();
            if !value.is_empty() {
                return value.to_owned();
            }
        }
    }
    "F5".to_owned()
}

#[tauri::command]
fn get_native_controls_info(
    state: State<'_, Launcher>,
    larp_exe: PathBuf,
) -> NativeControlsInfo {
    let root = process::runtime_dir(&larp_exe).unwrap_or_else(|_| state.base.clone());
    let nc_dir = root.join("native-controls").join("native-input");
    let dll_active = root.join("native-controls").join("native_input.dll");
    let dll_preset = root
        .join("presets")
        .join("native-controls")
        .join("native_input.dll");
    let menu_key = read_native_controls_menu_key(&nc_dir.join("native-input.ini"));
    NativeControlsInfo {
        version: "1.5.3",
        installed: dll_active.is_file() || dll_preset.is_file(),
        menu_key,
        path: nc_dir.to_string_lossy().into_owned(),
    }
}

#[tauri::command]
fn open_native_controls_dir(
    state: State<'_, Launcher>,
    larp_exe: PathBuf,
) -> Reply<()> {
    reply((|| {
        let root = process::runtime_dir(&larp_exe).unwrap_or_else(|_| state.base.clone());
        let dir = root.join("native-controls").join("native-input");
        fs::create_dir_all(&dir).context("Creating the native-controls directory")?;
        let explorer = std::env::var_os("WINDIR")
            .map(PathBuf::from)
            .context("The Windows folder could not be located")?
            .join("explorer.exe");
        process::command(explorer)
            .arg(&dir)
            .spawn()
            .context("Opening the native-controls folder")?;
        Ok(())
    })())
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
    _app: AppHandle,
    _state: State<'_, Launcher>,
    _larp_exe: PathBuf,
) -> Reply<updater::UpdateInfo> {
    Err("Classic Port rollback is unavailable in Engine v1.0. Use Previous Version (v0.8.4) rollback instead.".to_owned())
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
    async_runtime::spawn_blocking(move || {
        reply(updater::check_channel_release_for_base(&base, &channel))
    })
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
                !state.runner.busy() && !process::classic_prep_running(),
                "Stop GTA 6 before switching release channels so your saves finish cleanly."
            );
            ensure_native_stopped_for_maintenance(&larp_exe)?;
            let extra_data_dirs = collect_extra_data_dirs(&state.base);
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
            arabic_mod::ensure_installed_for_mode_for_engine(
                &app,
                &mods_dir,
                &cfg.arabic_mode,
                &cfg.arabic_font,
                fast_preflight.unwrap_or(false),
                is_classic_active(&cfg),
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
                !state.runner.busy() && !process::classic_prep_running(),
                "Stop GTA 6 before restoring built-in mods"
            );
            ensure!(!native::any_engine_running(), native::RUNNING);
            let list = mods::ensure_all_standard_mods_for_config(Some(&app), &config)?;
            let cfg = Config::load(&state.base).unwrap_or_else(|_| Config::initial(&state.base));
            if cfg.arabic_mode != arabic_mod::MODE_OFF {
                let status = arabic_mod::inspect_in_dir(Some(&list.dir), &cfg.arabic_font);
                let expected = arabic_mod::normalize_mode(&cfg.arabic_mode);
                if !status.installed || status.active_mode != expected {
                    let _ = arabic_mod::ensure_installed_for_mode_for_engine(
                        &app,
                        &list.dir,
                        &cfg.arabic_mode,
                        &cfg.arabic_font,
                        false,
                        is_classic_active(&cfg),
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
    ("dukkan-discord", "https://discord.gg/nbqBrWMuZ5"),
    ("dukkan-whatsapp", "https://wa.me/962776473265"),
    (
        "spotify-radio",
        "https://github.com/alexguale0508/LARP-SpotifyRadio/releases/tag/v2.0.1",
    ),
    ("nvidia-driver", "https://www.nvidia.com/en-us/geforce/drivers/"),
];

/// The folder `DukkanGamesEngine.exe` runs from (its runtimes, the MFG ini), or the
/// launcher's own folder when DukkanGamesEngine.exe is not chosen yet.
fn runtime_root(state: &Launcher, config: &Config) -> PathBuf {
    process::runtime_dir(&config.paths.larp_exe).unwrap_or_else(|_| state.base.clone())
}

#[tauri::command]
async fn pc_checks(
    state: State<'_, Launcher>,
    config: Config,
    console: String,
    texture: String,
) -> Reply<Vec<pcsetup::Check>> {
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
        if id == "pagefile" || id == "hags" {
            let _ = system_state::record_reboot_reasons(&[id.as_str()]);
        }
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
        let mut reboot_reasons: Vec<&str> = Vec::new();
        for applied_id in &report.applied {
            if applied_id == "pagefile" || applied_id == "hags" {
                reboot_reasons.push(applied_id.as_str());
            }
        }
        if !reboot_reasons.is_empty() {
            let _ = system_state::record_reboot_reasons(&reboot_reasons);
        }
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

#[derive(Clone, Copy)]
enum SaveAccess {
    Inspect,
    Replace,
}

fn with_saves<T>(
    state: &Launcher,
    access: SaveAccess,
    action: impl FnOnce() -> Result<T>,
) -> Result<T> {
    let _operation = state
        .operations
        .try_lock()
        .map_err(|_| anyhow::anyhow!("Another installation or update is in progress"))?;
    if matches!(access, SaveAccess::Replace) {
        ensure!(
            !state.runner.busy() && !process::classic_prep_running(),
            "Stop DukkanGames Port before modifying saves"
        );
        ensure!(!native::any_engine_running(), native::RUNNING);
    }
    action()
}

async fn save_operation<T: Send + 'static>(
    state: State<'_, Launcher>,
    access: SaveAccess,
    action: impl FnOnce(&Launcher) -> Result<T> + Send + 'static,
) -> Reply<T> {
    let state = state.inner().clone();
    async_runtime::spawn_blocking(move || reply(with_saves(&state, access, || action(&state))))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn list_save_profiles(
    state: State<'_, Launcher>,
    data_dir: PathBuf,
) -> Reply<Vec<saves::SaveProfileInfo>> {
    save_operation(state, SaveAccess::Inspect, move |_| {
        saves::list_save_profiles(&data_dir)
    })
    .await
}

#[tauri::command]
async fn create_save_profile(
    state: State<'_, Launcher>,
    data_dir: PathBuf,
    name: String,
    carry_settings: bool,
) -> Reply<saves::SaveProfileInfo> {
    save_operation(state, SaveAccess::Replace, move |_| {
        native::check_playing_lock(&data_dir)?;
        saves::create_save_profile(&data_dir, &name, carry_settings)
    })
    .await
}

#[tauri::command]
async fn switch_save_profile(
    state: State<'_, Launcher>,
    data_dir: PathBuf,
    id: String,
) -> Reply<Vec<saves::SaveProfileInfo>> {
    save_operation(state, SaveAccess::Replace, move |_| {
        native::check_playing_lock(&data_dir)?;
        saves::switch_save_profile(&data_dir, &id)
    })
    .await
}

#[tauri::command]
async fn rename_save_profile(
    state: State<'_, Launcher>,
    data_dir: PathBuf,
    id: String,
    name: String,
) -> Reply<()> {
    save_operation(state, SaveAccess::Inspect, move |_| {
        saves::rename_save_profile(&data_dir, &id, &name)
    })
    .await
}

#[tauri::command]
async fn discover_external_saves(
    state: State<'_, Launcher>,
    data_dir: PathBuf,
    larp_exe: Option<PathBuf>,
    extra: Option<PathBuf>,
) -> Reply<saves::Scan> {
    save_operation(state, SaveAccess::Inspect, move |state| {
        let root = larp_exe.as_deref().and_then(Path::parent).unwrap_or(&state.base);
        saves::scan_save_sources(&data_dir, root, extra.as_slice())
    })
    .await
}

#[tauri::command]
async fn import_external_save(
    state: State<'_, Launcher>,
    source: PathBuf,
    data_dir: PathBuf,
) -> Reply<String> {
    save_operation(state, SaveAccess::Replace, move |_| {
        native::check_playing_lock(&data_dir)?;
        saves::import_saves_universal(&source, &data_dir)
    })
    .await
}

#[tauri::command]
async fn list_save_backups(
    state: State<'_, Launcher>,
    data_dir: PathBuf,
) -> Reply<Vec<saves::Backup>> {
    save_operation(state, SaveAccess::Inspect, move |_| {
        saves::list_save_backups(&data_dir)
    })
    .await
}

#[tauri::command]
async fn restore_save_backup(
    state: State<'_, Launcher>,
    data_dir: PathBuf,
    name: String,
) -> Reply<String> {
    save_operation(state, SaveAccess::Replace, move |_| {
        native::check_playing_lock(&data_dir)?;
        saves::restore_save_backup(&data_dir, &name)
    })
    .await
}

#[tauri::command]
async fn open_saves_folder(state: State<'_, Launcher>, data_dir: PathBuf) -> Reply<()> {
    save_operation(state, SaveAccess::Inspect, move |_| {
        saves::open_saves_folder(&data_dir)
    })
    .await
}

#[tauri::command]
async fn find_saves(data_dir: PathBuf, extra: Option<PathBuf>) -> Reply<Vec<pcsetup::SaveSource>> {
    async_runtime::spawn_blocking(move || pcsetup::find_saves(&data_dir, extra.as_deref()))
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
async fn import_saves(
    state: State<'_, Launcher>,
    source: PathBuf,
    data_dir: PathBuf,
) -> Reply<String> {
    save_operation(state, SaveAccess::Replace, move |state| {
        let _settings = lock_unpoisoned(&state.settings_io);
        native::check_playing_lock(&data_dir)?;
        pcsetup::import_saves(&source, &data_dir)
    })
    .await
}

#[tauri::command]
async fn activation_status(state: State<'_, Launcher>) -> Reply<receipt_gate::ActivationStatus> {
    let base = state.base.clone();
    async_runtime::spawn_blocking(move || receipt_gate::verify_local_receipt(Some(&base)))
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
async fn activate_code(
    state: State<'_, Launcher>,
    code: String,
) -> Reply<receipt_gate::PortActivationResult> {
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
    save_operation(state, SaveAccess::Inspect, move |state| {
        let _settings = lock_unpoisoned(&state.settings_io);
        pcsetup::backup_saves_zip(&data_dir, &dest_zip)
    })
    .await
}

#[tauri::command]
async fn restore_saves(
    state: State<'_, Launcher>,
    src_zip: PathBuf,
    data_dir: PathBuf,
) -> Reply<String> {
    save_operation(state, SaveAccess::Replace, move |state| {
        let _settings = lock_unpoisoned(&state.settings_io);
        native::check_playing_lock(&data_dir)?;
        pcsetup::restore_saves_zip(&src_zip, &data_dir)
    })
    .await
}

#[tauri::command]
fn open_runtime_folder(
    state: State<'_, Launcher>,
    larp_exe: PathBuf,
    folder: PathBuf,
) -> Reply<()> {
    reply((|| {
        let root = process::runtime_dir(&larp_exe).unwrap_or_else(|_| state.base.clone());
        let canon_root = fs::canonicalize(&root).context("Resolving runtime root folder")?;
        let canon_folder =
            fs::canonicalize(&folder).with_context(|| format!("Opening {}", folder.display()))?;
        ensure!(canon_folder.is_dir(), "Runtime folder does not exist");
        ensure!(
            canon_folder.starts_with(&canon_root),
            "Folder is outside the DukkanGames Port runtime directory"
        );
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

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SupportBundle {
    text: String,
    saved_to: String,
}

#[tauri::command]
fn support_bundle(state: State<'_, Launcher>) -> Reply<SupportBundle> {
    reply((|| {
        let hardware = hardware::detect();
        let env = state.runner.last_launch_env();
        let (text, saved_to) =
            support::collect(&state.base, &hardware, &env, env!("DUKKAN_PORT_BUILD_ID"))?;
        Ok(SupportBundle { text, saved_to })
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
    #[cfg(windows)]
    platform::dll_search::restrict();
    std::hint::black_box(BUILD_ID);
    if let Some(ms) = std::env::args()
        .skip_while(|a| a != "--wait-ms")
        .nth(1)
        .and_then(|v| v.parse::<u64>().ok())
    {
        std::thread::sleep(std::time::Duration::from_millis(ms.min(2000)));
    }
    let quick_play_arg = std::env::args().any(|a| a == "--quick-play");
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            let wants_quick_play = args.iter().any(|a| a == "--quick-play");
            let current_quick_play = app.state::<Launcher>().quick_play.load(Ordering::Relaxed);
            if wants_quick_play != current_quick_play {
                let _ = apply_window_mode(app, wants_quick_play);
            } else if let Some(win) = app.get_webview_window("main") {
                let _ = win.unminimize();
                let _ = win.show();
                let _ = win.set_focus();
            }
        }))
        .plugin(tauri_plugin_dialog::init())
        .setup(move |app| {
            let beside = std::env::current_exe()
                .ok()
                .and_then(|exe| exe.parent().map(Path::to_owned));
            if let Some(dir) = beside.as_deref() {
                let _ = updater::recover_pending_update_journal(dir);
            }
            updater::cleanup_old_launcher();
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
            updater::sweep_previous_update_temp_dirs(&base);
            let _ = updater::retire_legacy_shaders_on_boot(&base);
            {
                let cfg = Config::load(&base).unwrap_or_else(|_| Config::initial(&base));
                let root = process::runtime_dir(&cfg.paths.larp_exe)
                    .unwrap_or_else(|_| base.clone());
                let _ = updater::materialize_classic_engine(&root);
            }
            let webview_data = base.join("webview");
            fs::create_dir_all(&webview_data)?;
            let initial_discord = Config::load(&base).map(|c| c.discord).unwrap_or_default();
            let discord = discord_rpc::DiscordRpcService::start(
                app.handle().clone(),
                base.clone(),
                initial_discord,
            );
            let shortcuts_done = Arc::new(AtomicBool::new(false));
            let runner = process::Runner::default();
            app.manage(Launcher {
                base: base.clone(),
                operations: Arc::default(),
                settings_io: Arc::default(),
                runner: runner.clone(),
                discord,
                quick_play: Arc::new(AtomicBool::new(quick_play_arg)),
                shortcuts_done: Arc::clone(&shortcuts_done),
            });
            {
                let bg_app = app.handle().clone();
                let bg_base = base.clone();
                let bg_runner = runner.clone();
                let bg_shortcuts_done = Arc::clone(&shortcuts_done);
                let shortcuts_initialized = Config::load(&base)
                    .ok()
                    .is_some_and(|c| c.desktop_shortcuts_initialized);
                std::thread::spawn(move || {
                    let cfg = Config::load(&bg_base).unwrap_or_else(|_| Config::initial(&bg_base));
                    let root = process::runtime_dir(&cfg.paths.larp_exe)
                        .unwrap_or_else(|_| bg_base.clone());
                    let _ = updater::materialize_classic_engine(&root);
                    if !shortcuts_initialized {
                        if let Ok(exe) = std::env::current_exe() {
                            if let Ok(created) = shortcuts::create_windows_shortcuts(&exe) {
                                if !created.is_empty() {
                                    bg_shortcuts_done.store(true, Ordering::Relaxed);
                                    if Config::read_saved(&bg_base).ok().flatten().is_some() {
                                        let mut updated = Config::load(&bg_base)
                                            .unwrap_or_else(|_| Config::initial(&bg_base));
                                        if !updated.desktop_shortcuts_initialized {
                                            updated.desktop_shortcuts_initialized = true;
                                            let _ = updated.save(&bg_base);
                                        }
                                    }
                                }
                            }
                        }
                    }
                    if bg_runner.busy()
                        || process::classic_prep_running()
                        || native::any_engine_running()
                    {
                        return;
                    }
                    let custom_mods = (!cfg.paths.mods_dir.as_os_str().is_empty())
                        .then_some(cfg.paths.mods_dir.as_path());
                    let mods_dir = arabic_mod::resolve_mods_dir(Some(&root), custom_mods)
                        .unwrap_or_else(|| root.join("mods"));
                    let preserve_classic = is_classic_active(&cfg)
                        && arabic_mod::normalize_mode(&cfg.arabic_mode) != arabic_mod::MODE_OFF;
                    if let Err(err) = mods::ensure_standard_mods_for_engine(
                        Some(&bg_app),
                        &root,
                        &mods_dir,
                        false,
                        preserve_classic,
                    ) {
                        eprintln!("Built-in mods self-healing warning: {err:#}");
                        if let Err(loc_err) = mods::upgrade_installed_companion_locales(
                            &mods_dir,
                            &root.join("presets").join("standard-mods"),
                        ) {
                            eprintln!("Companion locale upgrade warning: {loc_err}");
                        }
                    }
                    if bg_runner.busy()
                        || process::classic_prep_running()
                        || native::any_engine_running()
                    {
                        return;
                    }
                    let cfg = Config::load(&bg_base).unwrap_or_else(|_| Config::initial(&bg_base));
                    let classic_active = is_classic_active(&cfg);
                    if cfg.arabic_mode != arabic_mod::MODE_OFF {
                        if let Ok(status) = arabic_mod::ensure_installed_for_mode_for_engine(
                            &bg_app,
                            &mods_dir,
                            &cfg.arabic_mode,
                            &cfg.arabic_font,
                            false,
                            classic_active,
                        ) {
                            if classic_active
                                && status.active_mode != arabic_mod::MODE_OFF
                                && !bg_runner.busy()
                                && !process::classic_prep_running()
                                && !native::any_engine_running()
                            {
                                if let Err(err) = arabic_mod::stage_for_engine(
                                    &mods_dir,
                                    "classic",
                                    &status.active_mode,
                                    &status.active_font,
                                ) {
                                    eprintln!("Classic Arabic staging warning: {err:#}");
                                }
                            }
                            let _ = bg_app.emit("standard-mods-updated", ());
                        }
                    }
                });
            }
            let monitor = app.primary_monitor().ok().flatten().map(|mon| {
                let scale = mon.scale_factor().max(1.0);
                (
                    mon.size().width as f64 / scale,
                    mon.size().height as f64 / scale,
                )
            });
            let (target_w, target_h) = window_size_for_mode(quick_play_arg, monitor);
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
                let state = window.state::<Launcher>();
                state.discord.shutdown();
                let _ = state.runner.stop();
            }
        })
        .invoke_handler(tauri::generate_handler![
            bootstrap,
            get_launch_mode,
            set_full_window_mode,
            set_language,
            get_audio_muted,
            set_audio_muted,
            hardware_info,
            recommend_hardware_profile,
            auto_find_game_dir,
            check_path,
            save_config,
            discord_rpc_status,
            open_discord_regions,
            ps5_pro_preset_values,
            export_settings,
            import_settings,
            load_settings,
            save_settings,
            has_settings_backup,
            apply_ps5_pro_preset,
            apply_console_preset,
            restore_settings_backup,
            load_bindings,
            save_bindings,
            reset_bindings,
            start_process,
            stop_process,
            native_progress_action,
            native_state,
            clean_native,
            game_running,
            mfg_status,
            shader_prep_status,
            get_dual_engine_status,
            free_unused_engine_cache,
            prepare_classic_shaders,
            check_shader_disk_space,
            get_reboot_status,
            restart_pc_now,
            restore_default_pagefile,
            apply_single_uac_setup,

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
            install_update,
            previous_update_status,
            rollback_to_previous_update,
            switch_to_legacy_v084,
            native_rebar_status,
            auto_enable_rebar,
            open_windows_developer_settings,
            get_native_controls_info,
            open_native_controls_dir,
            classic_rollback_status,
            confirm_new_port_upgrade,
            rollback_to_classic_port,
            check_game_update,
            launch_setup_updater,
            open_logs,
            diagnostics::build_diagnostics,
            support_bundle,
            open_link,
            open_runtime_folder,
            pc_checks,
            pc_fix,
            pc_fix_batch,
            list_save_profiles,
            create_save_profile,
            switch_save_profile,
            rename_save_profile,
            discover_external_saves,
            import_external_save,
            list_save_backups,
            restore_save_backup,
            open_saves_folder,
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
            mods::mods_install,
            mods::mods_undo_remove,
            mods::mods_set_order,
            mods::mods_open_folder,
            mods::mods_standard_available,
            mods_restore_standard_mod,
            mods_ensure_standard_mods,
            mods_standard_busy,
            create_desktop_shortcuts,
        ])
        .run(tauri::generate_context!())
        .expect("DukkanGames Port failed to start");
}

#[cfg(test)]
mod webview_tests {
    use super::*;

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
        fs::create_dir_all(&base).unwrap();
        fs::create_dir_all(&game_dir).unwrap();
        fs::write(game_dir.join(config::GAME_EXE), b"MZ-game").unwrap();

        let boot = bootstrap_with_options(&base, Some(game_dir.clone()), false, true);
        assert!(
            !boot.has_saved_config,
            "fresh base must report has_saved_config == false even when fallback discovery saves launcher-config.json"
        );
        assert_eq!(boot.config.paths.game_dir, game_dir);
        assert!(
            base.join("launcher-config.json").is_file(),
            "fallback discovery should have written launcher-config.json"
        );

        let boot_existing = bootstrap_with_options(&base, Some(game_dir), false, true);
        assert!(
            boot_existing.has_saved_config,
            "subsequent bootstrap with existing launcher-config.json must report has_saved_config == true"
        );
    }

    #[test]
    fn bootstrap_preserves_data_dir_when_save_profiles_active_p02() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().join("base");
        let game_dir = dir.path().join("game");
        let custom_data = dir.path().join("custom-data");
        fs::create_dir_all(&base).unwrap();
        fs::create_dir_all(game_dir.join("data").join("7952987A").join("saves")).unwrap();
        fs::write(game_dir.join(config::GAME_EXE), b"MZ-game").unwrap();
        fs::write(
            game_dir
                .join("data")
                .join("7952987A")
                .join("saves")
                .join("slot.bin"),
            b"save",
        )
        .unwrap();
        fs::create_dir_all(custom_data.join("7952987A").join("save-profiles")).unwrap();
        fs::write(
            custom_data
                .join("7952987A")
                .join("save-profiles")
                .join("profiles.json"),
            br#"{"activeId":"p2","profiles":[{"id":"default","name":"Main Save","createdUnix":1},{"id":"p2","name":"Alt","createdUnix":2}]}"#,
        )
        .unwrap();
        let mut cfg = Config::default();
        cfg.paths.data_dir = custom_data.clone();
        cfg.save(&base).unwrap();

        let boot = bootstrap_with_options(&base, Some(game_dir), true, false);
        assert_eq!(boot.config.paths.data_dir, custom_data);
        assert_eq!(boot.saves_recovered, 0);
    }

    #[test]
    fn window_size_for_quick_play_and_full_mode_matches_spec() {
        assert_eq!(window_size_for_mode(true, Some((1920.0, 1080.0))), (780.0, 500.0));
        assert_eq!(window_size_for_mode(false, Some((1920.0, 1080.0))), (1360.0, 880.0));
        assert_eq!(window_size_for_mode(false, Some((1024.0, 720.0))), (992.0, 672.0));
        assert_eq!(window_size_for_mode(false, Some((800.0, 600.0))), (960.0, 660.0));
    }

    #[test]
    fn classic_door_5_rejects_shaders_kind_and_disables_classic_rollback() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = Config::default();
        let err =
            validate_start_request(dir.path(), &cfg, process::Kind::Shaders, None).unwrap_err();
        assert!(err.to_string().contains("Classic shader preparation is disabled"));
        assert!(!updater::classic_rollback_status(dir.path()).available);
    }

    #[test]
    fn validate_start_request_allows_classic_play_without_rebar_error() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let classic = root.join(updater::CLASSIC_ENGINE_NAME);
        fs::write(&classic, b"MZ-classic").unwrap();
        let mut cfg = Config::default();
        cfg.paths.larp_exe = root.join("DukkanGamesEngine.exe");
        cfg.launch.engine = "classic".into();
        if let Err(err) = validate_start_request(root, &cfg, process::Kind::Play, Some("classic")) {
            let msg = err.to_string();
            assert!(
                !msg.contains("REBAR_REQUIRED"),
                "classic play must not fail with REBAR_REQUIRED, got: {msg}"
            );
            assert!(
                !msg.contains("NATIVE_DISK_SPACE_LOW"),
                "classic play must not fail with NATIVE_DISK_SPACE_LOW, got: {msg}"
            );
        }

        // Missing Classic binary must fail with a missing-runtime error (or activation error on unactivated machines), never REBAR_REQUIRED.
        fs::remove_file(&classic).unwrap();
        let err = validate_start_request(root, &cfg, process::Kind::Play, Some("classic"))
            .unwrap_err()
            .to_string();
        assert!(
            !err.contains("REBAR_REQUIRED"),
            "missing classic runtime must not fail with REBAR_REQUIRED, got: {err}"
        );
    }

    #[test]
    fn evaluate_shader_disk_preflight_enforces_engine_thresholds() {
        let native_low = evaluate_shader_disk_preflight("native", "G:\\".into(), 4_000_000_000);
        assert!(!native_low.ok);
        assert_eq!(native_low.engine, "native");
        assert_eq!(native_low.required_bytes, 6_500_000_000);
        assert_eq!(native_low.shortage_bytes, 2_500_000_000);

        let native_ok = evaluate_shader_disk_preflight("native", "G:\\".into(), 7_000_000_000);
        assert!(native_ok.ok);
        assert_eq!(native_ok.shortage_bytes, 0);

        let classic_low = evaluate_shader_disk_preflight("classic", "D:\\".into(), 2_000_000_000);
        assert!(!classic_low.ok);
        assert_eq!(classic_low.engine, "classic");
        assert_eq!(classic_low.required_bytes, 3_500_000_000);
        assert_eq!(classic_low.shortage_bytes, 1_500_000_000);

        let classic_ok = evaluate_shader_disk_preflight("classic", "D:\\".into(), 4_000_000_000);
        assert!(classic_ok.ok);
        assert_eq!(classic_ok.shortage_bytes, 0);
    }

    #[test]
    fn validate_start_request_blocks_classic_play_when_shaders_unfinished() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let classic = root.join(updater::CLASSIC_ENGINE_NAME);
        fs::write(&classic, b"MZ-classic").unwrap();
        let mut cfg = Config::default();
        cfg.paths.larp_exe = root.join("DukkanGamesEngine.exe");
        cfg.paths.cache_dir = root.join("cache-native");
        cfg.launch.engine = "classic".into();
        // Without a Classic receipt + non-empty cache-classic, Play MUST be rejected (either by
        // activation gate in unactivated test dir or by CLASSIC_SHADERS_NOT_READY when activated).
        let err = validate_start_request(root, &cfg, process::Kind::Play, Some("classic"))
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("CLASSIC_SHADERS_NOT_READY")
                || err.contains("ACTIVATION_REQUIRED")
                || err.contains("ACTIVATION_PC_MISMATCH"),
            "unexpected error for unfinished classic shaders: {err}"
        );
    }
}

//! Local scrubbed diagnostics summary for troubleshooting & Dukkan Support.

use std::{fmt::Write, path::Path};

use tauri::{State, async_runtime};

use crate::{
    Config, Launcher, Reply, budget,
    config::{LaunchOptions, Paths},
    hardware, process, settings, shader_prep, updater,
};

const UNKNOWN: &str = "unknown";

fn scrub_line(paths: &Paths, launch: &LaunchOptions, base: &Path, line: &str) -> String {
    let mut out = line.to_owned();
    let pairs = [
        (&paths.game_dir, "<game>"),
        (&paths.larp_exe, "<engine>"),
        (&paths.data_dir, "<data>"),
        (&paths.cache_dir, "<cache>"),
        (&paths.bindings, "<bindings>"),
        (&paths.shader_replace, "<shader-replace>"),
        (&paths.mods_dir, "<mods>"),
        (&launch.mfg_unlocker, "<mfg-unlocker>"),
    ];
    for (path, label) in pairs {
        if !path.as_os_str().is_empty() {
            let text = path.to_string_lossy();
            if !text.is_empty() {
                out = out.replace(text.as_ref(), label);
            }
        }
    }
    let base_text = base.to_string_lossy();
    if !base_text.is_empty() {
        out = out.replace(base_text.as_ref(), "<port>");
    }
    for key in ["USERPROFILE", "USERNAME", "LOCALAPPDATA", "APPDATA"] {
        if let Some(val) = std::env::var_os(key) {
            let s = val.to_string_lossy();
            if s.len() >= 3 {
                out = out.replace(s.as_ref(), &format!("<{key}>"));
            }
        }
    }
    out
}

pub(crate) fn build_report(
    config: &Config,
    base: &Path,
    logs: &[process::Line],
    hw: &hardware::Hardware,
) -> String {
    let exe = &config.paths.larp_exe;
    let engine_build = updater::installed_build_id(exe);
    let launcher_build = env!("DUKKAN_PORT_BUILD_ID");
    let version = updater::CURRENT_VERSION;
    let mut text = format!(
        "DukkanGames Port diagnostics\n\
         Launcher {version} (build {launcher_build})\n\
         Engine build: {}\n\
         OS: {}\n\
         GPU: {} (arch: {})\n\
         VRAM (MiB): {}\n\
         Driver: {}\n\
         CPU: {}\n\
         Logical cores: {}\n",
        engine_build.as_deref().unwrap_or(UNKNOWN),
        scrub_line(&config.paths, &config.launch, base, &hw.os),
        scrub_line(&config.paths, &config.launch, base, hw.gpu.as_deref().unwrap_or(UNKNOWN)),
        hw.arch,
        hw.vram_bytes
            .map(|v| (v >> 20).to_string())
            .as_deref()
            .unwrap_or(UNKNOWN),
        hw.driver.as_deref().unwrap_or(UNKNOWN),
        scrub_line(&config.paths, &config.launch, base, hw.cpu.as_deref().unwrap_or(UNKNOWN)),
        hw.logical_cores,
    );

    let data = &config.paths.data_dir;
    let saved = data
        .is_absolute()
        .then(|| settings::load(data).ok())
        .flatten();
    if config.validate().is_ok() {
        let opt = &config.launch;
        if let Some(triage) = budget::format_diagnostics_triage(hw, config, saved.as_ref()) {
            let _ = writeln!(text, "{triage}");
        }
        let _ = writeln!(
            text,
            "Auto-tune: {} | Console: {} | Resolution: {} | DLSS preset: {} | INT8: {} | RT: {} | AsyncCompute: {} | MFG-Unlocker: {} | RainFix: {}",
            config.auto_tune_mode,
            opt.console,
            opt.resolution,
            opt.dlss_preset,
            opt.dlss_int8,
            opt.rt,
            opt.async_compute,
            opt.use_mfg_unlocker,
            opt.rain_fix,
        );
    } else {
        text.push_str("Current launch settings: incomplete paths\n");
    }

    let scrubbed_saved = saved
        .as_ref()
        .map(|map| {
            map.iter()
                .map(|(k, v)| {
                    (
                        k.clone(),
                        scrub_line(&config.paths, &config.launch, base, v),
                    )
                })
                .collect::<std::collections::BTreeMap<_, _>>()
        })
        .and_then(|v| serde_json::to_string(&v).ok())
        .unwrap_or_else(|| "{}".to_owned());
    let scrubbed_saved = scrub_line(&config.paths, &config.launch, base, &scrubbed_saved);
    let _ = writeln!(text, "Saved settings.ini overrides: {scrubbed_saved}");

    let probe = hardware::native_rebar_status();
    let dual = shader_prep::dual_engine_status(config, &probe);
    let install_dir = exe.parent().unwrap_or(base);
    let classic_exe = install_dir.join(updater::CLASSIC_ENGINE_NAME);
    let classic_build = updater::installed_build_id(&classic_exe);
    let native_prepared = install_dir.join("native").join("prepared.txt").is_file();
    let classic_receipt_state = match dual.classic_receipt.as_ref() {
        Some(r) => format!("complete (build={}, pipelines={})", r.engine_build_id, r.pipelines),
        None if install_dir
            .join(format!("{}.part", shader_prep::CLASSIC_RECEIPT_FILE))
            .exists() =>
        {
            "orphan_part".to_owned()
        }
        None if install_dir.join(shader_prep::CLASSIC_RECEIPT_FILE).is_file() => {
            "invalid".to_owned()
        }
        None => "missing".to_owned(),
    };
    let legacy_receipt_state = if install_dir.join(shader_prep::LEGACY_RECEIPT_FILE).is_file() {
        "present"
    } else {
        "missing"
    };
    let _ = writeln!(text, "\n=== Dual-Engine & Live GPU Probe ===");
    let _ = writeln!(
        text,
        "requested_engine: {} | active_engine: {} | fallback_reason: {} | transient_probe_failure: {}",
        dual.requested_engine,
        dual.active_engine,
        dual.fallback_reason.as_deref().unwrap_or("none"),
        dual.transient_probe_failure,
    );
    let _ = writeln!(
        text,
        "native_build_id: {} | classic_build_id: {}",
        engine_build.as_deref().unwrap_or(UNKNOWN),
        classic_build.as_deref().unwrap_or(UNKNOWN),
    );
    let _ = writeln!(
        text,
        "probe: status={} | pciBarBytes={} | gpu={} | driverVersion={} | adapterLuid={} | gpuUploadSupported={} | nvapiCvvBytes={}",
        probe.status,
        probe
            .pci_bar_bytes
            .map(|v| v.to_string())
            .as_deref()
            .unwrap_or(UNKNOWN),
        scrub_line(
            &config.paths,
            &config.launch,
            base,
            probe.gpu_name.as_deref().unwrap_or(UNKNOWN)
        ),
        probe.driver_version.as_deref().unwrap_or(UNKNOWN),
        probe.adapter_luid.as_deref().unwrap_or(UNKNOWN),
        probe.gpu_upload_supported,
        probe
            .nvapi_cvv_bytes
            .map(|v| v.to_string())
            .as_deref()
            .unwrap_or(UNKNOWN),
    );
    let _ = writeln!(text, "driver_621_fg_warning: {}", dual.driver_621_fg_warning);
    let _ = writeln!(
        text,
        "cache-native: {} bytes (native/prepared.txt: {})",
        dual.native_cache_bytes,
        if native_prepared { "present" } else { "missing" },
    );
    let _ = writeln!(
        text,
        "cache-classic: {} bytes ({}: {})",
        dual.classic_cache_bytes,
        shader_prep::CLASSIC_RECEIPT_FILE,
        classic_receipt_state,
    );
    let _ = writeln!(
        text,
        "cache-v06: {} bytes ({}: {})",
        dual.legacy_cache_bytes,
        shader_prep::LEGACY_RECEIPT_FILE,
        legacy_receipt_state,
    );

    if !logs.is_empty() {
        let _ = writeln!(text, "\nRecent session logs ({} lines):", logs.len().min(80));
        for line in logs.iter().rev().take(80).rev() {
            let _ = writeln!(
                text,
                "[{}] {}",
                line.source,
                scrub_line(&config.paths, &config.launch, base, &line.text)
            );
        }
    }

    text
}

#[tauri::command]
pub(crate) async fn build_diagnostics(
    state: State<'_, Launcher>,
    config: Config,
) -> Reply<String> {
    let base = state.base.clone();
    let logs = state.runner.recent_logs();
    async_runtime::spawn_blocking(move || {
        let hw = hardware::detect();
        build_report(&config, &base, &logs, &hw)
    })
    .await
    .map_err(|_| "Could not build diagnostics.".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn report_includes_config_fit_triage_line_when_tight_or_over() {
        let temp = tempfile::tempdir().unwrap();
        let game = temp.path().join("Game Files");
        let root = temp.path().join("Port");
        let data = root.join("data");
        let cache = root.join("cache");
        fs_setup(&game, &root, &data, &cache);

        let mut config = Config::default();
        config.paths.game_dir = game;
        config.paths.larp_exe = root.join("DukkanGamesEngine.exe");
        config.paths.data_dir = data;
        config.paths.cache_dir = cache;
        config.launch.console = "series-x".into();
        config.launch.resolution = "2560x1440".into();
        config.launch.dlss_preset = "M".into();

        let mut hw = hardware::detect();
        hw.gpu = Some("NVIDIA GeForce RTX 3070".into());
        hw.arch = "ampere".into();
        hw.vendor_id = Some(0x10de);
        hw.vram_bytes = Some(8 * 1024 * 1024 * 1024);
        hw.vram_budget_bytes = None;
        hw.logical_cores = 12;
        hw.cpu = Some("13th Gen Intel(R) Core(TM) i5-13400F".into());
        hw.os = "Windows 11".into();
        hw.driver = Some("572.16".into());
        hw.monitor_max_width = None;
        hw.monitor_max_height = None;

        let report = build_report(&config, &root, &[], &hw);
        assert!(report.contains("Config fit: tight (est. 6.2 / 7.04 GB usable on 8 GB ampere;"), "{report}");
        assert!(report.contains("dlss_preset=M"), "{report}");
        assert!(report.contains("Driver: 572.16"), "{report}");
    }

    #[test]
    fn report_scrubs_paths_and_tokens_inside_saved_settings_json() {
        let temp = tempfile::tempdir().unwrap();
        let game = temp.path().join("SecretUserGame");
        let root = temp.path().join("Port");
        let data = root.join("data");
        let cache = root.join("cache");
        fs_setup(&game, &root, &data, &cache);
        std::fs::write(
            data.join("settings.ini"),
            format!("pipeline_cache_dir = {}\n", cache.display()),
        )
        .unwrap();

        let mut config = Config::default();
        config.paths.game_dir = game.clone();
        config.paths.larp_exe = root.join("DukkanGamesEngine.exe");
        config.paths.data_dir = data;
        config.paths.cache_dir = cache.clone();

        let mut hw = hardware::detect();
        hw.gpu = Some("NVIDIA GeForce RTX 3070".into());
        hw.arch = "ampere".into();
        hw.vendor_id = Some(0x10de);
        hw.vram_bytes = Some(8 * 1024 * 1024 * 1024);
        hw.vram_budget_bytes = None;
        hw.logical_cores = 12;
        hw.cpu = Some("AMD Ryzen 5 5600".into());
        hw.os = "Windows 11".into();
        hw.driver = Some("572.16".into());
        hw.monitor_max_width = None;
        hw.monitor_max_height = None;

        let report = build_report(&config, &root, &[], &hw);
        let cache_str = cache.to_string_lossy().into_owned();
        let cache_escaped = cache_str.replace('\\', "\\\\");
        assert!(!report.contains(&cache_str), "raw path leaked: {report}");
        assert!(!report.contains(&cache_escaped), "escaped path leaked: {report}");
        assert!(report.contains("Saved settings.ini overrides:"), "{report}");
    }

    fn fs_setup(game: &Path, root: &Path, data: &Path, cache: &Path) {
        std::fs::create_dir_all(game).unwrap();
        std::fs::create_dir_all(root).unwrap();
        std::fs::create_dir_all(data).unwrap();
        std::fs::create_dir_all(cache).unwrap();
        std::fs::write(game.join(crate::config::GAME_EXE), b"exe").unwrap();
        std::fs::write(root.join("DukkanGamesEngine.exe"), b"MZ\0DUKKAN-PORT-BUILD-ID:7ad29128b712-20261215201426;").unwrap();
    }
}

//! Mandatory Native engine readiness status (v1.0).
//!
//! Replaces the Classic `cache-v06` shader-prep receipt check while preserving the
//! `ShaderPrepStatus` / `shader_prep_status` IPC contract for any callers.

use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::{config::Config, hardware::GpuDriverInfo, native};

pub const CLASSIC_RECEIPT_FILE: &str = "shader-prep-receipt-classic.json";
pub const LEGACY_RECEIPT_FILE: &str = "shader-prep-receipt.json";
pub const CLASSIC_CACHE_MIN_FREE_BYTES: u64 = 3_758_096_384; // 3.5 GiB
pub const NATIVE_CACHE_MIN_FREE_BYTES: u64 = 6_979_321_856; // 6.5 GiB

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClassicShaderPrepReceipt {
    pub schema: u32,
    pub status: String,
    pub engine_build_id: String,
    pub gpu: String,
    pub driver_version: String,
    pub console: String,
    pub pipelines: u64,
    pub created_utc: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EngineCapabilities {
    pub engine: String,
    pub arabic: bool,
    pub vise: bool,
    pub mango: bool,
    pub jf_native_controls: bool,
    pub mfg_unlocker: bool,
    pub hdr: bool,
    pub ray_reconstruction: bool,
    pub steady_indirect_light: bool,
    pub far_rt_reflections: bool,
    pub requires_dlss_path: bool,
    pub beer_rr: bool,
    pub rr_preset: bool,
    pub nvapi_cvv: bool,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DualEngineStatus {
    pub requested_engine: String,
    pub active_engine: String,
    pub fallback_reason: Option<String>,
    pub transient_probe_failure: bool,
    pub probe: crate::hardware::NativeRebarStatus,
    pub native_ready: bool,
    pub classic_ready: bool,
    pub classic_receipt: Option<ClassicShaderPrepReceipt>,
    pub can_upgrade_to_native: bool,
    pub classic_exe_present: bool,
    pub native_cache_bytes: u64,
    pub classic_cache_bytes: u64,
    pub legacy_cache_bytes: u64,
    pub native_disk_headroom_ok: bool,
    pub classic_disk_headroom_ok: bool,
    pub driver_version: Option<String>,
    pub capabilities: EngineCapabilities,
}

pub fn capabilities_for_engine(engine: &str) -> EngineCapabilities {
    if engine.eq_ignore_ascii_case("classic") {
        EngineCapabilities {
            engine: "classic".into(),
            arabic: true,
            vise: true,
            mango: true,
            jf_native_controls: true,
            mfg_unlocker: true,
            hdr: true,
            ray_reconstruction: true,
            steady_indirect_light: false,
            far_rt_reflections: false,
            requires_dlss_path: true,
            beer_rr: false,
            rr_preset: false,
            nvapi_cvv: false,
        }
    } else {
        EngineCapabilities {
            engine: "native".into(),
            arabic: true,
            vise: true,
            mango: true,
            jf_native_controls: true,
            mfg_unlocker: true,
            hdr: true,
            ray_reconstruction: true,
            steady_indirect_light: true,
            far_rt_reflections: true,
            requires_dlss_path: false,
            beer_rr: true,
            rr_preset: true,
            nvapi_cvv: true,
        }
    }
}

pub fn write_classic_receipt_atomic(
    install_dir: &Path,
    receipt: &ClassicShaderPrepReceipt,
) -> Result<PathBuf> {
    fs::create_dir_all(install_dir)
        .with_context(|| format!("create receipt directory {}", install_dir.display()))?;
    let dest = install_dir.join(CLASSIC_RECEIPT_FILE);
    let part = install_dir.join(format!("{CLASSIC_RECEIPT_FILE}.part"));
    let json = serde_json::to_vec_pretty(receipt).context("serialize classic receipt")?;
    let mut file = fs::File::create(&part)
        .with_context(|| format!("create temp receipt {}", part.display()))?;
    file.write_all(&json)
        .with_context(|| format!("write temp receipt {}", part.display()))?;
    file.sync_all()
        .with_context(|| format!("sync temp receipt {}", part.display()))?;
    drop(file);
    fs::rename(&part, &dest)
        .with_context(|| format!("rename {} to {}", part.display(), dest.display()))?;
    Ok(dest)
}

pub fn read_classic_receipt(install_dir: &Path) -> Option<ClassicShaderPrepReceipt> {
    let part = install_dir.join(format!("{CLASSIC_RECEIPT_FILE}.part"));
    if part.exists() {
        return None;
    }
    let path = install_dir.join(CLASSIC_RECEIPT_FILE);
    let bytes = fs::read(path).ok()?;
    let receipt: ClassicShaderPrepReceipt = serde_json::from_slice(&bytes).ok()?;
    if receipt.schema != 1 || receipt.status != "complete" {
        return None;
    }
    Some(receipt)
}

fn dir_has_non_empty_file(dir: &Path) -> bool {
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    for entry in entries.flatten() {
        let Ok(meta) = fs::symlink_metadata(entry.path()) else {
            continue;
        };
        if meta.is_file() && meta.len() > 0 {
            return true;
        }
        if meta.is_dir() && dir_has_non_empty_file(&entry.path()) {
            return true;
        }
    }
    false
}

pub fn classic_cache_has_files(cache_dir: &Path) -> bool {
    if !cache_dir.is_dir() {
        return false;
    }
    dir_has_non_empty_file(&cache_dir.join("shaders"))
        || dir_has_non_empty_file(&cache_dir.join("pipelines"))
}

pub(crate) fn dir_size(path: &Path) -> u64 {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return 0;
    };
    if meta.is_dir() {
        fs::read_dir(path)
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| dir_size(&entry.path()))
            .sum()
    } else if meta.is_file() {
        meta.len()
    } else {
        0
    }
}

pub(crate) fn legacy_cache_dir(configured: &Path) -> PathBuf {
    match configured.file_name().and_then(|s| s.to_str()) {
        Some(name) if name.eq_ignore_ascii_case("cache-v06") => configured.to_path_buf(),
        _ => configured
            .parent()
            .map(|p| p.join("cache-v06"))
            .unwrap_or_else(|| configured.join("cache-v06")),
    }
}

pub fn recommended_classic_prep_jobs(
    total_ram_bytes: u64,
    avail_ram_bytes: u64,
    logical_cores: usize,
) -> usize {
    const GIB: u64 = 1024 * 1024 * 1024;
    if avail_ram_bytes < 5 * GIB {
        2
    } else if total_ram_bytes <= 17 * GIB || avail_ram_bytes < 8 * GIB {
        logical_cores.clamp(2, 4)
    } else {
        logical_cores.clamp(2, 8)
    }
}

pub fn free_unused_engine_cache(
    config: &Config,
    active_engine: &str,
    target: &str,
    busy: bool,
) -> Result<u64> {
    if busy {
        bail!("Cannot clear engine cache while the game or shader preparation is running.");
    }
    let active = crate::config::normalize_engine_mode(active_engine);
    let tgt = target.trim().to_ascii_lowercase();
    if !matches!(tgt.as_str(), "native" | "classic" | "legacy") {
        bail!("Unknown cache target: {target}");
    }
    if tgt == active {
        bail!("Cannot clear the currently active engine cache ({tgt}).");
    }

    let install_dir = config
        .paths
        .larp_exe
        .parent()
        .unwrap_or_else(|| Path::new("."));
    let mut freed = 0u64;

    let remove_file = |p: &Path, freed: &mut u64| -> Result<()> {
        if let Ok(meta) = fs::symlink_metadata(p)
            && meta.is_file()
        {
            let len = meta.len();
            fs::remove_file(p).with_context(|| format!("remove {}", p.display()))?;
            *freed = freed.saturating_add(len);
        }
        Ok(())
    };
    let remove_dir = |p: &Path, freed: &mut u64| -> Result<()> {
        if p.exists() {
            let bytes = dir_size(p);
            fs::remove_dir_all(p).with_context(|| format!("remove {}", p.display()))?;
            *freed = freed.saturating_add(bytes);
        }
        Ok(())
    };

    match tgt.as_str() {
        "native" => {
            let dir = crate::config::map_cache_dir_for_engine(&config.paths.cache_dir, "native");
            remove_dir(&dir, &mut freed)?;
            remove_file(&install_dir.join(native::FOLDER).join("prepared.txt"), &mut freed)?;
        }
        "classic" => {
            let dir = crate::config::map_cache_dir_for_engine(&config.paths.cache_dir, "classic");
            remove_dir(&dir, &mut freed)?;
            remove_file(&install_dir.join(CLASSIC_RECEIPT_FILE), &mut freed)?;
            remove_file(
                &install_dir.join(format!("{CLASSIC_RECEIPT_FILE}.part")),
                &mut freed,
            )?;
        }
        "legacy" => {
            let dir = legacy_cache_dir(&config.paths.cache_dir);
            remove_dir(&dir, &mut freed)?;
            remove_file(&install_dir.join(LEGACY_RECEIPT_FILE), &mut freed)?;
        }
        _ => unreachable!(),
    }

    Ok(freed)
}

pub fn dual_engine_status(
    config: &Config,
    probe: &crate::hardware::NativeRebarStatus,
) -> DualEngineStatus {
    let requested_engine = crate::config::normalize_engine_mode(&config.launch.engine);
    let resolved = crate::hardware::resolve_active_engine(&requested_engine, probe);
    let active_engine = resolved.active;
    let fallback_reason = resolved.fallback_reason;

    let install_dir = config
        .paths
        .larp_exe
        .parent()
        .unwrap_or_else(|| Path::new("."));
    let classic_exe = install_dir.join(crate::updater::CLASSIC_ENGINE_NAME);
    let classic_exe_present =
        classic_exe.is_file() || install_dir.join(crate::updater::CLASSIC_ENGINE_REL).is_file();

    let native_cache = crate::config::map_cache_dir_for_engine(&config.paths.cache_dir, "native");
    let classic_cache = crate::config::map_cache_dir_for_engine(&config.paths.cache_dir, "classic");
    let legacy_cache = legacy_cache_dir(&config.paths.cache_dir);

    let native_cache_bytes = dir_size(&native_cache);
    let classic_cache_bytes = dir_size(&classic_cache);
    let legacy_cache_bytes = dir_size(&legacy_cache);

    let native_state = native::state(config).ok();
    let native_ready = native_state
        .as_ref()
        .is_some_and(|st| st.missing.is_empty() && st.made && st.ready);
    let free_bytes = native_state
        .as_ref()
        .and_then(|st| st.cache_free_bytes)
        .or_else(|| native::free(&classic_cache));
    let native_disk_headroom_ok =
        free_bytes.is_none_or(|free| free >= NATIVE_CACHE_MIN_FREE_BYTES);
    let classic_disk_headroom_ok =
        free_bytes.is_none_or(|free| free >= CLASSIC_CACHE_MIN_FREE_BYTES);

    let classic_receipt = read_classic_receipt(install_dir);
    let classic_ready =
        classic_exe_present && classic_receipt.is_some() && classic_cache_has_files(&classic_cache);
    let can_upgrade_to_native = active_engine != "native"
        && probe.status == "ready"
        && !probe.transient_failure
        && !native_ready
        && classic_ready;

    let driver_version = probe.driver_version.clone();
    let capabilities = capabilities_for_engine(&active_engine);

    DualEngineStatus {
        requested_engine,
        active_engine,
        fallback_reason,
        transient_probe_failure: probe.transient_failure,
        probe: probe.clone(),
        native_ready,
        classic_ready,
        classic_receipt,
        can_upgrade_to_native,
        classic_exe_present,
        native_cache_bytes,
        classic_cache_bytes,
        legacy_cache_bytes,
        native_disk_headroom_ok,
        classic_disk_headroom_ok,
        driver_version,
        capabilities,
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShaderPrepStatus {
    pub verified: bool,
    pub reason: &'static str,
    pub cache_has_entries: bool,
    pub completed_at_unix: Option<u64>,
    pub space_ok: bool,
    pub space_drive: Option<String>,
    pub space_free_bytes: Option<u64>,
    pub space_required_bytes: Option<u64>,
    pub space_shortage_bytes: Option<u64>,
}

fn paths_ready(config: &Config) -> bool {
    config.validate().is_ok()
        && crate::config::validate_path("gameDir", &config.paths.game_dir).is_ok()
        && crate::config::validate_path("larpExe", &config.paths.larp_exe).is_ok()
        && crate::config::validate_path("cacheDir", &config.paths.cache_dir).is_ok()
}

pub fn check_with_hardware(
    _base: &Path,
    config: &Config,
    _root: &Path,
    _hw: &GpuDriverInfo,
) -> ShaderPrepStatus {
    if !paths_ready(config) {
        return ShaderPrepStatus {
            verified: false,
            reason: "missing_paths",
            cache_has_entries: false,
            completed_at_unix: None,
            space_ok: true,
            space_drive: None,
            space_free_bytes: None,
            space_required_bytes: None,
            space_shortage_bytes: None,
        };
    }

    let Ok(st) = native::state(config) else {
        return ShaderPrepStatus {
            verified: false,
            reason: "missing_paths",
            cache_has_entries: false,
            completed_at_unix: None,
            space_ok: true,
            space_drive: None,
            space_free_bytes: None,
            space_required_bytes: None,
            space_shortage_bytes: None,
        };
    };

    let ready = st.missing.is_empty() && st.made && st.ready;
    let cache_has_entries = st.pipeline_bytes > 0 || st.made;
    let lacking = st.lacks_room();
    let (space_ok, space_free_bytes, space_required_bytes, space_shortage_bytes) = match lacking {
        Some((free, needed)) => (
            false,
            Some(free),
            Some(needed),
            Some(needed.saturating_sub(free)),
        ),
        None => (true, st.cache_free_bytes, Some(st.cache_needed_bytes), Some(0)),
    };

    let reason = if ready {
        "verified"
    } else if !st.missing.is_empty() || !st.made {
        "never_prepared"
    } else {
        "cache_empty"
    };

    ShaderPrepStatus {
        verified: ready,
        reason,
        cache_has_entries,
        completed_at_unix: None,
        space_ok,
        space_drive: Some(crate::pcsetup::drive_label(&config.paths.cache_dir)),
        space_free_bytes,
        space_required_bytes,
        space_shortage_bytes,
    }
}

pub fn status(config: &Config) -> ShaderPrepStatus {
    let probe = crate::hardware::native_rebar_status();
    let dual = dual_engine_status(config, &probe);
    if dual.active_engine == "classic" || dual.can_upgrade_to_native {
        let install_dir = config
            .paths
            .larp_exe
            .parent()
            .unwrap_or_else(|| Path::new("."));
        let classic_cache =
            crate::config::map_cache_dir_for_engine(&config.paths.cache_dir, "classic");
        let has_files = classic_cache_has_files(&classic_cache);
        let verified = dual.classic_ready;
        let reason = if verified {
            "verified"
        } else if !dual.classic_exe_present || dual.classic_receipt.is_none() {
            "never_prepared"
        } else {
            "cache_empty"
        };
        let free_bytes = native::state(config).ok().and_then(|st| st.cache_free_bytes);
        let shortage = free_bytes.map(|f| CLASSIC_CACHE_MIN_FREE_BYTES.saturating_sub(f));
        let _ = install_dir;
        return ShaderPrepStatus {
            verified,
            reason,
            cache_has_entries: has_files,
            completed_at_unix: None,
            space_ok: dual.classic_disk_headroom_ok,
            space_drive: Some(crate::pcsetup::drive_label(&classic_cache)),
            space_free_bytes: free_bytes,
            space_required_bytes: Some(CLASSIC_CACHE_MIN_FREE_BYTES),
            space_shortage_bytes: shortage,
        };
    }
    let hw = crate::hardware::detect_gpu_driver();
    let root = config
        .paths
        .larp_exe
        .parent()
        .unwrap_or_else(|| Path::new("."));
    check_with_hardware(root, config, root, &hw)
}

pub fn check(base: &Path, config: &Config, root: &Path) -> ShaderPrepStatus {
    let hw = crate::hardware::detect_gpu_driver();
    check_with_hardware(base, config, root, &hw)
}

pub fn clear_receipt(_base: &Path) {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{GAME_EXE, Paths};
    use std::fs;

    #[test]
    fn shader_prep_status_delegates_to_native_readiness() {
        let temp = tempfile::tempdir().unwrap();
        let base = temp.path().join("base");
        let root = temp.path().join("port");
        let game = temp.path().join("game");
        let cache = temp.path().join("cache-v06");
        let data = temp.path().join("data");
        fs::create_dir_all(&base).unwrap();
        fs::create_dir_all(&root).unwrap();
        fs::create_dir_all(&game).unwrap();
        fs::create_dir_all(&cache).unwrap();
        fs::create_dir_all(&data).unwrap();

        let engine = root.join("DukkanGamesEngine.exe");
        fs::write(&engine, b"MZ").unwrap();
        fs::write(game.join(GAME_EXE), b"game").unwrap();
        for name in native::SHIPPED {
            let p = root.join(name);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, b"shipped").unwrap();
        }

        let config = Config {
            paths: Paths {
                game_dir: game,
                larp_exe: engine,
                data_dir: data,
                cache_dir: cache.clone(),
                ..Default::default()
            },
            ..Default::default()
        };

        let before = check(&base, &config, &root);
        assert!(!before.verified);
        assert_eq!(before.reason, "never_prepared");

        let nat = root.join("native");
        fs::write(nat.join("render.pack"), b"pack").unwrap();
        fs::write(nat.join(native::PROGRAM), b"prog").unwrap();
        let stage1_done = check(&base, &config, &root);
        assert!(!stage1_done.verified);
        assert_eq!(stage1_done.reason, "cache_empty");

        fs::write(nat.join("prepared.txt"), b"done").unwrap();
        let pc = native::pipelines(&cache);
        fs::create_dir_all(&pc).unwrap();
        fs::write(pc.join("pipelines.list"), b"list").unwrap();

        let ready = check(&base, &config, &root);
        assert!(ready.verified);
        assert_eq!(ready.reason, "verified");
    }

    #[test]
    fn classic_receipt_atomic_write_read_and_orphan_part_rejection() {
        let temp = tempfile::tempdir().unwrap();
        let install_dir = temp.path();
        let receipt = ClassicShaderPrepReceipt {
            schema: 1,
            status: "complete".into(),
            engine_build_id: "classic-build-1".into(),
            gpu: "NVIDIA GeForce RTX 3060".into(),
            driver_version: "572.16".into(),
            console: "series-x".into(),
            pipelines: 1234,
            created_utc: "2026-12-29T00:00:00Z".into(),
        };
        let path = write_classic_receipt_atomic(install_dir, &receipt).unwrap();
        assert!(path.is_file());
        assert!(!install_dir.join(format!("{CLASSIC_RECEIPT_FILE}.part")).exists());
        assert_eq!(read_classic_receipt(install_dir), Some(receipt.clone()));

        // An orphaned .part file invalidates the receipt read.
        fs::write(
            install_dir.join(format!("{CLASSIC_RECEIPT_FILE}.part")),
            b"partial",
        )
        .unwrap();
        assert_eq!(read_classic_receipt(install_dir), None);
        fs::remove_file(install_dir.join(format!("{CLASSIC_RECEIPT_FILE}.part"))).unwrap();

        // Corrupt JSON or wrong schema/status returns None.
        fs::write(install_dir.join(CLASSIC_RECEIPT_FILE), b"{bad json").unwrap();
        assert_eq!(read_classic_receipt(install_dir), None);
        let mut wrong = receipt;
        wrong.schema = 2;
        fs::write(
            install_dir.join(CLASSIC_RECEIPT_FILE),
            serde_json::to_vec(&wrong).unwrap(),
        )
        .unwrap();
        assert_eq!(read_classic_receipt(install_dir), None);
    }

    #[test]
    fn recommended_classic_prep_jobs_caps_low_ram_hosts() {
        const GIB: u64 = 1024 * 1024 * 1024;
        assert_eq!(recommended_classic_prep_jobs(16 * GIB, 10 * GIB, 12), 4);
        assert_eq!(recommended_classic_prep_jobs(16 * GIB, 10 * GIB, 2), 2);
        assert_eq!(recommended_classic_prep_jobs(32 * GIB, 4 * GIB, 16), 2);
        assert_eq!(recommended_classic_prep_jobs(32 * GIB, 7 * GIB, 16), 4);
        assert_eq!(recommended_classic_prep_jobs(32 * GIB, 20 * GIB, 16), 8);
    }

    #[test]
    fn capabilities_match_native_and_classic_contracts() {
        let native = capabilities_for_engine("native");
        assert!(native.steady_indirect_light);
        assert!(native.far_rt_reflections);
        assert!(!native.requires_dlss_path);
        assert!(native.beer_rr);
        assert!(native.rr_preset);
        assert!(native.nvapi_cvv);

        let classic = capabilities_for_engine("classic");
        assert!(classic.arabic);
        assert!(classic.vise);
        assert!(classic.mango);
        assert!(classic.jf_native_controls);
        assert!(classic.mfg_unlocker);
        assert!(classic.hdr);
        assert!(classic.ray_reconstruction);
        assert!(!classic.steady_indirect_light);
        assert!(!classic.far_rt_reflections);
        assert!(classic.requires_dlss_path);
        assert!(!classic.beer_rr);
        assert!(!classic.rr_preset);
        assert!(!classic.nvapi_cvv);
    }

    #[test]
    fn free_unused_engine_cache_refuses_active_and_busy() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("port");
        let cache = temp.path().join("cache-native");
        let classic_cache = temp.path().join("cache-classic");
        fs::create_dir_all(&root).unwrap();
        fs::create_dir_all(classic_cache.join("shaders")).unwrap();
        fs::write(classic_cache.join("shaders").join("s1.bin"), vec![1u8; 64]).unwrap();
        fs::write(root.join(CLASSIC_RECEIPT_FILE), b"{}").unwrap();

        let config = Config {
            paths: Paths {
                larp_exe: root.join("DukkanGamesEngine.exe"),
                cache_dir: cache,
                ..Default::default()
            },
            ..Default::default()
        };

        assert!(free_unused_engine_cache(&config, "native", "native", false).is_err());
        assert!(free_unused_engine_cache(&config, "native", "classic", true).is_err());
        assert!(free_unused_engine_cache(&config, "native", "bogus", false).is_err());

        let freed = free_unused_engine_cache(&config, "native", "classic", false).unwrap();
        assert!(freed >= 66);
        assert!(!classic_cache.exists());
        assert!(!root.join(CLASSIC_RECEIPT_FILE).exists());
    }

    #[test]
    fn dual_engine_status_sets_can_upgrade_to_native() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("port");
        let game = temp.path().join("game");
        let classic_cache = temp.path().join("cache-classic");
        let native_cache = temp.path().join("cache-native");
        fs::create_dir_all(&root).unwrap();
        fs::create_dir_all(&game).unwrap();
        fs::create_dir_all(classic_cache.join("pipelines")).unwrap();
        fs::create_dir_all(&native_cache).unwrap();
        fs::write(game.join(GAME_EXE), b"game").unwrap();
        fs::write(root.join("DukkanGamesEngine.exe"), b"MZ").unwrap();
        fs::write(root.join(crate::updater::CLASSIC_ENGINE_NAME), b"MZ").unwrap();
        fs::write(classic_cache.join("pipelines").join("p.bin"), b"data").unwrap();
        write_classic_receipt_atomic(
            &root,
            &ClassicShaderPrepReceipt {
                schema: 1,
                status: "complete".into(),
                engine_build_id: "c1".into(),
                gpu: "RTX 3080".into(),
                driver_version: "572.16".into(),
                console: "series-x".into(),
                pipelines: 10,
                created_utc: "2026-12-29T00:00:00Z".into(),
            },
        )
        .unwrap();

        let config = Config {
            paths: Paths {
                game_dir: game,
                larp_exe: root.join("DukkanGamesEngine.exe"),
                cache_dir: native_cache,
                ..Default::default()
            },
            ..Default::default()
        };

        let probe = crate::hardware::NativeRebarStatus {
            status: "ready".into(),
            windows_build: 26100,
            needs_dev_mode: false,
            dev_mode_enabled: false,
            gpu_name: Some("RTX 3080".into()),
            gpu_tier: "high".into(),
            gpu_upload_supported: true,
            nvapi_cvv_bytes: None,
            pci_bar_bytes: Some(10u64 << 30),
            can_lacks: None,
            reason: "ok".into(),
            adapter_luid: None,
            driver_version: Some("572.16".into()),
            transient_failure: false,
            uefi_boot: true,
            firmware_year: Some(2024),
            is_laptop: false,
            rebar_capable_gpu: true,
            rebar_platform_modern: true,
            routing_case: 7,
            show_optional_rebar_tip: false,
            show_win11_note: false,
            needs_auto_drs_setup: false,
        };

        let st_native = dual_engine_status(&config, &probe);
        assert!(st_native.classic_ready);
        assert!(!st_native.native_ready);
        assert_eq!(st_native.active_engine, "native");
        assert!(!st_native.can_upgrade_to_native);

        let mut classic_config = config;
        classic_config.launch.engine = "classic".into();
        let st_classic = dual_engine_status(&classic_config, &probe);
        assert!(st_classic.classic_ready);
        assert!(!st_classic.native_ready);
        assert_eq!(st_classic.active_engine, "classic");
        assert!(st_classic.can_upgrade_to_native);
    }
}

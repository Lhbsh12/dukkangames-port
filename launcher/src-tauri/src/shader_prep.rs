//! Mandatory pre-compiled shader verification and completion receipt storage.
//!
//! Pre-compilation (`DukkanGamesEngine.exe prepare-shaders --pipelines`) warms
//! the two-level disk cache `<cacheDir>/shaders/<2-hex>/<62-hex>`. Completion is
//! recorded atomically in `<base>/shader-prep-receipt.json` and re-required only
//! when GPU/driver, Port engine build, `shader-replace/`, game files, or cache
//! paths change, or when the shader cache folder becomes empty.
//! Note: per-shader PostFX toggles (`depth_of_field`, `vignette`, `dark_edges`,
//! `heat_haze`) are keyed lazily at runtime and do NOT invalidate this receipt.

use std::{
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{
    config::{self, Config, GAME_EXE},
    hardware::GpuDriverInfo,
    pcsetup, settings,
};

pub const RECEIPT_SCHEMA_VERSION: u32 = 1;
const RECEIPT_FILENAME: &str = "shader-prep-receipt.json";
const SHADER_ABI_SIG: &str = env!("DUKKAN_SHADER_ABI_SIG");
const LEGACY_V075_SHADER_ABI_SIG: &str = "7158750e93e83e27249aa48e3e2db7c7921ba3e305e5167ec816b6c3ca26cbc7";
// v0.7.6 preserves 100% of v0.7.5 VSH5 + PSO shader caches (zero full rebuild; AMD/Intel compile 2 sun-tile shaders on boot).
const COMPATIBLE_SHADER_ABI_SIGS: &[&str] = &[LEGACY_V075_SHADER_ABI_SIG];
const LEGACY_V075_BUILD_PREFIXES: &[&str] = &["2764303", "a29e3ad", "4cfcbbe", "a5db771"];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShaderPrepFingerprint {
    pub schema_version: u32,
    pub gpu: String,
    pub driver_id: String,
    pub build_id: String,
    pub engine_identity: String,
    pub shader_replace_sig: String,
    pub game_sig: String,
    pub cache_dir: String,
    #[serde(default)]
    pub shader_abi_sig: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShaderPrepReceipt {
    pub fingerprint: ShaderPrepFingerprint,
    pub completed_at_unix: u64,
    pub translated: Option<u64>,
    pub total: Option<u64>,
    pub pipelines: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShaderPrepStatus {
    pub verified: bool,
    pub reason: &'static str,
    pub cache_has_entries: bool,
    pub completed_at_unix: Option<u64>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct LocalGameMeta {
    data_version: String,
    roots_hash: String,
}

pub fn receipt_path(base: &Path) -> PathBuf {
    base.join(RECEIPT_FILENAME)
}

fn normalize_path_key(path: &Path) -> String {
    let resolved = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    resolved
        .to_string_lossy()
        .trim_end_matches(['\\', '/'])
        .to_ascii_lowercase()
}

fn file_stamp(path: &Path) -> (u64, u64) {
    let Ok(meta) = fs::metadata(path) else {
        return (0, 0);
    };
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs());
    (meta.len(), mtime)
}

fn collect_shader_replace_entries(
    base: &Path,
    dir: &Path,
    depth: usize,
    out: &mut Vec<(String, PathBuf)>,
) {
    let Ok(read_dir) = fs::read_dir(dir) else {
        return;
    };
    for entry in read_dir.flatten() {
        let path = entry.path();
        let Ok(sym_meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if sym_meta.is_symlink() {
            continue;
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if sym_meta.file_attributes() & 0x400 != 0 {
                continue;
            }
        }
        if sym_meta.is_dir() {
            if depth < 2 {
                collect_shader_replace_entries(base, &path, depth + 1, out);
            }
            continue;
        }
        let Ok(meta) = fs::metadata(&path) else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let rel = path
            .strip_prefix(base)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/")
            .to_ascii_lowercase();
        out.push((rel, path));
    }
}

fn shader_replace_signature(config: &Config, root: &Path) -> String {
    let Some(dir) = pcsetup::resolve_shader_replace_dir(config, root) else {
        return String::from("missing");
    };
    let dir_key = normalize_path_key(&dir);
    let mut entries: Vec<(String, PathBuf)> = Vec::new();
    collect_shader_replace_entries(&dir, &dir, 0, &mut entries);
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    let mut hasher = Sha256::new();
    hasher.update(dir_key.as_bytes());
    let mut buf = [0u8; 64 * 1024];
    for (name, path) in entries {
        hasher.update(b"\0");
        hasher.update(name.as_bytes());
        if let Ok(mut file) = File::open(&path) {
            let mut total_len = 0u64;
            while let Ok(n) = file.read(&mut buf) {
                if n == 0 {
                    break;
                }
                total_len += n as u64;
                hasher.update(&buf[..n]);
            }
            hasher.update(total_len.to_le_bytes());
        }
    }
    format!("{dir_key}|{:x}", hasher.finalize())
}

fn game_signature(game_dir: &Path) -> String {
    let dir_key = normalize_path_key(game_dir);
    let (exe_len, exe_mtime) = file_stamp(&game_dir.join(GAME_EXE));
    let meta: LocalGameMeta = fs::read(game_dir.join(".dukkan-game-meta.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default();
    format!(
        "{dir_key}|{}|{}|{exe_len}:{exe_mtime}",
        meta.data_version.trim(),
        meta.roots_hash.trim()
    )
}

/// Computes the deterministic shader-preparation fingerprint for `config`.
pub fn compute_fingerprint_with_hardware(
    config: &Config,
    root: &Path,
    hw: &GpuDriverInfo,
) -> ShaderPrepFingerprint {
    let exe_key = normalize_path_key(&config.paths.larp_exe);
    let (exe_len, exe_mtime) = file_stamp(&config.paths.larp_exe);
    let cache_abs = config::absolute(&config.paths.cache_dir)
        .unwrap_or_else(|_| config.paths.cache_dir.clone());
    ShaderPrepFingerprint {
        schema_version: RECEIPT_SCHEMA_VERSION,
        gpu: hw.gpu.trim().to_owned(),
        driver_id: hw.driver_id.trim().to_owned(),
        build_id: env!("DUKKAN_PORT_BUILD_ID").to_owned(),
        engine_identity: format!("{exe_key}|{exe_len}:{exe_mtime}"),
        shader_replace_sig: shader_replace_signature(config, root),
        game_sig: game_signature(&config.paths.game_dir),
        cache_dir: normalize_path_key(&cache_abs),
        shader_abi_sig: SHADER_ABI_SIG.to_owned(),
    }
}

#[allow(dead_code)]
pub fn compute_fingerprint(config: &Config, root: &Path) -> ShaderPrepFingerprint {
    let hw = crate::hardware::detect_gpu_driver();
    compute_fingerprint_with_hardware(config, root, &hw)
}

/// Checks whether `<cacheDir>/shaders` contains at least one non-empty committed
/// shader cache entry in the 2-level fanout (`<cache>/shaders/<2-hex>/<62-hex>`),
/// ignoring temporary `.tmp-*` staging files and zero-byte stubs.
pub fn shader_cache_has_entries(cache_dir: &Path) -> bool {
    let shaders_dir = cache_dir.join("shaders");
    let Ok(buckets) = fs::read_dir(&shaders_dir) else {
        return false;
    };
    for entry in buckets.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if ft.is_file() {
            if !name_str.starts_with(".tmp-") && entry.metadata().is_ok_and(|m| m.len() > 0) {
                return true;
            }
            continue;
        }
        if ft.is_dir() {
            let Ok(inner) = fs::read_dir(entry.path()) else {
                continue;
            };
            for file in inner.flatten() {
                let inner_name = file.file_name();
                if inner_name.to_string_lossy().starts_with(".tmp-") {
                    continue;
                }
                if file.metadata().is_ok_and(|m| m.is_file() && m.len() > 0) {
                    return true;
                }
            }
        }
    }
    false
}

pub fn load_receipt(base: &Path) -> Option<ShaderPrepReceipt> {
    let bytes = fs::read(receipt_path(base)).ok()?;
    serde_json::from_slice(&bytes).ok()
}

pub fn save_receipt_with_hardware(
    base: &Path,
    config: &Config,
    root: &Path,
    hw: &GpuDriverInfo,
    translated: Option<u64>,
    total: Option<u64>,
    pipelines: Option<u64>,
) -> Result<ShaderPrepReceipt> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let receipt = ShaderPrepReceipt {
        fingerprint: compute_fingerprint_with_hardware(config, root, hw),
        completed_at_unix: now,
        translated,
        total,
        pipelines,
    };
    let mut bytes = serde_json::to_vec_pretty(&receipt).context("Serializing shader prep receipt")?;
    bytes.push(b'\n');
    settings::atomic_write(&receipt_path(base), &bytes)?;
    Ok(receipt)
}

#[allow(dead_code)]
pub fn save_receipt(
    base: &Path,
    config: &Config,
    root: &Path,
    translated: Option<u64>,
    total: Option<u64>,
    pipelines: Option<u64>,
) -> Result<ShaderPrepReceipt> {
    let hw = crate::hardware::detect_gpu_driver();
    save_receipt_with_hardware(base, config, root, &hw, translated, total, pipelines)
}

pub fn clear_receipt(base: &Path) {
    let path = receipt_path(base);
    if path.exists() {
        let _ = fs::remove_file(path);
    }
}

fn paths_ready(config: &Config) -> bool {
    config.validate().is_ok()
        && config::validate_path("gameDir", &config.paths.game_dir).is_ok()
        && config::validate_path("larpExe", &config.paths.larp_exe).is_ok()
        && config::validate_path("cacheDir", &config.paths.cache_dir).is_ok()
        && config::validate_path("shaderReplace", &config.paths.shader_replace).is_ok()
}

fn split_prefix(sig: &str) -> &str {
    sig.split_once('|').map_or(sig, |(prefix, _)| prefix)
}

fn same_path_prefix(a: &str, b: &str) -> bool {
    let pa = split_prefix(a);
    !pa.is_empty() && pa == split_prefix(b)
}

fn is_legacy_v075_compatible(
    receipt_fp: &ShaderPrepFingerprint,
    expected: &ShaderPrepFingerprint,
    config: &Config,
    root: &Path,
) -> bool {
    if !receipt_fp.shader_abi_sig.is_empty() {
        return false;
    }
    let build_ok = LEGACY_V075_BUILD_PREFIXES
        .iter()
        .any(|prefix| receipt_fp.build_id.starts_with(prefix))
        || (receipt_fp.build_id == "dev"
            && pcsetup::resolve_shader_replace_dir(config, root)
                .is_some_and(|dir| dir.join("nvidia-od").join("191ecaed66eea3b1.compute.dxil").is_file()));
    build_ok
        && same_path_prefix(&receipt_fp.engine_identity, &expected.engine_identity)
        && expected.shader_replace_sig != "missing"
        && same_path_prefix(&receipt_fp.shader_replace_sig, &expected.shader_replace_sig)
}

pub fn check_with_hardware(
    base: &Path,
    config: &Config,
    root: &Path,
    hw: &GpuDriverInfo,
) -> ShaderPrepStatus {
    let cache_has_entries = shader_cache_has_entries(&config.paths.cache_dir);
    if !paths_ready(config) {
        return ShaderPrepStatus {
            verified: false,
            reason: "missing_paths",
            cache_has_entries,
            completed_at_unix: None,
        };
    }

    let Some(receipt) = load_receipt(base) else {
        return ShaderPrepStatus {
            verified: false,
            reason: "never_prepared",
            cache_has_entries,
            completed_at_unix: None,
        };
    };

    if receipt.fingerprint.schema_version != RECEIPT_SCHEMA_VERSION {
        return ShaderPrepStatus {
            verified: false,
            reason: "never_prepared",
            cache_has_entries,
            completed_at_unix: None,
        };
    }

    let expected = compute_fingerprint_with_hardware(config, root, hw);
    let legacy_v075_ok = is_legacy_v075_compatible(&receipt.fingerprint, &expected, config, root);
    let compatible_abi_upgrade_ok = !receipt.fingerprint.shader_abi_sig.is_empty()
        && (receipt.fingerprint.shader_abi_sig == expected.shader_abi_sig
            || COMPATIBLE_SHADER_ABI_SIGS.contains(&receipt.fingerprint.shader_abi_sig.as_str()))
        && (receipt.fingerprint.build_id != expected.build_id
            || receipt.fingerprint.shader_abi_sig != expected.shader_abi_sig)
        && same_path_prefix(&receipt.fingerprint.engine_identity, &expected.engine_identity)
        && receipt.fingerprint.shader_replace_sig == expected.shader_replace_sig;

    let reason = if receipt.fingerprint.cache_dir != expected.cache_dir {
        Some("cache_dir_changed")
    } else if receipt.fingerprint.game_sig != expected.game_sig {
        Some("game_changed")
    } else if receipt.fingerprint.gpu != expected.gpu {
        Some("gpu_changed")
    } else if receipt.fingerprint.driver_id != expected.driver_id {
        Some("driver_changed")
    } else if !legacy_v075_ok && receipt.fingerprint.shader_replace_sig != expected.shader_replace_sig {
        Some("shader_replace_changed")
    } else if !legacy_v075_ok
        && !compatible_abi_upgrade_ok
        && (receipt.fingerprint.shader_abi_sig != expected.shader_abi_sig
            || receipt.fingerprint.build_id != expected.build_id
            || receipt.fingerprint.engine_identity != expected.engine_identity)
    {
        Some("engine_updated")
    } else if !cache_has_entries {
        Some("cache_empty")
    } else {
        None
    };

    if let Some(reason) = reason {
        return ShaderPrepStatus {
            verified: false,
            reason,
            cache_has_entries,
            completed_at_unix: Some(receipt.completed_at_unix),
        };
    }

    if legacy_v075_ok || compatible_abi_upgrade_ok {
        let mut upgraded = receipt.clone();
        upgraded.fingerprint = expected;
        if let Ok(mut bytes) = serde_json::to_vec_pretty(&upgraded) {
            bytes.push(b'\n');
            let _ = settings::atomic_write(&receipt_path(base), &bytes);
        }
    }

    ShaderPrepStatus {
        verified: true,
        reason: "verified",
        cache_has_entries: true,
        completed_at_unix: Some(receipt.completed_at_unix),
    }
}

pub fn check(base: &Path, config: &Config, root: &Path) -> ShaderPrepStatus {
    let hw = crate::hardware::detect_gpu_driver();
    check_with_hardware(base, config, root, &hw)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Paths;

    struct TestFixture {
        _temp: tempfile::TempDir,
        base: PathBuf,
        root: PathBuf,
        config: Config,
        hw: GpuDriverInfo,
    }

    impl TestFixture {
        fn new() -> Self {
            let temp = tempfile::tempdir().unwrap();
            let base = temp.path().join("base");
            let root = temp.path().join("port");
            let game = temp.path().join("game");
            let cache = temp.path().join("cache");
            let data = temp.path().join("data");
            let shaders_replace = root.join("shader-replace");
            fs::create_dir_all(&base).unwrap();
            fs::create_dir_all(&shaders_replace).unwrap();
            fs::create_dir_all(&game).unwrap();
            fs::create_dir_all(cache.join("shaders").join("ab")).unwrap();
            fs::create_dir_all(&data).unwrap();

            let engine = root.join("DukkanGamesEngine.exe");
            fs::write(&engine, b"engine-v1").unwrap();
            fs::write(game.join(GAME_EXE), b"game-exe").unwrap();
            fs::write(shaders_replace.join("00112233.pixel.dxil"), b"dxil").unwrap();
            fs::write(cache.join("shaders").join("ab").join("0123456789abcdef"), b"cached").unwrap();

            let config = Config {
                paths: Paths {
                    game_dir: game,
                    larp_exe: engine,
                    data_dir: data,
                    cache_dir: cache,
                    bindings: PathBuf::new(),
                    shader_replace: PathBuf::new(),
                    mods_dir: PathBuf::new(),
                },
                ..Default::default()
            };
            let hw = GpuDriverInfo {
                gpu: "NVIDIA GeForce RTX 4080".into(),
                vendor: 0x10de,
                vram_bytes: 16 << 30,
                driver_id: "572.16".into(),
                nvidia_driver: Some((572, 16)),
                adapters: 1,
            };
            Self { _temp: temp, base, root, config, hw }
        }
    }

    #[test]
    fn shader_cache_has_entries_handles_two_level_fanout_and_tmp_files() {
        let temp = tempfile::tempdir().unwrap();
        let cache = temp.path();
        assert!(!shader_cache_has_entries(cache));

        let bucket = cache.join("shaders").join("de");
        fs::create_dir_all(&bucket).unwrap();
        assert!(!shader_cache_has_entries(cache), "empty bucket must return false");

        fs::write(bucket.join(".tmp-1234-0"), b"partial").unwrap();
        assert!(!shader_cache_has_entries(cache), ".tmp-* staging file must not count");

        fs::write(bucket.join("deadbeef"), b"").unwrap();
        assert!(!shader_cache_has_entries(cache), "zero-byte file must not count");

        fs::write(bucket.join("deadbeef01"), b"dxil-blob").unwrap();
        assert!(shader_cache_has_entries(cache));
    }

    #[test]
    fn check_verifies_receipt_and_invalidates_with_exact_reason() {
        let mut fix = TestFixture::new();
        let initial = check_with_hardware(&fix.base, &fix.config, &fix.root, &fix.hw);
        assert!(!initial.verified);
        assert_eq!(initial.reason, "never_prepared");

        save_receipt_with_hardware(
            &fix.base,
            &fix.config,
            &fix.root,
            &fix.hw,
            Some(120),
            Some(120),
            Some(40),
        )
        .unwrap();
        let ok = check_with_hardware(&fix.base, &fix.config, &fix.root, &fix.hw);
        assert!(ok.verified);
        assert_eq!(ok.reason, "verified");

        // GPU change
        let mut hw2 = fix.hw.clone();
        hw2.gpu = "NVIDIA GeForce RTX 5080".into();
        assert_eq!(check_with_hardware(&fix.base, &fix.config, &fix.root, &hw2).reason, "gpu_changed");

        // Driver change
        let mut hw3 = fix.hw.clone();
        hw3.driver_id = "576.02".into();
        assert_eq!(check_with_hardware(&fix.base, &fix.config, &fix.root, &hw3).reason, "driver_changed");

        // shader-replace file change
        fs::write(fix.root.join("shader-replace").join("99887766.compute.dxil"), b"new").unwrap();
        assert_eq!(
            check_with_hardware(&fix.base, &fix.config, &fix.root, &fix.hw).reason,
            "shader_replace_changed"
        );
        save_receipt_with_hardware(&fix.base, &fix.config, &fix.root, &fix.hw, None, None, None).unwrap();

        // Game metadata change
        fs::write(
            fix.config.paths.game_dir.join(".dukkan-game-meta.json"),
            br#"{"dataVersion":"2026.12.15","rootsHash":"abc"}"#,
        )
        .unwrap();
        assert_eq!(check_with_hardware(&fix.base, &fix.config, &fix.root, &fix.hw).reason, "game_changed");
        save_receipt_with_hardware(&fix.base, &fix.config, &fix.root, &fix.hw, None, None, None).unwrap();

        // Engine update change
        fs::write(&fix.config.paths.larp_exe, b"engine-v2-updated").unwrap();
        assert_eq!(check_with_hardware(&fix.base, &fix.config, &fix.root, &fix.hw).reason, "engine_updated");
        save_receipt_with_hardware(&fix.base, &fix.config, &fix.root, &fix.hw, None, None, None).unwrap();

        // Cache cleared
        fs::remove_dir_all(fix.config.paths.cache_dir.join("shaders")).unwrap();
        assert_eq!(check_with_hardware(&fix.base, &fix.config, &fix.root, &fix.hw).reason, "cache_empty");

        // Cache dir switched
        let new_cache = fix._temp.path().join("cache2");
        fs::create_dir_all(&new_cache).unwrap();
        fix.config.paths.cache_dir = new_cache;
        assert_eq!(
            check_with_hardware(&fix.base, &fix.config, &fix.root, &fix.hw).reason,
            "cache_dir_changed"
        );
    }

    #[test]
    fn clear_receipt_removes_marker_cleanly() {
        let fix = TestFixture::new();
        save_receipt_with_hardware(&fix.base, &fix.config, &fix.root, &fix.hw, None, None, None).unwrap();
        assert!(receipt_path(&fix.base).is_file());
        clear_receipt(&fix.base);
        assert!(!receipt_path(&fix.base).exists());
    }

    #[test]
    fn nvidia_od_subdirectory_change_invalidates_shader_prep_receipt() {
        let fix = TestFixture::new();
        let od_dir = fix.root.join("shader-replace").join("nvidia-od");
        fs::create_dir_all(&od_dir).unwrap();
        let od_file = od_dir.join("191ecaed66eea3b1.compute.dxil");
        fs::write(&od_file, b"guard-v1").unwrap();
        save_receipt_with_hardware(&fix.base, &fix.config, &fix.root, &fix.hw, None, None, None).unwrap();
        assert!(check_with_hardware(&fix.base, &fix.config, &fix.root, &fix.hw).verified);

        fs::write(&od_file, b"guard-v2-updated").unwrap();
        assert_eq!(
            check_with_hardware(&fix.base, &fix.config, &fix.root, &fix.hw).reason,
            "shader_replace_changed"
        );
    }

    #[test]
    fn reextracting_identical_shader_replace_with_new_mtime_preserves_receipt() {
        let fix = TestFixture::new();
        let shader_file = fix.root.join("shader-replace").join("00112233.pixel.dxil");
        save_receipt_with_hardware(&fix.base, &fix.config, &fix.root, &fix.hw, Some(10), Some(10), Some(10))
            .unwrap();
        // Rewrite identical bytes after resetting the file (simulates zip re-extract with new mtime).
        fs::remove_file(&shader_file).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        fs::write(&shader_file, b"dxil").unwrap();
        let status = check_with_hardware(&fix.base, &fix.config, &fix.root, &fix.hw);
        assert!(status.verified);
        assert_eq!(status.reason, "verified");
    }

    #[test]
    fn launcher_only_update_preserves_and_migrates_v075_receipt() {
        let fix = TestFixture::new();
        assert_ne!(SHADER_ABI_SIG, LEGACY_V075_SHADER_ABI_SIG);
        let expected = compute_fingerprint_with_hardware(&fix.config, &fix.root, &fix.hw);
        let legacy = ShaderPrepReceipt {
            fingerprint: ShaderPrepFingerprint {
                build_id: "a5db77112233-20261215120000".into(),
                engine_identity: format!(
                    "{}|99999:1700000000",
                    split_prefix(&expected.engine_identity)
                ),
                shader_replace_sig: format!(
                    "{}|oldmtimehash",
                    split_prefix(&expected.shader_replace_sig)
                ),
                shader_abi_sig: String::new(),
                ..expected.clone()
            },
            completed_at_unix: 1_797_300_000,
            translated: Some(25_985),
            total: Some(25_985),
            pipelines: Some(25_985),
        };
        let bytes = serde_json::to_vec_pretty(&legacy).unwrap();
        fs::write(receipt_path(&fix.base), bytes).unwrap();

        let status = check_with_hardware(&fix.base, &fix.config, &fix.root, &fix.hw);
        assert!(status.verified);
        assert_eq!(status.reason, "verified");
        assert_eq!(status.completed_at_unix, Some(1_797_300_000));

        // Receipt should now be upgraded in-place to include v0.7.6 shader_abi_sig & content hash.
        let migrated = load_receipt(&fix.base).unwrap();
        assert_eq!(migrated.fingerprint.shader_abi_sig, SHADER_ABI_SIG);
        assert_eq!(migrated.fingerprint.shader_replace_sig, expected.shader_replace_sig);
        assert_eq!(migrated.pipelines, Some(25_985));
    }

    #[test]
    fn v075_dukkangames4_receipt_auto_upgrades_to_v076_without_reprepare() {
        let fix = TestFixture::new();
        let expected = compute_fingerprint_with_hardware(&fix.config, &fix.root, &fix.hw);
        let v075_4 = ShaderPrepReceipt {
            fingerprint: ShaderPrepFingerprint {
                build_id: "7ad29128b712-20261215201426".into(),
                engine_identity: format!(
                    "{}|30525440:1797366475",
                    split_prefix(&expected.engine_identity)
                ),
                shader_abi_sig: LEGACY_V075_SHADER_ABI_SIG.into(),
                ..expected.clone()
            },
            completed_at_unix: 1_797_366_464,
            translated: Some(25_985),
            total: Some(25_985),
            pipelines: Some(25_985),
        };
        fs::write(
            receipt_path(&fix.base),
            serde_json::to_vec_pretty(&v075_4).unwrap(),
        )
        .unwrap();

        let status = check_with_hardware(&fix.base, &fix.config, &fix.root, &fix.hw);
        assert!(status.verified);
        assert_eq!(status.reason, "verified");

        let upgraded = load_receipt(&fix.base).unwrap();
        assert_eq!(upgraded.fingerprint.shader_abi_sig, SHADER_ABI_SIG);
        assert_eq!(upgraded.fingerprint.engine_identity, expected.engine_identity);
    }

    #[test]
    fn older_pre_v075_receipt_still_requires_reprepare() {
        let fix = TestFixture::new();
        let expected = compute_fingerprint_with_hardware(&fix.config, &fix.root, &fix.hw);
        let old_v062 = ShaderPrepReceipt {
            fingerprint: ShaderPrepFingerprint {
                build_id: "1a5273500000-20261214000000".into(),
                shader_abi_sig: String::new(),
                ..expected
            },
            completed_at_unix: 1_797_200_000,
            translated: Some(20_000),
            total: Some(20_000),
            pipelines: Some(20_000),
        };
        fs::write(
            receipt_path(&fix.base),
            serde_json::to_vec_pretty(&old_v062).unwrap(),
        )
        .unwrap();
        let status = check_with_hardware(&fix.base, &fix.config, &fix.root, &fix.hw);
        assert!(!status.verified);
        assert_eq!(status.reason, "engine_updated");
    }

    #[test]
    fn shader_abi_change_still_invalidates_receipt() {
        let fix = TestFixture::new();
        let mut expected = compute_fingerprint_with_hardware(&fix.config, &fix.root, &fix.hw);
        expected.build_id = "other-release-build".into();
        expected.shader_abi_sig = "0000000000000000000000000000000000000000000000000000000000000000".into();
        let stale_abi = ShaderPrepReceipt {
            fingerprint: expected,
            completed_at_unix: 1_797_300_000,
            translated: Some(25_985),
            total: Some(25_985),
            pipelines: Some(25_985),
        };
        fs::write(
            receipt_path(&fix.base),
            serde_json::to_vec_pretty(&stale_abi).unwrap(),
        )
        .unwrap();
        let status = check_with_hardware(&fix.base, &fix.config, &fix.root, &fix.hw);
        assert!(!status.verified);
        assert_eq!(status.reason, "engine_updated");
    }
}

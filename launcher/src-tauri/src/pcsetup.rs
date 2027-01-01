//! PC Setup: checks of the PC that the usual crashes and slowdowns come from
//! (pagefile, NVIDIA shader heap profile, GPU choice, hardware scheduling,
//! driver, game files, remappers and overlays, RAM and disk), each with its
//! fix where one can be applied from here, and the import of saves from a
//! LarpCity install.
//!
//! The graphics preset by VRAM is decided here ([`recommended_preset`]) but
//! applied by the frontend, which owns the launcher config and settings.ini.

use std::{
    fs,
    path::{Path, PathBuf},
    time::SystemTime,
};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::{
    config::Config,
    process::{command, encode_ps_utf16le_base64},
};

include!(concat!(env!("OUT_DIR"), "/shipped_shaders.rs"));

pub(crate) const SHADOW_OD: &str = "nvidia-od/191ecaed66eea3b1.compute.dxil";

fn unlinked_metadata(path: &Path) -> Option<fs::Metadata> {
    let meta = fs::symlink_metadata(path).ok()?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return None;
        }
    }
    (!meta.is_symlink()).then_some(meta)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Status {
    Ok,
    Warn,
    Bad,
    Info,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Check {
    pub id: &'static str,
    pub title: &'static str,
    pub status: Status,
    pub detail: String,
    /// Label of the button that fixes it, when it can be fixed from here.
    pub fix: Option<&'static str>,
    /// The fix asks for administrator rights (one UAC prompt).
    pub admin: bool,
    /// The fix takes effect after a restart of Windows.
    pub reboot: bool,
}

impl Check {
    fn new(id: &'static str, title: &'static str, status: Status, detail: impl Into<String>) -> Self {
        Self { id, title, status, detail: detail.into(), fix: None, admin: false, reboot: false }
    }
    fn fix(mut self, label: &'static str, admin: bool, reboot: bool) -> Self {
        if self.status != Status::Ok {
            self.fix = Some(label);
            self.admin = admin;
            self.reboot = reboot;
        }
        self
    }
}

/// Hardware tier for automatic optimization across NVIDIA RTX generations.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum GpuTier {
    Rtx50,
    Rtx40,
    Rtx2030,
    Fallback,
}

/// Minimum DXGI VRAM (GiB) before recommending Series X (~11.7–11.9 GiB reports cleanly for 12 GB cards).
pub const SERIES_X_MIN_VRAM_GB: f64 = 11.5;

/// VRAM ceiling (GiB) identifying 6 GB-class GPUs that benefit from 2 levels down textures in Dukkan Special.
pub const LOW_VRAM_GB: f64 = 7.5;

/// CPU performance bracket for CPU-adaptive world scaling (§1.4).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum CpuTier {
    Low,
    #[default]
    Mid,
    High,
}

/// Classifies the host CPU into Low (`1..=8` threads, non-X3D), Mid (`9..=19` threads or `0`/unknown),
/// or High (`>= 20` threads or any AMD X3D).
pub fn classify_cpu_tier(logical_cores: usize, cpu_brand: &str) -> CpuTier {
    let lower = cpu_brand.to_ascii_lowercase();
    if logical_cores >= 20 || lower.contains("x3d") {
        CpuTier::High
    } else if logical_cores > 0 && logical_cores <= 8 {
        CpuTier::Low
    } else {
        CpuTier::Mid
    }
}

/// Computes `(draw_scale, crowd_density, traffic_density, cpu_tuned)` by capping each card
/// ceiling against the host CPU tier (`Low: 50/40/40`, `Mid: 80/65/65`, `High: 100/100/100`)
/// and canonicalizing `100` -> `"default"`.
///
/// On `CpuTier::Low`, presets also cap `max_tex_upgrades_per_frame` to `"2"` to curb streaming
/// CPU spikes.
pub fn apply_cpu_world_caps(
    cpu_tier: CpuTier,
    draw_ceiling: u8,
    crowd_ceiling: u8,
    traffic_ceiling: u8,
) -> (&'static str, &'static str, &'static str, bool) {
    let (draw_cap, density_cap) = match cpu_tier {
        CpuTier::Low => (50u8, 40u8),
        CpuTier::Mid => (80u8, 65u8),
        CpuTier::High => (100u8, 100u8),
    };
    let fmt_draw = |v: u8| -> &'static str {
        match v {
            20 => "20%",
            30 => "30%",
            40 => "40%",
            50 => "50%",
            60 => "60%",
            70 => "70%",
            80 => "80%",
            90 => "90%",
            _ => crate::settings::DEFAULT,
        }
    };
    let fmt_density = |v: u8| -> &'static str {
        match v {
            0 => "0%",
            10 => "10%",
            25 => "25%",
            40 => "40%",
            50 => "50%",
            65 => "65%",
            75 => "75%",
            85 => "85%",
            _ => crate::settings::DEFAULT,
        }
    };
    let eff_draw = draw_ceiling.min(draw_cap);
    let eff_crowd = crowd_ceiling.min(density_cap);
    let eff_traffic = traffic_ceiling.min(density_cap);
    let cpu_tuned = draw_cap < draw_ceiling
        || density_cap < crowd_ceiling
        || density_cap < traffic_ceiling;
    (
        fmt_draw(eff_draw),
        fmt_density(eff_crowd),
        fmt_density(eff_traffic),
        cpu_tuned,
    )
}

/// Complete recommended launch + graphics profile for detected hardware.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HardwareProfile {
    pub tier: GpuTier,
    pub cpu_tier: CpuTier,
    pub cpu_tuned: bool,
    pub is_rtx: bool,
    pub supports_mfg_selector: bool,
    pub console: &'static str,
    pub resolution: &'static str,
    pub ultrawide: Option<bool>,
    pub texture: &'static str,
    pub upscaler: &'static str,
    pub upscaler_mode: &'static str,
    pub dlss_preset: &'static str,
    pub dlss_int8: &'static str,
    pub frame_generation: &'static str,
    pub frame_generator: &'static str,
    pub use_mfg_unlocker: bool,
    pub reflex: &'static str,
    pub draw_scale: &'static str,
    pub crowd_density: &'static str,
    pub traffic_density: &'static str,
    pub small_cull_threshold: &'static str,
    pub frame_rate: &'static str,
    pub motion_blur: &'static str,
    pub subrender_workers: u8,
    pub async_compute: bool,
    pub allow_tearing: bool,
    pub vsync: bool,
    pub rain_fix: bool,
    pub upscaler_sharpening: &'static str,
    pub hdr: &'static str,
    pub kept_mips_mb: Option<u64>,
    pub stream_budget: Option<u64>,
    pub game_settings: std::collections::BTreeMap<&'static str, &'static str>,
}

/// Classifies GPU model names across consumer & workstation NVIDIA RTX families.
pub fn classify_gpu_tier(gpu: &str) -> GpuTier {
    let lower = gpu.to_ascii_lowercase();
    let is_50 = [
        "rtx 50",
        "rtx50",
        "blackwell",
        "rtx pro 6000",
        "rtx pro 5000",
        "rtx pro 4500",
        "rtx pro 4000",
        "rtx pro 2000",
    ]
    .iter()
    .any(|needle| lower.contains(needle));
    if is_50 {
        return GpuTier::Rtx50;
    }
    let words: Vec<&str> = lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    let is_40 = [
        "rtx 40",
        "rtx40",
        "rtx 6000 ada",
        "rtx 5000 ada",
        "rtx 4000 ada",
        "rtx 3500 ada",
        "rtx 2000 ada",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
        || words.iter().any(|&w| matches!(w, "ada" | "l40" | "l40s"));
    if is_40 {
        return GpuTier::Rtx40;
    }
    if lower.contains("rtx") {
        return GpuTier::Rtx2030;
    }
    GpuTier::Fallback
}

/// Picks the VRAM card (`6gb-vram` / `8gb-vram` / `10gb-vram` / `12gb-vram` / `16gb-vram` / `24gb-vram`) for a GPU's VRAM in GiB.
pub fn vram_card_for_gb(vram_gb: f64) -> &'static str {
    if vram_gb <= 0.0 || vram_gb < 7.6 {
        "6gb-vram"
    } else if vram_gb < 9.6 {
        "8gb-vram"
    } else if vram_gb < 11.6 {
        "10gb-vram"
    } else if vram_gb < 15.0 {
        "12gb-vram"
    } else if vram_gb < 22.0 {
        "16gb-vram"
    } else {
        "24gb-vram"
    }
}

/// Normalizes canonical 6-card preset IDs and migrates legacy `autoTuneMode` values
/// (`series-x` -> `12gb-vram`, `ps5-pro` -> `16gb-vram`, `dukkan-enhanced` -> VRAM-matched card).
pub fn normalize_tune_mode_for_vram(mode: &str, vram_gb: f64) -> &'static str {
    match mode.trim().to_ascii_lowercase().as_str() {
        "6gb-vram"
        | "6gb"
        | "6gb_vram"
        | "low-pc"
        | "low"
        | "low_pc"
        | "low-end"
        | "dukkan-enhanced-visuals"
        | "dukkan_enhanced_visuals"
        | "dukkan-enhanced-3"
        | "dukkan_enhanced_3"
        | "enhanced-3"
        | "enhanced3"
        | "dukkan enhanced visuals"
        | "dukkan enhanced 3" => "6gb-vram",
        "8gb-vram"
        | "8gb"
        | "8gb_vram"
        | "dukkan-enhanced-2"
        | "dukkan_enhanced_2"
        | "dukkan-enhanced-performance"
        | "dukkan_enhanced_performance"
        | "dukkan enhanced 2"
        | "dukkan enhanced performance"
        | "enhanced-2"
        | "enhanced2"
        | "1080p balanced"
        | "1080p-balanced"
        | "series-s"
        | "balanced"
        | "auto"
        | "optimized"
        | "xss"
        | "xbox-s" => "8gb-vram",
        "10gb-vram" | "10gb" | "10gb_vram" => "10gb-vram",
        "12gb-vram"
        | "12gb"
        | "12gb_vram"
        | "cinematic"
        | "quality"
        | "high-end"
        | "high_end"
        | "series-x"
        | "xsx"
        | "xbox-x" => "12gb-vram",
        "16gb-vram" | "16gb" | "16gb_vram" | "ps5-pro" | "ps5pro" | "ps5_pro" => "16gb-vram",
        "24gb-vram" | "24gb" | "24gb_vram" => "24gb-vram",
        "custom" => "custom",
        "dukkan-enhanced"
        | "dukkan-enhanced-1"
        | "dukkan_enhanced_1"
        | "enhanced-1"
        | "enhanced1"
        | "dukkan-classic"
        | "dukkan_classic"
        | "dukkan enhanced"
        | "dukkan enhanced 1"
        | "dukkan classic"
        | "smooth"
        | "dukkan-special"
        | "dukkan_special" => vram_card_for_gb(vram_gb),
        _ => vram_card_for_gb(vram_gb),
    }
}

/// Normalizes canonical and legacy `auto_tune_mode` preset identifiers:
/// - `dukkan-enhanced-visuals` -> `6gb-vram`
/// - `dukkan-enhanced-2` -> `8gb-vram`
/// - `dukkan-enhanced` -> VRAM-picked card (`6gb-vram` .. `24gb-vram`)
/// - `cinematic` / `series-x` -> `12gb-vram`
/// - `ps5-pro` -> `16gb-vram`
/// - `custom` -> preserved verbatim
pub fn normalize_tune_mode(mode: &str) -> &'static str {
    let vram_gb = if cfg!(test) {
        0.0
    } else {
        crate::settings::detected_vram() as f64 / (1u64 << 30) as f64
    };
    normalize_tune_mode_for_vram(mode, vram_gb)
}

fn monitor_hint() -> Option<(u32, u32)> {
    #[cfg(all(windows, not(test)))]
    {
        if let (Some(w), Some(h)) = crate::hardware::detect_monitor_max_resolution()
            && w > 0
            && h > 0
        {
            return Some((w, h));
        }
        None
    }
    #[cfg(any(not(windows), test))]
    {
        None
    }
}

/// Keys reset to `"default"` on every card apply so stale caps, quality overrides,
/// or native model overrides from another card never stick when switching presets.
const PRESET_RESET_KEYS: &[&str] = &[
    // PLAYERS_OWN + native quality
    "frame_generation",
    "frame_generator",
    "frame_rate",
    "first_person",
    "motion_blur",
    "depth_of_field",
    "reflex",
    "draw_scale",
    "rr_preset",
    "dlss_preset",
    // upscaling & ray tracing
    "upscaler",
    "upscaler_mode",
    "ray_reconstruction",
    "beer_rr",
    "upscaler_sharpener",
    "upscaler_sharpening",
    "texture_detail",
    "vrs_enabled",
    "async_compute_enabled",
    "heat_haze",
    "perf_alerts",
    // world & graphics quality
    "crowd_density",
    "traffic_density",
    "small_cull_threshold",
    "lod_scale",
    "grass_lod",
    "tex_lod_scale_global",
    "vehicle_lod_bias",
    "max_tex_upgrades_per_frame",
    "ssro_sample_count",
    "bvh_quality",
    "rt_directional_shadows",
    "rt_lod_light_shadows",
    "rt_dynamic_shadows",
    "global_illumination_quality",
    "reflection_quality",
    "mirror_quality",
    "directional_shadow_quality",
    "local_shadow_quality",
    "shadow_soft_shadows",
    "directional_screen_space_shadow_quality",
    "desired_fps",
    "lighting_quality",
    "particle_quality",
    "subsurface_scatter_quality",
    "tessellation",
    "volumetrics_quality",
    "water_quality",
    "alpha_transmission",
    "damage_models_enabled",
    "decal_quality",
    "decoration_resolution_shift",
    "deepsurface_quality",
    "fur_display_quality",
    "hair_gpu_memory_budget",
    "hair_simulation_quality",
    "imposter_quality",
    "texture_streaming_quality",
    "ped_max_texture_quality",
    "ped_prop_max_texture_quality",
    "pom_quality",
    "shadow_alpha_shadow_quality",
    "shadow_alpha_tinted_shadows",
    "shadow_grass_shadows",
    "shadow_long_shadows",
    "shadow_particle_shadows",
    "tree_quality",
    "tree_tessellation_enabled",
    "vehicle_max_texture_quality",
    "vehicle_hd_count",
    "volumetrics_lighting_quality",
    "volumetrics_raymarch_resolution_unclamped",
    "water_lighting_quality",
    "water_reflection_ssr",
    "water_simulation_quality",
    "water_surface_wave_sim_quality",
    "water_tessellation_quality",
    "weapon_max_texture_quality",
    "world_height_shadow_quality",
    "map_msaa",
    "timecycle_quality",
];

/// Target engine runtime for VRAM preset table selection.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum PresetEngine {
    #[default]
    Native,
    Classic,
}

impl PresetEngine {
    pub fn from_str(s: &str) -> Self {
        if s.trim().eq_ignore_ascii_case("classic") {
            Self::Classic
        } else {
            Self::Native
        }
    }
}

/// Builds DukkanGames Port standard maximum-smoothness defaults across the 6 VRAM cards:
/// `6gb-vram`, `8gb-vram`, `10gb-vram`, `12gb-vram`, `16gb-vram`, and `24gb-vram`.
/// Switching `variant` (resolution pill slug) changes ONLY `resolution`.
pub fn recommend_hardware_profile(
    gpu: &str,
    vram_gb: f64,
    logical_cores: usize,
    cpu_brand: &str,
    mode: &str,
    variant: Option<String>,
) -> HardwareProfile {
    recommend_hardware_profile_for_monitor_and_engine(
        gpu,
        vram_gb,
        logical_cores,
        cpu_brand,
        mode,
        variant,
        monitor_hint(),
        "native",
    )
}

pub fn recommend_hardware_profile_for_monitor(
    gpu: &str,
    vram_gb: f64,
    logical_cores: usize,
    cpu_brand: &str,
    mode: &str,
    variant: Option<String>,
    monitor_size: Option<(u32, u32)>,
) -> HardwareProfile {
    recommend_hardware_profile_for_monitor_and_engine(
        gpu,
        vram_gb,
        logical_cores,
        cpu_brand,
        mode,
        variant,
        monitor_size,
        "native",
    )
}

pub fn recommend_hardware_profile_for_engine(
    gpu: &str,
    vram_gb: f64,
    logical_cores: usize,
    cpu_brand: &str,
    mode: &str,
    variant: Option<String>,
    engine: &str,
) -> HardwareProfile {
    recommend_hardware_profile_for_monitor_and_engine(
        gpu,
        vram_gb,
        logical_cores,
        cpu_brand,
        mode,
        variant,
        monitor_hint(),
        engine,
    )
}

pub fn recommend_hardware_profile_for_monitor_and_engine(
    gpu: &str,
    vram_gb: f64,
    logical_cores: usize,
    cpu_brand: &str,
    mode: &str,
    variant: Option<String>,
    monitor_size: Option<(u32, u32)>,
    engine: &str,
) -> HardwareProfile {
    use std::collections::BTreeMap;

    let preset_engine = PresetEngine::from_str(engine);

    let tier = classify_gpu_tier(gpu);
    let cpu_tier = classify_cpu_tier(logical_cores, cpu_brand);
    let is_rtx = matches!(tier, GpuTier::Rtx50 | GpuTier::Rtx40 | GpuTier::Rtx2030);
    let lower_gpu = gpu.to_ascii_lowercase();
    let is_amd = !is_rtx && (lower_gpu.contains("radeon") || lower_gpu.contains("amd"));
    let is_intel = !is_rtx && !is_amd && (lower_gpu.contains("arc") || lower_gpu.contains("intel"));

    let vendor_upscaler = if is_rtx {
        Some("dlss")
    } else if is_amd {
        Some("fsr")
    } else if is_intel {
        Some("xess")
    } else {
        None
    };
    let vendor_reflex = if is_rtx { "on" } else { "off" };
    let vendor_dlss_preset_12gb = match tier {
        GpuTier::Rtx50 | GpuTier::Rtx40 | GpuTier::Rtx2030 => ("L", "l"),
        GpuTier::Fallback => ("default", "default"),
    };

    let resolved_mode = normalize_tune_mode_for_vram(mode, vram_gb);
    let card_mode = if resolved_mode == "custom" {
        vram_card_for_gb(vram_gb)
    } else {
        resolved_mode
    };
    let res_slug = crate::config::normalize_vram_resolution_for_monitor(
        card_mode,
        variant.as_deref(),
        monitor_size,
    );
    // INVARIANT: `resolution` is the ONLY profile field derived from `res_slug` / `variant`.
    let resolution = crate::config::resolution_slug_to_dims(res_slug);

    let cap_tex_upgrades = |raw: &'static str| -> &'static str {
        if matches!(cpu_tier, CpuTier::Low) && matches!(raw, "5" | "10" | "20" | "40") {
            "2"
        } else {
            raw
        }
    };

    let resolve_standard_fg = |allow_mfg_tier: bool| -> (&'static str, &'static str, bool, &'static str) {
        if allow_mfg_tier && tier == GpuTier::Rtx50 {
            ("4x", "dlss", true, "off")
        } else if allow_mfg_tier && tier == GpuTier::Rtx40 {
            ("3x", "dlss", true, "off")
        } else if is_rtx || is_intel {
            let int8 = if preset_engine == PresetEngine::Native && tier == GpuTier::Rtx2030 {
                "l-int8"
            } else {
                "off"
            };
            ("2x", "xess", true, int8)
        } else if is_amd {
            ("2x", "fsr", true, "off")
        } else {
            ("off", "default", true, "off")
        }
    };

    let mut game_settings: BTreeMap<&'static str, &'static str> = BTreeMap::new();
    for &key in PRESET_RESET_KEYS {
        game_settings.insert(key, crate::settings::DEFAULT);
    }
    let (vrs_enabled, upscaler_sharpening) = ("off", "0.5");
    for (k, v) in [
        ("display_mode", "borderless"),
        ("hdr", "off"),
        ("async_compute_enabled", "off"),
        ("vrs_enabled", vrs_enabled),
        ("upscaler_sharpener", "rcas"),
        ("upscaler_sharpening", upscaler_sharpening),
        ("motion_blur", "off"),
        ("depth_of_field", "off"),
        ("heat_haze", "off"),
        ("reflex", vendor_reflex),
        ("ray_reconstruction", "off"),
        ("beer_rr", "off"),
    ] {
        game_settings.insert(k, v);
    }

    let (
        console,
        frame_rate,
        upscaler_mode,
        texture,
        tex_stream,
        (d_cap, c_cap, t_cap),
        small_cull,
        bvh_q,
        ped_q,
        ped_prop_q,
        veh_q,
        weapon_q,
        hair_q,
        dec_shift,
        max_tex_up_raw,
        grass_sh,
        particle_sh,
        long_sh,
        vol_l_q,
        ssro,
        decal_q,
        particle_q,
        sun_dir_q,
        use_rr,
        allow_mfg_tier,
        kept_mips_mb,
        stream_budget,
        dlss_pair,
    ) = if preset_engine == PresetEngine::Classic {
        // Classic Compatibility (BAR1 <= 256 MiB): generalized CleanSharp v4 baseline across all 6 cards.
        // CPU/world/FX/shadow pacing stays locked (even if a customer pairs an i5-14400F with 24 GB VRAM);
        // only VRAM-bound texture/memory knobs scale by card tier, and pill selection changes only resolution.
        game_settings.insert("perf_alerts", "off");
        let (
            con,
            up_mode,
            tex,
            t_stream,
            caps,
            ped,
            ped_p,
            veh,
            weap,
            hair,
            dec_s,
            max_up,
            km,
            sb,
        ) = match card_mode {
            "6gb-vram" => (
                "series-s",
                "balanced",
                "2 levels down",
                "low",
                (40, 25, 25),
                "low",
                "low",
                "low",
                Some("low"),
                "low",
                "3",
                "1",
                Some(128),
                Some(1500),
            ),
            "10gb-vram" => (
                "series-s",
                "balanced",
                "default",
                "medium",
                (50, 40, 40),
                "medium",
                "medium",
                "high",
                None,
                "medium",
                "1",
                "2",
                Some(640),
                Some(3500),
            ),
            "12gb-vram" => (
                "series-s",
                "balanced",
                "default",
                "medium",
                (50, 40, 40),
                "high",
                "medium",
                "high",
                None,
                "medium",
                "1",
                "2",
                Some(768),
                Some(4000),
            ),
            "16gb-vram" => (
                "series-x",
                "balanced",
                "default",
                "high",
                (50, 40, 40),
                "high",
                "high",
                "ultra",
                None,
                "high",
                "0",
                "2",
                Some(1024),
                Some(5000),
            ),
            "24gb-vram" => (
                "series-x",
                "balanced",
                "default",
                "high",
                (50, 40, 40),
                "ultra",
                "ultra",
                "ultra",
                None,
                "high",
                "0",
                "2",
                Some(1536),
                Some(6000),
            ),
            _ => (
                // "8gb-vram": proven CleanSharp v4 winner (using valid engine values for cull/grass/tex_upgrades)
                "series-s",
                "balanced",
                "default",
                "default",
                (50, 40, 40),
                "low",
                "low",
                "medium",
                None,
                "low",
                "2",
                "2",
                Some(512),
                Some(3000),
            ),
        };
        let dlss = if is_rtx {
            vendor_dlss_preset_12gb
        } else {
            ("default", "default")
        };
        let small_cull = if card_mode == "6gb-vram" { "4" } else { "2" };
        (
            con,
            "30",
            up_mode,
            tex,
            t_stream,
            caps,
            small_cull,
            "low",
            ped,
            ped_p,
            veh,
            weap,
            hair,
            dec_s,
            max_up,
            "low",
            "off",
            "off",
            "low",
            "1",
            "low",
            "low",
            None,
            false,
            true,
            km,
            sb,
            dlss,
        )
    } else {
        // Direct Native (BAR1 > 256 MiB): generalized CleanSharp v4 CPU/world/FX lock across all 6 cards;
        // vrs_enabled="off", upscaler_sharpening="0.5", balanced upscaler, 30 FPS across all 6 cards;
        // >12 GB VRAM (16gb-vram, 24gb-vram) switches console to series-x and enables RR + Max RT on RTX.
        let (
            con,
            fps,
            up_mode,
            tex,
            t_stream,
            caps,
            ped,
            ped_p,
            veh,
            weap,
            hair,
            dec_s,
            max_up,
            mfg_tier,
        ) = match card_mode {
            "6gb-vram" => (
                "series-s",
                "30",
                "balanced",
                "2 levels down",
                "low",
                (40, 25, 25),
                "low",
                "low",
                "low",
                Some("low"),
                "low",
                "3",
                "1",
                false,
            ),
            "10gb-vram" => (
                "series-s",
                "30",
                "balanced",
                "default",
                "medium",
                (50, 40, 40),
                "medium",
                "medium",
                "high",
                None,
                "medium",
                "1",
                "2",
                true,
            ),
            "12gb-vram" => (
                "series-s",
                "30",
                "balanced",
                "default",
                "medium",
                (50, 40, 40),
                "high",
                "medium",
                "high",
                None,
                "medium",
                "1",
                "2",
                true,
            ),
            "16gb-vram" => (
                "series-x",
                "30",
                "balanced",
                "default",
                "high",
                (50, 40, 40),
                "high",
                "high",
                "ultra",
                None,
                "high",
                "0",
                "2",
                true,
            ),
            "24gb-vram" => (
                "series-x",
                "30",
                "balanced",
                "default",
                "high",
                (50, 40, 40),
                "ultra",
                "ultra",
                "ultra",
                None,
                "high",
                "0",
                "2",
                true,
            ),
            _ => (
                // "8gb-vram"
                "series-s",
                "30",
                "balanced",
                "default",
                "default",
                (50, 40, 40),
                "low",
                "low",
                "medium",
                None,
                "low",
                "2",
                "2",
                true,
            ),
        };
        let dlss = if is_rtx {
            vendor_dlss_preset_12gb
        } else {
            ("default", "default")
        };
        let use_rr = is_rtx && matches!(card_mode, "16gb-vram" | "24gb-vram");
        let small_cull = if card_mode == "6gb-vram" { "4" } else { "2" };
        (
            con,
            fps,
            up_mode,
            tex,
            t_stream,
            caps,
            small_cull,
            "low",
            ped,
            ped_p,
            veh,
            weap,
            hair,
            dec_s,
            max_up,
            "low",
            "off",
            "off",
            "low",
            "1",
            "low",
            "low",
            None,
            use_rr,
            mfg_tier,
            None,
            None,
            dlss,
        )
    };

    let (draw_scale, crowd_density, traffic_density, cpu_tuned) =
        apply_cpu_world_caps(cpu_tier, d_cap, c_cap, t_cap);
    let max_tex_upgrades = cap_tex_upgrades(max_tex_up_raw);
    let (frame_generation, frame_generator, use_mfg_unlocker, dlss_int8) =
        resolve_standard_fg(allow_mfg_tier);

    for (k, v) in [
        ("frame_rate", frame_rate),
        ("draw_scale", draw_scale),
        ("crowd_density", crowd_density),
        ("traffic_density", traffic_density),
        ("texture_detail", texture),
        ("texture_streaming_quality", tex_stream),
        ("small_cull_threshold", small_cull),
        ("bvh_quality", bvh_q),
        ("ped_max_texture_quality", ped_q),
        ("ped_prop_max_texture_quality", ped_prop_q),
        ("vehicle_max_texture_quality", veh_q),
        ("hair_gpu_memory_budget", hair_q),
        ("decoration_resolution_shift", dec_shift),
        ("max_tex_upgrades_per_frame", max_tex_upgrades),
        ("shadow_grass_shadows", grass_sh),
        ("shadow_particle_shadows", particle_sh),
        ("shadow_long_shadows", long_sh),
        ("volumetrics_lighting_quality", vol_l_q),
        ("ssro_sample_count", ssro),
        ("decal_quality", decal_q),
        ("particle_quality", particle_q),
        ("ray_reconstruction", if use_rr { "on" } else { "off" }),
        ("beer_rr", if use_rr { "on" } else { "off" }),
    ] {
        game_settings.insert(k, v);
    }
    if let Some(weap) = weapon_q {
        game_settings.insert("weapon_max_texture_quality", weap);
    }
    if let Some(dir_q) = sun_dir_q {
        for (k, v) in [
            ("directional_shadow_quality", dir_q),
            ("shadow_soft_shadows", "low"),
            ("directional_screen_space_shadow_quality", "3"),
            ("rt_directional_shadows", "low"),
        ] {
            game_settings.insert(k, v);
        }
    }
    let out_upscaler = vendor_upscaler.unwrap_or("default");
    let out_upscaler_mode = if vendor_upscaler.is_some() {
        game_settings.insert("upscaler", out_upscaler);
        game_settings.insert("upscaler_mode", upscaler_mode);
        upscaler_mode
    } else {
        "default"
    };
    if frame_generator != "default" {
        game_settings.insert("frame_generation", frame_generation);
        game_settings.insert("frame_generator", frame_generator);
    } else {
        game_settings.insert("frame_generation", "off");
    }
    if is_rtx {
        game_settings.insert("dlss_preset", dlss_pair.1);
    }

    HardwareProfile {
        tier,
        cpu_tier,
        cpu_tuned,
        is_rtx,
        supports_mfg_selector: true,
        console,
        resolution,
        ultrawide: Some(false),
        texture,
        upscaler: out_upscaler,
        upscaler_mode: out_upscaler_mode,
        dlss_preset: dlss_pair.0,
        dlss_int8,
        frame_generation,
        frame_generator,
        use_mfg_unlocker,
        reflex: vendor_reflex,
        draw_scale,
        crowd_density,
        traffic_density,
        small_cull_threshold: small_cull,
        frame_rate,
        motion_blur: "off",
        subrender_workers: 0,
        async_compute: false,
        allow_tearing: true,
        vsync: false,
        rain_fix: true,
        upscaler_sharpening,
        hdr: "off",
        kept_mips_mb,
        stream_budget,
        game_settings,
    }
}

/// Recommended console profile and texture detail for a card with
/// `vram_gb` GiB: Series S with `2 levels down` below `LOW_VRAM_GB`, Series S
/// with `default` below 11.5 GiB, and Series X from 11.5 GiB upward.
pub fn recommended_preset(vram_gb: f64) -> Option<(&'static str, &'static str)> {
    if vram_gb <= 0.0 {
        None
    } else if vram_gb < LOW_VRAM_GB {
        Some(("series-s", "2 levels down"))
    } else if vram_gb < SERIES_X_MIN_VRAM_GB {
        Some(("series-s", "default"))
    } else {
        Some(("series-x", "default"))
    }
}

// ---------------------------------------------------------------------------
// Small Windows readers, through the tools every Windows has (reg, tasklist).
// ---------------------------------------------------------------------------

fn run(program: &str, args: &[&str]) -> Option<String> {
    let out = command(program).args(args).output().ok()?;
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The data of value `name` under `key` as `reg query` prints it.
fn reg_value(key: &str, name: &str) -> Option<String> {
    let text = run("reg.exe", &["query", key, "/v", name])?;
    parse_reg_value(&text, name)
}

fn parse_reg_value(text: &str, name: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let line = line.trim();
        let rest = if line.len() >= name.len()
            && line.is_char_boundary(name.len())
            && line[..name.len()].eq_ignore_ascii_case(name)
        {
            &line[name.len()..]
        } else {
            return None;
        };
        if !rest.chars().next().is_some_and(char::is_whitespace) {
            return None;
        }
        let rest = rest.trim_start();
        let (_kind, data) = rest.split_once(char::is_whitespace)?;
        Some(data.trim().to_owned())
    })
}

fn dword(data: &str) -> Option<u32> {
    let trimmed = data.trim();
    let hex = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
        .unwrap_or(trimmed);
    u32::from_str_radix(hex, 16).ok()
}

/// Lower-case image names of the running processes.
fn processes() -> Vec<String> {
    run("tasklist.exe", &["/FO", "CSV", "/NH"])
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.trim().strip_prefix('"')?.split('"').next().map(str::to_ascii_lowercase))
        .collect()
}

fn ps_single_quote(text: &str) -> String {
    format!(
        "'{}'",
        text.replace('\'', "''")
            .replace(['\u{2018}', '\u{2019}', '\u{201A}', '\u{201B}'], "''")
    )
}

pub(crate) fn elevated_wrapper_ps_script(encoded_inner: &str) -> String {
    format!(
        "$ErrorActionPreference = 'Stop'; try {{ $p = Start-Process -FilePath \"$env:SystemRoot\\System32\\WindowsPowerShell\\v1.0\\powershell.exe\" -Verb RunAs -WindowStyle Hidden -Wait -PassThru -ArgumentList @('-NoProfile','-NonInteractive','-EncodedCommand','{encoded_inner}'); if ($null -eq $p) {{ exit 1 }}; exit $p.ExitCode }} catch {{ exit 1 }}"
    )
}

/// Runs `script` in an elevated PowerShell (one UAC prompt) and waits for it.
fn elevated_powershell(script: &str) -> Result<()> {
    let inner = format!("$ErrorActionPreference = 'Stop'; {script}");
    let encoded_inner = encode_ps_utf16le_base64(&inner);
    let outer = elevated_wrapper_ps_script(&encoded_inner);
    let encoded_outer = encode_ps_utf16le_base64(&outer);
    let status = command("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-EncodedCommand", &encoded_outer])
        .status()
        .context("Starting PowerShell")?;
    if !status.success() {
        bail!("The change was not made (administrator approval canceled or failed).");
    }
    Ok(())
}

/// Runs `script` in a single elevated PowerShell prompt and distinguishes UAC cancellation
/// (`Ok(None)`, Win32 error `1223`) from normal/reboot-requested exit codes (`Ok(Some(code))`).
pub(crate) fn elevated_powershell_status(script: &str) -> Result<Option<i32>> {
    let inner = format!("$ErrorActionPreference = 'Stop'; {script}");
    let encoded_inner = encode_ps_utf16le_base64(&inner);
    let outer = format!(
        "$ErrorActionPreference = 'Stop'; try {{ $p = Start-Process -FilePath \"$env:SystemRoot\\System32\\WindowsPowerShell\\v1.0\\powershell.exe\" -Verb RunAs -WindowStyle Hidden -Wait -PassThru -ArgumentList @('-NoProfile','-NonInteractive','-EncodedCommand','{encoded_inner}'); if ($null -eq $p) {{ exit 1 }}; exit $p.ExitCode }} catch [System.ComponentModel.Win32Exception] {{ if ($_.Exception.NativeErrorCode -eq 1223) {{ exit 1223 }}; exit 1 }} catch {{ exit 1 }}"
    );
    let encoded_outer = encode_ps_utf16le_base64(&outer);
    let status = command("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-EncodedCommand", &encoded_outer])
        .status()
        .context("Starting PowerShell")?;
    match status.code() {
        Some(1223) => Ok(None),
        Some(code) => Ok(Some(code)),
        None => Ok(Some(1)),
    }
}

// ---------------------------------------------------------------------------
// Hardware facts
// ---------------------------------------------------------------------------

#[derive(Debug, Default)]
struct Facts {
    gpu: String,
    vendor: u32,
    vram_gb: f64,
    /// NVIDIA's driver version (e.g. 572.16), from the user-mode driver version.
    nvidia_driver: Option<(u32, u32)>,
    /// Hardware (non-software) adapters.
    adapters: usize,
    ram_gb: f64,
}

#[cfg(windows)]
fn facts() -> Facts {
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let gpu_info = crate::hardware::detect_gpu_driver();
    let mut facts = Facts {
        gpu: gpu_info.gpu,
        vendor: gpu_info.vendor,
        vram_gb: gpu_info.vram_bytes as f64 / (1u64 << 30) as f64,
        nvidia_driver: gpu_info.nvidia_driver,
        adapters: gpu_info.adapters,
        ram_gb: 0.0,
    };
    unsafe {
        let mut memory = MEMORYSTATUSEX {
            dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        if GlobalMemoryStatusEx(&mut memory).is_ok() {
            facts.ram_gb = memory.ullTotalPhys as f64 / (1u64 << 30) as f64;
        }
    }
    facts
}

#[cfg(not(windows))]
fn facts() -> Facts {
    let logical_cores = std::thread::available_parallelism().map_or(1, usize::from);
    let cpu_brand = crate::hardware::detect_cpu_brand().unwrap_or_default();
    Facts {
        cpu_tier: classify_cpu_tier(logical_cores, &cpu_brand),
        ..Default::default()
    }
}

/// NVIDIA's version from the user-mode driver version `a.b.c.d` (e.g.
/// 32.0.15.7216 → 572.16): the last digit of `c` and the four of `d`.
#[cfg(test)]
fn nvidia_version(umd: u64) -> (u32, u32) {
    crate::hardware::nvidia_version(umd)
}

/// The oldest NVIDIA driver the Setup tab is happy with.
const MIN_NVIDIA_DRIVER: (u32, u32) = (572, 16);

// ---------------------------------------------------------------------------
// Checks
// ---------------------------------------------------------------------------

const MEMORY_KEY: &str = r"HKLM\SYSTEM\CurrentControlSet\Control\Session Manager\Memory Management";
const GRAPHICS_KEY: &str = r"HKLM\SYSTEM\CurrentControlSet\Control\GraphicsDrivers";
const GPU_PREFS_KEY: &str = r"HKCU\Software\Microsoft\DirectX\UserGpuPreferences";

/// How the pagefile is set, from the `PagingFiles` value.
#[derive(Debug, PartialEq)]
enum Pagefile {
    None,
    /// System managed (on some drive, or on all of them).
    Managed,
    /// Fixed sizes: the largest maximum in MB.
    Custom(u64),
}

fn parse_pagefile(data: &str) -> Pagefile {
    let entries: Vec<&str> = data.split("\\0").map(str::trim).filter(|e| !e.is_empty()).collect();
    if entries.is_empty() {
        return Pagefile::None;
    }
    let mut largest = 0;
    for entry in entries {
        let parts: Vec<&str> = entry.split_whitespace().collect();
        let sizes: Vec<u64> = parts.iter().skip(1).filter_map(|p| p.parse().ok()).collect();
        if entry.starts_with('?') || sizes.is_empty() || sizes.iter().all(|&s| s == 0) {
            return Pagefile::Managed;
        }
        largest = largest.max(*sizes.last().unwrap_or(&0));
    }
    Pagefile::Custom(largest)
}

fn extract_drive(entry: &str) -> Option<String> {
    let trimmed = entry.trim().trim_start_matches(r"\??\");
    let bytes = trimmed.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        Some(format!("{}:", (bytes[0] as char).to_ascii_uppercase()))
    } else {
        None
    }
}

/// Drives that have a system-managed pagefile according to `PagingFiles` (and
/// `ExistingPageFiles` when `PagingFiles` uses `?:\pagefile.sys`), falling back
/// to `sys_drive` when no explicit drive letter is present (#236).
fn managed_pagefile_drives(paging_files: &str, existing: Option<&str>, sys_drive: &str) -> Vec<String> {
    let mut drives = Vec::new();
    let mut saw_auto = false;
    for entry in paging_files.split("\\0").map(str::trim).filter(|e| !e.is_empty()) {
        let parts: Vec<&str> = entry.split_whitespace().collect();
        let sizes: Vec<u64> = parts.iter().skip(1).filter_map(|p| p.parse().ok()).collect();
        let is_managed = entry.starts_with('?') || sizes.is_empty() || sizes.iter().all(|&s| s == 0);
        if !is_managed {
            continue;
        }
        if entry.starts_with('?') {
            saw_auto = true;
        } else if let Some(d) = extract_drive(entry)
            && !drives.contains(&d)
        {
            drives.push(d);
        }
    }
    if saw_auto
        && let Some(existing) = existing
    {
        for entry in existing.split("\\0").map(str::trim).filter(|e| !e.is_empty()) {
            if let Some(d) = extract_drive(entry)
                && !drives.contains(&d)
            {
                drives.push(d);
            }
        }
    }
    if drives.is_empty() {
        drives.push(extract_drive(sys_drive).unwrap_or_else(|| "C:".to_owned()));
    }
    drives
}

fn check_pagefile(facts: &Facts) -> Check {
    let title = "Windows pagefile";
    let raw = reg_value(MEMORY_KEY, "PagingFiles");
    let state = raw.as_deref().map(parse_pagefile);
    let ram_mb = (facts.ram_gb.max(0.0) * 1024.0) as u64;
    let min_commit_mb: u64 = 36 * 1024;
    let wanted_mb = min_commit_mb.saturating_sub(ram_mb).max(16 * 1024);
    let sys_drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
    match state {
        Some(Pagefile::Managed) => {
            let existing = reg_value(MEMORY_KEY, "ExistingPageFiles");
            let drives = managed_pagefile_drives(raw.as_deref().unwrap_or(""), existing.as_deref(), &sys_drive);
            let best = drives
                .iter()
                .filter_map(|d| free_gb(Path::new(&format!("{d}\\"))).map(|free| (d.as_str(), free)))
                .max_by(|a, b| a.1.total_cmp(&b.1));
            if let Some((drive, free)) = best
                && free < 20.0
            {
                Check::new(
                    "pagefile",
                    title,
                    Status::Warn,
                    format!(
                        "System managed, but only {free:.1} GB free on {drive} — Windows needs ~20 GB free to grow the pagefile or the game can crash with os error 1455."
                    ),
                )
            } else {
                Check::new("pagefile", title, Status::Ok, "System managed: Windows grows it when the game needs more memory.")
            }
        }
        Some(Pagefile::Custom(mb)) if mb >= wanted_mb => {
            Check::new("pagefile", title, Status::Ok, format!("Custom, up to {} GB.", mb / 1024))
        }
        Some(Pagefile::Custom(mb)) => Check::new(
            "pagefile",
            title,
            Status::Bad,
            format!(
                "Custom and small (up to {} GB; commit limit ~{} GB). The game and shader compiler can crash with os error 1455 / 0xC0000409 when commit runs out.",
                mb / 1024,
                (ram_mb + mb) / 1024
            ),
        )
        .fix("Set to System Managed", true, true),
        Some(Pagefile::None) => Check::new("pagefile", title, Status::Bad, "Turned off. The game needs one: crashes with os error 1455 are likely.")
            .fix("Set to System Managed", true, true),
        None => Check::new("pagefile", title, Status::Info, "Could not be read."),
    }
}

fn check_gpu(facts: &Facts) -> Check {
    let title = "Graphics card";
    if facts.gpu.is_empty() {
        return Check::new("gpu", title, Status::Info, "Could not be read.");
    }
    let vram = format!("{} · {:.0} GB VRAM", facts.gpu, facts.vram_gb);
    match facts.vendor {
        0x10de => Check::new("gpu", title, Status::Ok, vram),
        0x1002 => Check::new(
            "gpu",
            title,
            Status::Info,
            format!("{vram} · AMD Radeon (Experimental)"),
        ),
        _ => Check::new("gpu", title, Status::Warn, vram),
    }
}

fn check_driver(facts: &Facts) -> Option<Check> {
    let (major, minor) = facts.nvidia_driver?;
    let title = "NVIDIA driver";
    let detail = format!("Version {major}.{minor:02}.");
    Some(if (major, minor) < MIN_NVIDIA_DRIVER {
        Check::new(
            "driver",
            title,
            Status::Warn,
            format!(
                "{detail} Older than {}.{:02}: update for DLSS 4 / Frame Generation and fewer driver resets.",
                MIN_NVIDIA_DRIVER.0, MIN_NVIDIA_DRIVER.1
            ),
        )
        .fix("Get the latest driver", false, false)
    } else if classify_gpu_tier(&facts.gpu) == GpuTier::Rtx2030 && major < 580 {
        Check::new(
            "driver",
            title,
            Status::Info,
            format!(
                "{detail} NVIDIA R580+ (580.00 or newer) is recommended for smoother INT8 DLSS on RTX 20/30."
            ),
        )
    } else {
        Check::new("driver", title, Status::Ok, detail)
    })
}

fn check_preset(facts: &Facts, console: &str, texture: &str, auto_tune_mode: &str) -> Option<Check> {
    if facts.vram_gb <= 0.0 {
        return None;
    }
    let title = "Settings for your VRAM";
    let normalized = normalize_tune_mode_for_vram(auto_tune_mode, facts.vram_gb);
    let recommended_card = vram_card_for_gb(facts.vram_gb);

    if normalized == "custom" {
        return Some(Check::new(
            "preset",
            title,
            Status::Info,
            format!("Using Custom preset on {:.0} GB VRAM.", facts.vram_gb),
        ));
    }

    // < 11 GiB guard on 12GB+ cards (Series X texture pool is 6236 MiB).
    if matches!(normalized, "12gb-vram" | "16gb-vram" | "24gb-vram") && facts.vram_gb < 11.0 {
        return Some(
            Check::new(
                "preset",
                title,
                Status::Warn,
                format!(
                    "Preset {normalized} targets 11+ GB GPUs. Recommended for {:.0} GB: {recommended_card}.",
                    facts.vram_gb
                ),
            )
            .fix("Apply recommended", false, false),
        );
    }

    let (want_console, want_texture) = match normalized {
        "6gb-vram" => ("series-s", "2 levels down"),
        "8gb-vram" | "10gb-vram" | "12gb-vram" => ("series-s", "default"),
        "16gb-vram" | "24gb-vram" => ("series-x", "default"),
        _ => recommended_preset(facts.vram_gb)?,
    };

    let texture_ok = match want_texture {
        "default" => true,
        "1 level down" => matches!(texture, "1 level down" | "2 levels down"),
        "2 levels down" => texture == "2 levels down",
        other => texture == other,
    };
    let vram_fit_ok = match normalized {
        "24gb-vram" if facts.vram_gb < 22.0 => false,
        "16gb-vram" if facts.vram_gb < 15.0 => false,
        "10gb-vram" if facts.vram_gb < 9.0 => false,
        "8gb-vram" if facts.vram_gb < 7.0 => false,
        _ => true,
    };
    let console_ok = match normalized {
        // Classic uses series-s on all 6 cards for 0-stutter pacing; Direct Native uses series-x on 16/24 GB.
        "12gb-vram" | "16gb-vram" | "24gb-vram" => matches!(console, "series-s" | "series-x"),
        _ => console == want_console,
    };
    let ok = vram_fit_ok && console_ok && texture_ok;
    let wanted = if want_texture == "default" {
        if want_console == "series-x" {
            "Series X".to_owned()
        } else {
            "Series S".to_owned()
        }
    } else if want_texture == "2 levels down" {
        "Series S and Texture Detail −2 levels".to_owned()
    } else {
        "Series S and Texture Detail −1 level".to_owned()
    };
    Some(if ok {
        Check::new(
            "preset",
            title,
            Status::Ok,
            format!("Matches the recommendation for {:.0} GB: {wanted}.", facts.vram_gb),
        )
    } else {
        Check::new(
            "preset",
            title,
            Status::Warn,
            format!("Recommended for {:.0} GB: {wanted} ({recommended_card}).", facts.vram_gb),
        )
        .fix("Apply recommended", false, false)
    })
}

/// Parses `DukkanGamesEngine.exe nv-profile --exe <root>\native\tequila.exe` output.
/// Returns `Some(Some(mb))` if configured, `Some(None)` if not set, or `None` if unreadable.
pub(crate) fn parse_nvprofile_heap_mb(stdout: &str) -> Option<Option<u32>> {
    let mut min_mb: Option<u32> = None;
    let mut saw_unset = false;
    for line in stdout.lines() {
        let lower = line.to_ascii_lowercase();
        if lower.contains("shader heap not set") {
            saw_unset = true;
            continue;
        }
        if let Some(idx) = lower.find("shader heap ") {
            let after = &lower[idx + "shader heap ".len()..];
            if let Some(mb_text) = after.split_whitespace().next()
                && let Ok(mb) = mb_text.parse::<u32>()
            {
                min_mb = Some(min_mb.map_or(mb, |prev| prev.min(mb)));
            }
        }
    }
    if saw_unset {
        Some(None)
    } else {
        min_mb.map(Some)
    }
}

fn native_program_target(root: &Path) -> PathBuf {
    root.join(crate::native::FOLDER).join(crate::native::PROGRAM)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct NvProfileStatus {
    pub heap_mb: Option<u32>,
    pub rbar_enabled: bool,
}

pub(crate) fn parse_nvprofile_status(stdout: &str) -> Option<NvProfileStatus> {
    let heap_mb = parse_nvprofile_heap_mb(stdout)?;
    let mut rbar_enabled = true;
    for line in stdout.lines() {
        let lower = line.to_ascii_lowercase();
        if lower.contains(": rbar unset") {
            rbar_enabled = false;
        } else if lower.contains(": rbar enabled") {
            rbar_enabled = true;
        }
    }
    Some(NvProfileStatus { heap_mb, rbar_enabled })
}

pub(crate) fn query_nvprofile_status(exe: &Path, root: &Path) -> Option<NvProfileStatus> {
    let target = native_program_target(root);
    let out = command(exe)
        .current_dir(root)
        .args(["nv-profile", "--exe", &target.to_string_lossy()])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    parse_nvprofile_status(&stdout)
}

pub(crate) fn query_nvprofile_heap_mb(exe: &Path, root: &Path) -> Option<Option<u32>> {
    query_nvprofile_status(exe, root).map(|s| s.heap_mb)
}

pub(crate) fn query_classic_nvprofile_status(classic_exe: &Path, root: &Path) -> Option<Option<u32>> {
    let out = command(classic_exe)
        .current_dir(root)
        .args(["nvprofile", "--status"])
        .output()
        .ok()?;
    let code = out.status.code();
    let stdout = String::from_utf8_lossy(&out.stdout);
    if code == Some(3) || (code != Some(0) && code != Some(2) && stdout.trim().is_empty()) {
        return None;
    }
    parse_nvprofile_heap_mb(&stdout)
}

pub fn query_classic_nvprofile_heap_mb(classic_exe: &Path, root: &Path) -> Option<u32> {
    query_classic_nvprofile_status(classic_exe, root).flatten()
}

fn check_nvprofile(facts: &Facts, config: &Config, root: &Path) -> Option<Check> {
    if facts.vendor != 0x10de {
        return None;
    }
    let exe = &config.paths.larp_exe;
    let title = "NVIDIA shader cache profile";
    let probe = crate::hardware::native_rebar_status();
    let resolved = crate::hardware::resolve_active_engine(&config.launch.engine, &probe);
    if resolved.active == "classic" {
        let classic_exe = crate::updater::materialize_classic_engine(root)
            .ok()
            .flatten()
            .unwrap_or_else(|| root.join(crate::updater::CLASSIC_ENGINE_NAME));
        if classic_exe.is_file() {
            return Some(match query_classic_nvprofile_status(&classic_exe, root) {
                Some(Some(2048)) => Check::new(
                    "nvprofile",
                    title,
                    Status::Ok,
                    "Classic engine shader heap is set to 2048 MB.",
                ),
                Some(Some(mb)) => Check::new(
                    "nvprofile",
                    title,
                    Status::Warn,
                    format!("Classic engine shader heap is {mb} MB instead of 2048 MB: apply the NVIDIA profile to prevent 0x887A0005 device resets."),
                )
                .fix("Apply NVIDIA profile", true, false),
                Some(None) => Check::new(
                    "nvprofile",
                    title,
                    Status::Warn,
                    "Classic engine shader heap is below 2048 MB (default 512 MB): apply the NVIDIA profile to prevent 0x887A0005 device resets.",
                )
                .fix("Apply NVIDIA profile", true, false),
                None => Check::new("nvprofile", title, Status::Info, "Could not be checked."),
            });
        }
    }
    if !exe.is_file() {
        return None;
    }
    Some(match query_nvprofile_status(exe, root) {
        Some(NvProfileStatus {
            heap_mb: Some(2048),
            rbar_enabled: true,
        }) => Check::new(
            "nvprofile",
            title,
            Status::Ok,
            "The driver's shader heap is set to 2048 MB and ReBAR is enabled (fewer 0x887A0005 device resets).",
        ),
        Some(NvProfileStatus {
            heap_mb: Some(2048),
            rbar_enabled: false,
        }) => Check::new(
            "nvprofile",
            title,
            Status::Warn,
            "The driver's shader heap is 2048 MB, but Resizable BAR is not enabled in the profile.",
        )
        .fix("Apply NVIDIA profile", true, false),
        Some(NvProfileStatus {
            heap_mb: Some(mb), ..
        }) => Check::new(
            "nvprofile",
            title,
            Status::Warn,
            format!("The driver's shader heap is {mb} MB instead of 2048 MB: apply the NVIDIA profile to prevent 0x887A0005 device resets."),
        )
        .fix("Apply NVIDIA profile", true, false),
        Some(NvProfileStatus { heap_mb: None, .. }) => Check::new(
            "nvprofile",
            title,
            Status::Warn,
            "The driver's shader heap is below 2048 MB (default 512 MB): 8 GB cards can hit 0x887A0005 device resets.",
        )
        .fix("Apply NVIDIA profile", true, false),
        None => Check::new("nvprofile", title, Status::Info, "Could not be checked."),
    })
}

fn gpu_pref_value(exe: &Path) -> Option<String> {
    reg_value(GPU_PREFS_KEY, &exe.to_string_lossy())
}

fn check_gpu_preference(facts: &Facts, exe: &Path, root: &Path) -> Option<Check> {
    if facts.adapters < 2 || !exe.is_file() {
        return None;
    }
    let title = "High-performance GPU preference";
    let native_prog = native_program_target(root);
    let classic_exe = root.join(crate::updater::CLASSIC_ENGINE_NAME);
    let native_ok = gpu_pref_value(&native_prog).is_some_and(|v| v.contains("GpuPreference=2"));
    let engine_ok = gpu_pref_value(exe).is_some_and(|v| v.contains("GpuPreference=2"));
    let classic_ok = !classic_exe.is_file()
        || gpu_pref_value(&classic_exe).is_some_and(|v| v.contains("GpuPreference=2"));
    let ok = if native_prog.is_file() {
        native_ok && engine_ok && classic_ok
    } else {
        (native_ok || engine_ok) && classic_ok
    };
    Some(if ok {
        Check::new("gpupref", title, Status::Ok, "Set to High performance.")
    } else {
        Check::new(
            "gpupref",
            title,
            Status::Warn,
            "This PC has more than one GPU. Windows may run the game on the integrated one (very slow, or 0xC0000409 crashes).",
        )
        .fix("Use High performance GPU", false, false)
    })
}

fn check_hags(facts: &Facts) -> Option<Check> {
    if facts.vendor != 0x10de {
        return None;
    }
    let title = "Hardware-accelerated GPU scheduling";
    let mode = reg_value(GRAPHICS_KEY, "HwSchMode").and_then(|d| dword(&d));
    Some(match mode {
        Some(2) => Check::new("hags", title, Status::Ok, "On (needed for DLSS Frame Generation)."),
        _ => Check::new("hags", title, Status::Warn, "Off: DLSS Frame Generation cannot run without it.").fix("Turn on", true, true),
    })
}

/// Files of the game dump whose absence the title asserts on.
const GAME_FILES: &[(&str, &str)] = &[
    ("appdata0.rpf", "appdata0.rpf next to game_scarlett_master.exe"),
    (r"data\ttdb\graphics\ttdb_graphics.ttpf", r"data\ttdb\graphics\ttdb_graphics.ttpf"),
];

fn check_game_files(game_dir: &Path) -> Check {
    let title = "Game files";
    if game_dir.as_os_str().is_empty() {
        return Check::new("gamefiles", title, Status::Info, "Choose the game folder in Settings → Game & Paths first.");
    }
    let missing: Vec<&str> = GAME_FILES.iter().filter(|(p, _)| !game_dir.join(p).is_file()).map(|(_, l)| *l).collect();
    if missing.is_empty() {
        Check::new("gamefiles", title, Status::Ok, "The files the game checks at start are there.")
    } else {
        Check::new("gamefiles", title, Status::Bad, format!("Missing: {}. Re-copy your game dump.", missing.join(", ")))
    }
}

/// Summary of files inside `shader-replace/` compared against DukkanGames Port's layout.
#[derive(Debug, Default)]
pub struct ShaderPackAudit {
    pub shipped_files: usize,
    pub dxil_files: usize,
    pub missing: std::collections::BTreeSet<&'static str>,
    pub foreign_files: Vec<PathBuf>,
    pub foreign_dxil: usize,
    pub has_victory_marker: bool,
    pub is_source_tree: bool,
}

/// Resolves the active `shader-replace` directory the same way `process.rs` does.
pub fn resolve_shader_replace_dir(config: &Config, root: &Path) -> Option<PathBuf> {
    if !config.paths.shader_replace.as_os_str().is_empty() {
        return config.paths.shader_replace.is_dir().then(|| config.paths.shader_replace.clone());
    }
    [
        Some(root.join("shader-replace")),
        config.paths.larp_exe.parent().map(|dir| dir.join("shader-replace")),
    ]
    .into_iter()
    .flatten()
    .find(|p| p.is_dir())
}

pub(crate) fn shader_extension(name: &str) -> Option<&str> {
    let mut parts = name.split('.');
    let hash = parts.next()?;
    if hash.len() != 16
        || !hash.bytes().all(|b| b.is_ascii_hexdigit())
        || !matches!(parts.next()?, "compute" | "pixel" | "vertex" | "mesh")
    {
        return None;
    }
    let ext = parts.next()?;
    parts.next().is_none().then_some(ext)
}

pub(crate) fn release_shader_name(name: &str) -> bool {
    matches!(
        shader_extension(name),
        Some("dxil" | "views" | "interface" | "cbvs" | "srvs" | "tsrvs" | "tuavs")
    )
}

fn collect_shader_files_for_audit(base: &Path, dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(meta) = unlinked_metadata(&path) else {
            continue;
        };
        if meta.is_dir() {
            let folder = entry.file_name();
            let folder_str = folder.to_string_lossy();
            let allowed_subdir = matches!(
                folder_str.as_ref(),
                "nvidia-od" | "6_10" | "heap-2097152"
            );
            if depth < 2 && (allowed_subdir || path == base) {
                collect_shader_files_for_audit(base, &path, depth + 1, out);
            }
            continue;
        }
        if meta.is_file() {
            out.push(path);
        }
    }
}

/// Audits `dir` for `.dxil` shader pack files and foreign pack markers (e.g. `.shader-pack-version`).
pub fn audit_shader_replace(dir: &Path) -> ShaderPackAudit {
    let mut audit = ShaderPackAudit::default();
    let mut files = Vec::new();
    collect_shader_files_for_audit(dir, dir, 0, &mut files);
    if files.is_empty() && fs::read_dir(dir).is_err() {
        return audit;
    }
    // Dev checkouts pointing directly at `shaders/replace` contain `.hlsl` sources.
    if files.iter().any(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("hlsl"))) {
        audit.is_source_tree = true;
        audit.shipped_files = files.len();
        return audit;
    }
    audit.missing.extend(RELEASE_SHADERS.iter().copied());
    for path in files {
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let lower = name.to_ascii_lowercase();
        if lower == ".shader-pack-version" {
            audit.has_victory_marker = true;
            audit.foreign_files.push(path);
            continue;
        }
        if !SHIPPED_SHADERS.is_empty() {
            if SHIPPED_SHADERS.binary_search(&lower.as_str()).is_ok() {
                audit.shipped_files += 1;
                if lower.ends_with(".dxil") {
                    audit.dxil_files += 1;
                }
                audit.missing.remove(name);
            } else if release_shader_name(&lower) {
                if lower.ends_with(".dxil") {
                    audit.foreign_dxil += 1;
                }
                audit.foreign_files.push(path);
            }
        } else if release_shader_name(&lower) || lower.ends_with(".dxil") {
            audit.shipped_files += 1;
            if lower.ends_with(".dxil") {
                audit.dxil_files += 1;
            }
        }
    }
    audit.foreign_files.sort();
    audit
}

pub(crate) fn check_shader_replace(config: &Config, root: &Path) -> Check {
    let title = "Shader replacements";
    let Some(dir) = resolve_shader_replace_dir(config, root) else {
        return Check::new(
            "shaders",
            title,
            Status::Ok,
            "Native DukkanGames Engine shaders active (no shader-replace folder required).",
        );
    };
    let audit = audit_shader_replace(&dir);
    if !audit.foreign_files.is_empty() {
        let n = audit.foreign_files.len();
        let detail = if audit.has_victory_marker {
            format!(
                "Found {n} foreign file(s) in shader-replace (Victory / ReVictory shader pack detected via .shader-pack-version). Foreign shader packs use a different layout and cause missing pipelines / a black 3D world."
            )
        } else if audit.foreign_dxil > 0 {
            format!(
                "Found {n} unrecognized file(s) in shader-replace ({} foreign .dxil). Mixing shader packs from other forks (Victory, LarpCity, etc.) causes missing pipelines and a black 3D world.",
                audit.foreign_dxil
            )
        } else {
            format!(
                "Found {n} unrecognized extra file(s) in shader-replace. Clean them so only valid DukkanGames Port shader files remain."
            )
        };
        let status = if audit.has_victory_marker || audit.foreign_dxil > 0 {
            Status::Bad
        } else {
            Status::Warn
        };
        return Check::new("shaders", title, status, detail).fix("Remove foreign shaders", false, false);
    }
    if audit.dxil_files > 0 || audit.is_source_tree {
        return Check::new(
            "shaders",
            title,
            Status::Ok,
            format!("Clean ({} DukkanGames Port shader file(s), no foreign shader packs).", audit.shipped_files),
        );
    }
    Check::new(
        "shaders",
        title,
        Status::Ok,
        "Native DukkanGames Engine shaders active (no shader-replace overrides active).",
    )
}

/// Programs that remap controllers (and can swap or double buttons) and
/// overlays that hook the game's presentation.
const REMAPPERS: &[(&str, &str)] = &[
    ("ds4windows.exe", "DS4Windows"),
    ("dsx.exe", "DSX"),
    ("rewasd.exe", "reWASD"),
    ("rewasdengine.exe", "reWASD"),
    ("x360ce.exe", "x360ce"),
    ("joytokey.exe", "JoyToKey"),
    ("antimicrox.exe", "AntiMicroX"),
];
const OVERLAYS: &[(&str, &str)] = &[("rtss.exe", "RivaTuner Statistics Server"), ("msiafterburner.exe", "MSI Afterburner")];

fn running(list: &[(&str, &'static str)], procs: &[String]) -> Vec<&'static str> {
    let mut found: Vec<&'static str> = list.iter().filter(|(exe, _)| procs.iter().any(|p| p == exe)).map(|(_, n)| *n).collect();
    found.dedup();
    found
}

fn check_controllers(procs: &[String]) -> Check {
    let title = "Controller remappers";
    let found = running(REMAPPERS, procs);
    if found.is_empty() {
        Check::new(
            "remappers",
            title,
            Status::Ok,
            "None running. If buttons still feel swapped, turn off Steam Input for DukkanGames Port (when added to Steam) and the controller's own remap app (e.g. SCUF).",
        )
    } else {
        Check::new(
            "remappers",
            title,
            Status::Warn,
            format!(
                "{} running: it can swap triggers and bumpers or send each button twice. Close it while playing (DukkanGames Port reads Xbox, PlayStation and most pads directly).",
                found.join(", ")
            ),
        )
    }
}

fn check_overlays(procs: &[String]) -> Option<Check> {
    let found = running(OVERLAYS, procs);
    (!found.is_empty()).then(|| {
        Check::new(
            "overlays",
            "Overlays",
            Status::Warn,
            format!("{} running: its overlay can crash Frame Generation or cost frames. Close it if you have problems.", found.join(", ")),
        )
    })
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DriveSpaceRequirement {
    pub drive: String,
    pub required_bytes: u64,
    pub free_bytes: u64,
    pub shortage_bytes: u64,
    pub ok: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SpacePreflight {
    pub ok: bool,
    pub drives: Vec<DriveSpaceRequirement>,
}

#[cfg(windows)]
pub fn free_bytes(path: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetDiskFreeSpaceExW(
            lp_directory_name: *const u16,
            lp_free_bytes_available_to_caller: *mut u64,
            lp_total_number_of_bytes: *mut u64,
            lp_total_number_of_free_bytes: *mut u64,
        ) -> i32;
    }

    let probe = path
        .ancestors()
        .find(|p| p.exists())
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(path);
    if probe.as_os_str().is_empty() {
        return None;
    }
    let wide: Vec<u16> = probe.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut free_avail: u64 = 0;
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            wide.as_ptr(),
            &mut free_avail,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    (ok != 0).then_some(free_avail)
}

#[cfg(not(windows))]
pub fn free_bytes(_path: &Path) -> Option<u64> {
    None
}

fn free_gb(path: &Path) -> Option<f64> {
    free_bytes(path).map(|b| b as f64 / (1u64 << 30) as f64)
}

pub fn drive_label(path: &Path) -> String {
    let resolved = if path.is_relative() {
        std::env::current_dir()
            .map(|cwd| cwd.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    } else {
        path.to_path_buf()
    };
    let canonical = fs::canonicalize(&resolved).unwrap_or(resolved);
    let raw = canonical.to_string_lossy();
    let trimmed = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
    if let Some(rest) = trimmed.strip_prefix(r"UNC\") {
        let mut parts = rest.split('\\');
        if let (Some(server), Some(share)) = (parts.next(), parts.next()) {
            return format!(r"\\{server}\{share}").to_ascii_lowercase();
        }
    }
    if trimmed.len() >= 2 && trimmed.as_bytes()[1] == b':' {
        return format!("{}:", trimmed[..1].to_ascii_uppercase());
    }
    "/".to_owned()
}

pub fn dir_size_bytes_capped(dir: &Path, cap: u64) -> u64 {
    if !dir.is_dir() {
        return 0;
    }
    let mut total = 0u64;
    let mut stack = vec![dir.to_path_buf()];
    let mut seen_entries = 0usize;
    while let Some(cur) = stack.pop() {
        let Ok(rd) = fs::read_dir(&cur) else {
            continue;
        };
        for entry in rd.flatten() {
            seen_entries += 1;
            if seen_entries > 80_000 || total >= cap {
                return total.min(cap);
            }
            let path = entry.path();
            let Some(meta) = unlinked_metadata(&path) else {
                continue;
            };
            if meta.is_dir() {
                stack.push(path);
            } else if meta.is_file() {
                let name = entry.file_name();
                if !name.to_string_lossy().starts_with(".tmp-") {
                    total = total.saturating_add(meta.len());
                }
            }
        }
    }
    total.min(cap)
}

pub fn assess_space_requirements(entries: &[(&Path, u64)]) -> SpacePreflight {
    use std::collections::BTreeMap;

    let mut grouped: BTreeMap<String, (PathBuf, u64)> = BTreeMap::new();
    for (raw_path, bytes) in entries {
        if raw_path.as_os_str().is_empty() || *bytes == 0 {
            continue;
        }
        let label = drive_label(raw_path);
        grouped
            .entry(label)
            .and_modify(|(_, sum)| *sum = sum.saturating_add(*bytes))
            .or_insert_with(|| ((*raw_path).to_path_buf(), *bytes));
    }

    let mut drives = Vec::with_capacity(grouped.len());
    let mut all_ok = true;
    for (drive, (probe, required_bytes)) in grouped {
        let Some(free_bytes) = free_bytes(&probe) else {
            continue;
        };
        let ok = free_bytes >= required_bytes;
        if !ok {
            all_ok = false;
        }
        drives.push(DriveSpaceRequirement {
            drive,
            required_bytes,
            free_bytes,
            shortage_bytes: required_bytes.saturating_sub(free_bytes),
            ok,
        });
    }

    SpacePreflight {
        ok: all_ok,
        drives,
    }
}

fn check_memory(facts: &Facts, cache_dir: &Path) -> Check {
    let title = "Memory and disk";
    let mut notes = Vec::new();
    let mut status = Status::Ok;
    if facts.ram_gb > 0.0 {
        if facts.ram_gb < 15.0 {
            status = Status::Warn;
            notes.push(format!("{:.0} GB RAM: 16 GB or more is needed; keep the pagefile System Managed and close other apps.", facts.ram_gb));
        } else {
            notes.push(format!("{:.0} GB RAM.", facts.ram_gb));
        }
    }
    if let Some(free) = (!cache_dir.as_os_str().is_empty()).then(|| free_gb(cache_dir)).flatten() {
        if free < 20.0 {
            status = Status::Warn;
            notes.push(format!("Only {free:.0} GB free on the shader cache drive: keep at least 20 GB free."));
        } else {
            notes.push(format!("{free:.0} GB free on the shader cache drive."));
        }
    }
    Check::new("memory", title, status, notes.join(" "))
}

/// Every check, for the launcher's config and the settings it read.
pub fn run_checks(config: &Config, root: &Path, console: &str, texture: &str) -> Vec<Check> {
    let facts = facts();
    let procs = processes();
    let exe = &config.paths.larp_exe;
    let mut checks = vec![check_gpu(&facts)];
    checks.extend(check_driver(&facts));
    checks.extend(check_preset(&facts, console, texture, &config.auto_tune_mode));
    checks.push(check_pagefile(&facts));
    if let Some(reason) = crate::cpu::incompatibility(exe) {
        checks.push(Check::new("cpu", "CPU", Status::Bad, reason));
    } else {
        checks.extend(check_nvprofile(&facts, config, root));
    }
    checks.extend(check_gpu_preference(&facts, exe, root));
    checks.extend(check_hags(&facts));
    checks.push(check_game_files(&config.paths.game_dir));
    checks.push(check_shader_replace(config, root));
    checks.push(check_controllers(&procs));
    checks.extend(check_overlays(&procs));
    checks.push(check_memory(
        &facts,
        &crate::config::resolve_native_cache_dir(&config.paths.cache_dir),
    ));
    checks
}

fn validated_system_drive() -> Result<String> {
    let raw_drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
    let drive = raw_drive.trim();
    anyhow::ensure!(
        drive.len() == 2
            && drive.as_bytes()[0].is_ascii_alphabetic()
            && drive.as_bytes()[1] == b':',
        "Unexpected SystemDrive value"
    );
    Ok(drive.to_owned())
}

fn pagefile_ps_snippet(drive: &str) -> String {
    format!(
        "Set-ItemProperty -Path 'HKLM:\\SYSTEM\\CurrentControlSet\\Control\\Session Manager\\Memory Management' -Name PagingFiles -Type MultiString -Value @('{drive}\\pagefile.sys 0 0')"
    )
}

const GIB: u64 = 1024 * 1024 * 1024;
const C_PAGEFILE_HEADROOM_EXTRA: u64 = 25 * GIB;
const ALT_PAGEFILE_HEADROOM_EXTRA: u64 = 15 * GIB;
const C_CRASH_DUMP_MIN_FREE: u64 = 4 * GIB;
const DRIVE_FIXED: u32 = 3;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VolumeCandidate {
    pub drive: String,
    pub is_fixed: bool,
    pub is_ntfs: bool,
    pub is_removable_or_usb: bool,
    pub is_ssd: bool,
    pub free_bytes: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PagefilePlan {
    pub entries: Vec<String>,
    pub target_drive: String,
    pub initial_mb: u64,
    pub max_mb: u64,
    pub keep_c_crash_dump: bool,
    pub leave_system_managed: bool,
    pub reason: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SingleUacPlan {
    pub script: String,
    pub actions: Vec<String>,
    pub reboot_reasons: Vec<String>,
}

fn normalize_drive_letter(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let bytes = trimmed.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        Some(format!("{}:", (bytes[0] as char).to_ascii_uppercase()))
    } else if bytes.len() == 1 && bytes[0].is_ascii_alphabetic() {
        Some(format!("{}:", (bytes[0] as char).to_ascii_uppercase()))
    } else {
        None
    }
}

/// Computes the safest Windows pagefile placement and sizing plan for the host RAM and volumes.
///
/// Never places a pagefile on USB/removable/non-NTFS volumes and never produces a plan that
/// would leave any target drive below 15 GiB of free headroom.
pub fn plan_smart_pagefile(
    ram_gb: f64,
    preferred_game_drive: Option<&str>,
    volumes: &[VolumeCandidate],
    current_is_system_managed: bool,
) -> Option<PagefilePlan> {
    let (init_mb, max_mb) = if ram_gb <= 16.5 {
        (20480u64, 32768u64)
    } else if ram_gb <= 33.0 {
        (16384u64, 24576u64)
    } else {
        (8192u64, 16384u64)
    };

    let eligible: Vec<(&VolumeCandidate, String)> = volumes
        .iter()
        .filter(|v| v.is_fixed && v.is_ntfs && !v.is_removable_or_usb)
        .filter_map(|v| normalize_drive_letter(&v.drive).map(|d| (v, d)))
        .collect();

    if eligible.is_empty() {
        return None;
    }

    let c_vol = eligible.iter().find(|(_, d)| d == "C:").map(|(v, _)| *v);
    if ram_gb > 33.0
        && current_is_system_managed
        && c_vol.is_some_and(|c| c.free_bytes >= C_PAGEFILE_HEADROOM_EXTRA)
    {
        return Some(PagefilePlan {
            entries: vec![r"?:\pagefile.sys".to_owned()],
            target_drive: "C:".to_owned(),
            initial_mb: 0,
            max_mb: 0,
            keep_c_crash_dump: false,
            leave_system_managed: true,
            reason: "System has over 33 GB RAM and C: has ample free space; keeping Windows System Managed pagefile.".to_owned(),
        });
    }

    let max_bytes = max_mb.saturating_mul(1024 * 1024);
    let c_headroom = max_bytes.saturating_add(C_PAGEFILE_HEADROOM_EXTRA);
    let alt_headroom = max_bytes.saturating_add(ALT_PAGEFILE_HEADROOM_EXTRA);

    if let Some(c) = c_vol {
        if (c.is_ssd || eligible.len() == 1) && c.free_bytes >= c_headroom {
            return Some(PagefilePlan {
                entries: vec![format!("C:\\pagefile.sys {init_mb} {max_mb}")],
                target_drive: "C:".to_owned(),
                initial_mb: init_mb,
                max_mb,
                keep_c_crash_dump: false,
                leave_system_managed: false,
                reason: format!("Placed {init_mb}–{max_mb} MB pagefile on C: with >= 25 GiB headroom."),
            });
        }
    }

    let preferred = preferred_game_drive.and_then(normalize_drive_letter);
    let best_alt = eligible
        .iter()
        .filter(|(v, d)| d != "C:" && v.free_bytes >= alt_headroom)
        .max_by_key(|(v, d)| {
            let is_preferred = preferred.as_deref() == Some(d.as_str());
            (v.is_ssd, is_preferred, v.free_bytes)
        });

    if let Some((alt, alt_drive)) = best_alt {
        let mut entries = vec![format!("{alt_drive}\\pagefile.sys {init_mb} {max_mb}")];
        let keep_c_crash_dump = c_vol.is_some_and(|c| c.free_bytes >= C_CRASH_DUMP_MIN_FREE);
        if keep_c_crash_dump {
            entries.push("C:\\pagefile.sys 1024 2048".to_owned());
        }
        let kind = if alt.is_ssd { "SSD" } else { "HDD" };
        let reason = if keep_c_crash_dump {
            format!(
                "Placed {init_mb}–{max_mb} MB pagefile on internal NTFS {kind} {alt_drive} with >= 15 GiB headroom and kept 1–2 GB crash-dump pagefile on C:."
            )
        } else {
            format!(
                "Placed {init_mb}–{max_mb} MB pagefile on internal NTFS {kind} {alt_drive} with >= 15 GiB headroom."
            )
        };
        return Some(PagefilePlan {
            entries,
            target_drive: alt_drive.clone(),
            initial_mb: init_mb,
            max_mb,
            keep_c_crash_dump,
            leave_system_managed: false,
            reason,
        });
    }

    // Fallback to C: HDD only if no alternative drive fits and C: keeps >= 25 GiB free.
    if let Some(c) = c_vol {
        if c.free_bytes >= c_headroom {
            return Some(PagefilePlan {
                entries: vec![format!("C:\\pagefile.sys {init_mb} {max_mb}")],
                target_drive: "C:".to_owned(),
                initial_mb: init_mb,
                max_mb,
                keep_c_crash_dump: false,
                leave_system_managed: false,
                reason: format!("No alternative drive met headroom requirements; placed {init_mb}–{max_mb} MB pagefile on C:."),
            });
        }
    }

    None
}

#[cfg(windows)]
fn query_volume_storage_traits(drive_letter: char) -> (bool, bool) {
    // Returns (is_removable_or_usb, is_ssd).
    use std::ffi::c_void;

    const FILE_SHARE_READ: u32 = 0x0000_0001;
    const FILE_SHARE_WRITE: u32 = 0x0000_0002;
    const OPEN_EXISTING: u32 = 3;
    const INVALID_HANDLE_VALUE: isize = -1;
    const IOCTL_STORAGE_QUERY_PROPERTY: u32 = 0x002D_1400;
    const STORAGE_DEVICE_PROPERTY: u32 = 0;
    const STORAGE_DEVICE_SEEK_PENALTY_PROPERTY: u32 = 7;
    const PROPERTY_STANDARD_QUERY: u32 = 0;
    const BUS_TYPE_USB: u32 = 7;
    const BUS_TYPE_SD: u32 = 12;
    const BUS_TYPE_MMC: u32 = 13;

    #[repr(C)]
    struct StoragePropertyQuery {
        property_id: u32,
        query_type: u32,
        additional_parameters: [u8; 1],
    }

    unsafe extern "system" {
        fn CreateFileW(
            lp_file_name: *const u16,
            dw_desired_access: u32,
            dw_share_mode: u32,
            lp_security_attributes: *const c_void,
            dw_creation_disposition: u32,
            dw_flags_and_attributes: u32,
            h_template_file: isize,
        ) -> isize;
        fn DeviceIoControl(
            h_device: isize,
            dw_io_control_code: u32,
            lp_in_buffer: *const c_void,
            n_in_buffer_size: u32,
            lp_out_buffer: *mut c_void,
            n_out_buffer_size: u32,
            lp_bytes_returned: *mut u32,
            lp_overlapped: *mut c_void,
        ) -> i32;
        fn CloseHandle(h_object: isize) -> i32;
    }

    let device_path = format!("\\\\.\\{drive_letter}:");
    let wide: Vec<u16> = device_path.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: `wide` is NUL-terminated UTF-16; opening with desired_access=0 allows metadata IOCTLs.
    let handle = unsafe {
        CreateFileW(
            wide.as_ptr(),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            std::ptr::null(),
            OPEN_EXISTING,
            0,
            0,
        )
    };
    if handle == INVALID_HANDLE_VALUE || handle == 0 {
        return (false, true);
    }

    let mut is_removable_or_usb = false;
    let mut is_ssd = true;

    let dev_query = StoragePropertyQuery {
        property_id: STORAGE_DEVICE_PROPERTY,
        query_type: PROPERTY_STANDARD_QUERY,
        additional_parameters: [0],
    };
    let mut dev_buf = [0u8; 512];
    let mut bytes_returned = 0u32;
    // SAFETY: buffers are valid stack allocations matching the passed sizes.
    let ok_dev = unsafe {
        DeviceIoControl(
            handle,
            IOCTL_STORAGE_QUERY_PROPERTY,
            (&dev_query as *const StoragePropertyQuery).cast::<c_void>(),
            std::mem::size_of::<StoragePropertyQuery>() as u32,
            dev_buf.as_mut_ptr().cast::<c_void>(),
            dev_buf.len() as u32,
            &mut bytes_returned,
            std::ptr::null_mut(),
        )
    };
    if ok_dev != 0 && bytes_returned >= 32 {
        let removable_media = dev_buf[11] != 0;
        let bus_type = u32::from_le_bytes([dev_buf[28], dev_buf[29], dev_buf[30], dev_buf[31]]);
        if removable_media
            || bus_type == BUS_TYPE_USB
            || bus_type == BUS_TYPE_SD
            || bus_type == BUS_TYPE_MMC
        {
            is_removable_or_usb = true;
        }
    }

    let seek_query = StoragePropertyQuery {
        property_id: STORAGE_DEVICE_SEEK_PENALTY_PROPERTY,
        query_type: PROPERTY_STANDARD_QUERY,
        additional_parameters: [0],
    };
    let mut seek_buf = [0u8; 16];
    bytes_returned = 0;
    // SAFETY: buffers are valid stack allocations matching the passed sizes.
    let ok_seek = unsafe {
        DeviceIoControl(
            handle,
            IOCTL_STORAGE_QUERY_PROPERTY,
            (&seek_query as *const StoragePropertyQuery).cast::<c_void>(),
            std::mem::size_of::<StoragePropertyQuery>() as u32,
            seek_buf.as_mut_ptr().cast::<c_void>(),
            seek_buf.len() as u32,
            &mut bytes_returned,
            std::ptr::null_mut(),
        )
    };
    if ok_seek != 0 && bytes_returned >= 9 {
        is_ssd = seek_buf[8] == 0;
    }

    // SAFETY: `handle` is a valid non-sentinel handle obtained from CreateFileW.
    unsafe {
        CloseHandle(handle);
    }

    (is_removable_or_usb, is_ssd)
}

/// Enumerates mounted Windows logical drives and classifies fixed NTFS volumes,
/// rejecting USB/SD/MMC devices and detecting SSD vs HDD seek penalty.
#[cfg(windows)]
pub fn enumerate_fixed_ntfs_volumes() -> Vec<VolumeCandidate> {
    use windows::Win32::Storage::FileSystem::{
        GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDriveStringsW, GetVolumeInformationW,
    };
    use windows::core::PCWSTR;

    let mut buf = vec![0u16; 512];
    // SAFETY: `buf` is a writable UTF-16 buffer of length `buf.len()`.
    let len = unsafe { GetLogicalDriveStringsW(Some(&mut buf)) } as usize;
    if len == 0 {
        return Vec::new();
    }
    let slice = &buf[..len.min(buf.len())];
    let mut out = Vec::new();
    for root in slice.split(|&c| c == 0) {
        if root.is_empty() {
            continue;
        }
        let root_str = String::from_utf16_lossy(root);
        let Some(drive_char) = root_str.chars().next().filter(|c| c.is_ascii_alphabetic()) else {
            continue;
        };
        let wide: Vec<u16> = root.iter().copied().chain(std::iter::once(0)).collect();
        // SAFETY: `wide` is NUL-terminated UTF-16.
        let drive_type = unsafe { GetDriveTypeW(PCWSTR(wide.as_ptr())) };
        let is_fixed = drive_type == DRIVE_FIXED;

        let mut fs_name = [0u16; 32];
        // SAFETY: `wide` is NUL-terminated UTF-16; `fs_name` is a valid output buffer.
        let vol_ok = unsafe {
            GetVolumeInformationW(
                PCWSTR(wide.as_ptr()),
                None,
                None,
                None,
                None,
                Some(&mut fs_name),
            )
        }
        .is_ok();
        let fs_len = fs_name.iter().position(|&c| c == 0).unwrap_or(fs_name.len());
        let is_ntfs = vol_ok
            && String::from_utf16_lossy(&fs_name[..fs_len]).eq_ignore_ascii_case("NTFS");

        let mut avail = 0u64;
        // SAFETY: `wide` is NUL-terminated UTF-16; `avail` is valid stack storage.
        let free_ok = unsafe {
            GetDiskFreeSpaceExW(PCWSTR(wide.as_ptr()), Some(&mut avail), None, None)
        }
        .is_ok();
        let free_bytes = if free_ok { avail } else { 0 };

        let (is_removable_or_usb, is_ssd) = if is_fixed {
            query_volume_storage_traits(drive_char.to_ascii_uppercase())
        } else {
            (true, false)
        };

        out.push(VolumeCandidate {
            drive: format!("{}:", drive_char.to_ascii_uppercase()),
            is_fixed,
            is_ntfs,
            is_removable_or_usb,
            is_ssd,
            free_bytes,
        });
    }
    out
}

#[cfg(not(windows))]
pub fn enumerate_fixed_ntfs_volumes() -> Vec<VolumeCandidate> {
    Vec::new()
}

pub fn smart_pagefile_ps_snippet(plan: &PagefilePlan) -> String {
    if plan.leave_system_managed {
        return restore_default_pagefile_ps_snippet();
    }
    let quoted_entries = plan
        .entries
        .iter()
        .map(|e| ps_single_quote(e))
        .collect::<Vec<_>>()
        .join(",");
    format!(
        "try {{ Get-CimInstance -ClassName Win32_ComputerSystem | Set-CimInstance -Property @{{ AutomaticManagedPagefile = $false }} -ErrorAction SilentlyContinue }} catch {{}}; Set-ItemProperty -Path 'HKLM:\\SYSTEM\\CurrentControlSet\\Control\\Session Manager\\Memory Management' -Name PagingFiles -Type MultiString -Value @({quoted_entries})"
    )
}

pub fn restore_default_pagefile_ps_snippet() -> String {
    "try { Get-CimInstance -ClassName Win32_ComputerSystem | Set-CimInstance -Property @{ AutomaticManagedPagefile = $true } -ErrorAction SilentlyContinue } catch {}; Set-ItemProperty -Path 'HKLM:\\SYSTEM\\CurrentControlSet\\Control\\Session Manager\\Memory Management' -Name PagingFiles -Type MultiString -Value @('?:\\pagefile.sys')".to_owned()
}

fn dev_mode_ps_snippet() -> &'static str {
    "& \"$env:SystemRoot\\System32\\reg.exe\" add \"HKLM\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\AppModelUnlock\" /v AllowDevelopmentWithoutDevLicense /t REG_DWORD /d 1 /f | Out-Null; if ($LASTEXITCODE -ne 0) { throw \"Failed to enable Developer Mode (exit $LASTEXITCODE)\" }"
}

fn vcredist_ps_snippet(installer: &Path) -> String {
    format!(
        "$vc = Start-Process -FilePath {} -ArgumentList @('/install','/quiet','/norestart') -WindowStyle Hidden -Wait -PassThru; if ($null -eq $vc) {{ throw 'vcredist failed to start' }} elseif ($vc.ExitCode -eq 0) {{ }} elseif ($vc.ExitCode -eq 3010) {{ $script:vcredistReboot = $true }} else {{ throw \"vcredist failed (exit $($vc.ExitCode))\" }}",
        ps_single_quote(&installer.to_string_lossy())
    )
}

/// Collapses all requested administrator setup actions into one elevated PowerShell script
/// requiring a single UAC prompt. Exit code `0` means success; `3010` means success with a
/// VC++ reboot required (`"vcredist"`); any other non-zero exit indicates at least one failure.
pub fn build_single_uac_setup_plan(
    pagefile: Option<&PagefilePlan>,
    enable_hags: bool,
    enable_dev_mode: bool,
    nvprofile_native_exe: Option<&Path>,
    nvprofile_classic_exe: Option<&Path>,
    vcredist_installer: Option<&Path>,
) -> SingleUacPlan {
    let mut actions: Vec<String> = Vec::new();
    let mut reboot_reasons: Vec<String> = Vec::new();
    let mut steps: Vec<String> = Vec::new();

    if let Some(plan) = pagefile {
        if !plan.leave_system_managed {
            actions.push("pagefile".to_owned());
            reboot_reasons.push("pagefile".to_owned());
            steps.push(smart_pagefile_ps_snippet(plan));
        }
    }

    if enable_hags {
        actions.push("hags".to_owned());
        reboot_reasons.push("hags".to_owned());
        steps.push(hags_ps_snippet().to_owned());
    }

    if enable_dev_mode {
        actions.push("devmode".to_owned());
        steps.push(dev_mode_ps_snippet().to_owned());
    }

    let mut nv_steps: Vec<String> = Vec::new();
    let dxcache = caller_dxcache_dir();
    let dxcache_args = dxcache.as_deref().map_or_else(String::new, |path| {
        let path_str = path.to_string_lossy();
        let path_arg = if path_str.contains(' ') {
            ps_single_quote(&format!("\"{path_str}\""))
        } else {
            ps_single_quote(&path_str)
        };
        format!(",'--dxcache-dir',{path_arg}")
    });
    if let Some(native_exe) = nvprofile_native_exe {
        let root = native_exe.parent().unwrap_or_else(|| Path::new("."));
        let target = native_program_target(root);
        let target_str = target.to_string_lossy();
        let target_arg = if target_str.contains(' ') {
            ps_single_quote(&format!("\"{target_str}\""))
        } else {
            ps_single_quote(&target_str)
        };
        nv_steps.push(format!(
            "$nv = Start-Process -FilePath {} -ArgumentList @('nv-profile','--mb','2048','--exe',{target_arg}{dxcache_args}) -WorkingDirectory {} -WindowStyle Hidden -Wait -PassThru; if ($null -eq $nv -or ($nv.ExitCode -ne 0 -and $nv.ExitCode -ne 3)) {{ throw 'nv-profile failed' }}",
            ps_single_quote(&native_exe.to_string_lossy()),
            ps_single_quote(&root.to_string_lossy()),
        ));
    }
    if let Some(classic_exe) = nvprofile_classic_exe {
        let root = classic_exe.parent().unwrap_or_else(|| Path::new("."));
        nv_steps.push(format!(
            "$nvClassic = Start-Process -FilePath {} -ArgumentList @('nvprofile') -WorkingDirectory {} -WindowStyle Hidden -Wait -PassThru; if ($null -eq $nvClassic -or ($nvClassic.ExitCode -ne 0 -and $nvClassic.ExitCode -ne 3)) {{ throw 'classic nvprofile failed' }}",
            ps_single_quote(&classic_exe.to_string_lossy()),
            ps_single_quote(&root.to_string_lossy()),
        ));
    }
    if !nv_steps.is_empty() {
        actions.push("nvprofile".to_owned());
        steps.push(nv_steps.join("; "));
    }

    if let Some(installer) = vcredist_installer {
        actions.push("vcredist".to_owned());
        steps.push(vcredist_ps_snippet(installer));
    }

    let body = steps
        .iter()
        .map(|s| format!("try {{ {s} }} catch {{ $script:hadError = 1 }}"))
        .collect::<Vec<_>>()
        .join("; ");
    let script = if body.is_empty() {
        "exit 0".to_owned()
    } else {
        format!(
            "$script:hadError = 0; $script:vcredistReboot = $false; {body}; if ($script:hadError -ne 0) {{ exit $script:hadError }}; if ($script:vcredistReboot) {{ exit 3010 }}; exit 0"
        )
    };

    SingleUacPlan {
        script,
        actions,
        reboot_reasons,
    }
}

fn hags_ps_snippet() -> &'static str {
    // Use reg.exe add (never New-Item -Force on an existing registry key, which deletes and
    // recreates the entire GraphicsDrivers subtree and fails on protected/open subkeys).
    "& \"$env:SystemRoot\\System32\\reg.exe\" add \"HKLM\\SYSTEM\\CurrentControlSet\\Control\\GraphicsDrivers\" /v HwSchMode /t REG_DWORD /d 2 /f | Out-Null; if ($LASTEXITCODE -ne 0) { throw \"Failed to write HwSchMode (exit $LASTEXITCODE)\" }"
}

fn verify_hags_applied() -> Result<()> {
    if reg_value(GRAPHICS_KEY, "HwSchMode").and_then(|d| dword(&d)) == Some(2) {
        Ok(())
    } else {
        bail!("Hardware-accelerated GPU scheduling did not update.")
    }
}

fn verify_pagefile_applied() -> Result<()> {
    if reg_value(MEMORY_KEY, "PagingFiles")
        .as_deref()
        .map(parse_pagefile)
        == Some(Pagefile::Managed)
    {
        Ok(())
    } else {
        bail!("Windows pagefile setting did not update.")
    }
}

fn verify_smart_pagefile_applied(plan: &PagefilePlan) -> Result<()> {
    if plan.leave_system_managed {
        return verify_pagefile_applied();
    }
    match reg_value(MEMORY_KEY, "PagingFiles")
        .as_deref()
        .map(parse_pagefile)
    {
        Some(Pagefile::Custom(mb)) if mb >= plan.max_mb.min(1024) => Ok(()),
        Some(Pagefile::Managed) => Ok(()),
        _ => bail!("Windows pagefile setting did not update."),
    }
}

/// Restores Windows pagefile management back to Windows default (`?:\pagefile.sys`).
pub fn restore_default_pagefile() -> Result<String> {
    elevated_powershell(&restore_default_pagefile_ps_snippet())?;
    verify_pagefile_applied()?;
    Ok("Windows pagefile restored to System Managed default. Restart Windows to apply it.".into())
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SingleUacOutcome {
    pub applied: bool,
    pub declined: bool,
    pub actions: Vec<String>,
    pub reboot: crate::system_state::RebootStatus,
    pub probe: Option<crate::hardware::NativeRebarStatus>,
    pub detail: String,
}

fn preferred_game_drive(config: &Config, root: &Path) -> Option<String> {
    let candidate = if !config.paths.game_dir.as_os_str().is_empty() {
        config.paths.game_dir.as_path()
    } else if !config.paths.cache_dir.as_os_str().is_empty() {
        config.paths.cache_dir.as_path()
    } else {
        root
    };
    normalize_drive_letter(&candidate.to_string_lossy())
}

fn vcredist_missing() -> bool {
    #[cfg(windows)]
    {
        let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
        let dll = PathBuf::from(root).join("System32").join("vcruntime140_1.dll");
        !dll.is_file()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

fn find_local_vcredist_installer(root: &Path) -> Option<PathBuf> {
    for candidate in [
        root.join("vc_redist.x64.exe"),
        root.join("runtimes").join("vc_redist.x64.exe"),
    ] {
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// Runs all needed administrator PC setup fixes (Smart Pagefile, HAGS, Case 5 Dev Mode,
/// NVIDIA DRS Native + Classic profiles, and VC++ 2015-2022 x64 if present/missing) in ONE
/// single UAC elevation pass. Never loops if the user cancels UAC.
pub fn run_single_uac_setup(
    config: &Config,
    root: &Path,
    include_dev_mode: bool,
) -> Result<SingleUacOutcome> {
    let facts = facts();
    let probe = crate::hardware::native_rebar_status();

    let pf_check = check_pagefile(&facts);
    let current_pf_managed = reg_value(MEMORY_KEY, "PagingFiles")
        .as_deref()
        .map(parse_pagefile)
        == Some(Pagefile::Managed);
    let smart_pf = if pf_check.status != Status::Ok {
        let vols = enumerate_fixed_ntfs_volumes();
        let pref = preferred_game_drive(config, root);
        plan_smart_pagefile(facts.ram_gb, pref.as_deref(), &vols, current_pf_managed)
    } else {
        None
    };

    let enable_hags = check_hags(&facts).is_some_and(|c| c.status != Status::Ok);
    let enable_dev_mode =
        !probe.dev_mode_enabled && (include_dev_mode || probe.routing_case == 5);

    let needs_nvprofile = facts.vendor == 0x10DE
        && (check_nvprofile(&facts, config, root).is_some_and(|c| c.status != Status::Ok)
            || probe.needs_auto_drs_setup
            || probe.routing_case == 5
            || probe.routing_case == 6);
    let native_exe = if needs_nvprofile
        && config.paths.larp_exe.is_file()
        && crate::cpu::incompatibility(&config.paths.larp_exe).is_none()
    {
        Some(config.paths.larp_exe.clone())
    } else {
        None
    };
    let classic_exe = if needs_nvprofile {
        crate::updater::materialize_classic_engine(root)
            .ok()
            .flatten()
            .filter(|p| p.is_file())
    } else {
        None
    };

    let vcredist_path = if vcredist_missing() {
        find_local_vcredist_installer(root)
    } else {
        None
    };

    if native_exe.is_some() {
        ensure_caller_dxcache_dir()?;
    }

    let plan = build_single_uac_setup_plan(
        smart_pf.as_ref(),
        enable_hags,
        enable_dev_mode,
        native_exe.as_deref(),
        classic_exe.as_deref(),
        vcredist_path.as_deref(),
    );

    if plan.actions.is_empty() {
        return Ok(SingleUacOutcome {
            applied: false,
            declined: false,
            actions: Vec::new(),
            reboot: crate::system_state::current_reboot_status(),
            probe: Some(probe),
            detail: "PC setup is already up to date.".into(),
        });
    }

    match elevated_powershell_status(&plan.script)? {
        None => Ok(SingleUacOutcome {
            applied: false,
            declined: true,
            actions: plan.actions,
            reboot: crate::system_state::current_reboot_status(),
            probe: None,
            detail: "Administrator approval was declined.".into(),
        }),
        Some(code) if code == 0 || code == 3010 => {
            let mut reasons: Vec<&str> = plan.reboot_reasons.iter().map(String::as_str).collect();
            if code == 3010 {
                reasons.push("vcredist");
            }
            if !reasons.is_empty() {
                let _ = crate::system_state::record_reboot_reasons(&reasons);
            }
            let refreshed_probe = if plan
                .actions
                .iter()
                .any(|a| a == "devmode" || a == "nvprofile")
            {
                Some(crate::hardware::native_rebar_status())
            } else {
                None
            };
            Ok(SingleUacOutcome {
                applied: true,
                declined: false,
                actions: plan.actions,
                reboot: crate::system_state::current_reboot_status(),
                probe: refreshed_probe,
                detail: if reasons.is_empty() {
                    "PC setup fixes applied.".into()
                } else {
                    "PC setup fixes applied. Restart Windows to activate system memory/GPU changes.".into()
                },
            })
        }
        Some(code) => {
            // Even on partial failure, record reboot reasons for any step that succeeded in registry.
            let mut partial_reasons: Vec<&str> = Vec::new();
            if let Some(ref pf) = smart_pf {
                if verify_smart_pagefile_applied(pf).is_ok() {
                    partial_reasons.push("pagefile");
                }
            }
            if enable_hags && verify_hags_applied().is_ok() {
                partial_reasons.push("hags");
            }
            if !partial_reasons.is_empty() {
                let _ = crate::system_state::record_reboot_reasons(&partial_reasons);
            }
            bail!("One or more PC setup fixes did not complete (exit code {code}).")
        }
    }
}

fn caller_dxcache_dir() -> Option<PathBuf> {
    if std::env::var_os("LARP_CACHE_DIR").is_some() {
        return None;
    }
    let local = std::env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty())?;
    Some(PathBuf::from(local).join("larp").join("dxcache"))
}

fn ensure_caller_dxcache_dir() -> Result<()> {
    if let Some(dir) = caller_dxcache_dir() {
        if dir.is_absolute() {
            fs::create_dir_all(&dir)
                .with_context(|| format!("Creating NVIDIA DXCache directory {}", dir.display()))?;
        }
    }
    Ok(())
}

fn nvprofile_ps_snippet_with(exe: &Path, root: &Path, dxcache: Option<&Path>) -> String {
    let target = native_program_target(root);
    let target_str = target.to_string_lossy();
    let target_arg = if target_str.contains(' ') {
        ps_single_quote(&format!("\"{target_str}\""))
    } else {
        ps_single_quote(&target_str)
    };
    let dxcache_args = dxcache.map_or_else(String::new, |path| {
        let path_str = path.to_string_lossy();
        let path_arg = if path_str.contains(' ') {
            ps_single_quote(&format!("\"{path_str}\""))
        } else {
            ps_single_quote(&path_str)
        };
        format!(",'--dxcache-dir',{path_arg}")
    });
    let mut script = format!(
        "$nv = Start-Process -FilePath {} -ArgumentList @('nv-profile','--mb','2048','--exe',{target_arg}{dxcache_args}) -WorkingDirectory {} -WindowStyle Hidden -Wait -PassThru; if ($null -eq $nv -or ($nv.ExitCode -ne 0 -and $nv.ExitCode -ne 3)) {{ throw 'nv-profile failed' }}",
        ps_single_quote(&exe.to_string_lossy()),
        ps_single_quote(&root.to_string_lossy()),
    );
    let classic_exe = crate::updater::materialize_classic_engine(root)
        .ok()
        .flatten()
        .unwrap_or_else(|| root.join(crate::updater::CLASSIC_ENGINE_NAME));
    if classic_exe.is_file() {
        script.push_str(&format!(
            "; $nvClassic = Start-Process -FilePath {} -ArgumentList @('nvprofile') -WorkingDirectory {} -WindowStyle Hidden -Wait -PassThru; if ($null -eq $nvClassic -or ($nvClassic.ExitCode -ne 0 -and $nvClassic.ExitCode -ne 3)) {{ throw 'classic nvprofile failed' }}",
            ps_single_quote(&classic_exe.to_string_lossy()),
            ps_single_quote(&root.to_string_lossy()),
        ));
    }
    script
}

fn nvprofile_ps_snippet(exe: &Path, root: &Path) -> String {
    nvprofile_ps_snippet_with(exe, root, caller_dxcache_dir().as_deref())
}

fn verify_nvprofile_applied(config: &Config, root: &Path) -> Result<()> {
    let exe = &config.paths.larp_exe;
    let probe = crate::hardware::native_rebar_status();
    let resolved = crate::hardware::resolve_active_engine(&config.launch.engine, &probe);
    if resolved.active == "classic" {
        let classic_exe = crate::updater::materialize_classic_engine(root)
            .ok()
            .flatten()
            .unwrap_or_else(|| root.join(crate::updater::CLASSIC_ENGINE_NAME));
        if classic_exe.is_file() {
            return match query_classic_nvprofile_status(&classic_exe, root) {
                Some(Some(2048)) => Ok(()),
                Some(Some(mb)) => bail!("Classic NVIDIA shader cache profile reported {mb} MB instead of 2048 MB. Approve the Administrator (UAC) prompt and retry."),
                Some(None) => bail!("Classic NVIDIA shader cache profile could not be saved. Approve the Administrator (UAC) prompt and retry."),
                None => bail!("Classic NVIDIA shader cache profile did not persist. Check that your NVIDIA driver is active and retry."),
            };
        }
    }
    match query_nvprofile_status(exe, root) {
        Some(NvProfileStatus {
            heap_mb: Some(2048),
            rbar_enabled: true,
        }) => Ok(()),
        Some(NvProfileStatus {
            heap_mb: Some(2048),
            rbar_enabled: false,
        }) => bail!("NVIDIA shader cache profile did not enable Resizable BAR. Approve the Administrator (UAC) prompt and retry."),
        Some(NvProfileStatus {
            heap_mb: Some(mb), ..
        }) => bail!("NVIDIA shader cache profile reported {mb} MB instead of 2048 MB. Approve the Administrator (UAC) prompt and retry."),
        Some(NvProfileStatus { heap_mb: None, .. }) => bail!("NVIDIA shader cache profile could not be saved. Approve the Administrator (UAC) prompt and retry."),
        None => bail!("NVIDIA shader cache profile did not persist. Check that your NVIDIA driver is active and retry."),
    }
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchFixFailure {
    pub id: String,
    pub error: String,
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchFixReport {
    pub applied: Vec<String>,
    pub messages: std::collections::BTreeMap<String, String>,
    pub failed: Vec<BatchFixFailure>,
    pub reboot_needed: bool,
}

/// Applies multiple PC Setup fixes together, collapsing all requested administrator actions
/// (`pagefile`, `hags`, `nvprofile`) into a single UAC elevation prompt and verifying each result.
pub fn apply_batch(ids: &[String], config: &Config, root: &Path) -> BatchFixReport {
    let mut report = BatchFixReport::default();
    let mut seen = std::collections::BTreeSet::new();
    let unique: Vec<String> = ids
        .iter()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty() && seen.insert(s.clone()))
        .collect();

    let mut admin_steps: Vec<(String, String)> = Vec::new();
    for id in unique {
        match id.as_str() {
            "gpupref" | "shaders" => match apply(&id, config, root) {
                Ok(msg) => {
                    report.messages.insert(id.clone(), msg);
                    report.applied.push(id);
                }
                Err(err) => report.failed.push(BatchFixFailure {
                    id,
                    error: format!("{err:#}"),
                }),
            },
            "pagefile" => {
                let f = facts();
                let current_managed = reg_value(MEMORY_KEY, "PagingFiles")
                    .as_deref()
                    .map(parse_pagefile)
                    == Some(Pagefile::Managed);
                let vols = enumerate_fixed_ntfs_volumes();
                let pref = preferred_game_drive(config, root);
                if let Some(plan) = plan_smart_pagefile(f.ram_gb, pref.as_deref(), &vols, current_managed) {
                    admin_steps.push((id, smart_pagefile_ps_snippet(&plan)));
                } else {
                    match validated_system_drive() {
                        Ok(drive) => admin_steps.push((id, pagefile_ps_snippet(&drive))),
                        Err(err) => report.failed.push(BatchFixFailure {
                            id,
                            error: format!("{err:#}"),
                        }),
                    }
                }
            }
            "hags" => admin_steps.push((id, hags_ps_snippet().to_owned())),
            "nvprofile" => {
                let exe = &config.paths.larp_exe;
                if let Some(reason) = crate::cpu::incompatibility(exe) {
                    report.failed.push(BatchFixFailure { id, error: reason });
                } else if let Err(err) = ensure_caller_dxcache_dir() {
                    report.failed.push(BatchFixFailure {
                        id,
                        error: format!("{err:#}"),
                    });
                } else {
                    admin_steps.push((id, nvprofile_ps_snippet(exe, root)));
                }
            }
            _ => report.failed.push(BatchFixFailure {
                id: id.clone(),
                error: format!("Nothing to apply for {id}"),
            }),
        }
    }

    if !admin_steps.is_empty() {
        if admin_steps.len() == 1 {
            let (id, _) = admin_steps.into_iter().next().unwrap();
            match apply(&id, config, root) {
                Ok(msg) => {
                    if id == "pagefile" || id == "hags" {
                        report.reboot_needed = true;
                    }
                    report.messages.insert(id.clone(), msg);
                    report.applied.push(id);
                }
                Err(err) => report.failed.push(BatchFixFailure {
                    id,
                    error: format!("{err:#}"),
                }),
            }
        } else {
            let combined = admin_steps
                .iter()
                .map(|(_, snippet)| format!("try {{ {snippet} }} catch {{ $script:hadError = 1 }}"))
                .collect::<Vec<_>>()
                .join("; ");
            let combined_script = format!("$script:hadError = 0; {combined}; exit $script:hadError");
            let exec_err = elevated_powershell(&combined_script).err();
            let exe = &config.paths.larp_exe;
            let mut admin_outcomes: Vec<(String, Result<(&'static str, bool)>)> = Vec::with_capacity(admin_steps.len());
            for (id, _) in admin_steps {
                let outcome = match id.as_str() {
                    "pagefile" => match reg_value(MEMORY_KEY, "PagingFiles")
                        .as_deref()
                        .map(parse_pagefile)
                    {
                        Some(Pagefile::Managed) | Some(Pagefile::Custom(_)) => Ok((
                            "Smart Windows pagefile configured. Restart Windows to apply it.",
                            true,
                        )),
                        _ => Err(anyhow::anyhow!("Windows pagefile setting did not update.")),
                    },
                    "hags" => verify_hags_applied()
                        .map(|()| ("Hardware-accelerated GPU scheduling turned on. Restart Windows to apply it.", true)),
                    "nvprofile" => verify_nvprofile_applied(config, root)
                        .map(|()| ("NVIDIA shader cache profile applied.", false)),
                    _ => continue,
                };
                admin_outcomes.push((id, outcome));
            }
            let any_admin_applied = admin_outcomes.iter().any(|(_, res)| res.is_ok());
            for (id, outcome) in admin_outcomes {
                match outcome {
                    Ok((msg, reboot)) => {
                        if reboot {
                            report.reboot_needed = true;
                        }
                        report.messages.insert(id.clone(), msg.into());
                        report.applied.push(id);
                    }
                    Err(err) => {
                        let error_msg = if !any_admin_applied {
                            exec_err
                                .as_ref()
                                .map(|e| format!("{e:#}"))
                                .unwrap_or_else(|| format!("{err:#}"))
                        } else {
                            format!("{err:#}")
                        };
                        report.failed.push(BatchFixFailure { id, error: error_msg });
                    }
                }
            }
        }
    }

    report
}

/// Applies the system fix of check `id` (the preset is the frontend's).
pub fn apply(id: &str, config: &Config, root: &Path) -> Result<String> {
    let exe = &config.paths.larp_exe;
    match id {
        "pagefile" => {
            let f = facts();
            let current_managed = reg_value(MEMORY_KEY, "PagingFiles")
                .as_deref()
                .map(parse_pagefile)
                == Some(Pagefile::Managed);
            let vols = enumerate_fixed_ntfs_volumes();
            let pref = preferred_game_drive(config, root);
            if let Some(plan) = plan_smart_pagefile(f.ram_gb, pref.as_deref(), &vols, current_managed) {
                elevated_powershell(&smart_pagefile_ps_snippet(&plan))?;
                verify_smart_pagefile_applied(&plan)?;
                if plan.leave_system_managed {
                    Ok("Pagefile set to System Managed. Restart Windows to apply it.".into())
                } else {
                    Ok(format!(
                        "Smart pagefile configured on {} ({}–{} GB). Restart Windows to apply it.",
                        plan.target_drive,
                        plan.initial_mb / 1024,
                        plan.max_mb / 1024
                    ))
                }
            } else {
                let drive = validated_system_drive()?;
                elevated_powershell(&pagefile_ps_snippet(&drive))?;
                verify_pagefile_applied()?;
                Ok("Pagefile set to System Managed. Restart Windows to apply it.".into())
            }
        }
        "hags" => {
            elevated_powershell(hags_ps_snippet())?;
            verify_hags_applied()?;
            Ok("Hardware-accelerated GPU scheduling turned on. Restart Windows to apply it.".into())
        }
        "nvprofile" => {
            if let Some(reason) = crate::cpu::incompatibility(exe) {
                bail!(reason);
            }
            if !crate::process::run_nvprofile_elevated(exe, root) {
                bail!("The NVIDIA profile was not applied (administrator approval canceled or failed).")
            }
            verify_nvprofile_applied(config, root)?;
            Ok("NVIDIA shader cache profile applied.".into())
        }
        "gpupref" => {
            let native_prog = native_program_target(root);
            let classic_exe = root.join(crate::updater::CLASSIC_ENGINE_NAME);
            let include_classic = classic_exe.is_file()
                || root.join("presets").join("classic-engine").exists();
            let mut targets: Vec<&Path> = vec![native_prog.as_path(), exe];
            if include_classic {
                targets.push(classic_exe.as_path());
            }
            for target in targets {
                if target.as_os_str().is_empty() {
                    continue;
                }
                let status = command("reg.exe")
                    .args(["add", GPU_PREFS_KEY, "/v", &target.to_string_lossy(), "/t", "REG_SZ", "/d", "GpuPreference=2;", "/f"])
                    .status()?;
                if !status.success() {
                    bail!("Windows refused the GPU preference.");
                }
            }
            Ok("Game and engine executables now run on the High performance GPU.".into())
        }
        "shaders" => {
            let Some(dir) = resolve_shader_replace_dir(config, root) else {
                return Ok("No shader-replace folder present (Native DukkanGames Engine shaders active).".into());
            };
            let audit = audit_shader_replace(&dir);
            let mut removed = 0usize;
            for file in &audit.foreign_files {
                fs::remove_file(file)
                    .with_context(|| format!("Removing foreign shader file {}", file.display()))?;
                removed += 1;
            }
            if removed == 0 {
                Ok("shader-replace is already clean.".into())
            } else {
                Ok(format!(
                    "Removed {removed} foreign file(s) from shader-replace."
                ))
            }
        }
        other => bail!("Nothing to apply for {other}"),
    }
}

// ---------------------------------------------------------------------------
// Saves from LarpCity
// ---------------------------------------------------------------------------

const TITLE: &str = "7952987A";

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveSource {
    /// The `data` folder holding `7952987A\saves`.
    pub data_dir: PathBuf,
    pub label: String,
    /// Story save slots (`SARC*`).
    pub slots: usize,
    /// Newest save, seconds since 1970.
    pub newest: u64,
}

/// Returns true when `<data_dir>/7952987A/saves` contains at least one save file.
pub fn has_saved_game_data(data_dir: &Path) -> bool {
    if data_dir.as_os_str().is_empty() {
        return false;
    }
    let saves = data_dir.join(TITLE).join("saves");
    if !saves.is_dir() {
        return false;
    }
    let mut stack = vec![saves];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_file() {
                return true;
            }
            if ft.is_dir() {
                stack.push(entry.path());
            }
        }
    }
    false
}

fn unique_backup_dir(title: &Path, stamp: u128) -> PathBuf {
    let base = title.join(format!("saves-backup-{stamp}"));
    if !base.exists() {
        return base;
    }
    for n in 1u32..10_000 {
        let candidate = title.join(format!("saves-backup-{stamp}-{n}"));
        if !candidate.exists() {
            return candidate;
        }
    }
    title.join(format!("saves-backup-{stamp}-{}", std::process::id()))
}

pub fn parse_xbox_save_manifest(bytes: &[u8]) -> Option<Vec<String>> {
    let mut out = Vec::new();
    let mut rest = bytes;
    while !rest.is_empty() {
        let (len, tail) = rest.split_first_chunk::<4>()?;
        let len = u32::from_le_bytes(*len) as usize;
        out.push(String::from_utf8(tail.get(..len)?.to_vec()).ok()?);
        rest = &tail[len..];
    }
    (out.len() >= 2).then_some(out)
}

pub fn parse_version_dir_num(name: &str) -> Option<u64> {
    let digits = name.strip_prefix('v')?;
    if digits.is_empty() || digits.starts_with('0') || !digits.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveProgressionScore {
    pub valid_story_slots: usize,
    pub max_story_revision: u64,
    pub sum_story_revisions: u64,
    pub total_story_bytes: u64,
    pub max_any_revision: u64,
    pub total_files: usize,
    pub newest_valid_unix: u64,
}

impl SaveProgressionScore {
    fn rank_key(&self) -> (bool, usize, u64, u64, u64, u64, usize, u64) {
        (
            self.valid_story_slots > 0,
            self.valid_story_slots,
            self.max_story_revision,
            self.sum_story_revisions,
            self.newest_valid_unix,
            self.max_any_revision,
            self.total_files,
            self.total_story_bytes,
        )
    }
}

impl PartialOrd for SaveProgressionScore {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for SaveProgressionScore {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.rank_key().cmp(&other.rank_key())
    }
}

struct ValidContainerInfo {
    rev: u64,
    blob0_bytes: u64,
    total_bytes: u64,
    newest_unix: u64,
}

fn mtime_unix(meta: &fs::Metadata) -> u64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs())
}

fn is_sarc_name(name: &str) -> bool {
    name.get(..4).is_some_and(|p| p.eq_ignore_ascii_case("SARC"))
}

fn inspect_container_dir(container_dir: &Path, is_story: bool) -> (Option<ValidContainerInfo>, usize, u64) {
    let Ok(entries) = fs::read_dir(container_dir) else {
        return (None, 0, 0);
    };
    let mut versions: Vec<(u64, PathBuf)> = Vec::new();
    let mut flat_files = 0usize;
    let mut flat_newest = 0u64;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if name_str.starts_with(".tmp-") || name_str.ends_with(".new") {
            continue;
        }
        let path = entry.path();
        let Some(meta) = unlinked_metadata(&path) else {
            continue;
        };
        if meta.is_dir() {
            if let Some(rev) = parse_version_dir_num(&name_str) {
                versions.push((rev, path));
            }
        } else if meta.is_file() {
            flat_files += 1;
            flat_newest = flat_newest.max(mtime_unix(&meta));
        }
    }

    versions.sort_unstable_by(|a, b| b.0.cmp(&a.0));
    for (rev, vdir) in versions {
        let manifest_path = vdir.join("manifest");
        let Some(manifest_meta) = unlinked_metadata(&manifest_path) else {
            continue;
        };
        if !manifest_meta.is_file() {
            continue;
        }
        let Ok(manifest_bytes) = fs::read(&manifest_path) else {
            continue;
        };
        let Some(names) = parse_xbox_save_manifest(&manifest_bytes) else {
            continue;
        };
        let blobs = &names[2..];
        let blobs_path = vdir.join("blobs");
        if fs::symlink_metadata(&blobs_path).is_ok() {
            let Some(blobs_meta) = unlinked_metadata(&blobs_path) else {
                continue;
            };
            if !blobs_meta.is_file() {
                continue;
            }
            let Ok(blobs_bytes) = fs::read(&blobs_path) else {
                continue;
            };
            let Ok(raw_count) = <[u8; 4]>::try_from(blobs_bytes.as_slice()) else {
                continue;
            };
            if u32::from_le_bytes(raw_count) as usize != blobs.len() {
                continue;
            }
        }
        let mut blob0_bytes = 0u64;
        let mut total_bytes = 0u64;
        let mut newest_unix = mtime_unix(&manifest_meta);
        let mut complete = true;
        for b in 0..blobs.len() {
            let blob_path = vdir.join(b.to_string());
            let Some(blob_meta) = unlinked_metadata(&blob_path) else {
                complete = false;
                break;
            };
            if !blob_meta.is_file() {
                complete = false;
                break;
            }
            let len = blob_meta.len();
            if b == 0 {
                blob0_bytes = len;
            }
            total_bytes = total_bytes.saturating_add(len);
            newest_unix = newest_unix.max(mtime_unix(&blob_meta));
        }
        if !complete {
            continue;
        }
        if is_story && (blobs.is_empty() || blob0_bytes == 0) {
            continue;
        }
        let file_count = blobs.len() + 1;
        return (
            Some(ValidContainerInfo {
                rev,
                blob0_bytes,
                total_bytes,
                newest_unix,
            }),
            flat_files + file_count,
            flat_newest.max(newest_unix),
        );
    }

    (None, flat_files, flat_newest)
}

fn score_saves_dir(saves: &Path) -> SaveProgressionScore {
    let mut score = SaveProgressionScore::default();
    if !saves.is_dir() {
        return score;
    }
    let Ok(profiles) = fs::read_dir(saves) else {
        return score;
    };
    for profile in profiles.flatten() {
        let p_name = profile.file_name();
        let p_str = p_name.to_string_lossy();
        if p_str.starts_with(".tmp-") || p_str.ends_with(".new") {
            continue;
        }
        let p_path = profile.path();
        let Some(p_meta) = unlinked_metadata(&p_path) else {
            continue;
        };
        if !p_meta.is_dir() {
            if p_meta.is_file() {
                score.total_files += 1;
            }
            continue;
        }
        let Ok(titles) = fs::read_dir(&p_path) else {
            continue;
        };
        for title in titles.flatten() {
            let t_name = title.file_name();
            let t_str = t_name.to_string_lossy();
            if t_str.starts_with(".tmp-") || t_str.ends_with(".new") {
                continue;
            }
            let t_path = title.path();
            let Some(t_meta) = unlinked_metadata(&t_path) else {
                continue;
            };
            if !t_meta.is_dir() {
                if t_meta.is_file() {
                    score.total_files += 1;
                }
                continue;
            }
            // Flat legacy layout: <xuid>/SARC*/* (no <scid> nesting)
            if is_sarc_name(&t_str) {
                let (valid, files, newest) = inspect_container_dir(&t_path, true);
                score.total_files += files;
                if let Some(info) = valid {
                    score.valid_story_slots += 1;
                    score.max_story_revision = score.max_story_revision.max(info.rev);
                    score.sum_story_revisions = score.sum_story_revisions.saturating_add(info.rev);
                    score.max_any_revision = score.max_any_revision.max(info.rev);
                    score.total_story_bytes = score.total_story_bytes.saturating_add(info.total_bytes);
                    score.newest_valid_unix = score.newest_valid_unix.max(info.newest_unix);
                } else if files > 0 {
                    score.newest_valid_unix = score.newest_valid_unix.max(newest);
                }
                continue;
            }
            let Ok(containers) = fs::read_dir(&t_path) else {
                continue;
            };
            for container in containers.flatten() {
                let c_name = container.file_name();
                let c_str = c_name.to_string_lossy();
                if c_str.starts_with(".tmp-") || c_str.ends_with(".new") {
                    continue;
                }
                let c_path = container.path();
                let Some(c_meta) = unlinked_metadata(&c_path) else {
                    continue;
                };
                if !c_meta.is_dir() {
                    if c_meta.is_file() {
                        score.total_files += 1;
                    }
                    continue;
                }
                let is_story = is_sarc_name(&c_str);
                let (valid, files, newest) = inspect_container_dir(&c_path, is_story);
                score.total_files += files;
                if let Some(info) = valid {
                    score.max_any_revision = score.max_any_revision.max(info.rev);
                    score.newest_valid_unix = score.newest_valid_unix.max(info.newest_unix);
                    if is_story {
                        score.valid_story_slots += 1;
                        score.max_story_revision = score.max_story_revision.max(info.rev);
                        score.sum_story_revisions = score.sum_story_revisions.saturating_add(info.rev);
                        score.total_story_bytes = score.total_story_bytes.saturating_add(info.total_bytes);
                    }
                } else if files > 0 && is_story {
                    score.newest_valid_unix = score.newest_valid_unix.max(newest);
                }
            }
        }
    }
    score
}

pub fn score_save_data_dir(data_dir: &Path) -> SaveProgressionScore {
    if data_dir.as_os_str().is_empty() {
        return SaveProgressionScore::default();
    }
    score_saves_dir(&data_dir.join(TITLE).join("saves"))
}

#[allow(dead_code)]
pub fn has_story_saves(data_dir: &Path) -> bool {
    score_save_data_dir(data_dir).valid_story_slots > 0
}

fn story_slots(saves: &Path) -> (usize, u64) {
    let score = score_saves_dir(saves);
    if score.valid_story_slots > 0 {
        return (score.valid_story_slots, score.newest_valid_unix);
    }
    // Fallback for legacy flat SARC* folders without versioned manifest+blobs
    let mut slots = 0;
    let mut newest = 0;
    let Ok(profiles) = fs::read_dir(saves) else { return (0, 0) };
    for profile in profiles.flatten() {
        let Ok(titles) = fs::read_dir(profile.path()) else { continue };
        for title in titles.flatten() {
            let Ok(items) = fs::read_dir(title.path()) else { continue };
            for item in items.flatten() {
                if is_sarc_name(&item.file_name().to_string_lossy()) {
                    slots += 1;
                    let time = item
                        .metadata()
                        .ok()
                        .map_or(0, |m| mtime_unix(&m));
                    newest = newest.max(time);
                }
            }
        }
    }
    (slots, newest)
}

/// LarpCity's data folders: `%LOCALAPPDATA%\larp\data`, `%APPDATA%\com.dukkangames.port\data`,
/// `%LOCALAPPDATA%\DukkanGames\Port\data`, sibling folders under `<install_root>`, the folders
/// previous launchers keep beside `larp.exe` under `%LOCALAPPDATA%` (two levels), and `extra`.
/// DukkanGames Port's own `current` is left out.
pub fn find_saves(current: &Path, extra: Option<&Path>) -> Vec<SaveSource> {
    let app_data = std::env::var_os("APPDATA").map(PathBuf::from);
    let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    find_saves_with_roots(current, extra, app_data.as_deref(), local.as_deref())
}

fn find_saves_with_roots(
    current: &Path,
    extra: Option<&Path>,
    app_data: Option<&Path>,
    local: Option<&Path>,
) -> Vec<SaveSource> {
    let mut candidates: Vec<(PathBuf, String)> = Vec::new();
    if let Some(app_data) = app_data {
        candidates.push((
            app_data.join("com.dukkangames.port").join("data"),
            "DukkanGames Port profile (Roaming)".into(),
        ));
    }
    if let Some(local) = local {
        candidates.push((
            local.join("DukkanGames").join("Port").join("data"),
            "DukkanGames Port profile (Local)".into(),
        ));
        candidates.push((
            local.join("com.dukkangames.port").join("data"),
            "DukkanGames Port profile".into(),
        ));
        candidates.push((local.join("larp").join("data"), "Legacy saves (AppData)".into()));
        for entry in fs::read_dir(local).into_iter().flatten().flatten() {
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            if !(name.contains("larp") || name.contains("americas") || name.contains("gta") || name.contains("dukkan")) {
                continue;
            }
            candidates.push((entry.path().join("data"), entry.file_name().to_string_lossy().into_owned()));
            for sub in fs::read_dir(entry.path()).into_iter().flatten().flatten() {
                candidates.push((sub.path().join("data"), entry.file_name().to_string_lossy().into_owned()));
                for deeper in fs::read_dir(sub.path()).into_iter().flatten().flatten() {
                    candidates.push((deeper.path().join("data"), entry.file_name().to_string_lossy().into_owned()));
                }
            }
        }
    }
    if let Some(install_root) = current.parent() {
        candidates.push((install_root.join("data"), "Port install folder".into()));
        if let Some(gta_root) = install_root.parent() {
            candidates.push((gta_root.join("Game Files").join("data"), "Game Files folder".into()));
            for sibling in fs::read_dir(gta_root).into_iter().flatten().flatten() {
                let name = sibling.file_name().to_string_lossy().to_ascii_lowercase();
                if name.contains("port") || name.contains("dukkan") || name.contains("vodka") || name.contains("larp") || name.contains("game") {
                    candidates.push((
                        sibling.path().join("data"),
                        sibling.file_name().to_string_lossy().into_owned(),
                    ));
                }
            }
        }
    }
    if let Some(extra) = extra {
        let label = "Chosen folder".to_owned();
        candidates.push((extra.to_owned(), label.clone()));
        candidates.push((extra.join("data"), label));
    }
    let current = fs::canonicalize(current).unwrap_or_else(|_| current.to_owned());
    let mut found: Vec<SaveSource> = Vec::new();
    for (dir, label) in candidates {
        let saves = dir.join(TITLE).join("saves");
        if !saves.is_dir() {
            continue;
        }
        let canonical = fs::canonicalize(&dir).unwrap_or_else(|_| dir.clone());
        if canonical == current || found.iter().any(|f| fs::canonicalize(&f.data_dir).ok().as_ref() == Some(&canonical)) {
            continue;
        }
        let (slots, newest) = story_slots(&saves);
        if slots > 0 {
            found.push(SaveSource { data_dir: dir, label, slots, newest });
        }
    }
    found.sort_by(|a, b| {
        let sa = score_save_data_dir(&a.data_dir);
        let sb = score_save_data_dir(&b.data_dir);
        sb.cmp(&sa).then_with(|| b.newest.cmp(&a.newest))
    });
    found
}

fn copy_tree(from: &Path, to: &Path) -> Result<u64> {
    crate::saves::copy_tree_checked(from, to)
}

/// Copies the saves of `source` (a `data` folder) into DukkanGames Port's `data_dir`,
/// after moving existing saves to `saves-backup-<time>` beside them safely via staging.
pub fn import_saves(source: &Path, data_dir: &Path) -> Result<String> {
    crate::native::check_playing_lock(data_dir)?;
    let canon_source = fs::canonicalize(source).unwrap_or_else(|_| source.to_owned());
    let canon_dest = fs::canonicalize(data_dir).unwrap_or_else(|_| data_dir.to_owned());
    anyhow::ensure!(
        canon_source != canon_dest,
        "Choose a different folder than DukkanGames Port's own data directory"
    );
    let from = source.join(TITLE).join("saves");
    if !from.is_dir() {
        bail!("No saves in {}", source.display());
    }
    let title = data_dir.join(TITLE);
    fs::create_dir_all(&title)?;
    let to = title.join("saves");
    let stamp = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    let staged = title.join(format!("saves-staging-{stamp}"));
    if staged.exists() {
        let _ = fs::remove_dir_all(&staged);
    }
    let copied = match copy_tree(&from, &staged) {
        Ok(n) => n,
        Err(err) => {
            let _ = fs::remove_dir_all(&staged);
            return Err(err).context("Copying the saves");
        }
    };
    let mut note = String::new();
    let mut backup_path: Option<PathBuf> = None;
    if to.exists() {
        let backup = unique_backup_dir(&title, stamp);
        if let Err(err) = fs::rename(&to, &backup) {
            let _ = fs::remove_dir_all(&staged);
            return Err(err).with_context(|| format!("Backing up {}", to.display()));
        }
        note = format!(" Your previous DukkanGames Port saves were kept in {}.", backup.display());
        backup_path = Some(backup);
    }
    if let Err(err) = fs::rename(&staged, &to) {
        let _ = fs::remove_dir_all(&staged);
        if let Some(backup) = backup_path {
            if let Err(rb_err) = fs::rename(&backup, &to) {
                return Err(anyhow::anyhow!(
                    "Installing imported saves failed ({err}); rollback also failed ({rb_err}). Original saves remain at {}",
                    backup.display()
                ));
            }
        }
        return Err(err).context("Installing imported saves");
    }
    Ok(format!("Imported {copied} save files.{note}"))
}

fn collect_zip_save_entries(
    prefix: &str,
    root: &Path,
    dir: &Path,
    out: &mut Vec<(String, PathBuf)>,
) -> Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if name_str.starts_with(".tmp-") || name_str.ends_with(".new") {
            continue;
        }
        let path = entry.path();
        let Some(meta) = unlinked_metadata(&path) else {
            continue;
        };
        if meta.is_dir() {
            collect_zip_save_entries(prefix, root, &path, out)?;
        } else if meta.is_file() {
            let rel = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            out.push((format!("{prefix}/{rel}"), path));
        }
    }
    Ok(())
}

fn has_dir_files(dir: &Path) -> bool {
    let Some(meta) = unlinked_metadata(dir) else {
        return false;
    };
    if !meta.is_dir() {
        return false;
    }
    let mut stack = vec![dir.to_path_buf()];
    while let Some(cur) = stack.pop() {
        let Ok(entries) = fs::read_dir(&cur) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Some(m) = unlinked_metadata(&path) else {
                continue;
            };
            if m.is_file() {
                return true;
            }
            if m.is_dir() {
                stack.push(path);
            }
        }
    }
    false
}

fn has_backup_worthy_game_data(data_dir: &Path) -> bool {
    if data_dir.as_os_str().is_empty() {
        return false;
    }
    let title = data_dir.join(TITLE);
    has_dir_files(&title.join("saves"))
        || has_dir_files(&title.join("save-profiles"))
        || has_dir_files(&title.join("storage"))
}

fn write_zip_entries_file(files: &[(String, PathBuf)], dest_zip: &Path) -> Result<usize> {
    if files.is_empty() {
        bail!("No saved game files were found to back up.");
    }
    let mut sorted = files.to_vec();
    sorted.sort_by(|a, b| a.0.cmp(&b.0));

    let parent = dest_zip
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;
    let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
    {
        let mut writer = zip::ZipWriter::new(&mut tmp);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        for (arc_name, src_path) in &sorted {
            writer.start_file(arc_name, options)?;
            let mut src = fs::File::open(src_path)?;
            std::io::copy(&mut src, &mut writer)?;
        }
        writer.finish()?;
    }
    tmp.as_file().sync_all()?;
    tmp.persist(dest_zip)
        .map_err(|e| e.error)
        .with_context(|| format!("Saving backup archive to {}", dest_zip.display()))?;
    Ok(sorted.len())
}

fn write_saves_zip_file(saves_dir: &Path, dest_zip: &Path) -> Result<usize> {
    let mut files = Vec::new();
    collect_zip_save_entries("saves", saves_dir, saves_dir, &mut files)?;
    write_zip_entries_file(&files, dest_zip)
}

fn write_pre_update_backup_zip_file(title_dir: &Path, dest_zip: &Path) -> Result<usize> {
    let mut files = Vec::new();
    for subdir in ["saves", "save-profiles", "storage"] {
        let dir = title_dir.join(subdir);
        if unlinked_metadata(&dir).is_some_and(|m| m.is_dir()) {
            collect_zip_save_entries(subdir, &dir, &dir, &mut files)?;
        }
    }
    write_zip_entries_file(&files, dest_zip)
}

fn retain_recent_auto_backups(dir: &Path, keep: usize) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut autos: Vec<(u128, String, PathBuf)> = entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            if !(name.starts_with("pre-update-") && name.ends_with(".zip")) {
                return None;
            }
            let meta = entry.metadata().ok()?;
            if !meta.is_file() {
                return None;
            }
            let modified = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_nanos());
            Some((modified, name, entry.path()))
        })
        .collect();
    if autos.len() <= keep {
        return;
    }
    autos.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    for (_, _, old_path) in autos.into_iter().skip(keep) {
        let _ = fs::remove_file(old_path);
    }
}

pub(crate) fn default_pre_update_backup_mirror() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .map(|base| base.join("DukkanGames").join("Port").join("save-backups"))
}

pub fn persistent_appdata_data_dir() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .map(|base| base.join("DukkanGames").join("Port").join("data"))
}

pub fn default_saves_vault_dir() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .map(|base| base.join("DukkanGames").join("Port").join("SavesVault").join("latest"))
}

fn saves_vault_disabled() -> bool {
    std::env::var_os("LARP_DATA_DIR").is_some_and(|v| !v.is_empty())
        || std::env::var_os("LARP_DISABLE_SAVES_VAULT")
            .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"))
}

fn sync_saves_tree_newer(from: &Path, to: &Path) -> Result<usize> {
    fs::create_dir_all(to)?;
    let mut copied = 0usize;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if name_str.starts_with(".tmp-") {
            continue;
        }
        let src_path = entry.path();
        let Some(src_meta) = unlinked_metadata(&src_path) else {
            continue;
        };
        let target = to.join(&name);
        if src_meta.is_dir() {
            copied += sync_saves_tree_newer(&src_path, &target)?;
        } else if src_meta.is_file() {
            let needs_copy = match fs::metadata(&target) {
                Ok(dst_meta) if dst_meta.is_file() => {
                    if dst_meta.len() != src_meta.len() {
                        true
                    } else {
                        match (src_meta.modified().ok(), dst_meta.modified().ok()) {
                            (Some(s), Some(d)) => s > d,
                            _ => false,
                        }
                    }
                }
                _ => true,
            };
            if needs_copy {
                let mut staged = tempfile::NamedTempFile::new_in(to)?;
                let mut src = fs::File::open(&src_path)?;
                std::io::copy(&mut src, &mut staged)?;
                staged.as_file().sync_all()?;
                staged
                    .persist(&target)
                    .map_err(|e| e.error)
                    .with_context(|| format!("Syncing save file {}", target.display()))?;
                copied += 1;
            }
        }
    }
    Ok(copied)
}

fn should_skip_vault_container_overwrite(src_container: &Path, dst_container: &Path, is_story: bool) -> bool {
    let (Some(dst_info), _, _) = inspect_container_dir(dst_container, is_story) else {
        return false;
    };
    let (Some(src_info), _, _) = inspect_container_dir(src_container, is_story) else {
        return true;
    };
    if dst_info.rev > src_info.rev {
        return true;
    }
    if dst_info.rev == src_info.rev && dst_info.newest_unix > src_info.newest_unix {
        return true;
    }
    if is_story && dst_info.rev == src_info.rev && dst_info.blob0_bytes > src_info.blob0_bytes {
        return true;
    }
    false
}

fn collect_valid_containers(
    saves_dir: &Path,
) -> std::collections::BTreeMap<(String, String, String), ValidContainerInfo> {
    let mut out = std::collections::BTreeMap::new();
    if !saves_dir.is_dir() {
        return out;
    }
    let Ok(profiles) = fs::read_dir(saves_dir) else {
        return out;
    };
    for profile in profiles.flatten() {
        let p_name = profile.file_name();
        let p_str = p_name.to_string_lossy();
        if p_str.starts_with(".tmp-") || p_str.ends_with(".new") {
            continue;
        }
        let p_path = profile.path();
        if !unlinked_metadata(&p_path).is_some_and(|m| m.is_dir()) {
            continue;
        }
        let Ok(titles) = fs::read_dir(&p_path) else {
            continue;
        };
        let p_key = p_str.to_ascii_lowercase();
        for title in titles.flatten() {
            let t_name = title.file_name();
            let t_str = t_name.to_string_lossy();
            if t_str.starts_with(".tmp-") || t_str.ends_with(".new") {
                continue;
            }
            let t_path = title.path();
            if !unlinked_metadata(&t_path).is_some_and(|m| m.is_dir()) {
                continue;
            }
            if is_sarc_name(&t_str) {
                let (valid, _, _) = inspect_container_dir(&t_path, true);
                if let Some(info) = valid {
                    out.insert((p_key.clone(), String::new(), t_str.to_ascii_lowercase()), info);
                }
                continue;
            }
            let Ok(containers) = fs::read_dir(&t_path) else {
                continue;
            };
            let t_key = t_str.to_ascii_lowercase();
            for container in containers.flatten() {
                let c_name = container.file_name();
                let c_str = c_name.to_string_lossy();
                if c_str.starts_with(".tmp-") || c_str.ends_with(".new") {
                    continue;
                }
                let c_path = container.path();
                if !unlinked_metadata(&c_path).is_some_and(|m| m.is_dir()) {
                    continue;
                }
                let is_story = is_sarc_name(&c_str);
                let (valid, _, _) = inspect_container_dir(&c_path, is_story);
                if let Some(info) = valid {
                    out.insert((p_key.clone(), t_key.clone(), c_str.to_ascii_lowercase()), info);
                }
            }
        }
    }
    out
}

fn candidate_regresses_active_container(cand_saves: &Path, active_saves: &Path) -> bool {
    let active_containers = collect_valid_containers(active_saves);
    if active_containers.is_empty() {
        return false;
    }
    let cand_containers = collect_valid_containers(cand_saves);
    for (key, active_info) in &active_containers {
        match cand_containers.get(key) {
            None => {
                if key.2.starts_with("sarc") {
                    return true;
                }
            }
            Some(cand_info) => {
                if cand_info.rev < active_info.rev
                    || (cand_info.rev == active_info.rev && cand_info.newest_unix < active_info.newest_unix)
                {
                    return true;
                }
            }
        }
    }
    false
}

/// Mirrors `<active_data_dir>/7952987A/saves` safely (additive, progression-guarded & newer-only)
/// into `vault_root` so customer progress survives game deletions, reinstalls, or folder moves.
/// Disabled when `save-profiles/` is active (`P0-2`) or while the game holds its `playing` lock.
pub fn sync_saves_to_vault_with(active_data_dir: &Path, vault_root: Option<&Path>) -> Result<usize> {
    if active_data_dir.as_os_str().is_empty()
        || crate::saves::has_active_save_profiles(active_data_dir)
        || crate::native::check_playing_lock(active_data_dir).is_err()
        || !has_saved_game_data(active_data_dir)
    {
        return Ok(0);
    }
    let Some(vault) = vault_root else {
        return Ok(0);
    };
    let canon_src = fs::canonicalize(active_data_dir).unwrap_or_else(|_| active_data_dir.to_path_buf());
    let canon_vault = fs::canonicalize(vault).unwrap_or_else(|_| vault.to_path_buf());
    if canon_src == canon_vault {
        return Ok(0);
    }
    let active_score = score_save_data_dir(active_data_dir);
    let vault_score = score_save_data_dir(vault);
    if vault_score.valid_story_slots > 0 && active_score.valid_story_slots == 0 {
        return Ok(0);
    }
    let src_saves = active_data_dir.join(TITLE).join("saves");
    let dst_saves = vault.join(TITLE).join("saves");
    fs::create_dir_all(&dst_saves)?;
    let mut copied = 0usize;
    for profile in fs::read_dir(&src_saves)? {
        let profile = profile?;
        let p_name = profile.file_name();
        let p_str = p_name.to_string_lossy();
        if p_str.starts_with(".tmp-") || p_str.ends_with(".new") {
            continue;
        }
        let p_src = profile.path();
        let Some(p_meta) = unlinked_metadata(&p_src) else {
            continue;
        };
        let p_dst = dst_saves.join(&p_name);
        if !p_meta.is_dir() {
            if p_meta.is_file() {
                copied += sync_saves_tree_newer(&src_saves, &dst_saves)?;
                break;
            }
            continue;
        }
        for title in fs::read_dir(&p_src)? {
            let title = title?;
            let t_name = title.file_name();
            let t_str = t_name.to_string_lossy();
            if t_str.starts_with(".tmp-") || t_str.ends_with(".new") {
                continue;
            }
            let t_src = title.path();
            let Some(t_meta) = unlinked_metadata(&t_src) else {
                continue;
            };
            let t_dst = p_dst.join(&t_name);
            if !t_meta.is_dir() {
                continue;
            }
            if is_sarc_name(&t_str) {
                if should_skip_vault_container_overwrite(&t_src, &t_dst, true) {
                    continue;
                }
                copied += sync_saves_tree_newer(&t_src, &t_dst)?;
                continue;
            }
            for container in fs::read_dir(&t_src)? {
                let container = container?;
                let c_name = container.file_name();
                let c_str = c_name.to_string_lossy();
                if c_str.starts_with(".tmp-") || c_str.ends_with(".new") {
                    continue;
                }
                let c_src = container.path();
                let Some(c_meta) = unlinked_metadata(&c_src) else {
                    continue;
                };
                if !c_meta.is_dir() {
                    continue;
                }
                let c_dst = t_dst.join(&c_name);
                let is_story = is_sarc_name(&c_str);
                if should_skip_vault_container_overwrite(&c_src, &c_dst, is_story) {
                    continue;
                }
                copied += sync_saves_tree_newer(&c_src, &c_dst)?;
            }
        }
    }
    Ok(copied)
}

pub fn sync_saves_to_vault(active_data_dir: &Path) -> Result<usize> {
    if saves_vault_disabled()
        || crate::saves::has_active_save_profiles(active_data_dir)
        || crate::native::check_playing_lock(active_data_dir).is_err()
    {
        return Ok(0);
    }
    sync_saves_to_vault_with(active_data_dir, default_saves_vault_dir().as_deref())
}

pub fn discover_all_save_candidates_with_roots(
    active_data_dir: &Path,
    extra_sources: &[PathBuf],
    vault_root: Option<&Path>,
    app_data: Option<&Path>,
    local: Option<&Path>,
) -> Vec<PathBuf> {
    let active_canon = fs::canonicalize(active_data_dir).unwrap_or_else(|_| active_data_dir.to_path_buf());
    let mut raw: Vec<PathBuf> = Vec::new();
    if let Some(vault) = vault_root {
        raw.push(vault.to_path_buf());
    }
    if let Some(app_data) = app_data {
        raw.push(app_data.join("com.dukkangames.port").join("data"));
    }
    if let Some(local) = local {
        raw.push(local.join("DukkanGames").join("Port").join("data"));
        raw.push(local.join("com.dukkangames.port").join("data"));
        raw.push(local.join("larp").join("data"));
    }
    for src in find_saves_with_roots(active_data_dir, None, app_data, local) {
        raw.push(src.data_dir);
    }
    raw.extend(extra_sources.iter().cloned());

    let mut seen: Vec<PathBuf> = Vec::new();
    let mut out: Vec<PathBuf> = Vec::new();
    for cand in raw {
        if cand.as_os_str().is_empty() {
            continue;
        }
        let canon = fs::canonicalize(&cand).unwrap_or_else(|_| cand.clone());
        if canon == active_canon || seen.iter().any(|s| s == &canon) {
            continue;
        }
        seen.push(canon);
        out.push(cand);
    }
    out
}

/// Automatically recovers saves into `active_data_dir` from `vault_root` or any discovered
/// higher-progression save source. Never downgrades or loses existing active saves: any displaced
/// active `<data_dir>/7952987A/saves` directory is renamed to `saves-backup-<stamp>` first.
pub fn auto_recover_saves_from_vault_with(
    active_data_dir: &Path,
    extra_sources: &[PathBuf],
    vault_root: Option<&Path>,
) -> Result<usize> {
    let app_data = std::env::var_os("APPDATA").map(PathBuf::from);
    let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    auto_recover_saves_from_vault_in(
        active_data_dir,
        extra_sources,
        vault_root,
        app_data.as_deref(),
        local.as_deref(),
    )
}

fn auto_recover_saves_from_vault_in(
    active_data_dir: &Path,
    extra_sources: &[PathBuf],
    vault_root: Option<&Path>,
    app_data: Option<&Path>,
    local: Option<&Path>,
) -> Result<usize> {
    if active_data_dir.as_os_str().is_empty()
        || crate::saves::has_active_save_profiles(active_data_dir)
        || crate::native::check_playing_lock(active_data_dir).is_err()
    {
        return Ok(0);
    }
    let active_score = score_save_data_dir(active_data_dir);
    let active_has_data = has_saved_game_data(active_data_dir);
    let candidates = discover_all_save_candidates_with_roots(
        active_data_dir,
        extra_sources,
        vault_root,
        app_data,
        local,
    );

    let active_saves = active_data_dir.join(TITLE).join("saves");
    let mut best: Option<(SaveProgressionScore, PathBuf)> = None;
    for cand in candidates {
        if !has_saved_game_data(&cand) {
            continue;
        }
        if active_score.valid_story_slots > 0
            && candidate_regresses_active_container(&cand.join(TITLE).join("saves"), &active_saves)
        {
            continue;
        }
        let cand_score = score_save_data_dir(&cand);
        if best.as_ref().is_none_or(|(best_score, _)| cand_score > *best_score) {
            best = Some((cand_score, cand));
        }
    }

    let Some((best_score, source_root)) = best else {
        return Ok(0);
    };
    let should_recover = best_score > active_score
        && (best_score.valid_story_slots > 0 || !active_has_data);
    if !should_recover {
        return Ok(0);
    }

    let from = source_root.join(TITLE).join("saves");
    let title = active_data_dir.join(TITLE);
    fs::create_dir_all(&title)?;
    let to = title.join("saves");
    let stamp = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    let staged = title.join(format!("saves-recover-{stamp}"));
    if staged.exists() {
        let _ = fs::remove_dir_all(&staged);
    }
    let copied = match copy_tree(&from, &staged) {
        Ok(n) => n as usize,
        Err(err) => {
            let _ = fs::remove_dir_all(&staged);
            return Err(err).context("Recovering saves from Windows Save Vault");
        }
    };
    let mut backup_path: Option<PathBuf> = None;
    if to.exists() {
        let backup = unique_backup_dir(&title, stamp);
        if let Err(err) = fs::rename(&to, &backup) {
            let _ = fs::remove_dir_all(&staged);
            return Err(err).with_context(|| format!("Backing up {}", to.display()));
        }
        backup_path = Some(backup);
    }
    if let Err(err) = fs::rename(&staged, &to) {
        let _ = fs::remove_dir_all(&staged);
        if let Some(backup) = backup_path {
            if let Err(rb_err) = fs::rename(&backup, &to) {
                return Err(anyhow::anyhow!(
                    "Activating recovered saves failed ({err}); rollback also failed ({rb_err}). Original saves remain at {}",
                    backup.display()
                ));
            }
        }
        return Err(err).context("Activating recovered saves");
    }
    Ok(copied)
}

pub fn auto_recover_saves_from_vault(active_data_dir: &Path, extra_sources: &[PathBuf]) -> Result<usize> {
    if saves_vault_disabled()
        || crate::saves::has_active_save_profiles(active_data_dir)
        || crate::native::check_playing_lock(active_data_dir).is_err()
    {
        return Ok(0);
    }
    let mut all_sources = Vec::with_capacity(extra_sources.len() + 1);
    if let Some(appdata) = persistent_appdata_data_dir() {
        all_sources.push(appdata);
    }
    all_sources.extend(extra_sources.iter().cloned());
    auto_recover_saves_from_vault_with(active_data_dir, &all_sources, default_saves_vault_dir().as_deref())
}

fn unique_auto_backup_zip_path(dir: &Path, version_tag: &str, stamp: u128) -> PathBuf {
    let clean_ver: String = version_tag
        .trim()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '-'
            }
        })
        .take(32)
        .collect();
    let ver = if clean_ver.is_empty() { "update" } else { clean_ver.as_str() };
    let first = dir.join(format!("pre-update-v{ver}-{stamp}.zip"));
    if !first.exists() {
        return first;
    }
    for n in 1u32..10_000 {
        let candidate = dir.join(format!("pre-update-v{ver}-{stamp}-{n}.zip"));
        if !candidate.exists() {
            return candidate;
        }
    }
    dir.join(format!("pre-update-v{ver}-{stamp}-{}.zip", std::process::id()))
}

pub fn backup_saves_before_update_with_mirror(
    version: &str,
    candidate_dirs: &[PathBuf],
    mirror_root: Option<&Path>,
) -> Result<Vec<PathBuf>> {
    let mut seen: Vec<PathBuf> = Vec::new();
    let mut created: Vec<PathBuf> = Vec::new();
    let stamp = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());

    for raw in candidate_dirs {
        if raw.as_os_str().is_empty() || !has_backup_worthy_game_data(raw) {
            continue;
        }
        let canon = fs::canonicalize(raw).unwrap_or_else(|_| raw.clone());
        if seen.iter().any(|existing| existing == &canon) {
            continue;
        }
        seen.push(canon);

        let title_dir = raw.join(TITLE);
        let local_backup_dir = title_dir.join("save-backups");
        let local_zip = unique_auto_backup_zip_path(&local_backup_dir, version, stamp);
        let count = write_pre_update_backup_zip_file(&title_dir, &local_zip)?;
        if count == 0 {
            continue;
        }
        retain_recent_auto_backups(&local_backup_dir, 5);
        created.push(local_zip.clone());

        if let Some(mirror_dir) = mirror_root {
            let mirror_canon = fs::canonicalize(mirror_dir).ok();
            let local_canon = fs::canonicalize(&local_backup_dir).ok();
            if mirror_canon.is_none() || mirror_canon != local_canon {
                let mirror_zip = unique_auto_backup_zip_path(mirror_dir, version, stamp);
                fs::create_dir_all(mirror_dir)?;
                let tmp = tempfile::NamedTempFile::new_in(mirror_dir)?;
                let mut src = fs::File::open(&local_zip)?;
                let mut dst = tmp;
                std::io::copy(&mut src, &mut dst)?;
                dst.as_file().sync_all()?;
                dst.persist(&mirror_zip)
                    .map_err(|e| e.error)
                    .with_context(|| format!("Writing mirror save backup {}", mirror_zip.display()))?;
                retain_recent_auto_backups(mirror_dir, 5);
                created.push(mirror_zip);
            }
        }
    }
    Ok(created)
}

/// Snapshot any active saves in `candidate_dirs` before updating DukkanGames Port, writing a
/// verified archive beside the saves and a mirror copy in `%LOCALAPPDATA%\DukkanGames\Port\save-backups`.
pub fn backup_saves_before_update(version: &str, candidate_dirs: &[PathBuf]) -> Result<Vec<PathBuf>> {
    let mirror = default_pre_update_backup_mirror();
    backup_saves_before_update_with_mirror(version, candidate_dirs, mirror.as_deref())
}

/// Packages `<data_dir>/<TITLE>/saves` into a compressed `.zip` backup written atomically.
pub fn backup_saves_zip(data_dir: &Path, dest_zip: &Path) -> Result<String> {
    let saves_dir = data_dir.join(TITLE).join("saves");
    if !saves_dir.is_dir() {
        bail!("No saved game files were found to back up.");
    }
    let count = write_saves_zip_file(&saves_dir, dest_zip)?;
    Ok(format!(
        "Backed up {} save files to {}.",
        count,
        dest_zip.display()
    ))
}

/// Validates and restores a DukkanGames Port saves `.zip` archive into `<data_dir>/<TITLE>/saves`,
/// preserving existing saves as `saves-backup-<timestamp>`.
pub fn restore_saves_zip(src_zip: &Path, data_dir: &Path) -> Result<String> {
    use std::io::Read;

    crate::native::check_playing_lock(data_dir)?;

    const MAX_RESTORE_FILES: usize = 5000;
    const MAX_RESTORE_BYTES: u64 = 256 * 1024 * 1024;

    let file = fs::File::open(src_zip)
        .with_context(|| format!("Opening backup archive {}", src_zip.display()))?;
    let mut archive = zip::ZipArchive::new(file)
        .with_context(|| format!("Reading ZIP archive {}", src_zip.display()))?;

    let title = data_dir.join(TITLE);
    fs::create_dir_all(&title)?;
    let stamp = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    let staged = title.join(format!("saves-staging-{stamp}"));
    if staged.exists() {
        let _ = fs::remove_dir_all(&staged);
    }
    fs::create_dir_all(&staged)?;

    let mut restored_files = 0usize;
    let mut total_bytes = 0u64;
    let extract_res = (|| -> Result<()> {
        for i in 0..archive.len() {
            let mut entry = archive.by_index(i)?;
            if entry.is_dir() {
                continue;
            }
            let Some(enclosed) = entry.enclosed_name().map(|p| p.to_path_buf()) else {
                bail!("Save backup contains an invalid path");
            };
            let rel = match enclosed.strip_prefix("saves") {
                Ok(stripped) if !stripped.as_os_str().is_empty() => stripped.to_path_buf(),
                _ => enclosed,
            };
            if rel.as_os_str().is_empty() {
                continue;
            }
            restored_files += 1;
            anyhow::ensure!(
                restored_files <= MAX_RESTORE_FILES,
                "Save backup contains too many files"
            );
            total_bytes = total_bytes.saturating_add(entry.size());
            anyhow::ensure!(
                total_bytes <= MAX_RESTORE_BYTES,
                "Save backup exceeds 256 MB uncompressed safety limit"
            );

            let out_path = staged.join(&rel);
            if let Some(p) = out_path.parent() {
                fs::create_dir_all(p)?;
            }
            let mut out = fs::File::create(&out_path)?;
            let mut limited = (&mut entry).take(MAX_RESTORE_BYTES + 1);
            let written = std::io::copy(&mut limited, &mut out)?;
            anyhow::ensure!(
                written <= MAX_RESTORE_BYTES,
                "Save backup entry exceeded size guard"
            );
        }
        anyhow::ensure!(restored_files > 0, "No save files were found inside that ZIP.");
        Ok(())
    })();

    if let Err(err) = extract_res {
        let _ = fs::remove_dir_all(&staged);
        return Err(err);
    }

    let to = title.join("saves");
    let mut note = String::new();
    let mut backup_path: Option<PathBuf> = None;
    if to.exists() {
        let backup = unique_backup_dir(&title, stamp);
        if let Err(err) = fs::rename(&to, &backup) {
            let _ = fs::remove_dir_all(&staged);
            return Err(err).with_context(|| format!("Backing up {}", to.display()));
        }
        note = format!(" Previous saves were kept in {}.", backup.display());
        backup_path = Some(backup);
    }
    if let Err(err) = fs::rename(&staged, &to) {
        let _ = fs::remove_dir_all(&staged);
        if let Some(backup) = backup_path {
            if let Err(rb_err) = fs::rename(&backup, &to) {
                return Err(anyhow::anyhow!(
                    "Installing restored saves failed ({err}); rollback also failed ({rb_err}). Original saves remain at {}",
                    backup.display()
                ));
            }
        }
        return Err(err).context("Installing restored saves");
    }
    Ok(format!("Restored {restored_files} save files.{note}"))
}

const GAME_ROOT_NAMES: &[&str] = &[
    "GTA 6",
    "GTA VI",
    "Grand Theft Auto VI",
    "Games",
    "DukkanGames",
    "Dukkan",
    "Game Files",
];

const GAME_SUBFOLDER_NAMES: &[&str] = &[
    "Game Files",
    "GTA 6",
    "GTA VI",
    "Grand Theft Auto VI",
];

fn is_valid_game_dir(dir: &Path) -> bool {
    !dir.as_os_str().is_empty() && dir.join(crate::config::GAME_EXE).is_file()
}

fn consider_game_candidate(candidate: &Path, best_stub: &mut Option<PathBuf>) -> Option<PathBuf> {
    if !is_valid_game_dir(candidate) {
        return None;
    }
    if candidate.join("appdata0.rpf").is_file() {
        return Some(candidate.to_path_buf());
    }
    if best_stub.is_none() {
        *best_stub = Some(candidate.to_path_buf());
    }
    None
}

fn scan_named_tree(root: &Path, best_stub: &mut Option<PathBuf>) -> Option<PathBuf> {
    if let Some(full) = consider_game_candidate(root, best_stub) {
        return Some(full);
    }
    for name in GAME_ROOT_NAMES {
        let level1 = root.join(name);
        if let Some(full) = consider_game_candidate(&level1, best_stub) {
            return Some(full);
        }
        if let Ok(entries) = fs::read_dir(&level1) {
            for entry in entries.flatten() {
                let child = entry.path();
                if child.is_dir() {
                    if let Some(full) = consider_game_candidate(&child, best_stub) {
                        return Some(full);
                    }
                }
            }
        }
    }
    None
}

#[cfg(windows)]
fn fixed_drive_roots() -> Vec<PathBuf> {
    use windows::Win32::Storage::FileSystem::GetDriveTypeW;
    use windows::core::PCWSTR;

    let mut roots = Vec::new();
    for letter in b'A'..=b'Z' {
        let wide = [u16::from(letter), u16::from(b':'), u16::from(b'\\'), 0];
        // SAFETY: `wide` is a valid NUL-terminated UTF-16 root path.
        if unsafe { GetDriveTypeW(PCWSTR(wide.as_ptr())) } == 3 {
            roots.push(PathBuf::from(format!("{}:\\", letter as char)));
        }
    }
    roots
}

#[cfg(not(windows))]
fn fixed_drive_roots() -> Vec<PathBuf> {
    Vec::new()
}

/// Deterministic game-directory locator used by both runtime startup and unit tests.
/// Prefers a folder containing both `game_scarlett_master.exe` and `appdata0.rpf`.
pub fn auto_find_game_dir_with_roots(
    base: Option<&Path>,
    exe_dir: Option<&Path>,
    remembered: Option<&Path>,
    user_roots: &[PathBuf],
    drive_roots: &[PathBuf],
) -> Option<PathBuf> {
    let mut best_stub: Option<PathBuf> = None;

    // a) Remembered AppData gamePath
    if let Some(dir) = remembered {
        if let Some(full) = consider_game_candidate(dir, &mut best_stub) {
            return Some(full);
        }
    }

    // b) Relative to base and exe_dir
    for anchor in [base, exe_dir].into_iter().flatten() {
        let game_files = anchor.join("Game Files");
        if let Some(full) = consider_game_candidate(anchor, &mut best_stub) {
            return Some(full);
        }
        if let Some(full) = consider_game_candidate(&game_files, &mut best_stub) {
            return Some(full);
        }
        if let Some(parent) = anchor.parent() {
            let parent_game = parent.join("Game Files");
            if let Some(full) = consider_game_candidate(parent, &mut best_stub) {
                return Some(full);
            }
            if let Some(full) = consider_game_candidate(&parent_game, &mut best_stub) {
                return Some(full);
            }
        }
    }

    // c) User profile roots (depth 0..=2 over named subfolders and their direct children)
    for user_root in user_roots {
        if let Some(full) = scan_named_tree(user_root, &mut best_stub) {
            return Some(full);
        }
        for sub in ["Desktop", "Downloads", "Documents", "Saved Games", "Games"] {
            let sub_path = user_root.join(sub);
            if sub_path.is_dir() {
                if let Some(full) = scan_named_tree(&sub_path, &mut best_stub) {
                    return Some(full);
                }
            }
        }
    }

    // d) Fixed local drive roots (bounded depth <= 2, no full disk walk)
    for drive in drive_roots {
        if let Some(full) = consider_game_candidate(drive, &mut best_stub) {
            return Some(full);
        }
        for name in GAME_ROOT_NAMES {
            let root = drive.join(name);
            if let Some(full) = consider_game_candidate(&root, &mut best_stub) {
                return Some(full);
            }
            if *name != "Game Files" {
                for sub in GAME_SUBFOLDER_NAMES {
                    let nested = root.join(sub);
                    if let Some(full) = consider_game_candidate(&nested, &mut best_stub) {
                        return Some(full);
                    }
                }
            }
        }
        let users = drive.join("Users");
        if let Ok(entries) = fs::read_dir(&users) {
            for entry in entries.flatten() {
                let user_dir = entry.path();
                if !user_dir.is_dir() {
                    continue;
                }
                for folder in ["Desktop", "Downloads", "Documents"] {
                    let base_folder = user_dir.join(folder);
                    if let Some(full) = consider_game_candidate(&base_folder, &mut best_stub) {
                        return Some(full);
                    }
                    for name in GAME_ROOT_NAMES {
                        let nested = base_folder.join(name);
                        if let Some(full) = consider_game_candidate(&nested, &mut best_stub) {
                            return Some(full);
                        }
                    }
                }
            }
        }
    }

    best_stub
}

/// Automatically locates the customer's Game Files folder across remembered AppData config,
/// launcher-relative paths, user profile folders, and fixed local drives.
pub fn auto_find_game_dir(base: Option<&Path>) -> Option<PathBuf> {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_owned));
    let remembered = {
        let cfg = crate::dukkan_config::load_default();
        let p = PathBuf::from(cfg.game_path.trim());
        (!p.as_os_str().is_empty()).then_some(p)
    };
    let user_roots = std::env::var_os("USERPROFILE")
        .filter(|v| !v.is_empty())
        .map(|v| vec![PathBuf::from(v)])
        .unwrap_or_default();
    let drive_roots = fixed_drive_roots();
    auto_find_game_dir_with_roots(
        base,
        exe_dir.as_deref(),
        remembered.as_deref(),
        &user_roots,
        &drive_roots,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_follow_vram() {
        assert_eq!(recommended_preset(5.9), Some(("series-s", "2 levels down")));
        assert_eq!(recommended_preset(8.0), Some(("series-s", "default")));
        assert_eq!(recommended_preset(11.4), Some(("series-s", "default")));
        assert_eq!(recommended_preset(11.5), Some(("series-x", "default")));
        assert_eq!(recommended_preset(12.0), Some(("series-x", "default")));
        assert_eq!(recommended_preset(0.0), None);
    }

    #[test]
    fn classify_cpu_tiers_handle_low_mid_high_and_x3d() {
        assert_eq!(classify_cpu_tier(4, "Intel Core i3-10100F"), CpuTier::Low);
        assert_eq!(classify_cpu_tier(8, "AMD Ryzen 7 3700X 4-Core"), CpuTier::Low);
        assert_eq!(classify_cpu_tier(12, "AMD Ryzen 5 5600"), CpuTier::Mid);
        assert_eq!(classify_cpu_tier(16, "13th Gen Intel(R) Core(TM) i5-13400F"), CpuTier::Mid);
        assert_eq!(classify_cpu_tier(20, "Intel Core i7-14700K"), CpuTier::High);
        assert_eq!(classify_cpu_tier(16, "AMD Ryzen 7 7800X3D 8-Core Processor"), CpuTier::High);
        assert_eq!(classify_cpu_tier(0, ""), CpuTier::Mid);
    }

    #[test]
    fn normalize_tune_mode_maps_all_canonical_and_legacy_ids() {
        for (input, expected) in [
            ("6gb-vram", "6gb-vram"),
            ("6gb", "6gb-vram"),
            ("low-pc", "6gb-vram"),
            ("dukkan-enhanced-visuals", "6gb-vram"),
            ("dukkan_enhanced_visuals", "6gb-vram"),
            ("dukkan-enhanced-3", "6gb-vram"),
            ("8gb-vram", "8gb-vram"),
            ("dukkan-enhanced-2", "8gb-vram"),
            ("dukkan_enhanced_2", "8gb-vram"),
            ("dukkan-enhanced-performance", "8gb-vram"),
            ("series-s", "8gb-vram"),
            ("balanced", "8gb-vram"),
            ("auto", "8gb-vram"),
            ("10gb-vram", "10gb-vram"),
            ("12gb-vram", "12gb-vram"),
            ("cinematic", "12gb-vram"),
            ("quality", "12gb-vram"),
            ("high-end", "12gb-vram"),
            ("series-x", "12gb-vram"),
            ("xsx", "12gb-vram"),
            ("16gb-vram", "16gb-vram"),
            ("16gb", "16gb-vram"),
            ("ps5-pro", "16gb-vram"),
            ("ps5pro", "16gb-vram"),
            ("24gb-vram", "24gb-vram"),
            ("24gb", "24gb-vram"),
            ("custom", "custom"),
        ] {
            assert_eq!(normalize_tune_mode(input), expected, "input={input}");
        }

        // Exact 6-card VRAM bucketing (<7.6 / <9.6 / <11.6 / <15.0 / <22.0 / >=22.0)
        assert_eq!(vram_card_for_gb(0.0), "6gb-vram");
        assert_eq!(vram_card_for_gb(4.0), "6gb-vram");
        assert_eq!(vram_card_for_gb(5.84), "6gb-vram");
        assert_eq!(vram_card_for_gb(7.59), "6gb-vram");
        assert_eq!(vram_card_for_gb(7.6), "8gb-vram");
        assert_eq!(vram_card_for_gb(7.83), "8gb-vram");
        assert_eq!(vram_card_for_gb(9.59), "8gb-vram");
        assert_eq!(vram_card_for_gb(9.6), "10gb-vram");
        assert_eq!(vram_card_for_gb(9.77), "10gb-vram");
        assert_eq!(vram_card_for_gb(11.59), "10gb-vram");
        assert_eq!(vram_card_for_gb(11.6), "12gb-vram");
        assert_eq!(vram_card_for_gb(14.99), "12gb-vram");
        assert_eq!(vram_card_for_gb(15.0), "16gb-vram");
        assert_eq!(vram_card_for_gb(16.0), "16gb-vram");
        assert_eq!(vram_card_for_gb(21.99), "16gb-vram");
        assert_eq!(vram_card_for_gb(22.0), "24gb-vram");
        assert_eq!(vram_card_for_gb(24.0), "24gb-vram");

        // Legacy dukkan-enhanced maps to the VRAM-matched card
        assert_eq!(normalize_tune_mode_for_vram("dukkan-enhanced", 6.0), "6gb-vram");
        assert_eq!(normalize_tune_mode_for_vram("dukkan-enhanced", 8.0), "8gb-vram");
        assert_eq!(normalize_tune_mode_for_vram("dukkan-enhanced", 10.0), "10gb-vram");
        assert_eq!(normalize_tune_mode_for_vram("dukkan-enhanced", 12.0), "12gb-vram");
        assert_eq!(normalize_tune_mode_for_vram("dukkan-enhanced", 16.0), "16gb-vram");
        assert_eq!(normalize_tune_mode_for_vram("dukkan-enhanced", 24.0), "24gb-vram");
        assert_eq!(normalize_tune_mode_for_vram("dukkan-enhanced", 0.0), "6gb-vram");
    }

    #[test]
    fn cpu_world_caps_every_card_and_tier_produce_valid_choices_and_default_canonicalization() {
        let cards: [(&str, u8, u8, u8); 6] = [
            ("6gb-vram", 40, 25, 25),
            ("8gb-vram", 50, 40, 40),
            ("10gb-vram", 50, 40, 40),
            ("12gb-vram", 50, 40, 40),
            ("16gb-vram", 50, 40, 40),
            ("24gb-vram", 50, 40, 40),
        ];
        for (card, d_ceil, c_ceil, t_ceil) in cards {
            for (tier, cores, brand) in [
                (CpuTier::Low, 6, "Intel Core i5-9400F"),
                (CpuTier::Mid, 12, "AMD Ryzen 5 5600"),
                (CpuTier::High, 16, "AMD Ryzen 7 7800X3D"),
            ] {
                assert_eq!(classify_cpu_tier(cores, brand), tier);
                let (draw, crowd, traffic, tuned) = apply_cpu_world_caps(tier, d_ceil, c_ceil, t_ceil);
                assert!(!tuned, "{card} {tier:?} should already sit at or below Low CPU cap");
                assert!(crate::settings::valid_choice("draw_scale", draw), "{card} {tier:?} draw={draw}");
                assert!(crate::settings::valid_choice("crowd_density", crowd), "{card} {tier:?} crowd={crowd}");
                assert!(crate::settings::valid_choice("traffic_density", traffic), "{card} {tier:?} traffic={traffic}");

                let prof = recommend_hardware_profile("NVIDIA GeForce RTX 4070", 12.0, cores, brand, card, None);
                assert_eq!(prof.cpu_tier, tier);
                assert_eq!(prof.cpu_tuned, tuned);
                assert_eq!(prof.draw_scale, draw);
                assert_eq!(prof.crowd_density, crowd);
                assert_eq!(prof.traffic_density, traffic);
                assert_eq!(prof.game_settings.get("draw_scale"), Some(&draw));
                assert_eq!(prof.game_settings.get("crowd_density"), Some(&crowd));
                assert_eq!(prof.game_settings.get("traffic_density"), Some(&traffic));
            }
        }
        // High tier canonicalizes 100% -> "default"
        assert_eq!(apply_cpu_world_caps(CpuTier::High, 100, 100, 100), ("default", "default", "default", false));
        // Low tier matches 8..24gb-vram ceiling exactly (cpu_tuned = false), caps higher ceilings with cpu_tuned = true
        assert_eq!(apply_cpu_world_caps(CpuTier::Low, 50, 40, 40), ("50%", "40%", "40%", false));
        assert_eq!(apply_cpu_world_caps(CpuTier::Low, 60, 50, 50), ("50%", "40%", "40%", true));
        // Mid tier matches 80/65/65 ceiling exactly (cpu_tuned = false), caps 100/100/100 (cpu_tuned = true)
        assert_eq!(apply_cpu_world_caps(CpuTier::Mid, 80, 65, 65), ("80%", "65%", "65%", false));
        assert_eq!(apply_cpu_world_caps(CpuTier::Mid, 100, 100, 100), ("80%", "65%", "65%", true));
    }

    #[test]
    fn recommend_hardware_profile_covers_all_six_cards_fg_policy_and_resolution_invariance() {
        // Resolution pill invariance: changing variant changes ONLY HardwareProfile.resolution.
        for engine in ["classic", "native"] {
            for (card, pills) in [
                ("6gb-vram", &["720p", "1080p"][..]),
                ("8gb-vram", &["1080p", "2k"][..]),
                ("10gb-vram", &["1080p", "2k"][..]),
                ("12gb-vram", &["1080p", "2k", "4k"][..]),
                ("16gb-vram", &["1080p", "2k", "4k"][..]),
                ("24gb-vram", &["1080p", "2k", "4k"][..]),
            ] {
                let first = recommend_hardware_profile_for_monitor_and_engine(
                    "NVIDIA GeForce RTX 3070",
                    8.0,
                    16,
                    "Intel Core i5-14400F",
                    card,
                    Some(pills[0].to_owned()),
                    Some((1920, 1080)),
                    engine,
                );
                assert_eq!(first.resolution, crate::config::resolution_slug_to_dims(pills[0]));
                for &pill in &pills[1..] {
                    let other = recommend_hardware_profile_for_monitor_and_engine(
                        "NVIDIA GeForce RTX 3070",
                        8.0,
                        16,
                        "Intel Core i5-14400F",
                        card,
                        Some(pill.to_owned()),
                        Some((1920, 1080)),
                        engine,
                    );
                    assert_eq!(other.resolution, crate::config::resolution_slug_to_dims(pill));
                    let mut normalized_other = other.clone();
                    normalized_other.resolution = first.resolution;
                    assert_eq!(
                        normalized_other, first,
                        "{engine}/{card}: changing pill {pill} must change ONLY resolution"
                    );
                }
            }
        }

        // Default resolution is 1080p across all cards and monitors when variant is None
        let m4k_8 = recommend_hardware_profile_for_monitor_and_engine(
            "NVIDIA GeForce RTX 3070", 8.0, 16, "i5", "8gb-vram", None, Some((3840, 2160)), "classic",
        );
        assert_eq!(m4k_8.resolution, "1920x1080");
        let m1080_12 = recommend_hardware_profile_for_monitor_and_engine(
            "NVIDIA GeForce RTX 4070", 12.0, 16, "i5", "12gb-vram", None, Some((1920, 1080)), "native",
        );
        assert_eq!(m1080_12.resolution, "1920x1080");
        let m4k_24 = recommend_hardware_profile_for_monitor_and_engine(
            "NVIDIA GeForce RTX 5090", 24.0, 24, "i9", "24gb-vram", None, Some((3840, 2160)), "native",
        );
        assert_eq!(m4k_24.resolution, "1920x1080");
        let m4k_6 = recommend_hardware_profile_for_monitor_and_engine(
            "NVIDIA GeForce RTX 2060", 6.0, 12, "i5", "6gb-vram", None, Some((3840, 2160)), "classic",
        );
        assert_eq!(m4k_6.resolution, "1920x1080");
        let m_unknown = recommend_hardware_profile_for_monitor_and_engine(
            "NVIDIA GeForce RTX 4070", 12.0, 16, "i5", "12gb-vram", None, None, "native",
        );
        assert_eq!(m_unknown.resolution, "1920x1080");

        // Exact Classic 6 GB & 8 GB CleanSharp v4 winner + generalized VRAM-only scaling on 10..24 GB
        let c6 = recommend_hardware_profile_for_engine(
            "NVIDIA GeForce RTX 2060", 6.0, 16, "Intel Core i5-14400F", "6gb-vram", Some("1080p".to_owned()), "classic",
        );
        assert_eq!(c6.kept_mips_mb, Some(128));
        assert_eq!(c6.stream_budget, Some(1500));
        assert_eq!(c6.upscaler_mode, "balanced");
        assert_eq!(c6.texture, "2 levels down");
        assert_eq!(c6.draw_scale, "40%");
        assert_eq!(c6.crowd_density, "25%");
        assert_eq!(c6.traffic_density, "25%");
        assert_eq!(c6.game_settings.get("weapon_max_texture_quality"), Some(&"low"));
        assert_eq!(c6.game_settings.get("max_tex_upgrades_per_frame"), Some(&"1"));
        assert_eq!(c6.small_cull_threshold, "4");
        assert_eq!(c6.game_settings.get("small_cull_threshold"), Some(&"4"));

        let c8 = recommend_hardware_profile_for_engine(
            "NVIDIA GeForce RTX 3070", 8.0, 16, "Intel Core i5-14400F", "8gb-vram", Some("1080p".to_owned()), "classic",
        );
        assert_eq!(c8.console, "series-s");
        assert_eq!(c8.frame_rate, "30");
        assert_eq!(c8.frame_generation, "2x");
        assert_eq!(c8.frame_generator, "xess");
        assert!(c8.use_mfg_unlocker);
        assert_eq!(c8.dlss_int8, "off");
        assert_eq!(c8.dlss_preset, "L");
        assert_eq!(c8.upscaler_mode, "balanced");
        assert_eq!(c8.texture, "default");
        assert_eq!(c8.draw_scale, "50%");
        assert_eq!(c8.crowd_density, "40%");
        assert_eq!(c8.traffic_density, "40%");
        assert_eq!(c8.small_cull_threshold, "2");
        assert_eq!(c8.upscaler_sharpening, "0.5");
        assert_eq!(c8.kept_mips_mb, Some(512));
        assert_eq!(c8.stream_budget, Some(3000));
        assert_eq!(c8.game_settings.get("vrs_enabled"), Some(&"off"));
        assert_eq!(c8.game_settings.get("upscaler_sharpening"), Some(&"0.5"));
        assert_eq!(c8.game_settings.get("perf_alerts"), Some(&"off"));
        assert_eq!(c8.game_settings.get("texture_streaming_quality"), Some(&"default"));
        assert_eq!(c8.game_settings.get("max_tex_upgrades_per_frame"), Some(&"2"));
        assert_eq!(c8.game_settings.get("shadow_grass_shadows"), Some(&"low"));
        assert_eq!(c8.game_settings.get("particle_quality"), Some(&"low"));
        assert_eq!(c8.game_settings.get("decal_quality"), Some(&"low"));
        assert_eq!(c8.game_settings.get("bvh_quality"), Some(&"low"));
        assert_eq!(c8.game_settings.get("volumetrics_lighting_quality"), Some(&"low"));
        assert_eq!(c8.game_settings.get("ssro_sample_count"), Some(&"1"));
        assert_eq!(c8.game_settings.get("vehicle_max_texture_quality"), Some(&"medium"));

        // Across 8..24 GB on BOTH Classic and Native (even with an i5-14400F paired with a 24 GB GPU),
        // every CPU/world/shadow/FX knob stays locked to CleanSharp v4 while only VRAM knobs scale.
        for (card, exp_km, exp_sb, exp_stream, exp_ped, exp_prop, exp_veh, exp_hair, exp_dec) in [
            ("8gb-vram", 512, 3000, "default", "low", "low", "medium", "low", "2"),
            ("10gb-vram", 640, 3500, "medium", "medium", "medium", "high", "medium", "1"),
            ("12gb-vram", 768, 4000, "medium", "high", "medium", "high", "medium", "1"),
            ("16gb-vram", 1024, 5000, "high", "high", "high", "ultra", "high", "0"),
            ("24gb-vram", 1536, 6000, "high", "ultra", "ultra", "ultra", "high", "0"),
        ] {
            for engine in ["classic", "native"] {
                let p = recommend_hardware_profile_for_engine(
                    "NVIDIA GeForce RTX 4090", 24.0, 16, "Intel(R) Core(TM) i5-14400F", card, None, engine,
                );
                let exp_con = if matches!(card, "16gb-vram" | "24gb-vram") { "series-x" } else { "series-s" };
                let exp_rr = if engine == "native" && matches!(card, "16gb-vram" | "24gb-vram") { "on" } else { "off" };
                assert_eq!(p.console, exp_con, "{engine}/{card}");
                assert_eq!(p.frame_rate, "30", "{engine}/{card}");
                assert_eq!(p.upscaler_mode, "balanced", "{engine}/{card}");
                assert_eq!(p.upscaler_sharpening, "0.5", "{engine}/{card}");
                assert_eq!(p.dlss_preset, "L", "{engine}/{card}");
                assert!(p.use_mfg_unlocker, "{engine}/{card}");
                assert_eq!(p.texture, "default", "{engine}/{card}");
                assert_eq!(p.draw_scale, "50%", "{engine}/{card}");
                assert_eq!(p.crowd_density, "40%", "{engine}/{card}");
                assert_eq!(p.traffic_density, "40%", "{engine}/{card}");
                assert_eq!(p.small_cull_threshold, "2", "{engine}/{card}");
                assert_eq!(p.game_settings.get("max_tex_upgrades_per_frame"), Some(&"2"), "{engine}/{card}");
                assert_eq!(p.game_settings.get("bvh_quality"), Some(&"low"), "{engine}/{card}");
                assert_eq!(p.game_settings.get("shadow_grass_shadows"), Some(&"low"), "{engine}/{card}");
                assert_eq!(p.game_settings.get("shadow_particle_shadows"), Some(&"off"), "{engine}/{card}");
                assert_eq!(p.game_settings.get("shadow_long_shadows"), Some(&"off"), "{engine}/{card}");
                assert_eq!(p.game_settings.get("volumetrics_lighting_quality"), Some(&"low"), "{engine}/{card}");
                assert_eq!(p.game_settings.get("ssro_sample_count"), Some(&"1"), "{engine}/{card}");
                assert_eq!(p.game_settings.get("decal_quality"), Some(&"low"), "{engine}/{card}");
                assert_eq!(p.game_settings.get("particle_quality"), Some(&"low"), "{engine}/{card}");
                assert_eq!(p.game_settings.get("directional_shadow_quality"), Some(&"default"), "{engine}/{card}");
                assert_eq!(p.game_settings.get("ray_reconstruction"), Some(&exp_rr), "{engine}/{card}");
                assert_eq!(p.game_settings.get("beer_rr"), Some(&exp_rr), "{engine}/{card}");
                assert_eq!(p.game_settings.get("texture_streaming_quality"), Some(&exp_stream), "{engine}/{card}");
                assert_eq!(p.game_settings.get("ped_max_texture_quality"), Some(&exp_ped), "{engine}/{card}");
                assert_eq!(p.game_settings.get("ped_prop_max_texture_quality"), Some(&exp_prop), "{engine}/{card}");
                assert_eq!(p.game_settings.get("vehicle_max_texture_quality"), Some(&exp_veh), "{engine}/{card}");
                assert_eq!(p.game_settings.get("hair_gpu_memory_budget"), Some(&exp_hair), "{engine}/{card}");
                assert_eq!(p.game_settings.get("decoration_resolution_shift"), Some(&exp_dec), "{engine}/{card}");
                if engine == "classic" {
                    assert_eq!(p.kept_mips_mb, Some(exp_km), "classic {card}");
                    assert_eq!(p.stream_budget, Some(exp_sb), "classic {card}");
                } else {
                    assert_eq!(p.kept_mips_mb, None, "native {card}");
                    assert_eq!(p.stream_budget, None, "native {card}");
                }
            }
        }

        // Exact FPS & FG policy + engine invariants across Classic and Direct Native
        for (engine, card, gpu, exp_fps, exp_fg, exp_gen, exp_mfg, exp_int8, exp_dlss) in [
            // Classic: 30 FPS on all 6 cards, full vendor FG policy, sharpen=0.5, perf_alerts=off, dlss_preset=L on RTX, use_mfg_unlocker=true
            ("classic", "6gb-vram", "NVIDIA GeForce RTX 3060", "30", "2x", "xess", true, "off", "L"),
            ("classic", "6gb-vram", "NVIDIA GeForce RTX 4060", "30", "3x", "dlss", true, "off", "L"),
            ("classic", "6gb-vram", "NVIDIA GeForce RTX 5060", "30", "4x", "dlss", true, "off", "L"),
            ("classic", "8gb-vram", "AMD Radeon RX 7600", "30", "2x", "fsr", true, "off", "default"),
            ("classic", "10gb-vram", "Intel(R) Arc(TM) B580", "30", "2x", "xess", true, "off", "default"),
            ("classic", "24gb-vram", "NVIDIA GeForce RTX 5090", "30", "4x", "dlss", true, "off", "L"),
            ("classic", "12gb-vram", "Generic Display Adapter", "30", "off", "default", true, "off", "default"),
            // Native: 30 FPS on all 6 cards, 6 GB safe FG-OFF/2x (no MFG tier); 8..24 GB vendor FG policy; RTX 20/30 uses l-int8 + L
            ("native", "6gb-vram", "NVIDIA GeForce RTX 4060", "30", "2x", "xess", true, "off", "L"),
            ("native", "6gb-vram", "NVIDIA GeForce RTX 5060", "30", "2x", "xess", true, "off", "L"),
            ("native", "6gb-vram", "NVIDIA GeForce RTX 3060", "30", "2x", "xess", true, "l-int8", "L"),
            ("native", "6gb-vram", "AMD Radeon RX 6600", "30", "2x", "fsr", true, "off", "default"),
            ("native", "6gb-vram", "Intel(R) Arc(TM) A750", "30", "2x", "xess", true, "off", "default"),
            ("native", "6gb-vram", "Generic Display Adapter", "30", "off", "default", true, "off", "default"),
            ("native", "8gb-vram", "NVIDIA GeForce RTX 3070", "30", "2x", "xess", true, "l-int8", "L"),
            ("native", "8gb-vram", "NVIDIA GeForce RTX 4070", "30", "3x", "dlss", true, "off", "L"),
            ("native", "8gb-vram", "NVIDIA GeForce RTX 5070", "30", "4x", "dlss", true, "off", "L"),
            ("native", "12gb-vram", "AMD Radeon RX 7800 XT", "30", "2x", "fsr", true, "off", "default"),
            ("native", "16gb-vram", "Intel(R) Arc(TM) B580", "30", "2x", "xess", true, "off", "default"),
            ("native", "24gb-vram", "NVIDIA GeForce RTX 5090", "30", "4x", "dlss", true, "off", "L"),
        ] {
            let p = recommend_hardware_profile_for_engine(
                gpu, 12.0, 16, "AMD Ryzen 7 7800X3D", card, None, engine,
            );
            assert_eq!(
                (p.frame_rate, p.frame_generation, p.frame_generator, p.use_mfg_unlocker, p.dlss_int8, p.dlss_preset),
                (exp_fps, exp_fg, exp_gen, exp_mfg, exp_int8, exp_dlss),
                "mismatch for {engine}/{card}/{gpu}"
            );
            assert!(!p.async_compute, "{engine}/{card} async_compute must stay off");
            assert_eq!(p.game_settings.get("async_compute_enabled"), Some(&"off"), "{engine}/{card}");
            let exp_con = if matches!(card, "16gb-vram" | "24gb-vram") { "series-x" } else { "series-s" };
            assert_eq!(p.console, exp_con, "{engine}/{card}");
            assert_eq!(p.upscaler_sharpening, "0.5", "{engine}/{card}");
            assert_eq!(p.game_settings.get("vrs_enabled"), Some(&"off"), "{engine}/{card}");
            assert_eq!(p.game_settings.get("upscaler_sharpening"), Some(&"0.5"), "{engine}/{card}");
            if engine == "classic" {
                assert_eq!(p.game_settings.get("perf_alerts"), Some(&"off"), "{engine}/{card}");
                assert_eq!(p.game_settings.get("ray_reconstruction"), Some(&"off"), "{engine}/{card}");
                assert_eq!(p.game_settings.get("beer_rr"), Some(&"off"), "{engine}/{card}");
            } else {
                assert_eq!(p.kept_mips_mb, None, "{engine}/{card}");
                assert_eq!(p.stream_budget, None, "{engine}/{card}");
                assert_eq!(p.game_settings.get("perf_alerts"), Some(&"default"), "{engine}/{card}");
            }
        }

        // Direct Native 16 GB & 24 GB step up to series-x and enable RR + Max RT on RTX only.
        let n16 = recommend_hardware_profile_for_engine(
            "NVIDIA GeForce RTX 4080", 16.0, 16, "AMD Ryzen 7 7800X3D", "16gb-vram", None, "native",
        );
        assert_eq!(n16.console, "series-x");
        assert_eq!(n16.game_settings.get("ray_reconstruction"), Some(&"on"));
        assert_eq!(n16.game_settings.get("beer_rr"), Some(&"on"));

        let n24_rtx = recommend_hardware_profile_for_engine(
            "NVIDIA GeForce RTX 5090", 24.0, 24, "AMD Ryzen 9 9950X", "24gb-vram", None, "native",
        );
        assert_eq!(n24_rtx.console, "series-x");
        assert_eq!(n24_rtx.game_settings.get("ray_reconstruction"), Some(&"on"));
        assert_eq!(n24_rtx.game_settings.get("beer_rr"), Some(&"on"));

        let n24_amd = recommend_hardware_profile_for_engine(
            "AMD Radeon RX 7900 XTX", 24.0, 24, "AMD Ryzen 9 9950X", "24gb-vram", None, "native",
        );
        assert_eq!(n24_amd.console, "series-x");
        assert_eq!(n24_amd.game_settings.get("ray_reconstruction"), Some(&"off"));
        assert_eq!(n24_amd.game_settings.get("beer_rr"), Some(&"off"));

        // Legacy series-x / ps5-pro migrate cleanly to 12gb-vram / 16gb-vram
        let sx_migrated = recommend_hardware_profile_for_engine(
            "NVIDIA GeForce RTX 4070", 12.0, 16, "AMD Ryzen 7 7800X3D", "series-x", None, "native",
        );
        let c12_direct = recommend_hardware_profile_for_engine(
            "NVIDIA GeForce RTX 4070", 12.0, 16, "AMD Ryzen 7 7800X3D", "12gb-vram", None, "native",
        );
        assert_eq!(sx_migrated, c12_direct);

        let ps5_migrated = recommend_hardware_profile_for_engine(
            "NVIDIA GeForce RTX 4080", 16.0, 16, "AMD Ryzen 7 7800X3D", "ps5-pro", None, "native",
        );
        let c16_direct = recommend_hardware_profile_for_engine(
            "NVIDIA GeForce RTX 4080", 16.0, 16, "AMD Ryzen 7 7800X3D", "16gb-vram", None, "native",
        );
        assert_eq!(ps5_migrated, c16_direct);
    }

    #[test]
    fn every_vram_preset_game_setting_key_is_covered_by_preset_reset_keys() {
        let reset_set: std::collections::HashSet<&str> = PRESET_RESET_KEYS.iter().copied().collect();
        let global_always_set: std::collections::HashSet<&str> =
            ["display_mode", "hdr", "dlss_preset"].into_iter().collect();
        for engine in ["native", "classic"] {
            for card in ["6gb-vram", "8gb-vram", "10gb-vram", "12gb-vram", "16gb-vram", "24gb-vram"] {
                let prof = recommend_hardware_profile_for_engine(
                    "NVIDIA GeForce RTX 4080",
                    16.0,
                    16,
                    "AMD Ryzen 7 7800X3D",
                    card,
                    None,
                    engine,
                );
                for &key in prof.game_settings.keys() {
                    assert!(
                        reset_set.contains(key) || global_always_set.contains(key),
                        "preset key `{key}` emitted by {engine}/{card} is missing from PRESET_RESET_KEYS"
                    );
                }
            }
        }
    }

    #[test]
    fn native_and_classic_tables_only_emit_valid_settings_values() {
        let res_def = crate::settings::SETTINGS
            .iter()
            .find(|def| def.key == "resolution")
            .expect("resolution definition");
        for engine in ["native", "classic"] {
            for (card, pills) in [
                ("6gb-vram", &["720p", "1080p"][..]),
                ("8gb-vram", &["1080p", "2k"][..]),
                ("10gb-vram", &["1080p", "2k"][..]),
                ("12gb-vram", &["1080p", "2k", "4k"][..]),
                ("16gb-vram", &["1080p", "2k", "4k"][..]),
                ("24gb-vram", &["1080p", "2k", "4k"][..]),
            ] {
                for &pill in pills {
                    for (gpu, vram) in [
                        ("NVIDIA GeForce RTX 5080", 16.0),
                        ("NVIDIA GeForce RTX 4070", 12.0),
                        ("NVIDIA GeForce RTX 3070", 8.0),
                        ("NVIDIA GeForce RTX 2060", 6.0),
                        ("AMD Radeon RX 7800 XT", 16.0),
                        ("Intel(R) Arc(TM) B580 Graphics", 12.0),
                        ("Generic Display Adapter", 10.0),
                    ] {
                        for (cores, brand) in [
                            (6, "Intel Core i5-9400F"),
                            (12, "AMD Ryzen 5 5600"),
                            (16, "AMD Ryzen 7 7800X3D"),
                        ] {
                            let prof = recommend_hardware_profile_for_monitor_and_engine(
                                gpu,
                                vram,
                                cores,
                                brand,
                                card,
                                Some(pill.to_owned()),
                                Some((2560, 1440)),
                                engine,
                            );
                            for (&key, &val) in &prof.game_settings {
                                assert!(
                                    crate::settings::valid_choice(key, val),
                                    "Invalid setting: engine={engine} card={card} pill={pill} gpu={gpu} key={key} val={val:?}"
                                );
                            }
                            assert!(
                                res_def.choices.iter().any(|c| c.text == prof.resolution),
                                "Invalid resolution {} for {engine}/{card}/{pill}",
                                prof.resolution
                            );
                            assert!(crate::settings::valid_choice("draw_scale", prof.draw_scale));
                            assert!(crate::settings::valid_choice("crowd_density", prof.crowd_density));
                            assert!(crate::settings::valid_choice("traffic_density", prof.traffic_density));
                            assert!(crate::settings::valid_choice("frame_rate", prof.frame_rate));
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn check_preset_guards_under_11gb_and_matches_v10_cards() {
        let gpu_8gb = Facts {
            vram_gb: 8.0,
            ..Default::default()
        };
        assert_eq!(check_preset(&gpu_8gb, "series-s", "default", "8gb-vram").unwrap().status, Status::Ok);
        assert_eq!(check_preset(&gpu_8gb, "series-x", "default", "series-x").unwrap().status, Status::Warn);
        assert_eq!(check_preset(&gpu_8gb, "series-x", "default", "ps5-pro").unwrap().status, Status::Warn);
        assert_eq!(check_preset(&gpu_8gb, "series-x", "default", "12gb-vram").unwrap().status, Status::Warn);

        let gpu_6gb = Facts {
            vram_gb: 6.0,
            ..Default::default()
        };
        assert_eq!(check_preset(&gpu_6gb, "series-s", "2 levels down", "6gb-vram").unwrap().status, Status::Ok);
        assert_eq!(check_preset(&gpu_6gb, "series-s", "default", "6gb-vram").unwrap().status, Status::Warn);
        assert_eq!(check_preset(&gpu_6gb, "series-s", "default", "dukkan-enhanced-visuals").unwrap().status, Status::Warn);
        assert_eq!(check_preset(&gpu_6gb, "series-s", "2 levels down", "dukkan-enhanced-visuals").unwrap().status, Status::Ok);

        let gpu_12gb = Facts {
            vram_gb: 12.0,
            ..Default::default()
        };
        assert_eq!(check_preset(&gpu_12gb, "series-x", "default", "12gb-vram").unwrap().status, Status::Ok);
        assert_eq!(check_preset(&gpu_12gb, "series-x", "default", "series-x").unwrap().status, Status::Ok);
        // ps5-pro migrates to 16gb-vram, which warns on 12.0 GiB (< 15.0 GiB floor).
        assert_eq!(check_preset(&gpu_12gb, "series-x", "default", "ps5-pro").unwrap().status, Status::Warn);

        let gpu_16gb = Facts {
            vram_gb: 16.0,
            ..Default::default()
        };
        assert_eq!(check_preset(&gpu_16gb, "series-x", "default", "16gb-vram").unwrap().status, Status::Ok);
        assert_eq!(check_preset(&gpu_16gb, "series-x", "default", "ps5-pro").unwrap().status, Status::Ok);
        assert_eq!(check_preset(&gpu_16gb, "series-x", "default", "24gb-vram").unwrap().status, Status::Warn);

        let gpu_24gb = Facts {
            vram_gb: 24.0,
            ..Default::default()
        };
        assert_eq!(check_preset(&gpu_24gb, "series-x", "default", "24gb-vram").unwrap().status, Status::Ok);
    }

    #[test]
    fn pagefile_values_are_read() {
        assert_eq!(parse_pagefile(r"?:\pagefile.sys"), Pagefile::Managed);
        assert_eq!(parse_pagefile(r"C:\pagefile.sys 0 0"), Pagefile::Managed);
        assert_eq!(parse_pagefile(r"C:\pagefile.sys 16 4096"), Pagefile::Custom(4096));
        assert_eq!(parse_pagefile(r"C:\pagefile.sys 1024 2048\0D:\pagefile.sys 8192 32768"), Pagefile::Custom(32768));
        assert_eq!(parse_pagefile(""), Pagefile::None);
        // Issue #236: configured non-C: managed pagefile drive is respected instead of assuming C:.
        assert_eq!(managed_pagefile_drives(r"g:\pagefile.sys 0 0", None, "C:"), vec!["G:"]);
        assert_eq!(
            managed_pagefile_drives(r"C:\pagefile.sys 1024 2048\0G:\pagefile.sys 0 0", None, "C:"),
            vec!["G:"]
        );
        assert_eq!(
            managed_pagefile_drives(r"?:\pagefile.sys", Some(r"\??\G:\pagefile.sys"), "C:"),
            vec!["G:"]
        );
        assert_eq!(managed_pagefile_drives(r"?:\pagefile.sys", None, "C:"), vec!["C:"]);
    }

    #[test]
    fn reg_query_output_is_parsed() {
        let text = "\r\nHKEY_LOCAL_MACHINE\\SYSTEM\\...\\GraphicsDrivers\r\n    HwSchMode    REG_DWORD    0x2\r\n\r\n";
        assert_eq!(parse_reg_value(text, "HwSchMode").as_deref(), Some("0x2"));
        assert_eq!(parse_reg_value(text, "hwschmode").as_deref(), Some("0x2"));
        assert_eq!(dword("0x2"), Some(2));
        let text = "    f:\\Games\\DukkanGamesEngine.exe    REG_SZ    GpuPreference=2;\r\n";
        assert_eq!(parse_reg_value(text, "F:\\Games\\DukkanGamesEngine.exe").as_deref(), Some("GpuPreference=2;"));
        assert_eq!(parse_reg_value(text, "F:\\Games\\Dukkan").as_deref(), None);
    }

    #[test]
    fn elevation_scripts_never_return_zero_when_uac_is_canceled() {
        let wrapper = elevated_wrapper_ps_script("QQBCAA==");
        assert!(wrapper.contains("$ErrorActionPreference = 'Stop'"));
        assert!(wrapper.contains("if ($null -eq $p) { exit 1 }"));
        assert!(wrapper.contains("catch { exit 1 }"));

        let hags = hags_ps_snippet();
        assert!(!hags.contains("New-Item"), "hags_ps_snippet must never use New-Item -Force on GraphicsDrivers");
        assert!(hags.contains("reg.exe"));
        assert!(hags.contains("HwSchMode"));
        assert!(hags.contains("/t REG_DWORD /d 2 /f"));
        assert!(hags.contains("$LASTEXITCODE -ne 0"));

        let nv = crate::process::nvprofile_elevated_ps_script(
            Path::new(r"G:\GTA 6\Port\DukkanGamesEngine.exe"),
            Path::new(r"G:\GTA 6\Port"),
        );
        assert!(nv.contains("-WindowStyle Hidden"));
        assert!(nv.contains("if ($null -eq $p) { exit 1 }"));
        assert!(nv.contains("catch { exit 1 }"));
    }

    #[test]
    fn nvidia_versions_come_from_the_umd_version() {
        // 32.0.15.7216
        let umd = (32u64 << 48) | (15 << 16) | 7216;
        assert_eq!(nvidia_version(umd), (572, 16));
        // 32.0.16.2147 → 621.47
        assert_eq!(nvidia_version((32u64 << 48) | (16 << 16) | 2147), (621, 47));
    }

    #[test]
    fn saves_import_keeps_a_backup() {
        let temp = tempfile::tempdir().unwrap();
        let larp = temp.path().join("larp").join("data");
        let slot = larp.join(TITLE).join("saves").join("0009000000000001").join("t").join("SARC0001~x").join("v1");
        fs::create_dir_all(&slot).unwrap();
        fs::write(slot.join("0"), b"save").unwrap();
        let port_dir = temp.path().join("gta").join("port");
        let own = port_dir.join(TITLE).join("saves").join("old");
        fs::create_dir_all(&own).unwrap();

        let found = find_saves_with_roots(&port_dir, Some(&larp), None, None);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].slots, 1);

        let message = import_saves(&larp, &port_dir).unwrap();
        assert!(message.contains("Imported 1"), "{message}");
        assert!(port_dir.join(TITLE).join("saves").join("0009000000000001").is_dir());
        let backups = fs::read_dir(port_dir.join(TITLE)).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().starts_with("saves-backup-")).count();
        assert_eq!(backups, 1);
    }

    #[test]
    fn shader_replace_checks_are_native_safe_and_clean_foreign_files() {
        let temp = tempfile::tempdir().unwrap();
        let mut cfg = Config::default();

        // Missing shader-replace folder is always Ok in Native-only mode (even if mode == "pack" or "auto").
        for mode in ["native", "auto", "pack"] {
            cfg.launch.shader_replace_mode = mode.into();
            let ok = check_shader_replace(&cfg, temp.path());
            assert_eq!(ok.status, Status::Ok, "mode={mode}");
            assert!(apply("shaders", &cfg, temp.path()).unwrap().contains("Native"), "mode={mode}");
        }

        // Empty shader-replace folder is Ok.
        let dir = temp.path().join("shader-replace");
        fs::create_dir_all(dir.join("6_10")).unwrap();
        cfg.launch.shader_replace_mode = "auto".into();
        cfg.paths.shader_replace = dir.clone();
        assert_eq!(check_shader_replace(&cfg, temp.path()).status, Status::Ok);

        let sample_dxil = SHIPPED_SHADERS
            .iter()
            .find(|s| s.ends_with(".dxil"))
            .copied()
            .unwrap_or("a53a7977fe762268.compute.dxil");
        fs::write(dir.join("6_10").join(sample_dxil), b"dxil").unwrap();
        assert_eq!(check_shader_replace(&cfg, temp.path()).status, Status::Ok);

        // Foreign Victory marker flags Bad and is removed by apply("shaders").
        fs::write(dir.join(".shader-pack-version"), b"1").unwrap();
        let dirty = check_shader_replace(&cfg, temp.path());
        assert_eq!(dirty.status, Status::Bad);
        assert_eq!(dirty.fix, Some("Remove foreign shaders"));
        assert!(dirty.detail.contains("Victory"), "{}", dirty.detail);

        let msg = apply("shaders", &cfg, temp.path()).unwrap();
        assert!(msg.contains("Removed 1"), "{msg}");
        assert!(dir.join("6_10").join(sample_dxil).is_file());
        assert!(!dir.join(".shader-pack-version").exists());
        assert_eq!(check_shader_replace(&cfg, temp.path()).status, Status::Ok);
    }

    #[test]
    fn nvprofile_stdout_parser_reads_native_tequila_configured_and_unset_states() {
        assert_eq!(
            parse_nvprofile_heap_mb("native\\tequila.exe: profile \"DukkanGames\", shader heap 2048 MiB (0x80000000)\n"),
            Some(Some(2048))
        );
        assert_eq!(
            parse_nvprofile_heap_mb("native\\tequila.exe: shader heap not set (the driver's 512 MiB)\n"),
            Some(None)
        );
        assert_eq!(parse_nvprofile_heap_mb(""), None);
        let snippet = nvprofile_ps_snippet_with(
            Path::new(r"C:\Port\DukkanGamesEngine.exe"),
            Path::new(r"C:\Port"),
            Some(Path::new(r"C:\Users\Test\AppData\Local\larp\dxcache")),
        );
        assert!(snippet.contains(r"'--exe','C:\Port\native\tequila.exe'"), "{snippet}");
        assert!(
            snippet.contains(r"'--dxcache-dir','C:\Users\Test\AppData\Local\larp\dxcache'"),
            "{snippet}"
        );
    }

    #[test]
    fn nvprofile_status_parser_reads_heap_and_rbar_lines() {
        assert_eq!(
            parse_nvprofile_status(
                "native\\tequila.exe: profile \"DukkanGames\", shader heap 2048 MiB (0x80000000)\nnative\\tequila.exe: rbar enabled\n"
            ),
            Some(NvProfileStatus { heap_mb: Some(2048), rbar_enabled: true })
        );
        assert_eq!(
            parse_nvprofile_status(
                "native\\tequila.exe: profile \"DukkanGames\", shader heap 2048 MiB (0x80000000)\nnative\\tequila.exe: rbar unset\n"
            ),
            Some(NvProfileStatus { heap_mb: Some(2048), rbar_enabled: false })
        );
        assert_eq!(
            parse_nvprofile_status(
                "native\\tequila.exe: shader heap not set (the driver's 512 MiB)\nnative\\tequila.exe: rbar unset\n"
            ),
            Some(NvProfileStatus { heap_mb: None, rbar_enabled: false })
        );
        assert_eq!(
            parse_nvprofile_status(
                "native\\tequila.exe: profile \"DukkanGames\", shader heap 2048 MiB (0x80000000)\n"
            ),
            Some(NvProfileStatus { heap_mb: Some(2048), rbar_enabled: true })
        );
    }

    #[test]
    fn check_gpu_and_driver_report_amd_info_and_r580_rtx2030_hint() {
        let amd = Facts {
            gpu: "AMD Radeon RX 7900 XT".into(),
            vendor: 0x1002,
            vram_gb: 20.0,
            ..Facts::default()
        };
        let amd_check = check_gpu(&amd);
        assert_eq!(amd_check.status, Status::Info);
        assert!(amd_check.detail.contains("Experimental"));

        let old_rtx30 = Facts {
            gpu: "NVIDIA GeForce RTX 3070".into(),
            vendor: 0x10de,
            vram_gb: 8.0,
            nvidia_driver: Some((576, 80)),
            ..Facts::default()
        };
        let drv = check_driver(&old_rtx30).unwrap();
        assert_eq!(drv.status, Status::Info);
        assert!(drv.detail.contains("R580+"));
    }

    #[test]
    fn import_saves_rejects_same_directory_and_encodes_utf16le_ps() {
        let temp = tempfile::tempdir().unwrap();
        assert!(import_saves(temp.path(), temp.path()).is_err());
        let encoded = crate::process::encode_ps_utf16le_base64("abc");
        assert_eq!(encoded, "YQBiAGMA");
    }

    #[test]
    fn backup_and_restore_saves_zip_roundtrips_and_backs_up_existing() {
        let temp = tempfile::tempdir().unwrap();
        let data_dir = temp.path().join("data");
        let slot = data_dir
            .join(TITLE)
            .join("saves")
            .join("0009000000000001")
            .join("slot1");
        fs::create_dir_all(&slot).unwrap();
        fs::write(slot.join("save.dat"), b"story-progress-v1").unwrap();

        let zip_path = temp.path().join("backups").join("my-saves.zip");
        let msg = backup_saves_zip(&data_dir, &zip_path).unwrap();
        assert!(msg.contains("Backed up 1 save files"), "{msg}");
        assert!(zip_path.is_file());

        // Modify live saves and add old marker, then restore from zip
        let saves_root = data_dir.join(TITLE).join("saves");
        fs::write(slot.join("save.dat"), b"overwritten").unwrap();
        fs::write(saves_root.join("extra.tmp"), b"old").unwrap();

        let restore_msg = restore_saves_zip(&zip_path, &data_dir).unwrap();
        assert!(restore_msg.contains("Restored 1 save files"), "{restore_msg}");
        assert_eq!(
            fs::read(slot.join("save.dat")).unwrap(),
            b"story-progress-v1"
        );
        assert!(!saves_root.join("extra.tmp").exists());
        let backups = fs::read_dir(data_dir.join(TITLE))
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with("saves-backup-"))
            .count();
        assert_eq!(backups, 1);
    }

    #[test]
    fn pre_update_save_backup_snapshots_saves_profiles_and_storage_and_rotates() {
        let temp = tempfile::tempdir().unwrap();
        let data_dir = temp.path().join("Port").join("data");
        let empty_dir = temp.path().join("EmptyData");
        fs::create_dir_all(&empty_dir).unwrap();
        let slot = data_dir
            .join(TITLE)
            .join("saves")
            .join("0009000000000001")
            .join("SARC0001~slot");
        fs::create_dir_all(&slot).unwrap();
        fs::write(slot.join("story.sav"), b"mission-42").unwrap();
        let prof_slot = data_dir
            .join(TITLE)
            .join("save-profiles")
            .join("alt-run")
            .join("saves");
        fs::create_dir_all(&prof_slot).unwrap();
        fs::write(prof_slot.join("alt.sav"), b"alt-mission").unwrap();
        let storage_dir = data_dir.join(TITLE).join("storage");
        fs::create_dir_all(&storage_dir).unwrap();
        fs::write(storage_dir.join("cache.dat"), b"storage-bytes").unwrap();

        let mirror = temp.path().join("LocalAppData").join("DukkanGames").join("Port").join("save-backups");
        let manual_keep = data_dir.join(TITLE).join("save-backups").join("manual-backup.zip");
        fs::create_dir_all(manual_keep.parent().unwrap()).unwrap();
        fs::write(&manual_keep, b"user-manual-zip").unwrap();

        assert!(has_backup_worthy_game_data(&data_dir));
        assert!(!has_backup_worthy_game_data(&empty_dir));

        for rev in 1..=7 {
            let paths = backup_saves_before_update_with_mirror(
                &format!("0.7.5-dukkangames.{rev}"),
                &[empty_dir.clone(), data_dir.clone(), data_dir.clone()],
                Some(&mirror),
            )
            .unwrap();
            assert_eq!(paths.len(), 2, "Should write local + mirror backup once per unique data dir");
        }

        // Verify latest backup zip contains saves/, save-profiles/, and storage/
        let latest_local = fs::read_dir(data_dir.join(TITLE).join("save-backups"))
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .find(|p| p.file_name().unwrap().to_string_lossy().starts_with("pre-update-"))
            .unwrap();
        let mut archive = zip::ZipArchive::new(fs::File::open(&latest_local).unwrap()).unwrap();
        let arc_names: Vec<String> = (0..archive.len())
            .map(|i| archive.by_index(i).unwrap().name().to_owned())
            .collect();
        assert!(arc_names.iter().any(|n| n.starts_with("saves/")), "{arc_names:?}");
        assert!(arc_names.iter().any(|n| n == "save-profiles/alt-run/saves/alt.sav"), "{arc_names:?}");
        assert!(arc_names.iter().any(|n| n == "storage/cache.dat"), "{arc_names:?}");

        // Active saves & user manual backups remain untouched; auto-backups rotate at 5
        assert_eq!(fs::read(slot.join("story.sav")).unwrap(), b"mission-42");
        assert!(manual_keep.is_file());
        let local_autos = fs::read_dir(data_dir.join(TITLE).join("save-backups"))
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with("pre-update-"))
            .count();
        let mirror_autos = fs::read_dir(&mirror)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with("pre-update-"))
            .count();
        assert_eq!(local_autos, 5);
        assert_eq!(mirror_autos, 5);
    }

    #[test]
    fn saves_vault_disabled_when_save_profiles_active_and_blobs_validated() {
        let temp = tempfile::tempdir().unwrap();
        let active = temp.path().join("Active");
        let vault = temp.path().join("Vault");
        let slot = active.join(TITLE).join("saves").join("0009000000000001").join("SARC0001~slot");
        fs::create_dir_all(&slot).unwrap();
        fs::write(slot.join("story.sav"), b"chapter-5").unwrap();
        let profiles = active.join(TITLE).join("save-profiles");
        fs::create_dir_all(&profiles).unwrap();
        fs::write(profiles.join("profiles.json"), r#"{"activeId":"default","profiles":[]}"#).unwrap();

        assert_eq!(sync_saves_to_vault_with(&active, Some(&vault)).unwrap(), 0);
        assert!(!vault.exists());
        assert_eq!(
            auto_recover_saves_from_vault_in(&active, &[], Some(&vault), None, None).unwrap(),
            0
        );

        // inspect_container_dir rejects mismatched blobs file
        let vdir = write_xbox_save_container(
            temp.path(),
            "0009000000000001",
            "scid",
            "SARC0002~b",
            5,
            &[("0", b"ok")],
        );
        fs::write(vdir.join("blobs"), 1u32.to_le_bytes()).unwrap();
        assert!(inspect_container_dir(vdir.parent().unwrap(), true).0.is_some());
        fs::write(vdir.join("blobs"), 3u32.to_le_bytes()).unwrap();
        assert!(inspect_container_dir(vdir.parent().unwrap(), true).0.is_none());
    }

    #[test]
    fn find_saves_discovers_sibling_port_and_game_folders() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("GTA 6");
        let old_port_saves = root.join("DukkanGames Port").join("data").join(TITLE).join("saves").join("0009000000000001").join("t").join("SARC0001~x");
        fs::create_dir_all(&old_port_saves).unwrap();
        fs::write(old_port_saves.join("v1"), b"save-bytes").unwrap();

        let new_data = root.join("DukkanGames Port v2").join("data");
        fs::create_dir_all(&new_data).unwrap();
        let found = find_saves(&new_data, None);
        assert!(
            found.iter().any(|s| s.data_dir == root.join("DukkanGames Port").join("data") && s.slots == 1),
            "Expected sibling old Port data folder in find_saves: {found:?}"
        );
    }

    #[test]
    fn saves_vault_mirrors_and_auto_recovers_only_when_active_empty() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("isolated").join("port");
        let active = root.join("GamePort").join("data");
        let vault = root.join("LocalAppData").join("DukkanGames").join("Port").join("SavesVault").join("latest");
        let active_slot = active.join(TITLE).join("saves").join("0009000000000001").join("SARC0001~slot");
        fs::create_dir_all(&active_slot).unwrap();
        fs::write(active_slot.join("story.sav"), b"chapter-3").unwrap();

        let synced = sync_saves_to_vault_with(&active, Some(&vault)).unwrap();
        assert_eq!(synced, 1);
        assert_eq!(
            fs::read(vault.join(TITLE).join("saves").join("0009000000000001").join("SARC0001~slot").join("story.sav")).unwrap(),
            b"chapter-3"
        );

        // Simulate accidental deletion of active saves folder; vault must never be emptied
        fs::remove_dir_all(&active).unwrap();
        assert_eq!(sync_saves_to_vault_with(&active, Some(&vault)).unwrap(), 0);
        assert!(has_saved_game_data(&vault));

        // Fresh/reinstalled active dir automatically recovers saves from vault
        let fresh_active = root.join("NewInstall").join("data");
        let recovered = auto_recover_saves_from_vault_in(&fresh_active, &[], Some(&vault), None, None).unwrap();
        assert_eq!(recovered, 1);
        assert_eq!(
            fs::read(fresh_active.join(TITLE).join("saves").join("0009000000000001").join("SARC0001~slot").join("story.sav")).unwrap(),
            b"chapter-3"
        );

        // Once active saves exist, auto_recover refuses to touch or overwrite them
        fs::write(fresh_active.join(TITLE).join("saves").join("0009000000000001").join("SARC0001~slot").join("story.sav"), b"chapter-9-newer").unwrap();
        assert_eq!(auto_recover_saves_from_vault_in(&fresh_active, &[], Some(&vault), None, None).unwrap(), 0);
        assert_eq!(
            fs::read(fresh_active.join(TITLE).join("saves").join("0009000000000001").join("SARC0001~slot").join("story.sav")).unwrap(),
            b"chapter-9-newer"
        );
    }

    fn write_xbox_save_container(
        data_dir: &Path,
        xuid: &str,
        scid: &str,
        container: &str,
        rev: u64,
        blobs: &[(&str, &[u8])],
    ) -> PathBuf {
        let vdir = data_dir
            .join(TITLE)
            .join("saves")
            .join(xuid)
            .join(scid)
            .join(container)
            .join(format!("v{rev}"));
        fs::create_dir_all(&vdir).unwrap();
        let mut manifest = Vec::new();
        let push_str = |buf: &mut Vec<u8>, s: &str| {
            buf.extend_from_slice(&(s.len() as u32).to_le_bytes());
            buf.extend_from_slice(s.as_bytes());
        };
        push_str(&mut manifest, container);
        push_str(&mut manifest, container);
        for (name, _) in blobs {
            push_str(&mut manifest, name);
        }
        fs::write(vdir.join("manifest"), &manifest).unwrap();
        for (i, (_, data)) in blobs.iter().enumerate() {
            fs::write(vdir.join(i.to_string()), data).unwrap();
        }
        vdir
    }

    #[test]
    fn save_progression_scorer_prefers_campaign_over_empty_settings_and_tutorial() {
        let temp = tempfile::tempdir().unwrap();
        let settings_only = temp.path().join("SettingsOnly");
        write_xbox_save_container(
            &settings_only,
            "0009000000000001",
            "scid",
            "SettingsProfileSettings",
            50,
            &[("0", b"settings-data")],
        );

        let campaign = temp.path().join("Campaign");
        write_xbox_save_container(
            &campaign,
            "0009000000000001",
            "scid",
            "SARC0001~slot1",
            104,
            &[("0", &vec![b'A'; 4096])],
        );
        write_xbox_save_container(
            &campaign,
            "0009000000000001",
            "scid",
            "SARC0002~slot2",
            104,
            &[("0", &vec![b'B'; 4096])],
        );
        // Corrupt newer v105 (manifest without blob 0) must fall back to valid v104
        let corrupt_v105 = campaign
            .join(TITLE)
            .join("saves")
            .join("0009000000000001")
            .join("scid")
            .join("SARC0001~slot1")
            .join("v105");
        fs::create_dir_all(&corrupt_v105).unwrap();
        fs::write(corrupt_v105.join("manifest"), b"bad").unwrap();

        let tutorial = temp.path().join("Tutorial");
        write_xbox_save_container(
            &tutorial,
            "0009000000000001",
            "scid",
            "SARC0001~slot1",
            1,
            &[("0", b"tiny")],
        );

        let s_settings = score_save_data_dir(&settings_only);
        let s_tutorial = score_save_data_dir(&tutorial);
        let s_campaign = score_save_data_dir(&campaign);
        assert_eq!(s_settings.valid_story_slots, 0);
        assert_eq!(s_tutorial.valid_story_slots, 1);
        assert_eq!(s_campaign.valid_story_slots, 2);
        assert_eq!(s_campaign.max_story_revision, 104);
        assert!(s_campaign > s_tutorial);
        assert!(s_tutorial > s_settings);

        // Recovering into tutorial active dir must install campaign and preserve tutorial in saves-backup-*
        let recovered = auto_recover_saves_from_vault_with(&tutorial, &[campaign.clone()], Some(&settings_only)).unwrap();
        assert!(recovered > 0);
        assert_eq!(score_save_data_dir(&tutorial).valid_story_slots, 2);
        let has_backup = fs::read_dir(tutorial.join(TITLE))
            .unwrap()
            .flatten()
            .any(|e| e.file_name().to_string_lossy().starts_with("saves-backup-"));
        assert!(has_backup, "Expected displaced active saves to be backed up in saves-backup-*");
    }

    #[test]
    fn saves_vault_sync_never_downgrades_higher_progression_campaign() {
        let temp = tempfile::tempdir().unwrap();
        let vault = temp.path().join("Vault");
        let active_settings = temp.path().join("ActiveSettingsOnly");
        let active_tutorial = temp.path().join("ActiveTutorial");

        write_xbox_save_container(
            &vault,
            "0009000000000001",
            "scid",
            "SARC0001~slot1",
            104,
            &[("0", &vec![b'X'; 2048])],
        );
        write_xbox_save_container(
            &active_settings,
            "0009000000000001",
            "scid",
            "SettingsProfileSettings",
            200,
            &[("0", b"settings")],
        );
        write_xbox_save_container(
            &active_tutorial,
            "0009000000000001",
            "scid",
            "SARC0001~slot1",
            1,
            &[("0", b"tiny")],
        );

        assert_eq!(sync_saves_to_vault_with(&active_settings, Some(&vault)).unwrap(), 0);
        assert_eq!(sync_saves_to_vault_with(&active_tutorial, Some(&vault)).unwrap(), 0);
        assert_eq!(score_save_data_dir(&vault).max_story_revision, 104);
    }

    #[test]
    fn auto_recover_saves_never_overwrites_newer_revision_with_larger_older_byte_size() {
        let temp = tempfile::tempdir().unwrap();
        let active = temp.path().join("Active");
        let older_sibling = temp.path().join("OlderSibling");

        // Active save: SARC0004\v200 (10,000 B) + SARC0015\v142 (543,552 B)
        write_xbox_save_container(
            &active,
            "0009000000000001",
            "scid",
            "SARC0004",
            200,
            &[("0", &vec![b'A'; 10_000])],
        );
        write_xbox_save_container(
            &active,
            "0009000000000001",
            "scid",
            "SARC0015",
            142,
            &[("0", &vec![b'B'; 543_552])],
        );

        // Older sibling save: SARC0004\v200 (10,000 B) + SARC0015\v36 (546,000 B - larger raw size!)
        write_xbox_save_container(
            &older_sibling,
            "0009000000000001",
            "scid",
            "SARC0004",
            200,
            &[("0", &vec![b'A'; 10_000])],
        );
        write_xbox_save_container(
            &older_sibling,
            "0009000000000001",
            "scid",
            "SARC0015",
            36,
            &[("0", &vec![b'C'; 546_000])],
        );

        let active_score = score_save_data_dir(&active);
        let sibling_score = score_save_data_dir(&older_sibling);
        assert_eq!(active_score.max_story_revision, 200);
        assert_eq!(sibling_score.max_story_revision, 200);
        assert_eq!(active_score.sum_story_revisions, 342);
        assert_eq!(sibling_score.sum_story_revisions, 236);
        assert!(active_score > sibling_score, "v142 must outrank larger v36");

        let recovered = auto_recover_saves_from_vault_in(
            &active,
            &[older_sibling],
            None,
            None,
            None,
        )
        .unwrap();
        assert_eq!(recovered, 0, "older v36 sibling must not overwrite active v142");
        assert!(
            active
                .join(TITLE)
                .join("saves")
                .join("0009000000000001")
                .join("scid")
                .join("SARC0015")
                .join("v142")
                .is_dir(),
            "SARC0015\\v142 must stay intact"
        );
        let has_backup = fs::read_dir(active.join(TITLE))
            .unwrap()
            .flatten()
            .any(|e| e.file_name().to_string_lossy().starts_with("saves-backup-"));
        assert!(!has_backup, "no spurious saves-backup-* should be created");
    }

    #[test]
    fn all_preset_game_settings_persist_cleanly_to_settings_ini() {
        let dir = tempfile::tempdir().unwrap();
        for engine in ["classic", "native"] {
            for mode in ["6gb-vram", "8gb-vram", "10gb-vram", "12gb-vram", "16gb-vram", "24gb-vram"] {
                let profile = recommend_hardware_profile_for_engine(
                    "NVIDIA GeForce RTX 4070", 12.0, 12, "AMD Ryzen 5 5600", mode, None, engine,
                );
                let changes: crate::settings::Values = profile
                    .game_settings
                    .iter()
                    .map(|(&k, &v)| (k.to_owned(), v.to_owned()))
                    .collect();
                let sub = dir.path().join(format!("{engine}-{mode}"));
                fs::create_dir_all(&sub).unwrap();
                crate::settings::save(&sub, &changes)
                    .unwrap_or_else(|e| panic!("Preset {engine}/{mode} failed writing settings.ini: {e:#}"));
                let reloaded = crate::settings::load(&sub).unwrap();
                for (k, v) in &changes {
                    if v == crate::settings::DEFAULT {
                        assert!(
                            reloaded.get(k).is_none_or(|rv| rv == crate::settings::DEFAULT),
                            "Preset {engine}/{mode} key {k} should remain default after reload, got {:?}",
                            reloaded.get(k)
                        );
                    } else {
                        assert_eq!(
                            reloaded.get(k).map(String::as_str),
                            Some(v.as_str()),
                            "Preset {engine}/{mode} key {k} did not round-trip through settings.ini"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn auto_find_game_dir_prefers_full_game_over_stub_and_ignores_junk() {
        let temp = tempfile::tempdir().unwrap();
        let base = temp.path().join("Launcher");
        let exe_dir = temp.path().join("ExeDir");
        let user_root = temp.path().join("UserProfile");
        let drive_root = temp.path().join("FixedDrive");
        fs::create_dir_all(&base).unwrap();
        fs::create_dir_all(&exe_dir).unwrap();
        fs::create_dir_all(&user_root).unwrap();
        fs::create_dir_all(&drive_root).unwrap();

        // Junk folder with no game exe must be ignored.
        let junk = drive_root.join("RandomJunk").join("GTA 6");
        fs::create_dir_all(&junk).unwrap();
        fs::write(junk.join("readme.txt"), b"not the game").unwrap();

        // Earlier remembered stub has game exe without appdata0.rpf.
        let stub = temp.path().join("StubGame");
        fs::create_dir_all(&stub).unwrap();
        fs::write(stub.join(crate::config::GAME_EXE), b"stub").unwrap();

        // Mock fixed drive full game folder with both exe and appdata0.rpf.
        let full = drive_root.join("GTA 6").join("Game Files");
        fs::create_dir_all(&full).unwrap();
        fs::write(full.join(crate::config::GAME_EXE), b"full").unwrap();
        fs::write(full.join("appdata0.rpf"), b"rpf").unwrap();

        let found = auto_find_game_dir_with_roots(
            Some(&base),
            Some(&exe_dir),
            Some(&stub),
            &[user_root.clone()],
            &[drive_root.clone()],
        );
        assert_eq!(found.as_deref(), Some(full.as_path()));

        // Without any full game folder, falls back to the stub folder.
        let found_stub_only = auto_find_game_dir_with_roots(
            Some(&base),
            Some(&exe_dir),
            Some(&stub),
            &[user_root],
            &[],
        );
        assert_eq!(found_stub_only.as_deref(), Some(stub.as_path()));

        // With only junk present, returns None.
        let found_none = auto_find_game_dir_with_roots(
            Some(&base),
            Some(&exe_dir),
            None,
            &[],
            &[temp.path().join("EmptyDrive")],
        );
        assert_eq!(found_none, None);
    }

    #[test]
    fn smart_pagefile_picks_c_when_spacious_and_respects_ram_tiers() {
        let vols = vec![VolumeCandidate {
            drive: "C:".into(),
            is_fixed: true,
            is_ntfs: true,
            is_removable_or_usb: false,
            is_ssd: true,
            free_bytes: 100 * GIB,
        }];

        // <= 16.5 GB RAM -> 20480-32768 MB (needs 32 GiB + 25 GiB = 57 GiB).
        let p16 = plan_smart_pagefile(16.0, None, &vols, false).unwrap();
        assert_eq!(p16.target_drive, "C:");
        assert_eq!((p16.initial_mb, p16.max_mb), (20480, 32768));
        assert_eq!(p16.entries, vec!["C:\\pagefile.sys 20480 32768"]);
        assert!(!p16.keep_c_crash_dump);
        assert!(!p16.leave_system_managed);

        // <= 33 GB RAM -> 16384-24576 MB.
        let p32 = plan_smart_pagefile(32.0, None, &vols, false).unwrap();
        assert_eq!((p32.initial_mb, p32.max_mb), (16384, 24576));
        assert_eq!(p32.entries, vec!["C:\\pagefile.sys 16384 24576"]);

        // > 33 GB RAM with system managed on spacious C: -> leave system managed.
        let p64_managed = plan_smart_pagefile(64.0, None, &vols, true).unwrap();
        assert!(p64_managed.leave_system_managed);
        assert_eq!(p64_managed.entries, vec![r"?:\pagefile.sys"]);

        // > 33 GB RAM when not system managed -> 8192-16384 MB.
        let p64_custom = plan_smart_pagefile(64.0, None, &vols, false).unwrap();
        assert!(!p64_custom.leave_system_managed);
        assert_eq!((p64_custom.initial_mb, p64_custom.max_mb), (8192, 16384));
    }

    #[test]
    fn smart_pagefile_falls_back_to_internal_ssd_and_keeps_crash_dump() {
        let vols = vec![
            VolumeCandidate {
                drive: "C:".into(),
                is_fixed: true,
                is_ntfs: true,
                is_removable_or_usb: false,
                is_ssd: true,
                free_bytes: 12 * GIB, // too tight for 32+25 GiB, enough for 4 GiB crash dump
            },
            VolumeCandidate {
                drive: "U:".into(),
                is_fixed: true,
                is_ntfs: true,
                is_removable_or_usb: true, // USB must be rejected
                is_ssd: true,
                free_bytes: 500 * GIB,
            },
            VolumeCandidate {
                drive: "H:".into(),
                is_fixed: true,
                is_ntfs: true,
                is_removable_or_usb: false,
                is_ssd: false, // HDD must lose to SSD
                free_bytes: 500 * GIB,
            },
            VolumeCandidate {
                drive: "D:".into(),
                is_fixed: true,
                is_ntfs: true,
                is_removable_or_usb: false,
                is_ssd: true,
                free_bytes: 80 * GIB, // preferred game drive wins among SSDs
            },
            VolumeCandidate {
                drive: "E:".into(),
                is_fixed: true,
                is_ntfs: true,
                is_removable_or_usb: false,
                is_ssd: true,
                free_bytes: 200 * GIB,
            },
        ];

        let plan = plan_smart_pagefile(16.0, Some("D:\\Games\\GTA6"), &vols, false).unwrap();
        assert_eq!(plan.target_drive, "D:");
        assert!(plan.keep_c_crash_dump);
        assert_eq!(
            plan.entries,
            vec!["D:\\pagefile.sys 20480 32768", "C:\\pagefile.sys 1024 2048"]
        );

        let ps = smart_pagefile_ps_snippet(&plan);
        assert!(ps.contains("D:\\pagefile.sys 20480 32768"));
        assert!(ps.contains("C:\\pagefile.sys 1024 2048"));
        assert!(restore_default_pagefile_ps_snippet().contains("?:\\pagefile.sys"));
    }

    #[test]
    fn smart_pagefile_refuses_to_drop_below_15_gib_free() {
        let vols = vec![
            VolumeCandidate {
                drive: "C:".into(),
                is_fixed: true,
                is_ntfs: true,
                is_removable_or_usb: false,
                is_ssd: true,
                free_bytes: 40 * GIB, // < 32 + 25 GiB
            },
            VolumeCandidate {
                drive: "D:".into(),
                is_fixed: true,
                is_ntfs: true,
                is_removable_or_usb: false,
                is_ssd: true,
                free_bytes: 46 * GIB, // < 32 + 15 GiB = 47 GiB
            },
        ];
        assert!(plan_smart_pagefile(16.0, Some("D:"), &vols, false).is_none());
    }

    #[test]
    fn single_uac_setup_plan_combines_all_steps_and_handles_3010() {
        let pf = PagefilePlan {
            entries: vec!["C:\\pagefile.sys 16384 24576".into()],
            target_drive: "C:".into(),
            initial_mb: 16384,
            max_mb: 24576,
            keep_c_crash_dump: false,
            leave_system_managed: false,
            reason: "test".into(),
        };
        let plan = build_single_uac_setup_plan(
            Some(&pf),
            true,
            true,
            Some(Path::new(r"C:\Port\DukkanGamesEngine.exe")),
            Some(Path::new(r"C:\Port\classic.exe")),
            Some(Path::new(r"C:\Port\vc_redist.x64.exe")),
        );

        assert_eq!(
            plan.actions,
            vec!["pagefile", "hags", "devmode", "nvprofile", "vcredist"]
        );
        assert_eq!(plan.reboot_reasons, vec!["pagefile", "hags"]);
        assert!(plan.script.contains("PagingFiles"));
        assert!(plan.script.contains("HwSchMode"));
        assert!(plan.script.contains("AllowDevelopmentWithoutDevLicense"));
        assert!(plan.script.contains("nv-profile"));
        assert!(plan.script.contains("nvprofile"));
        assert!(plan.script.contains("vc_redist.x64.exe"));
        assert!(plan.script.contains("3010"));
        assert!(plan.script.contains("$script:vcredistReboot = $true"));
    }
}

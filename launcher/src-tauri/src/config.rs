use std::{
    collections::BTreeMap,
    env, fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::settings::{self, DEFAULT, SETTINGS};

pub const GAME_EXE: &str = "game_scarlett_master.exe";
pub const ENGINE_AUTO: &str = "auto";
pub const ENGINE_CLASSIC: &str = "classic";
pub const ENGINE_NATIVE: &str = "native";
pub const DEFAULT_ENGINE: &str = ENGINE_AUTO;

/// Normalizes an engine selector to `"auto"`, `"classic"`, or `"native"`.
pub fn normalize_engine_mode(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        ENGINE_CLASSIC => ENGINE_CLASSIC.into(),
        ENGINE_NATIVE => ENGINE_NATIVE.into(),
        _ => ENGINE_AUTO.into(),
    }
}

/// Third-party bindings compatibility is enabled by default for imported profiles.
pub fn third_party_bindings() -> bool {
    true
}

pub const FG_CAMERA_REAL: &str = "real";
pub const FG_CAMERA_PROJECTION: &str = "projection";

pub const THEME_TOKENS: &[&str] = &[
    "bg",
    "bg-elevated",
    "surface",
    "surface-hover",
    "border",
    "border-strong",
    "fg",
    "fg-muted",
    "fg-subtle",
    "accent",
    "accent-fg",
    "ok",
    "warn",
    "danger",
];

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Paths {
    pub game_dir: PathBuf,
    pub larp_exe: PathBuf,
    pub data_dir: PathBuf,
    pub cache_dir: PathBuf,
    pub bindings: PathBuf,
    pub shader_replace: PathBuf,
    /// Extra mods folder (`LARP_MODS_DIR`), searched before `mods` beside DukkanGamesEngine.exe.
    pub mods_dir: PathBuf,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PlayStationInput {
    #[default]
    Auto,
    Native,
    Sdl,
}

mod ds_input {
    use super::PlayStationInput;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<PlayStationInput, D::Error> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct SavedInput {
            ds_input: Option<PlayStationInput>,
            #[serde(default)]
            ds_prefer_native: bool,
        }
        let saved = SavedInput::deserialize(deserializer)?;
        Ok(saved.ds_input.unwrap_or(if saved.ds_prefer_native {
            PlayStationInput::Native
        } else {
            PlayStationInput::Auto
        }))
    }

    pub fn serialize<S: Serializer>(mode: &PlayStationInput, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_map([("dsInput", mode)])
    }
}

fn deserialize_opt_mip_bias<'de, D: serde::Deserializer<'de>>(input: D) -> Result<Option<f32>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Bias {
        Text(String),
        Number(f32),
    }
    Ok(match Option::<Bias>::deserialize(input)? {
        Some(Bias::Number(v)) => Some(v),
        Some(Bias::Text(s)) => s.trim().parse::<f32>().ok(),
        None => None,
    })
}

fn default_true() -> bool {
    true
}

fn default_mip_bias_mode() -> String {
    "stable".into()
}

fn default_cpu_profile() -> String {
    "custom".into()
}

fn default_ds_ps5_feel() -> String {
    "auto".into()
}

fn default_xbox_led() -> String {
    "auto".into()
}

fn default_fg_camera() -> String {
    FG_CAMERA_REAL.into()
}

fn default_engine() -> String {
    DEFAULT_ENGINE.into()
}

fn default_pc_controls_mode_legacy() -> String {
    "jf_native".into()
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct LaunchOptions {
    #[serde(default = "default_engine")]
    pub engine: String,
    #[serde(default = "default_pc_controls_mode_legacy")]
    pub pc_controls_mode: String,
    pub console: String,
    pub resolution: String,
    pub skip_intro: bool,
    pub stream_budget: Option<u64>,
    pub card_budget: Option<u64>,
    pub kept_mips_mb: Option<u64>,
    pub texture_policy: Option<String>,
    pub quad_prewarm: bool,
    #[serde(default)]
    pub prewarm_reviewed: bool,
    pub rain_barriers: Option<String>,
    pub ultimate_edition: bool,
    pub vice_city_pack: bool,
    pub dlss_preset: String,
    pub dlss_int8: String,
    pub rt: String,
    #[serde(default, deserialize_with = "deserialize_opt_mip_bias")]
    pub mip_bias: Option<f32>,
    #[serde(default = "default_mip_bias_mode")]
    pub mip_bias_mode: String,
    /// Zero lets the runtime choose based on the available CPU threads.
    pub subrender_workers: u8,
    #[serde(default = "default_cpu_profile")]
    pub cpu_profile: String,
    #[serde(default)]
    pub workers_reviewed: bool,
    pub lazy_pipelines: bool,
    pub prepare_mode: String,
    pub perf_overlay: bool,
    pub hide_pipeline_banner: bool,
    #[serde(default = "default_true")]
    pub keyboard_mouse: bool,
    pub auto_minimize: bool,
    pub game_language: String,
    pub ultrawide: bool,
    pub allow_tearing: bool,
    pub vsync: bool,
    pub async_compute: bool,
    pub weather_fix: bool,
    #[serde(default)]
    pub weather_fix_reviewed: bool,
    #[serde(default)]
    pub console_reviewed: bool,
    pub rain_fix: bool,
    pub gpu_crash_diagnostics: bool,
    #[serde(flatten, with = "ds_input")]
    pub ds_input: PlayStationInput,
    pub ds_triggers: bool,
    pub ds_trigger_strength: String,
    pub ds_lightbar: String,
    #[serde(default = "default_xbox_led")]
    pub xbox_led: String,
    pub ds_haptics: bool,
    #[serde(default)]
    pub ds_speaker: bool,
    #[serde(default)]
    pub ds_speaker_reviewed: bool,
    #[serde(default = "default_true")]
    pub ds_police_radio: bool,
    #[serde(default = "default_ds_ps5_feel")]
    pub ds_ps5_feel: String,
    #[serde(default)]
    pub ds_haptics_gain_db: Option<i32>,
    #[serde(default)]
    pub ds_speaker_gain_db: Option<i32>,
    #[serde(default)]
    pub ds_haptics_log: bool,
    pub dstorage_cache_gb: Option<u64>,
    pub use_mfg_unlocker: bool,
    pub mfg_unlocker: PathBuf,
    pub shader_replace_mode: String,
    pub cpu_cores_policy: String,
    pub nvapi_cvv: bool,
    pub memory_mode: String,
    pub frame_generator: String,
    pub overlay_legacy: bool,
    #[serde(default = "default_fg_camera")]
    pub fg_camera: String,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

impl LaunchOptions {
    pub fn mip_bias_value(&self) -> String {
        self.mip_bias
            .map_or_else(|| self.mip_bias_mode.clone(), |v| v.to_string())
    }
}

fn prewarm_for_ram(bytes: u64) -> bool {
    bytes >= 40 * (1 << 30)
}

#[cfg(windows)]
pub(crate) fn host_ram() -> u64 {
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut memory = MEMORYSTATUSEX {
        dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // SAFETY: the writable buffer has the size recorded in dwLength.
    unsafe { GlobalMemoryStatusEx(&mut memory) }.map_or(0, |_| memory.ullTotalPhys)
}

#[cfg(not(windows))]
pub(crate) fn host_ram() -> u64 {
    0
}

impl Default for LaunchOptions {
    fn default() -> Self {
        Self {
            engine: DEFAULT_ENGINE.into(),
            pc_controls_mode: default_pc_controls_mode_legacy(),
            console: "series-s".into(),
            resolution: DEFAULT.into(),
            skip_intro: true,
            stream_budget: None,
            card_budget: None,
            kept_mips_mb: None,
            texture_policy: None,
            quad_prewarm: prewarm_for_ram(host_ram()),
            prewarm_reviewed: true,
            rain_barriers: None,
            ultimate_edition: false,
            vice_city_pack: false,
            dlss_preset: DEFAULT.into(),
            dlss_int8: "off".into(),
            rt: "hardware".into(),
            mip_bias: None,
            mip_bias_mode: default_mip_bias_mode(),
            subrender_workers: 0,
            cpu_profile: default_cpu_profile(),
            workers_reviewed: true,
            lazy_pipelines: false,
            prepare_mode: "fast".into(),
            perf_overlay: false,
            hide_pipeline_banner: false,
            keyboard_mouse: true,
            auto_minimize: true,
            game_language: "auto".into(),
            ultrawide: false,
            allow_tearing: true,
            vsync: false,
            async_compute: true,
            weather_fix: false,
            weather_fix_reviewed: true,
            console_reviewed: true,
            rain_fix: true,
            gpu_crash_diagnostics: false,
            ds_input: PlayStationInput::Auto,
            ds_triggers: true,
            ds_trigger_strength: "strong".into(),
            ds_lightbar: "dynamic".into(),
            xbox_led: default_xbox_led(),
            ds_haptics: true,
            ds_speaker: false,
            ds_speaker_reviewed: true,
            ds_police_radio: true,
            ds_ps5_feel: default_ds_ps5_feel(),
            ds_haptics_gain_db: None,
            ds_speaker_gain_db: None,
            ds_haptics_log: false,
            dstorage_cache_gb: None,
            use_mfg_unlocker: true,
            mfg_unlocker: PathBuf::new(),
            shader_replace_mode: "auto".into(),
            cpu_cores_policy: "fast".into(),
            nvapi_cvv: false,
            memory_mode: "auto".into(),
            frame_generator: "auto".into(),
            overlay_legacy: false,
            fg_camera: default_fg_camera(),
            extra: BTreeMap::new(),
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct Theme {
    pub preset: String,
    pub colors: settings::Values,
}

impl Default for Theme {
    fn default() -> Self {
        Self {
            preset: "dukkan".into(),
            colors: Default::default(),
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct DiscordRpc {
    pub enabled: bool,
    pub client_id: String,
    pub config_url: String,
    pub show_activity: bool,
}

impl Default for DiscordRpc {
    fn default() -> Self {
        Self {
            enabled: false,
            client_id: String::new(),
            config_url: String::new(),
            show_activity: true,
        }
    }
}

fn default_tune_mode() -> String {
    "8gb-vram".into()
}

/// Returns `"full"` for any Arabic Windows UI LANGID (primary language `LANG_ARABIC == 0x01`)
/// and `"off"` (English) for English or any other language.
pub fn arabic_mode_for_langid(langid: u16) -> &'static str {
    if (langid & 0x03ff) == 0x0001 {
        "full"
    } else {
        "off"
    }
}

#[cfg(windows)]
fn system_default_arabic_mode() -> &'static str {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetUserDefaultUILanguage() -> u16;
    }
    // Safety: GetUserDefaultUILanguage takes no arguments and returns a u16 LANGID.
    arabic_mode_for_langid(unsafe { GetUserDefaultUILanguage() })
}

#[cfg(not(windows))]
fn system_default_arabic_mode() -> &'static str {
    for key in ["LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Ok(val) = env::var(key) {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                return if trimmed.to_ascii_lowercase().starts_with("ar") {
                    "full"
                } else {
                    "off"
                };
            }
        }
    }
    "off"
}

fn default_arabic_mode() -> String {
    system_default_arabic_mode().into()
}

fn default_arabic_font() -> String {
    "ibm_plex".into()
}

fn default_update_channel() -> String {
    "stable".into()
}

pub const SUPPORTED_GAME_LANGUAGES: &[&str] = &[
    "auto", "en-US", "fr-FR", "de-DE", "it-IT", "es-ES", "es-MX", "pt-BR", "pt-PT", "ru-RU",
    "pl-PL", "ko-KR", "zh-CN", "zh-TW",
];

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Config {
    pub paths: Paths,
    pub launch: LaunchOptions,
    pub theme: Theme,
    pub discord: DiscordRpc,
    #[serde(default = "default_true")]
    pub simple_mode: bool,
    #[serde(default = "default_tune_mode")]
    pub auto_tune_mode: String,
    #[serde(default)]
    pub v10_tune_mode: Option<String>,
    #[serde(default)]
    pub vram_tier_style: Option<String>,
    #[serde(default)]
    pub vram_tier_styles: BTreeMap<String, String>,
    #[serde(default)]
    pub vram_resolutions: BTreeMap<String, String>,
    #[serde(default)]
    pub vram_tier_overrides: BTreeMap<String, BTreeMap<String, String>>,
    #[serde(default)]
    pub auto_tuned_signature: String,
    #[serde(default = "default_arabic_mode")]
    pub arabic_mode: String,
    #[serde(default = "default_arabic_font")]
    pub arabic_font: String,
    #[serde(default = "default_update_channel")]
    pub update_channel: String,
    #[serde(default)]
    pub active_profile: Option<String>,
    /// Informational record of the last resolved engine (`"native"` or `"classic"`),
    /// used only to detect engine switches; never trusted for readiness.
    #[serde(default)]
    pub last_active_engine: Option<String>,
    #[serde(default)]
    pub desktop_shortcuts_initialized: bool,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            paths: Paths::default(),
            launch: LaunchOptions::default(),
            theme: Theme::default(),
            discord: DiscordRpc::default(),
            simple_mode: true,
            auto_tune_mode: default_tune_mode(),
            v10_tune_mode: None,
            vram_tier_style: None,
            vram_tier_styles: BTreeMap::new(),
            vram_resolutions: BTreeMap::new(),
            vram_tier_overrides: BTreeMap::new(),
            auto_tuned_signature: String::new(),
            arabic_mode: default_arabic_mode(),
            arabic_font: default_arabic_font(),
            update_channel: default_update_channel(),
            active_profile: None,
            last_active_engine: None,
            desktop_shortcuts_initialized: false,
            extra: BTreeMap::new(),
        }
    }
}

pub const VRAM_RES_6GB: &[&str] = &["720p", "1080p"];
pub const VRAM_RES_8GB: &[&str] = &["1080p", "2k"];
pub const VRAM_RES_10GB: &[&str] = &["1080p", "2k"];
pub const VRAM_RES_12GB: &[&str] = &["1080p", "2k", "4k"];
pub const VRAM_RES_16GB: &[&str] = &["1080p", "2k", "4k"];
pub const VRAM_RES_24GB: &[&str] = &["1080p", "2k", "4k"];

const ALL_VRAM_RES_ORDER: &[&str] = &["720p", "1080p", "2k", "4k"];

fn is_valid_v10_card(mode: &str) -> bool {
    matches!(
        mode,
        "6gb-vram"
            | "8gb-vram"
            | "10gb-vram"
            | "12gb-vram"
            | "16gb-vram"
            | "24gb-vram"
            | "custom"
    )
}

fn is_vram_card_id(mode: &str) -> bool {
    matches!(
        mode,
        "6gb-vram" | "8gb-vram" | "10gb-vram" | "12gb-vram" | "16gb-vram" | "24gb-vram"
    )
}

pub fn available_vram_resolutions(mode: &str) -> &'static [&'static str] {
    match mode {
        "6gb-vram" => VRAM_RES_6GB,
        "8gb-vram" => VRAM_RES_8GB,
        "10gb-vram" => VRAM_RES_10GB,
        "12gb-vram" => VRAM_RES_12GB,
        "16gb-vram" => VRAM_RES_16GB,
        "24gb-vram" => VRAM_RES_24GB,
        _ => VRAM_RES_8GB,
    }
}

pub fn resolution_slug_to_dims(slug: &str) -> &'static str {
    match slug.trim().to_ascii_lowercase().as_str() {
        "720p" | "1280x720" => "1280x720",
        "1080p" | "1920x1080" => "1920x1080",
        "2k" | "1440p" | "2560x1440" => "2560x1440",
        "4k" | "2160p" | "3840x2160" => "3840x2160",
        _ => "1920x1080",
    }
}

fn res_rank(slug: &str) -> usize {
    ALL_VRAM_RES_ORDER
        .iter()
        .position(|&s| s == slug)
        .unwrap_or(1)
}

fn clamp_res_to_allowed(allowed: &'static [&'static str], slug: &'static str) -> &'static str {
    if allowed.contains(&slug) {
        return slug;
    }
    let rank = res_rank(slug);
    let max_allowed = allowed.last().copied().unwrap_or("1080p");
    if rank > res_rank(max_allowed) {
        max_allowed
    } else {
        allowed.first().copied().unwrap_or("1080p")
    }
}

pub fn default_vram_resolution_for_monitor(
    mode: &str,
    monitor_size: Option<(u32, u32)>,
) -> &'static str {
    let target = match monitor_size {
        Some((w, h)) if w >= 3840 && h >= 2160 => "4k",
        Some((w, h)) if w >= 2560 && h >= 1440 => "2k",
        Some((w, h)) if w >= 1920 && h >= 1080 => "1080p",
        Some((w, h)) if w > 0 && h > 0 => "720p",
        _ => "1080p",
    };
    clamp_res_to_allowed(available_vram_resolutions(mode), target)
}

pub fn normalize_vram_resolution_for_monitor(
    mode: &str,
    raw: Option<&str>,
    monitor_size: Option<(u32, u32)>,
) -> &'static str {
    let parsed = match raw.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        Some("720p" | "1280x720") => Some("720p"),
        Some("1080p" | "1920x1080") => Some("1080p"),
        Some("2k" | "1440p" | "2560x1440") => Some("2k"),
        Some("4k" | "2160p" | "3840x2160") => Some("4k"),
        _ => None,
    };
    let Some(slug) = parsed else {
        return default_vram_resolution_for_monitor(mode, monitor_size);
    };
    clamp_res_to_allowed(available_vram_resolutions(mode), slug)
}

pub fn is_valid_vram_override_key(key: &str) -> bool {
    let Some((card, res)) = key.split_once(':') else {
        return false;
    };
    is_vram_card_id(card) && available_vram_resolutions(card).contains(&res)
}

impl Config {
    pub fn initial(base: &Path) -> Self {
        let from_env = |key| {
            env::var_os(key)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        };
        let cwd = env::current_dir().ok();
        let launcher = env::current_exe().ok();
        let beside = launcher.as_deref().and_then(Path::parent);
        let beside_game = beside.map(|d| d.join("Game Files"));
        let parent_game = beside.and_then(Path::parent).map(|p| p.join("Game Files"));
        let game_dir = from_env("LARP_GAME_DIR")
            .or_else(|| {
                [
                    cwd.as_deref(),
                    beside,
                    beside_game.as_deref(),
                    beside.and_then(Path::parent),
                    parent_game.as_deref(),
                ]
                .into_iter()
                .flatten()
                .find(|dir| dir.join(GAME_EXE).is_file())
                .map(Path::to_owned)
            })
            .or_else(|| {
                if cfg!(test) {
                    None
                } else {
                    let found = crate::pcsetup::auto_find_game_dir(Some(base))?;
                    let _ = crate::dukkan_config::sync_game_path_default(&found);
                    Some(found)
                }
            })
            .unwrap_or_default();
        let larp_exe = [beside, cwd.as_deref(), Some(game_dir.as_path())]
            .into_iter()
            .flatten()
            .filter(|dir| !dir.as_os_str().is_empty())
            .flat_map(|dir| {
                [
                    dir.join("DukkanGamesEngine.exe"),
                    dir.join("bin").join("DukkanGamesEngine.exe"),
                    dir.join("tequila.exe"),
                    dir.join("bin").join("tequila.exe"),
                    dir.join("larp.exe"),
                    dir.join("bin").join("larp.exe"),
                ]
            })
            .find(|file| file.is_file())
            .unwrap_or_default();
        let bindings = from_env("LARP_MNK_BINDINGS").unwrap_or_else(|| {
            let file = game_dir.join("bindings.ini");
            if file.is_absolute() && file.is_file() {
                file
            } else {
                PathBuf::new()
            }
        });
        let data_dir = from_env("LARP_DATA_DIR").unwrap_or_else(|| {
            Self::default_data_dir_with_appdata(
                base,
                &game_dir,
                if cfg!(test) {
                    None
                } else {
                    crate::pcsetup::persistent_appdata_data_dir()
                },
            )
        });
        let pc_controls_mode = "jf_native".into();
        Self {
            paths: Paths {
                game_dir,
                larp_exe,
                data_dir,
                bindings,
                cache_dir: from_env("LARP_CACHE_DIR")
                    .map(|p| resolve_native_cache_dir(&p))
                    .unwrap_or_else(|| base.join("cache-native")),
                shader_replace: from_env("LARP_SHADER_REPLACE").unwrap_or_default(),
                mods_dir: from_env("LARP_MODS_DIR").unwrap_or_default(),
            },
            launch: LaunchOptions {
                pc_controls_mode,
                ..LaunchOptions::default()
            },
            ..Self::default()
        }
    }

    pub fn default_data_dir_with_appdata(
        base: &Path,
        game_dir: &Path,
        appdata_data: Option<PathBuf>,
    ) -> PathBuf {
        let portable = base.join("data");
        let packaged = game_dir.join("data");
        if crate::pcsetup::has_saved_game_data(&portable) {
            portable
        } else if packaged.is_absolute()
            && packaged.is_dir()
            && crate::pcsetup::has_saved_game_data(&packaged)
        {
            packaged
        } else if let Some(vault_data) = appdata_data
            && !vault_data.as_os_str().is_empty()
        {
            vault_data
        } else {
            portable
        }
    }

    pub fn read_saved(base: &Path) -> Result<Option<Self>> {
        let path = base.join("launcher-config.json");
        match fs::read(&path) {
            Ok(bytes) => Self::parse_saved(&bytes)
                .map(Some)
                .with_context(|| format!("Reading {}", path.display())),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error).with_context(|| format!("Opening {}", path.display())),
        }
    }

    pub(crate) fn parse_saved(bytes: &[u8]) -> Result<Self> {
        let json = std::str::from_utf8(bytes)?;
        Ok(serde_json::from_str(json.trim_start_matches('\u{feff}'))?)
    }

    #[allow(dead_code)]
    pub(crate) fn repair_values(&mut self) -> bool {
        sanitize_launch_options(&mut self.launch)
    }

    pub fn load(base: &Path) -> Result<Self> {
        match Self::read_saved(base)? {
            Some(mut config) => {
                let beside = env::current_exe()
                    .ok()
                    .and_then(|exe| exe.parent().map(Path::to_owned));
                let mut dirty = migrate_core_exe(&mut config.paths, beside.as_deref());
                if let Some(dir) = beside.as_deref()
                    && follow_matching_engine(
                        &mut config.paths,
                        dir,
                        env!("DUKKAN_PORT_BUILD_ID"),
                        crate::updater::installed_build_id,
                    )
                {
                    dirty = true;
                }
                let resolved_cache = resolve_native_cache_dir(&config.paths.cache_dir);
                if resolved_cache != config.paths.cache_dir {
                    config.paths.cache_dir = resolved_cache;
                    dirty = true;
                }
                let norm_engine = normalize_engine_mode(&config.launch.engine);
                if config.launch.engine != norm_engine {
                    config.launch.engine = norm_engine;
                    dirty = true;
                }
                if !matches!(config.launch.pc_controls_mode.as_str(), "jf_native" | "classic") {
                    config.launch.pc_controls_mode = "jf_native".into();
                    dirty = true;
                }
                let workers = config.launch.subrender_workers;
                if workers != 0 && !(5..=8).contains(&workers) {
                    config.launch.subrender_workers = workers.clamp(5, 8);
                    dirty = true;
                }
                if config.launch.rt != "hardware" {
                    config.launch.rt = "hardware".into();
                    dirty = true;
                }
                if config.launch.cpu_profile == crate::cpu_profile::RETIRED_HYBRID_LARGE {
                    config.launch.cpu_profile = "hybrid".into();
                    dirty = true;
                }
                // P0-9: one-time migration of legacy dualsenseSpeaker: true -> dsSpeaker: false, dsSpeakerReviewed: true,
                // clearing dualsenseSpeaker so rollback does not re-enable it.
                if let Some(legacy_speaker) = config.launch.extra.remove("dualsenseSpeaker") {
                    if legacy_speaker.as_bool() == Some(true) && !config.launch.ds_speaker_reviewed {
                        config.launch.ds_speaker = false;
                        config.launch.ds_speaker_reviewed = true;
                    } else if legacy_speaker.as_bool() == Some(true) && config.launch.ds_speaker {
                        config.launch.ds_speaker = false;
                        config.launch.ds_speaker_reviewed = true;
                    }
                    dirty = true;
                }
                if !config.launch.ds_speaker_reviewed {
                    review_ds_speaker(&mut config.launch);
                    dirty = true;
                }
                if !theme_preset_supported(&config.theme.preset) || !config.theme.colors.is_empty() {
                    config.theme.preset = "dukkan".into();
                    config.theme.colors.clear();
                    dirty = true;
                }
                if sanitize_launch_options(&mut config.launch) {
                    dirty = true;
                }
                // Restore v10TuneMode if present (migrating legacy series-x/ps5-pro), otherwise normalize autoTuneMode.
                if let Some(v10) = config.v10_tune_mode.as_deref().map(str::trim) {
                    let migrated = match v10.to_ascii_lowercase().as_str() {
                        "series-x" | "xsx" | "xbox-x" => Some("12gb-vram"),
                        "ps5-pro" | "ps5pro" | "ps5_pro" => Some("16gb-vram"),
                        other if is_valid_v10_card(other) => {
                            if other == "custom" {
                                Some("custom")
                            } else {
                                Some(crate::pcsetup::normalize_tune_mode(other))
                            }
                        }
                        _ => None,
                    };
                    if let Some(card) = migrated {
                        if config.auto_tune_mode != card {
                            config.auto_tune_mode = card.to_owned();
                            dirty = true;
                        }
                        if config.v10_tune_mode.as_deref() != Some(card) {
                            config.v10_tune_mode = Some(card.to_owned());
                            dirty = true;
                        }
                    } else {
                        let normalized_tune_mode =
                            if config.auto_tune_mode.trim().eq_ignore_ascii_case("custom") {
                                "custom"
                            } else {
                                crate::pcsetup::normalize_tune_mode(&config.auto_tune_mode)
                            };
                        if config.auto_tune_mode != normalized_tune_mode {
                            config.auto_tune_mode = normalized_tune_mode.into();
                            dirty = true;
                        }
                        config.v10_tune_mode = Some(config.auto_tune_mode.clone());
                        dirty = true;
                    }
                } else {
                    let normalized_tune_mode =
                        if config.auto_tune_mode.trim().eq_ignore_ascii_case("custom") {
                            "custom"
                        } else {
                            crate::pcsetup::normalize_tune_mode(&config.auto_tune_mode)
                        };
                    if config.auto_tune_mode != normalized_tune_mode {
                        config.auto_tune_mode = normalized_tune_mode.into();
                        dirty = true;
                    }
                }
                if !SUPPORTED_GAME_LANGUAGES.contains(&config.launch.game_language.as_str()) {
                    config.launch.game_language = "auto".into();
                    dirty = true;
                }
                if config.vram_tier_style.take().is_some() {
                    dirty = true;
                }
                if !config.vram_tier_styles.is_empty() {
                    config.vram_tier_styles.clear();
                    dirty = true;
                }
                config.vram_resolutions.retain(|k, v| {
                    if !is_vram_card_id(k) {
                        dirty = true;
                        return false;
                    }
                    let normalized = normalize_vram_resolution_for_monitor(k, Some(v.as_str()), None);
                    if v != normalized {
                        *v = normalized.into();
                        dirty = true;
                    }
                    true
                });
                config.vram_tier_overrides.retain(|k, map| {
                    if !is_valid_vram_override_key(k) {
                        dirty = true;
                        return false;
                    }
                    let before = map.len();
                    map.retain(|sk, sv| !sk.trim().is_empty() && !sv.trim().is_empty());
                    if map.len() != before {
                        dirty = true;
                    }
                    if map.is_empty() {
                        dirty = true;
                        return false;
                    }
                    true
                });
                let normalized_ar_mode = crate::arabic_mod::normalize_mode(&config.arabic_mode);
                if normalized_ar_mode != config.arabic_mode {
                    config.arabic_mode = normalized_ar_mode;
                    dirty = true;
                }
                let normalized_ar_font = crate::arabic_mod::normalize_font(&config.arabic_font);
                if normalized_ar_font != config.arabic_font {
                    config.arabic_font = normalized_ar_font;
                    dirty = true;
                }
                if dirty {
                    let _ = config.save(base);
                }
                Ok(config)
            }
            None => Ok(Self::initial(base)),
        }
    }

    pub fn save(&self, base: &Path) -> Result<()> {
        self.validate()?;
        let mut bytes = serde_json::to_vec_pretty(self)?;
        bytes.push(b'\n');
        let path = base.join("launcher-config.json");
        if let Ok(original) = fs::read(&path)
            && Self::parse_saved(&original).is_err()
        {
            let _ = backup_unreadable(&path, &original);
        }
        settings::atomic_write(&path, &bytes)
    }

    pub fn validate(&self) -> Result<()> {
        let options = &self.launch;
        ensure!(
            engine_supported(&options.engine),
            "Choose a supported engine (auto, classic, or native)"
        );
        ensure!(
            matches!(options.pc_controls_mode.as_str(), "jf_native" | "classic"),
            "Choose a supported PC controls mode"
        );
        ensure!(
            matches!(options.console.as_str(), "series-x" | "series-s"),
            "Choose a console"
        );
        ensure!(
            options.resolution == DEFAULT
                || SETTINGS.iter().any(|def| {
                    def.key == "resolution"
                        && def
                            .choices
                            .iter()
                            .any(|choice| choice.text == options.resolution)
                }),
            "Choose a supported resolution"
        );
        ensure!(
            matches!(
                options.dlss_preset.as_str(),
                "default" | "O" | "N" | "M" | "L" | "K" | "J" | "E" | "D" | "C" | "B" | "A"
            ),
            "Choose a supported DLSS preset"
        );
        ensure!(
            matches!(
                options.dlss_int8.as_str(),
                "off"
                    | "auto-precision"
                    | "auto-performance"
                    | "m-int8"
                    | "m-perf"
                    | "l-int8"
                    | "l-perf"
            ),
            "Choose a supported DLSS INT8 mode"
        );
        ensure!(
            matches!(options.rt.as_str(), "hardware" | "off"),
            "Choose a ray tracing mode"
        );
        ensure!(
            SUPPORTED_GAME_LANGUAGES.contains(&options.game_language.as_str()),
            "Choose a supported game language"
        );
        ensure!(
            matches!(
                options.ds_trigger_strength.as_str(),
                "strong" | "medium" | "weak" | "off"
            ),
            "Choose a supported DualSense trigger strength"
        );
        ensure!(
            matches!(
                options.ds_lightbar.as_str(),
                "dynamic" | "off" | "blue" | "red" | "amber" | "magenta" | "white"
            ),
            "Choose a supported DualSense lightbar mode"
        );
        ensure!(
            matches!(options.ds_ps5_feel.as_str(), "auto" | "on" | "off"),
            "Choose a supported DualSense PS5 feel mode"
        );
        ensure!(
            !options.xbox_led.is_empty(),
            "Choose a supported Xbox controller LED mode"
        );
        ensure!(
            options.mip_bias.is_none_or(f32::is_finite)
                && mip_bias_mode_supported(&options.mip_bias_mode),
            "Mip bias must be a finite number or valid mode"
        );
        ensure!(
            matches!(options.prepare_mode.as_str(), "full" | "balanced" | "fast"),
            "Choose a supported shader preparation mode"
        );
        ensure!(
            matches!(
                options.shader_replace_mode.as_str(),
                "auto" | "native" | "pack"
            ),
            "Choose a supported shader replacement mode"
        );
        ensure!(
            matches!(
                options.cpu_cores_policy.as_str(),
                "fast" | "tiers" | "title" | "spread" | "free"
            ),
            "Choose a supported CPU thread placement policy"
        );
        ensure!(
            crate::cpu_profile::is_known(&options.cpu_profile),
            "Choose a supported CPU profile"
        );
        ensure!(
            fg_camera_supported(&options.fg_camera),
            "Choose a supported Frame Generation camera"
        );
        ensure!(
            matches!(options.memory_mode.as_str(), "auto" | "low_ram"),
            "Choose a supported pipeline memory mode"
        );
        ensure!(
            matches!(
                options.frame_generator.as_str(),
                "auto" | "dlss" | "fsr" | "mvfg" | "ditto" | "xess" | "skodar"
            ),
            "Choose a supported frame generator"
        );
        ensure!(
            matches!(options.subrender_workers, 0 | 5..=8),
            "Choose Auto to match your CPU or select 5 to 8 rendering threads."
        );
        for (label, value) in [
            ("Stream budget", options.stream_budget),
            ("Card budget", options.card_budget),
            ("Kept mip budget", options.kept_mips_mb),
        ] {
            ensure!(
                value.is_none_or(|amount| (1..=(u64::MAX >> 20)).contains(&amount)),
                "{label} must be a positive number of MB"
            );
        }
        ensure!(
            options
                .dstorage_cache_gb
                .is_none_or(|amount| amount <= (u64::MAX >> 30)),
            "DirectStorage cache cap is too large"
        );
        ensure!(theme_preset_supported(&self.theme.preset), "Unknown theme");
        for (key, value) in &self.theme.colors {
            let digits = value.strip_prefix('#').unwrap_or("");
            ensure!(
                THEME_TOKENS.contains(&key.as_str())
                    && digits.len() == 6
                    && digits.bytes().all(|digit| digit.is_ascii_hexdigit()),
                "Invalid theme color {key}"
            );
        }
        let client_id = self.discord.client_id.trim();
        ensure!(
            client_id.is_empty()
                || ((10..=24).contains(&client_id.len())
                    && client_id.bytes().all(|b| b.is_ascii_digit())),
            "Discord Application ID must be digits only (10-24 characters) or blank"
        );
        let config_url = self.discord.config_url.trim();
        ensure!(
            config_url.is_empty() || config_url.starts_with("https://"),
            "Discord RPC config URL must use https:// or be blank"
        );
        Ok(())
    }
}

pub fn engine_supported(engine: &str) -> bool {
    matches!(engine, ENGINE_AUTO | ENGINE_CLASSIC | ENGINE_NATIVE)
}

fn fg_camera_supported(value: &str) -> bool {
    matches!(value, FG_CAMERA_REAL | FG_CAMERA_PROJECTION)
}

fn mip_bias_mode_supported(value: &str) -> bool {
    matches!(value, "stable" | "auto-soft" | "auto" | "off")
}

pub fn theme_preset_supported(value: &str) -> bool {
    matches!(value, "dukkan" | "sunset" | "ember" | "obsidian" | "paper" | "zinc" | "chalk")
}

fn backup_unreadable(path: &Path, bytes: &[u8]) -> Result<()> {
    use std::io::Write;
    for index in 0u64.. {
        let backup = path.with_file_name(match index {
            0 => "launcher-config.json.bak".to_owned(),
            n => format!("launcher-config.json.bak.{n}"),
        });
        let context = || format!("Keeping the unreadable {} as {}", path.display(), backup.display());
        let mut file = match fs::File::create_new(&backup) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error).with_context(context),
        };
        if let Err(error) = file.write_all(bytes).and_then(|()| file.sync_all()) {
            drop(file);
            let _ = fs::remove_file(&backup);
            return Err(error).with_context(context);
        }
        return Ok(());
    }
    unreachable!("a free backup name always exists")
}

/// Maps standard engine cache directory names into strictly isolated sibling directories
/// for `"classic"` (`cache-classic`) or `"native"` (`cache-native`), preserving custom names.
pub fn map_cache_dir_for_engine(configured: &Path, engine: &str) -> PathBuf {
    let target_leaf = if engine.eq_ignore_ascii_case(ENGINE_CLASSIC) {
        "cache-classic"
    } else {
        "cache-native"
    };
    if configured.as_os_str().is_empty() {
        return PathBuf::from(target_leaf);
    }
    if let Some(name) = configured.file_name().and_then(|n| n.to_str()) {
        if name.eq_ignore_ascii_case(target_leaf) {
            return configured.to_path_buf();
        }
        if name.eq_ignore_ascii_case("cache")
            || name.eq_ignore_ascii_case("cache-v06")
            || name.eq_ignore_ascii_case("cache-v07")
            || name.eq_ignore_ascii_case("cache-v08")
            || name.eq_ignore_ascii_case("cache-classic")
            || name.eq_ignore_ascii_case("cache-native")
        {
            if let Some(parent) = configured.parent()
                && !parent.as_os_str().is_empty()
            {
                return parent.join(target_leaf);
            }
            return PathBuf::from(target_leaf);
        }
    }
    configured.join(target_leaf)
}

pub fn resolve_native_cache_dir(raw: &Path) -> PathBuf {
    if raw.as_os_str().is_empty() {
        return PathBuf::new();
    }
    map_cache_dir_for_engine(raw, ENGINE_NATIVE)
}

#[deprecated(note = "use resolve_native_cache_dir")]
pub fn resolve_v06_cache_dir(raw: &Path) -> PathBuf {
    resolve_native_cache_dir(raw)
}

pub fn absolute(path: &Path) -> Result<PathBuf> {
    ensure!(path.is_absolute(), "Choose an absolute path");
    Ok(path.to_owned())
}

fn is_in_source_tree(path: &Path) -> bool {
    path.ancestors().any(|dir| dir.join(".larp-root").is_file())
}

pub fn writable_dir(path: &Path) -> Result<PathBuf> {
    let path = absolute(path)?;
    let parent = path
        .ancestors()
        .find(|dir| dir.exists())
        .context("This drive does not exist")?;
    let resolved = parent.canonicalize()?;
    ensure!(resolved.is_dir(), "{} is a file", parent.display());
    ensure!(
        !is_in_source_tree(&resolved),
        "Choose a folder outside the source tree"
    );
    Ok(path)
}

pub fn data_dir(path: &Path) -> Result<PathBuf> {
    ensure!(
        !path.as_os_str().is_empty(),
        "Choose the data directory in Settings -> Folders first."
    );
    let dir = writable_dir(path)?;
    writable_dir(&dir.join("7952987A"))?;
    Ok(dir)
}

pub fn is_launcher_exe(path: &Path) -> bool {
    let by_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| {
            n.eq_ignore_ascii_case("DukkanGamesPort.exe")
                || n.eq_ignore_ascii_case("DukkanGamesLauncher.exe")
                || n.eq_ignore_ascii_case("larp-launcher.exe")
                || n.eq_ignore_ascii_case("tequila-launcher.exe")
        });
    if by_name {
        return true;
    }
    if let (Ok(given), Ok(current)) = (path.canonicalize(), env::current_exe().and_then(|p| p.canonicalize())) {
        return given == current;
    }
    false
}

pub fn validate_runner_target(path: &Path) -> Result<()> {
    let resolved = path.canonicalize().ok();
    check_runner_names(path, resolved.as_deref())
}

fn check_runner_names(path: &Path, resolved: Option<&Path>) -> Result<()> {
    const LAUNCHER: &str =
        "That is the launcher itself. Select the engine file (DukkanGamesEngine.exe) in Settings -> Folders.";
    for candidate in std::iter::once(path).chain(resolved) {
        if let Some(name) = candidate.file_name() {
            ensure!(
                !name.eq_ignore_ascii_case(GAME_EXE),
                "Select DukkanGamesEngine.exe in Settings -> Folders."
            );
            ensure!(
                !name.eq_ignore_ascii_case("DukkanGamesPort.exe")
                    && !name.eq_ignore_ascii_case("DukkanGamesLauncher.exe")
                    && !name.eq_ignore_ascii_case("larp-launcher.exe")
                    && !name.eq_ignore_ascii_case("tequila-launcher.exe"),
                LAUNCHER
            );
        }
    }
    if let Some(given) = resolved
        && let Ok(current) = env::current_exe().and_then(|p| p.canonicalize())
    {
        ensure!(given != current, LAUNCHER);
    }
    Ok(())
}

pub fn validate_path(key: &str, path: &Path) -> Result<()> {
    match key {
        "gameDir" => {
            ensure!(
                absolute(path)?.join(GAME_EXE).is_file(),
                "Select the folder containing {GAME_EXE}"
            );
        }
        "larpExe" => {
            ensure!(
                absolute(path)?.is_file()
                    && path
                        .extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("exe")),
                "Select the DukkanGames Port engine executable (DukkanGamesEngine.exe)"
            );
            ensure!(!is_launcher_exe(path), "That is the launcher itself. Select DukkanGamesEngine.exe instead.");
            validate_runner_target(path)?;
        }
        "dataDir" => {
            data_dir(path)?;
        }
        "cacheDir" => {
            writable_dir(path)?;
        }
        "modsDir" => {
            ensure!(
                path.as_os_str().is_empty() || absolute(path)?.is_dir(),
                "Select a mods folder"
            );
        }
        "shaderReplace" => {
            ensure!(
                path.as_os_str().is_empty() || absolute(path)?.is_dir(),
                "Select a shader replacement folder"
            );
        }
        "bindings" | "mfgUnlocker" => {
            let ext = if key == "bindings" { "ini" } else { "dll" };
            ensure!(
                path.as_os_str().is_empty()
                    || (absolute(path)?.is_file()
                        && path
                            .extension()
                            .is_some_and(|given| given.eq_ignore_ascii_case(ext))),
                "Select an existing .{ext} file"
            );
        }
        _ => anyhow::bail!("Unknown path field"),
    }
    Ok(())
}

pub fn migrate_core_exe(paths: &mut Paths, beside: Option<&Path>) -> bool {
    let is_legacy_name = paths
        .larp_exe
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.eq_ignore_ascii_case("larp.exe") || n.eq_ignore_ascii_case("tequila.exe"));
    if is_legacy_name
        && let Some(parent) = paths.larp_exe.parent()
    {
        let sibling = parent.join("DukkanGamesEngine.exe");
        if sibling.is_file() {
            paths.larp_exe = sibling;
            return true;
        }
    }
    if (paths.larp_exe.as_os_str().is_empty() || !paths.larp_exe.is_file())
        && let Some(dir) = beside
    {
        for candidate in [
            dir.join("DukkanGamesEngine.exe"),
            dir.join("bin").join("DukkanGamesEngine.exe"),
        ] {
            if candidate.is_file() {
                paths.larp_exe = candidate;
                return true;
            }
        }
    }
    false
}

pub fn follow_matching_engine(
    paths: &mut Paths,
    beside: &Path,
    own_id: &str,
    read_id: impl Fn(&Path) -> Option<String>,
) -> bool {
    let candidate = beside.join("DukkanGamesEngine.exe");
    if !candidate.is_file() || paths.larp_exe == candidate {
        return false;
    }
    if read_id(&candidate).as_deref() != Some(own_id) {
        return false;
    }
    if paths.larp_exe.is_file() && read_id(&paths.larp_exe).as_deref() == Some(own_id) {
        return false;
    }
    paths.larp_exe = candidate;
    true
}

fn review_ds_speaker(launch: &mut LaunchOptions) -> bool {
    launch.ds_speaker_reviewed = true;
    let changed = launch.ds_speaker;
    launch.ds_speaker = false;
    changed
}

fn sanitize_launch_options(options: &mut LaunchOptions) -> bool {
    let defaults = LaunchOptions::default();
    let mut changed = false;
    let norm_engine = normalize_engine_mode(&options.engine);
    if options.engine != norm_engine {
        options.engine = norm_engine;
        changed = true;
    }
    if !matches!(options.console.as_str(), "series-x" | "series-s") {
        options.console = defaults.console;
        changed = true;
    }
    let resolution_valid = options.resolution == DEFAULT
        || SETTINGS.iter().any(|def| {
            def.key == "resolution"
                && def.choices.iter().any(|choice| choice.text == options.resolution)
        });
    if !resolution_valid {
        options.resolution = defaults.resolution;
        changed = true;
    }
    if !matches!(
        options.dlss_preset.as_str(),
        "default" | "O" | "N" | "M" | "L" | "K" | "J" | "E" | "D" | "C" | "B" | "A"
    ) {
        options.dlss_preset = defaults.dlss_preset;
        changed = true;
    }
    if !matches!(
        options.dlss_int8.as_str(),
        "off"
            | "auto-precision"
            | "auto-performance"
            | "m-int8"
            | "m-perf"
            | "l-int8"
            | "l-perf"
    ) {
        options.dlss_int8 = defaults.dlss_int8;
        changed = true;
    }
    if !matches!(
        options.ds_trigger_strength.as_str(),
        "strong" | "medium" | "weak" | "off"
    ) {
        options.ds_trigger_strength = defaults.ds_trigger_strength;
        changed = true;
    }
    if !matches!(
        options.ds_lightbar.as_str(),
        "dynamic" | "off" | "blue" | "red" | "amber" | "magenta" | "white"
    ) {
        options.ds_lightbar = defaults.ds_lightbar;
        changed = true;
    }
    if !matches!(options.ds_ps5_feel.as_str(), "auto" | "on" | "off") {
        options.ds_ps5_feel = defaults.ds_ps5_feel;
        changed = true;
    }
    if options.xbox_led.is_empty() {
        options.xbox_led = defaults.xbox_led;
        changed = true;
    }
    if options.mip_bias.is_some_and(|v| !v.is_finite()) {
        options.mip_bias = None;
        changed = true;
    }
    if !mip_bias_mode_supported(&options.mip_bias_mode) {
        options.mip_bias_mode = defaults.mip_bias_mode;
        changed = true;
    }
    if options
        .stream_budget
        .is_some_and(|amount| !(1..=(u64::MAX >> 20)).contains(&amount))
    {
        options.stream_budget = None;
        changed = true;
    }
    if options
        .card_budget
        .is_some_and(|amount| !(1..=(u64::MAX >> 20)).contains(&amount))
    {
        options.card_budget = None;
        changed = true;
    }
    if options
        .kept_mips_mb
        .is_some_and(|amount| !(1..=(u64::MAX >> 20)).contains(&amount))
    {
        options.kept_mips_mb = None;
        changed = true;
    }
    if !matches!(options.prepare_mode.as_str(), "full" | "balanced" | "fast") {
        options.prepare_mode = defaults.prepare_mode;
        changed = true;
    }
    if !matches!(
        options.shader_replace_mode.as_str(),
        "auto" | "native" | "pack"
    ) {
        options.shader_replace_mode = defaults.shader_replace_mode;
        changed = true;
    }
    if !matches!(
        options.cpu_cores_policy.as_str(),
        "fast" | "tiers" | "title" | "spread" | "free"
    ) {
        options.cpu_cores_policy = defaults.cpu_cores_policy;
        changed = true;
    }
    if !crate::cpu_profile::is_known(&options.cpu_profile) {
        options.cpu_profile = defaults.cpu_profile;
        changed = true;
    }
    if !fg_camera_supported(&options.fg_camera) {
        options.fg_camera = defaults.fg_camera;
        changed = true;
    }
    if !matches!(options.memory_mode.as_str(), "auto" | "low_ram") {
        options.memory_mode = defaults.memory_mode;
        changed = true;
    }
    if !matches!(
        options.frame_generator.as_str(),
        "auto" | "dlss" | "fsr" | "mvfg" | "ditto" | "xess" | "skodar"
    ) {
        options.frame_generator = defaults.frame_generator;
        changed = true;
    }
    if options
        .dstorage_cache_gb
        .is_some_and(|amount| amount > (u64::MAX >> 30))
    {
        options.dstorage_cache_gb = None;
        changed = true;
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn engine_mode_accepts_auto_classic_native_and_normalizes_unknown() {
        assert_eq!(normalize_engine_mode("classic"), ENGINE_CLASSIC);
        assert_eq!(normalize_engine_mode("CLASSIC"), ENGINE_CLASSIC);
        assert_eq!(normalize_engine_mode("native"), ENGINE_NATIVE);
        assert_eq!(normalize_engine_mode(" Native "), ENGINE_NATIVE);
        assert_eq!(normalize_engine_mode("auto"), ENGINE_AUTO);
        assert_eq!(normalize_engine_mode(""), ENGINE_AUTO);
        assert_eq!(normalize_engine_mode("vulkan"), ENGINE_AUTO);

        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("launcher-config.json"),
            r#"{"launch": {"engine": "classic"}}"#,
        )
        .unwrap();
        let mut loaded = Config::load(dir.path()).unwrap();
        assert_eq!(loaded.launch.engine, ENGINE_CLASSIC);
        assert!(loaded.validate().is_ok());

        loaded.launch.engine = "unknown".into();
        assert!(loaded.validate().is_err());
    }

    #[test]
    fn dualsense_speaker_migration_clears_legacy_field_once() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("launcher-config.json"),
            r#"{"launch": {"dualsenseSpeaker": true}}"#,
        )
        .unwrap();
        let loaded = Config::load(dir.path()).unwrap();
        assert!(!loaded.launch.ds_speaker);
        assert!(loaded.launch.ds_speaker_reviewed);
        assert!(!loaded.launch.extra.contains_key("dualsenseSpeaker"));
    }

    #[test]
    fn v10_tune_mode_round_trip_survives_rollback_normalization() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("launcher-config.json"),
            r#"{"autoTuneMode": "dukkan-enhanced-visuals", "v10TuneMode": "10gb-vram"}"#,
        )
        .unwrap();
        let loaded = Config::load(dir.path()).unwrap();
        assert_eq!(loaded.auto_tune_mode, "10gb-vram");
        assert_eq!(loaded.v10_tune_mode.as_deref(), Some("10gb-vram"));
    }

    #[test]
    fn legacy_dukkan_enhanced_visuals_migrates_to_6gb_vram() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("launcher-config.json"),
            r#"{"autoTuneMode": "dukkan-enhanced-visuals"}"#,
        )
        .unwrap();
        let loaded = Config::load(dir.path()).unwrap();
        assert_eq!(loaded.auto_tune_mode, "6gb-vram");
    }

    #[test]
    fn legacy_vram_tier_fields_clear_and_series_x_ps5_pro_migrate_to_six_cards() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("launcher-config.json"),
            r#"{"autoTuneMode":"series-x","v10TuneMode":"series-x","vramTierStyle":"Quality","vramTierStyles":{"8gb-vram":"quality","10gb-vram":"balanced"},"vramResolutions":{"6gb-vram":"4k","8gb-vram":"2560x1440","12gb-vram":"4k","16gb-vram":"2k","24gb-vram":"720p","bogus":"1080p"}}"#,
        )
        .unwrap();
        let loaded = Config::load(dir.path()).unwrap();
        assert_eq!(loaded.auto_tune_mode, "12gb-vram");
        assert_eq!(loaded.v10_tune_mode.as_deref(), Some("12gb-vram"));
        assert_eq!(loaded.vram_tier_style, None);
        assert!(loaded.vram_tier_styles.is_empty());
        assert_eq!(loaded.vram_resolutions.get("6gb-vram").map(String::as_str), Some("1080p"));
        assert_eq!(loaded.vram_resolutions.get("8gb-vram").map(String::as_str), Some("2k"));
        assert_eq!(loaded.vram_resolutions.get("12gb-vram").map(String::as_str), Some("4k"));
        assert_eq!(loaded.vram_resolutions.get("16gb-vram").map(String::as_str), Some("2k"));
        assert_eq!(loaded.vram_resolutions.get("24gb-vram").map(String::as_str), Some("1080p"));
        assert!(!loaded.vram_resolutions.contains_key("bogus"));

        let dir2 = tempfile::tempdir().unwrap();
        fs::write(
            dir2.path().join("launcher-config.json"),
            r#"{"autoTuneMode":"ps5-pro","v10TuneMode":"ps5-pro"}"#,
        )
        .unwrap();
        let loaded2 = Config::load(dir2.path()).unwrap();
        assert_eq!(loaded2.auto_tune_mode, "16gb-vram");
        assert_eq!(loaded2.v10_tune_mode.as_deref(), Some("16gb-vram"));

        let dir3 = tempfile::tempdir().unwrap();
        fs::write(
            dir3.path().join("launcher-config.json"),
            r#"{"autoTuneMode":"custom","v10TuneMode":"custom"}"#,
        )
        .unwrap();
        let loaded3 = Config::load(dir3.path()).unwrap();
        assert_eq!(loaded3.auto_tune_mode, "custom");
        assert_eq!(loaded3.v10_tune_mode.as_deref(), Some("custom"));

        assert_eq!(available_vram_resolutions("6gb-vram"), &["720p", "1080p"]);
        assert_eq!(available_vram_resolutions("8gb-vram"), &["1080p", "2k"]);
        assert_eq!(available_vram_resolutions("10gb-vram"), &["1080p", "2k"]);
        assert_eq!(available_vram_resolutions("12gb-vram"), &["1080p", "2k", "4k"]);
        assert_eq!(available_vram_resolutions("16gb-vram"), &["1080p", "2k", "4k"]);
        assert_eq!(available_vram_resolutions("24gb-vram"), &["1080p", "2k", "4k"]);

        assert_eq!(resolution_slug_to_dims("720p"), "1280x720");
        assert_eq!(resolution_slug_to_dims("1080p"), "1920x1080");
        assert_eq!(resolution_slug_to_dims("2k"), "2560x1440");
        assert_eq!(resolution_slug_to_dims("4k"), "3840x2160");

        assert_eq!(default_vram_resolution_for_monitor("6gb-vram", Some((3840, 2160))), "1080p");
        assert_eq!(default_vram_resolution_for_monitor("6gb-vram", Some((1280, 720))), "720p");
        assert_eq!(default_vram_resolution_for_monitor("8gb-vram", Some((3840, 2160))), "2k");
        assert_eq!(default_vram_resolution_for_monitor("8gb-vram", Some((1280, 720))), "1080p");
        assert_eq!(default_vram_resolution_for_monitor("12gb-vram", Some((1920, 1080))), "1080p");
        assert_eq!(default_vram_resolution_for_monitor("24gb-vram", Some((3840, 2160))), "4k");
    }

    #[test]
    fn vram_tier_overrides_sanitizes_resolution_keys_and_preserves_valid_entries() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("launcher-config.json"),
            r#"{"vramTierOverrides":{"6gb-vram:720p":{"crowd_density":"25%","empty":"  "},"8gb-vram:2k":{"draw_scale":"60%"},"24gb-vram:4k":{"motion_blur":"off"},"6gb-vram:2k":{"x":"1"},"8gb-vram:balanced":{"x":"1"},"bogus:1080p":{"x":"1"},"12gb-vram:4k":{}}}"#,
        )
        .unwrap();
        let loaded = Config::load(dir.path()).unwrap();
        assert_eq!(loaded.vram_tier_overrides.len(), 3);
        let e6 = loaded.vram_tier_overrides.get("6gb-vram:720p").unwrap();
        assert_eq!(e6.get("crowd_density").map(String::as_str), Some("25%"));
        assert!(!e6.contains_key("empty"));
        assert_eq!(
            loaded.vram_tier_overrides.get("8gb-vram:2k").and_then(|m| m.get("draw_scale")).map(String::as_str),
            Some("60%")
        );
        assert_eq!(
            loaded.vram_tier_overrides.get("24gb-vram:4k").and_then(|m| m.get("motion_blur")).map(String::as_str),
            Some("off")
        );
        assert!(!loaded.vram_tier_overrides.contains_key("6gb-vram:2k"));
        assert!(!loaded.vram_tier_overrides.contains_key("8gb-vram:balanced"));
        assert!(!loaded.vram_tier_overrides.contains_key("bogus:1080p"));
        assert!(!loaded.vram_tier_overrides.contains_key("12gb-vram:4k"));
    }

    #[test]
    fn defaults_match_v10_contract() {
        let cfg = Config::default();
        assert_eq!(cfg.launch.engine, DEFAULT_ENGINE);
        assert_eq!(cfg.launch.engine, ENGINE_AUTO);
        assert_eq!(cfg.last_active_engine, None);
        assert!(cfg.launch.use_mfg_unlocker);
        assert!(!cfg.discord.enabled);
        assert_eq!(cfg.theme.preset, "dukkan");
        assert!(!cfg.launch.ds_speaker);
        assert!(cfg.launch.ds_speaker_reviewed);
        assert!(cfg.launch.keyboard_mouse);
        assert!(cfg.launch.ds_police_radio);
        assert_eq!(cfg.launch.ds_ps5_feel, "auto");
        assert_eq!(cfg.launch.xbox_led, "auto");
        assert!(theme_preset_supported("dukkan"));
    }

    #[test]
    fn unknown_fields_and_mip_bias_round_trip_with_flatten() {
        let dir = tempfile::tempdir().unwrap();
        let raw = serde_json::json!({
            "futureConfigFlag": true,
            "launch": {
                "dsInput": "native",
                "mipBias": -0.5,
                "futureLaunchFlag": 42
            }
        });
        fs::write(
            dir.path().join("launcher-config.json"),
            serde_json::to_vec(&raw).unwrap(),
        )
        .unwrap();

        let loaded = Config::load(dir.path()).unwrap();
        assert_eq!(loaded.launch.ds_input, PlayStationInput::Native);
        assert_eq!(loaded.launch.mip_bias, Some(-0.5));
        assert_eq!(loaded.extra.get("futureConfigFlag"), Some(&serde_json::json!(true)));
        assert_eq!(loaded.launch.extra.get("futureLaunchFlag"), Some(&serde_json::json!(42)));

        loaded.save(dir.path()).unwrap();
        let reloaded = Config::load(dir.path()).unwrap();
        assert_eq!(reloaded.extra, loaded.extra);
        assert_eq!(reloaded.launch.extra, loaded.launch.extra);
    }

    #[test]
    fn follows_matching_engine_for_dukkan_engine_exe() {
        let tmp = tempfile::tempdir().unwrap();
        let old_dir = tmp.path().join("old");
        let new_dir = tmp.path().join("new");
        fs::create_dir_all(&old_dir).unwrap();
        fs::create_dir_all(&new_dir).unwrap();
        let old = old_dir.join("DukkanGamesEngine.exe");
        let new = new_dir.join("DukkanGamesEngine.exe");
        fs::write(&old, b"old").unwrap();
        fs::write(&new, b"new").unwrap();
        let ids = |p: &Path| Some(if p.starts_with(&new_dir) { "NEW".to_owned() } else { "OLD".to_owned() });
        let mut paths = Paths { larp_exe: old.clone(), ..Paths::default() };
        assert!(follow_matching_engine(&mut paths, &new_dir, "NEW", ids));
        assert_eq!(paths.larp_exe, new);
    }

    #[test]
    fn legacy_trophy_config_keys_deserialize_cleanly() {
        let raw = r#"{"launch":{"trophies":true,"trophySize":"large","trophyPlace":"top-left","trophyVolume":"loud"}}"#;
        let parsed = serde_json::from_str::<Config>(raw);
        assert!(parsed.is_ok(), "legacy trophy keys should deserialize cleanly: {parsed:?}");
    }

    #[test]
    fn arabic_mode_defaults_from_system_langid_and_preserves_saved_value() {
        assert_eq!(arabic_mode_for_langid(0x0401), "full"); // ar-SA
        assert_eq!(arabic_mode_for_langid(0x0c01), "full"); // ar-EG
        assert_eq!(arabic_mode_for_langid(0x2c01), "full"); // ar-JO
        assert_eq!(arabic_mode_for_langid(0x0409), "off"); // en-US
        assert_eq!(arabic_mode_for_langid(0x040c), "off"); // fr-FR
        assert_eq!(arabic_mode_for_langid(0x0804), "off"); // zh-CN
        assert_eq!(arabic_mode_for_langid(0x0000), "off");

        let dir = tempfile::tempdir().unwrap();
        for saved in ["off", "subtitles", "full"] {
            fs::write(
                dir.path().join("launcher-config.json"),
                format!(r#"{{"arabicMode":"{saved}"}}"#),
            )
            .unwrap();
            let loaded = Config::load(dir.path()).unwrap();
            assert_eq!(loaded.arabic_mode, saved);
        }

        // When omitted, defaults to the host's Windows UI language policy.
        fs::write(dir.path().join("launcher-config.json"), r#"{}"#).unwrap();
        let loaded = Config::load(dir.path()).unwrap();
        assert_eq!(loaded.arabic_mode, default_arabic_mode());
    }

    #[test]
    fn resolve_native_cache_dir_maps_legacy_leaves_and_preserves_custom() {
        let root = Path::new("C:\\Dukkan");
        for legacy in ["cache", "CACHE", "cache-v06", "Cache-V07", "cache-v08"] {
            assert_eq!(
                resolve_native_cache_dir(&root.join(legacy)),
                root.join("cache-native")
            );
        }
        assert_eq!(
            resolve_native_cache_dir(&root.join("cache-native")),
            root.join("cache-native")
        );
        let custom = root.join("my-custom-shaders");
        assert_eq!(resolve_native_cache_dir(&custom), custom.join("cache-native"));
        assert_eq!(resolve_native_cache_dir(Path::new("")), PathBuf::new());
    }

    #[test]
    fn map_cache_dir_for_engine_keeps_native_classic_and_v06_isolated() {
        let root = Path::new("C:\\Dukkan");
        for leaf in ["cache", "cache-v06", "cache-v07", "cache-v08", "cache-native", "cache-classic"] {
            assert_eq!(
                map_cache_dir_for_engine(&root.join(leaf), "classic"),
                root.join("cache-classic")
            );
            assert_eq!(
                map_cache_dir_for_engine(&root.join(leaf), "native"),
                root.join("cache-native")
            );
        }
        assert_eq!(
            map_cache_dir_for_engine(Path::new(""), "classic"),
            PathBuf::from("cache-classic")
        );
        assert_eq!(
            map_cache_dir_for_engine(Path::new(""), "native"),
            PathBuf::from("cache-native")
        );
        let custom = root.join("custom-shader-dir");
        assert_eq!(
            map_cache_dir_for_engine(&custom, "classic"),
            custom.join("cache-classic")
        );
        assert_eq!(
            map_cache_dir_for_engine(&custom, "native"),
            custom.join("cache-native")
        );
        assert_ne!(
            map_cache_dir_for_engine(&root.join("cache-v06"), "classic"),
            root.join("cache-v06")
        );
        assert_ne!(
            map_cache_dir_for_engine(&root.join("cache-v06"), "native"),
            root.join("cache-v06")
        );
    }

    #[test]
    fn map_cache_dir_for_engine_isolates_custom_cache_dirs() {
        let custom = Path::new("D:\\MyCache");
        let native_dir = map_cache_dir_for_engine(custom, ENGINE_NATIVE);
        let classic_dir = map_cache_dir_for_engine(custom, ENGINE_CLASSIC);
        assert_eq!(native_dir, custom.join("cache-native"));
        assert_eq!(classic_dir, custom.join("cache-classic"));
        assert_ne!(native_dir, classic_dir);
        assert_eq!(map_cache_dir_for_engine(&native_dir, ENGINE_NATIVE), native_dir);
        assert_eq!(map_cache_dir_for_engine(&classic_dir, ENGINE_CLASSIC), classic_dir);
    }

    #[test]
    fn legacy_config_without_pc_controls_mode_defaults_to_jf_native() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("launcher-config.json"), r#"{"launch":{}}"#).unwrap();
        let loaded = Config::load(dir.path()).unwrap();
        assert_eq!(loaded.launch.pc_controls_mode, "jf_native");

        fs::write(
            dir.path().join("launcher-config.json"),
            r#"{"launch":{"pcControlsMode":"invalid"}}"#,
        )
        .unwrap();
        let loaded_invalid = Config::load(dir.path()).unwrap();
        assert_eq!(loaded_invalid.launch.pc_controls_mode, "jf_native");
    }

    #[test]
    fn fresh_initial_pc_controls_mode_defaults_to_jf_native_even_with_bindings_ini() {
        let fresh = tempfile::tempdir().unwrap();
        assert_eq!(Config::initial(fresh.path()).launch.pc_controls_mode, "jf_native");

        let with_bindings = tempfile::tempdir().unwrap();
        fs::write(with_bindings.path().join("bindings.ini"), b"").unwrap();
        assert_eq!(
            Config::initial(with_bindings.path()).launch.pc_controls_mode,
            "jf_native"
        );
    }
}

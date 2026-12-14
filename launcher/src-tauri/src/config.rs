use std::{
    env, fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

use crate::settings::{self, DEFAULT, SETTINGS};

pub const GAME_EXE: &str = "game_scarlett_master.exe";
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
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct LaunchOptions {
    pub console: String,
    pub resolution: String,
    pub skip_intro: bool,
    pub stream_budget: Option<u64>,
    pub card_budget: Option<u64>,
    pub ultimate_edition: bool,
    pub vice_city_pack: bool,
    pub dlss_preset: String,
    pub dlss_int8: String,
    pub rt: String,
    pub mip_bias: Option<f32>,
    pub subrender_workers: u8,
    pub lazy_pipelines: bool,
    pub perf_overlay: bool,
    pub ultrawide: bool,
    pub allow_tearing: bool,
    pub vsync: bool,
    pub async_compute: bool,
    pub weather_fix: bool,
    pub ds_triggers: bool,
    pub ds_trigger_strength: String,
    pub ds_lightbar: String,
    pub ds_haptics: bool,
    pub dstorage_cache_gb: Option<u64>,
    pub use_mfg_unlocker: bool,
    pub mfg_unlocker: PathBuf,
}

impl Default for LaunchOptions {
    fn default() -> Self {
        Self {
            console: "series-s".into(),
            resolution: DEFAULT.into(),
            skip_intro: true,
            stream_budget: None,
            card_budget: None,
            ultimate_edition: false,
            vice_city_pack: false,
            dlss_preset: DEFAULT.into(),
            dlss_int8: "off".into(),
            rt: "hardware".into(),
            mip_bias: None,
            subrender_workers: 8,
            lazy_pipelines: false,
            perf_overlay: false,
            ultrawide: false,
            allow_tearing: true,
            vsync: false,
            async_compute: true,
            weather_fix: false,
            ds_triggers: true,
            ds_trigger_strength: "strong".into(),
            ds_lightbar: "dynamic".into(),
            ds_haptics: true,
            dstorage_cache_gb: None,
            use_mfg_unlocker: true,
            mfg_unlocker: PathBuf::new(),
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

fn default_true() -> bool {
    true
}

fn default_tune_mode() -> String {
    "auto".into()
}

fn default_arabic_mode() -> String {
    "off".into()
}

fn default_arabic_font() -> String {
    "ibm_plex".into()
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Config {
    pub paths: Paths,
    pub launch: LaunchOptions,
    pub theme: Theme,
    #[serde(default = "default_true")]
    pub simple_mode: bool,
    #[serde(default = "default_tune_mode")]
    pub auto_tune_mode: String,
    #[serde(default)]
    pub auto_tuned_signature: String,
    #[serde(default = "default_arabic_mode")]
    pub arabic_mode: String,
    #[serde(default = "default_arabic_font")]
    pub arabic_font: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            paths: Paths::default(),
            launch: LaunchOptions::default(),
            theme: Theme::default(),
            simple_mode: true,
            auto_tune_mode: default_tune_mode(),
            auto_tuned_signature: String::new(),
            arabic_mode: default_arabic_mode(),
            arabic_font: default_arabic_font(),
        }
    }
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
            .unwrap_or_default();
        let larp_exe = [beside, cwd.as_deref(), Some(game_dir.as_path())]
            .into_iter()
            .flatten()
            .filter(|dir| !dir.as_os_str().is_empty())
            .flat_map(|dir| {
                [
                    dir.join("DukkanGamesEngine.exe"),
                    dir.join("bin").join("DukkanGamesEngine.exe"),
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
            let packaged = game_dir.join("data");
            if packaged.is_absolute() && packaged.is_dir() {
                packaged
            } else {
                base.join("data")
            }
        });
        Self {
            paths: Paths {
                game_dir,
                larp_exe,
                data_dir,
                bindings,
                cache_dir: from_env("LARP_CACHE_DIR").unwrap_or_else(|| base.join("cache")),
                shader_replace: from_env("LARP_SHADER_REPLACE").unwrap_or_default(),
            },
            ..Self::default()
        }
    }

    pub fn load(base: &Path) -> Result<Self> {
        let path = base.join("launcher-config.json");
        match fs::read(&path) {
            Ok(bytes) => {
                let mut config: Self = serde_json::from_slice(&bytes)
                    .with_context(|| format!("Reading {}", path.display()))?;
                let beside = env::current_exe()
                    .ok()
                    .and_then(|exe| exe.parent().map(Path::to_owned));
                let mut dirty = migrate_core_exe(&mut config.paths, beside.as_deref());
                let clamped = config.launch.subrender_workers.clamp(5, 8);
                if clamped != config.launch.subrender_workers {
                    config.launch.subrender_workers = clamped;
                    dirty = true;
                }
                if config.launch.rt != "hardware" {
                    config.launch.rt = "hardware".into();
                    dirty = true;
                }
                if config.theme.preset != "dukkan" || !config.theme.colors.is_empty() {
                    config.theme.preset = "dukkan".into();
                    config.theme.colors.clear();
                    dirty = true;
                }
                if sanitize_launch_options(&mut config.launch) {
                    dirty = true;
                }
                if !matches!(
                    config.auto_tune_mode.as_str(),
                    "auto" | "smooth" | "quality" | "custom"
                ) {
                    config.auto_tune_mode = default_tune_mode();
                    dirty = true;
                }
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
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Self::initial(base)),
            Err(error) => Err(error).with_context(|| format!("Opening {}", path.display())),
        }
    }

    pub fn save(&self, base: &Path) -> Result<()> {
        self.validate()?;
        let mut bytes = serde_json::to_vec_pretty(self)?;
        bytes.push(b'\n');
        settings::atomic_write(&base.join("launcher-config.json"), &bytes)
    }

    pub fn validate(&self) -> Result<()> {
        let options = &self.launch;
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
                "default" | "M" | "L" | "K" | "J" | "E" | "D" | "C" | "B" | "A"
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
            matches!(options.rt.as_str(), "hardware"),
            "Choose a ray tracing mode"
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
            options.mip_bias.is_none_or(f32::is_finite),
            "Mip bias must be a finite number"
        );
        ensure!(
            (5..=8).contains(&options.subrender_workers),
            "Subrender workers must be between 5 and 8"
        );
        for (label, value) in [
            ("Stream budget", options.stream_budget),
            ("Card budget", options.card_budget),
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
        ensure!(
            self.theme.preset == "dukkan",
            "Unknown theme"
        );
        for (key, value) in &self.theme.colors {
            let digits = value.strip_prefix('#').unwrap_or("");
            ensure!(
                THEME_TOKENS.contains(&key.as_str())
                    && digits.len() == 6
                    && digits.bytes().all(|digit| digit.is_ascii_hexdigit()),
                "Invalid theme color {key}"
            );
        }
        Ok(())
    }
}

pub fn absolute(path: &Path) -> Result<PathBuf> {
    ensure!(path.is_absolute(), "Choose an absolute path");
    // Keep the user-facing Windows path syntax for arguments and environment variables.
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
                || n.eq_ignore_ascii_case("larp-launcher.exe")
                || n.eq_ignore_ascii_case("vodka-launcher.exe")
        });
    if by_name {
        return true;
    }
    if let (Ok(given), Ok(current)) = (path.canonicalize(), std::env::current_exe().and_then(|p| p.canonicalize())) {
        return given == current;
    }
    false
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
            ensure!(
                !is_launcher_exe(path),
                "That is the launcher itself. Select the engine file (DukkanGamesEngine.exe) instead."
            );
        }
        "dataDir" => {
            data_dir(path)?;
        }
        "cacheDir" => {
            writable_dir(path)?;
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
        .is_some_and(|n| n.eq_ignore_ascii_case("larp.exe"));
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

fn sanitize_launch_options(options: &mut LaunchOptions) -> bool {
    let defaults = LaunchOptions::default();
    let mut changed = false;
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
        "default" | "M" | "L" | "K" | "J" | "E" | "D" | "C" | "B" | "A"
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
    if options.mip_bias.is_some_and(|v| !v.is_finite()) {
        options.mip_bias = None;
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
    fn dlss_int8_defaults_to_off_and_validates_modes() {
        let mut config: Config =
            serde_json::from_str(r#"{"launch": {"dlssPreset": "K"}}"#).unwrap();
        assert_eq!(config.launch.dlss_int8, "off");
        for mode in [
            "off",
            "auto-precision",
            "auto-performance",
            "m-int8",
            "m-perf",
            "l-int8",
            "l-perf",
        ] {
            config.launch.dlss_int8 = mode.into();
            config.validate().unwrap();
        }
        config.launch.dlss_int8 = "unsupported".into();
        assert_eq!(
            config.validate().unwrap_err().to_string(),
            "Choose a supported DLSS INT8 mode"
        );
    }

    #[test]
    fn migrates_legacy_rt_off_to_hardware() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("launcher-config.json"),
            r#"{"launch": {"rt": "off"}}"#,
        )
        .unwrap();
        let loaded = Config::load(dir.path()).unwrap();
        assert_eq!(loaded.launch.rt, "hardware");
    }

    #[test]
    fn migrates_legacy_larp_exe_to_engine_exe() {
        let dir = tempfile::tempdir().unwrap();
        let legacy = dir.path().join("larp.exe");
        let engine = dir.path().join("DukkanGamesEngine.exe");
        fs::write(&legacy, b"old").unwrap();
        fs::write(&engine, b"new").unwrap();
        let mut paths = Paths {
            larp_exe: legacy,
            ..Paths::default()
        };
        assert!(migrate_core_exe(&mut paths, None));
        assert_eq!(paths.larp_exe, engine);
    }

    #[test]
    fn migrates_legacy_theme_preset_to_dukkan() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("launcher-config.json"),
            r##"{"theme": {"preset": "ember", "colors": {"accent": "#f2ae50"}}}"##,
        )
        .unwrap();
        let loaded = Config::load(dir.path()).unwrap();
        assert_eq!(loaded.theme.preset, "dukkan");
        assert!(loaded.theme.colors.is_empty());
    }

    #[test]
    fn config_round_trips_paths_launch_and_theme() {
        let dir = tempfile::tempdir().unwrap();
        let mut config = Config::initial(dir.path());
        config.launch.resolution = "2560x1440".into();
        config.launch.card_budget = Some(6144);
        config.theme.preset = "dukkan".into();
        config.save(dir.path()).unwrap();
        assert_eq!(Config::load(dir.path()).unwrap(), config);
        config
            .theme
            .colors
            .insert("accent".into(), "#xyzxyz".into());
        assert!(config.save(dir.path()).is_err());
        assert_eq!(
            Config::load(dir.path()).unwrap().theme.preset,
            "dukkan"
        );
    }

    #[test]
    fn load_sanitizes_corrupt_launch_fields_to_saveable_defaults() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("launcher-config.json"),
            r#"{"launch": {"console": "ps4", "resolution": "999x999", "streamBudget": 0, "dsLightbar": "neon", "subrenderWorkers": 99}}"#,
        )
        .unwrap();
        let loaded = Config::load(dir.path()).unwrap();
        assert_eq!(loaded.launch.console, "series-s");
        assert_eq!(loaded.launch.resolution, "default");
        assert_eq!(loaded.launch.stream_budget, None);
        assert_eq!(loaded.launch.ds_lightbar, "dynamic");
        assert_eq!(loaded.launch.subrender_workers, 8);
        loaded.validate().unwrap();
    }

    #[test]
    fn migrate_core_exe_checks_beside_bin_engine() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        fs::create_dir_all(&bin).unwrap();
        let exe = bin.join("DukkanGamesEngine.exe");
        fs::write(&exe, b"ok").unwrap();
        let mut paths = Paths::default();
        assert!(migrate_core_exe(&mut paths, Some(dir.path())));
        assert_eq!(paths.larp_exe, exe);
    }
}

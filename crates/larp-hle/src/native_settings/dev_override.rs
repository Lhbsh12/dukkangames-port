//! Dev-only live hot-reload watcher for native Settings (`LARP_DEV_UI_OVERRIDE=<path>`).
//!
//! Strictly inactive unless `LARP_DEV_UI_OVERRIDE` is set to a non-empty file path.
//! Supports hot-reloading UI text overrides, snappiness tuning knobs, and candidate
//! Live Preview backdrop element hashes on `F5` or file modification without restarting.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant, SystemTime};

use super::joaat_lower;
use crate::settings::lmb_config::{LmbDocument, parse_tolerant_bool};
use crate::ui_text;

pub(super) const DEFAULT_RESET_DEBOUNCE_MS: u64 = 450;
pub(super) const DEFAULT_ENTER_FADE_S: f32 = 0.05;
/// Main Settings rows container hash (`PAN_Settings_Page_Host`, `0x14f5fcdc`); never allowed in `backdrop_hide_ids`.
pub(super) const PROTECTED_SETTINGS_CONTAINER_ID: u32 = 0x14f5_fcdc;
/// Protected Settings foreground UI safezone (`SFZ_ContentArea`, `0x04260720`); never allowed in `backdrop_hide_ids`.
pub(super) const PROTECTED_CONTENT_AREA_ID: u32 = 0x0426_0720;

const STAT_INTERVAL: Duration = Duration::from_millis(250);

static OVERRIDE_PATH: OnceLock<Option<PathBuf>> = OnceLock::new();
static DEDUPE_ENV: OnceLock<bool> = OnceLock::new();

static RESET_DEBOUNCE_MS: AtomicU64 = AtomicU64::new(DEFAULT_RESET_DEBOUNCE_MS);
static ENTER_FADE_BITS: AtomicU32 = AtomicU32::new(DEFAULT_ENTER_FADE_S.to_bits());
/// 0 = inherit `LARP_DEDUPE_BUILD_ROWS` (default true), 1 = force false, 2 = force true.
static DEDUPE_OVERRIDE: AtomicU8 = AtomicU8::new(0);
static BACKDROP_HIDE_IDS: LazyLock<RwLock<Vec<u32>>> = LazyLock::new(|| RwLock::new(Vec::new()));
static WATCHER: LazyLock<Mutex<Watcher>> = LazyLock::new(|| Mutex::new(Watcher::default()));
static F5_WAS_DOWN: AtomicBool = AtomicBool::new(false);

fn override_path() -> Option<&'static PathBuf> {
    OVERRIDE_PATH
        .get_or_init(|| {
            std::env::var_os("LARP_DEV_UI_OVERRIDE")
                .map(PathBuf::from)
                .filter(|p| !p.as_os_str().is_empty())
        })
        .as_ref()
}

pub(super) fn active() -> bool {
    override_path().is_some()
}

pub(super) fn reset_debounce_ms() -> u64 {
    RESET_DEBOUNCE_MS.load(Ordering::Acquire)
}

pub(super) fn enter_fade_s() -> f32 {
    f32::from_bits(ENTER_FADE_BITS.load(Ordering::Acquire))
}

pub(super) fn dedupe_build_rows() -> bool {
    match DEDUPE_OVERRIDE.load(Ordering::Acquire) {
        1 => false,
        2 => true,
        _ => *DEDUPE_ENV.get_or_init(|| {
            std::env::var("LARP_DEDUPE_BUILD_ROWS")
                .ok()
                .and_then(|v| parse_tolerant_bool(&v))
                .unwrap_or(true)
        }),
    }
}

pub(super) fn backdrop_hide_ids() -> Vec<u32> {
    BACKDROP_HIDE_IDS
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct ParsedOverride {
    pub reset_debounce_ms: Option<u64>,
    pub enter_fade_s: Option<f32>,
    pub menu_fg_pause: Option<bool>,
    pub dedupe_build_rows: Option<bool>,
    pub backdrop_hide_ids: Vec<u32>,
    pub ui_text: HashMap<u32, String>,
}

fn parse_hash_token(raw: &str) -> Option<u32> {
    let trimmed = raw.trim();
    if let Some(hex) = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
    {
        u32::from_str_radix(hex, 16).ok()
    } else {
        trimmed.parse::<u32>().ok()
    }
}

fn parse_text_key(raw: &str) -> u32 {
    let trimmed = raw.trim();
    if let Some(hex) = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
    {
        if let Ok(hash) = u32::from_str_radix(hex, 16) {
            return hash;
        }
    }
    joaat_lower(trimmed)
}

pub(super) fn parse_override_toml(text: &str) -> ParsedOverride {
    let doc = LmbDocument::parse(text);
    let mut out = ParsedOverride::default();

    let lookup_i64 = |key: &str| {
        doc.get_i64("tuning", key)
            .or_else(|| doc.get_i64("", key))
    };
    let lookup_f64 = |key: &str| {
        doc.get_f64("tuning", key)
            .or_else(|| doc.get_f64("", key))
    };
    let lookup_bool = |key: &str| {
        doc.get_bool("tuning", key)
            .or_else(|| doc.get_bool("", key))
    };

    if let Some(ms) = lookup_i64("reset_debounce_ms") {
        out.reset_debounce_ms = Some(ms.clamp(0, 5_000) as u64);
    }
    if let Some(fade) = lookup_f64("enter_fade_s") {
        out.enter_fade_s = Some((fade as f32).clamp(0.0, 1.0));
    }
    out.menu_fg_pause = lookup_bool("menu_fg_pause");
    out.dedupe_build_rows = lookup_bool("dedupe_build_rows");

    let raw_ids = doc
        .get_array("preview", "backdrop_hide_ids")
        .or_else(|| doc.get_array("tuning", "backdrop_hide_ids"))
        .or_else(|| doc.get_array("", "backdrop_hide_ids"))
        .unwrap_or_default();
    for item in raw_ids {
        let Some(hash) = parse_hash_token(&item) else {
            tracing::warn!(token = %item, "dev ui override: ignoring invalid backdrop_hide_ids entry");
            continue;
        };
        if matches!(hash, PROTECTED_SETTINGS_CONTAINER_ID | PROTECTED_CONTENT_AREA_ID) {
            tracing::warn!(
                hash = format_args!("{hash:#010x}"),
                "dev ui override: refusing to hide protected Settings UI element"
            );
            continue;
        }
        if !out.backdrop_hide_ids.contains(&hash) {
            out.backdrop_hide_ids.push(hash);
        }
    }

    for (key, value) in doc.section_entries("ui_text") {
        if let Some(text) = value.as_str() {
            out.ui_text.insert(parse_text_key(key), text);
        }
    }
    out
}

pub(super) fn apply_parsed(parsed: ParsedOverride) {
    RESET_DEBOUNCE_MS.store(
        parsed.reset_debounce_ms.unwrap_or(DEFAULT_RESET_DEBOUNCE_MS),
        Ordering::Release,
    );
    ENTER_FADE_BITS.store(
        parsed.enter_fade_s.unwrap_or(DEFAULT_ENTER_FADE_S).to_bits(),
        Ordering::Release,
    );
    DEDUPE_OVERRIDE.store(
        match parsed.dedupe_build_rows {
            None => 0,
            Some(false) => 1,
            Some(true) => 2,
        },
        Ordering::Release,
    );
    larp_gpu::slfg::set_menu_fg_pause_enabled_override(parsed.menu_fg_pause);
    super::sync_menu_fg_pause();

    let text_count = match ui_text::set_dev_overrides(parsed.ui_text) {
        Ok(n) => n,
        Err(why) => {
            tracing::warn!(why, "dev ui override: failed to apply ui_text overrides");
            0
        }
    };
    let backdrop_count = parsed.backdrop_hide_ids.len();
    *BACKDROP_HIDE_IDS.write().unwrap_or_else(|e| e.into_inner()) = parsed.backdrop_hide_ids;
    tracing::info!(
        reset_debounce_ms = reset_debounce_ms(),
        enter_fade_s = enter_fade_s(),
        dedupe_build_rows = dedupe_build_rows(),
        text_count,
        backdrop_count,
        "dev ui override: reloaded"
    );
}

#[derive(Default)]
struct Watcher {
    last_stat: Option<Instant>,
    last_stamp: Option<(Option<SystemTime>, u64)>,
}

impl Watcher {
    fn poll_path(&mut self, path: &Path, now: Instant, force_reload: bool) -> bool {
        if !force_reload {
            if let Some(last) = self.last_stat {
                if now.saturating_duration_since(last) < STAT_INTERVAL {
                    return false;
                }
            }
        }
        self.last_stat = Some(now);
        let Ok(meta) = std::fs::metadata(path) else {
            return false;
        };
        let stamp = (meta.modified().ok(), meta.len());
        if !force_reload && self.last_stamp == Some(stamp) {
            return false;
        }
        let Ok(text) = std::fs::read_to_string(path) else {
            return false;
        };
        self.last_stamp = Some(stamp);
        apply_parsed(parse_override_toml(&text));
        true
    }
}

#[cfg(windows)]
fn f5_key_down() -> bool {
    // VK_F5 = 0x74; high bit (0x8000) indicates key currently pressed.
    unsafe { (windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState(0x74) as u16) & 0x8000 != 0 }
}

#[cfg(not(windows))]
fn f5_key_down() -> bool {
    false
}

fn take_f5_edge(focused: bool, key_down: bool) -> bool {
    if !focused {
        F5_WAS_DOWN.store(false, Ordering::Relaxed);
        return false;
    }
    let was = F5_WAS_DOWN.swap(key_down, Ordering::AcqRel);
    key_down && !was
}

/// Polls the `LARP_DEV_UI_OVERRIDE` file (on `F5` press or `250 ms` mtime change).
/// Returns `true` when an override reload was applied.
pub(super) fn poll_live(focused: bool) -> bool {
    let Some(path) = override_path() else {
        return false;
    };
    let force = take_f5_edge(focused, f5_key_down());
    let mut watcher = WATCHER.lock().unwrap_or_else(|e| e.into_inner());
    watcher.poll_path(path, Instant::now(), force)
}

#[cfg(test)]
pub(super) fn test_lock() -> std::sync::MutexGuard<'static, ()> {
    static TEST_LOCK: Mutex<()> = Mutex::new(());
    TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_tuning_ui_text_and_filters_protected_container_hash() {
        let raw = r#"
[tuning]
reset_debounce_ms = 250
enter_fade_s = 0.02
menu_fg_pause = false
dedupe_build_rows = false

[preview]
backdrop_hide_ids = ["0x14f5fcdc", "0x04260720", "0x12345678", "0xabcdef01", "0x12345678", "bogus"]

[ui_text]
LARP_TAB_GRAPHICS = "Graphics Dev"
"0xdeadbeef" = "Direct Hash"
"#;
        let parsed = parse_override_toml(raw);
        assert_eq!(parsed.reset_debounce_ms, Some(250));
        assert_eq!(parsed.enter_fade_s, Some(0.02));
        assert_eq!(parsed.menu_fg_pause, Some(false));
        assert_eq!(parsed.dedupe_build_rows, Some(false));
        assert_eq!(parsed.backdrop_hide_ids, vec![0x1234_5678, 0xabcd_ef01]);
        assert_eq!(
            parsed.ui_text.get(&joaat_lower("LARP_TAB_GRAPHICS")).map(String::as_str),
            Some("Graphics Dev")
        );
        assert_eq!(
            parsed.ui_text.get(&0xdead_beef).map(String::as_str),
            Some("Direct Hash")
        );
    }

    #[test]
    fn watcher_reloads_on_change_and_f5_edge_and_updates_ui_text_live() {
        let _serial = test_lock();
        let dir = std::env::temp_dir().join(format!("larp-dev-override-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("ui_override.toml");
        std::fs::write(
            &path,
            "[tuning]\nreset_debounce_ms = 320\nenter_fade_s = 0.03\n[ui_text]\n\"0x77771111\" = \"First\"\n",
        )
        .unwrap();

        let mut watcher = Watcher::default();
        let t0 = Instant::now();
        assert!(watcher.poll_path(&path, t0, false), "initial load succeeds");
        assert_eq!(reset_debounce_ms(), 320);
        assert!((enter_fade_s() - 0.03).abs() < 1e-6);

        // Unchanged within stat interval does not reload.
        assert!(!watcher.poll_path(&path, t0 + Duration::from_millis(50), false));
        assert!(!watcher.poll_path(&path, t0 + Duration::from_millis(300), false));

        // F5 edge forces reload even within stat interval.
        assert!(take_f5_edge(true, true));
        assert!(!take_f5_edge(true, true), "held F5 does not re-trigger");
        assert!(!take_f5_edge(true, false));
        assert!(!take_f5_edge(false, true), "unfocused F5 is ignored");

        std::fs::write(
            &path,
            "[tuning]\nreset_debounce_ms = 0\nenter_fade_s = 0.0\n[preview]\nbackdrop_hide_ids = [\"0x22223333\"]\n",
        )
        .unwrap();
        assert!(watcher.poll_path(&path, t0 + Duration::from_millis(310), true));
        assert_eq!(reset_debounce_ms(), 0);
        assert_eq!(enter_fade_s(), 0.0);
        assert_eq!(backdrop_hide_ids(), vec![0x2222_3333]);

        // Restore defaults so later tests in the same process see stock defaults.
        apply_parsed(ParsedOverride::default());
        assert_eq!(reset_debounce_ms(), DEFAULT_RESET_DEBOUNCE_MS);
        assert!((enter_fade_s() - DEFAULT_ENTER_FADE_S).abs() < 1e-6);
        assert!(backdrop_hide_ids().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

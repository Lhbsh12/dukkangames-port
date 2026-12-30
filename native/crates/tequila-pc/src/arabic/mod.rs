//! Native Rust Arabic localization & font override (`P0-4`).
//!
//! Adapted from `Tetn5/GTA6-Arabic` (`tools/vodka_mod/src/{lib.rs, text_hooks.rs, packs.rs, config.rs}`).
//! Runs natively inside `tequila-pc` via `LARP_ARABIC_MODE`, `LARP_ARABIC_FONT`, and `LARP_ARABIC_DIR`
//! without dropping any `.dll`/`.asi` in `mods/`, keeping all 6 `JOB_HOOKS` enabled.

pub mod packs;
pub mod text_hooks;

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use packs::{LarFontPack, LarPack};

/// Verified IAT slot RVA of `GetUserDefaultLocaleName` in GTA VI Xbox Series 1.0.2.1.
pub const GET_USER_DEFAULT_LOCALE_IAT_RVA: usize = 0x6793A90;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArabicMode {
    Off,
    Subtitles,
    Full,
}

impl ArabicMode {
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "subtitles" | "subs" => Self::Subtitles,
            "full" | "ar" | "arabic" | "on" | "1" | "true" => Self::Full,
            _ => Self::Off,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArabicConfig {
    pub mode: ArabicMode,
    pub font: String,
    pub data_dir: PathBuf,
    pub pack_path: PathBuf,
    pub font_path: PathBuf,
}

impl ArabicConfig {
    pub fn from_env() -> Option<Self> {
        Self::from_lookup(|k| std::env::var(k).ok(), crate::mods::beside("mods"))
    }

    pub fn from_lookup(env: impl Fn(&str) -> Option<String>, beside_mods: Option<PathBuf>) -> Option<Self> {
        let mode = env("LARP_ARABIC_MODE")
            .as_deref()
            .map(ArabicMode::parse)
            .unwrap_or(ArabicMode::Off);
        if mode == ArabicMode::Off {
            return None;
        }
        let font = env("LARP_ARABIC_FONT")
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "ibm_plex".to_owned());

        let data_dir = env("LARP_ARABIC_DIR")
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .or_else(|| {
                env("LARP_MODS_DIR")
                    .map(|s| s.trim().to_owned())
                    .filter(|s| !s.is_empty())
                    .map(|m| PathBuf::from(m).join("arabic_data").join("v1"))
            })
            .or_else(|| beside_mods.map(|m| m.join("arabic_data").join("v1")))
            .unwrap_or_else(|| PathBuf::from("mods").join("arabic_data").join("v1"));

        let pack_path = match mode {
            ArabicMode::Subtitles => data_dir.join("ar_subtitles_only.bin"),
            ArabicMode::Full => data_dir.join("ar_strings_packed.bin"),
            ArabicMode::Off => unreachable!(),
        };
        let font_path = resolve_font_path(&data_dir, &font);

        Some(Self {
            mode,
            font,
            data_dir,
            pack_path,
            font_path,
        })
    }
}

fn resolve_font_path(data_dir: &Path, font: &str) -> PathBuf {
    let lower = font.trim().to_ascii_lowercase();
    let filename = match lower.as_str() {
        "ibm_plex" | "ibm" => "ar_font_ibm_plex.bin",
        "thmanyah_sans" | "sans" => "ar_font_thmanyah_sans.bin",
        "thmanyah_serif" | "serif" => "ar_font_thmanyah_serif.bin",
        "tahoma" => "ar_font_tahoma.bin",
        "tajawal_comfort" | "tajawal" => "ar_font_tajawal_comfort.bin",
        "cairo_comfort" | "cairo" => "ar_font_cairo_comfort.bin",
        _ => {
            let p = PathBuf::from(font);
            return if p.is_absolute() { p } else { data_dir.join(p) };
        }
    };
    data_dir.join("fonts").join(filename)
}

static ACTIVE_FONT: OnceLock<Option<LarFontPack>> = OnceLock::new();

/// Loads the configured `LAF1` font pack (`ar_font_<font>.bin`) once for `system::reads`
/// if `LARP_ARABIC_MODE` is `subtitles` or `full`.
pub(crate) fn init_font_override() -> Option<&'static LarFontPack> {
    ACTIVE_FONT
        .get_or_init(|| {
            if std::env::var("LARP_ARABIC_NO_FONT").is_ok_and(|v| v.trim() == "1") {
                tracing::info!("arabic: font override skipped via LARP_ARABIC_NO_FONT=1");
                return None;
            }
            let cfg = ArabicConfig::from_env()?;
            match LarFontPack::load(&cfg.font_path) {
                Ok(pack) => {
                    tracing::info!(
                        path = %cfg.font_path.display(),
                        chunks = pack.chunks.len(),
                        gfx_bytes = pack.gfx.len(),
                        "arabic: loaded LAF1 font pack"
                    );
                    Some(pack)
                }
                Err(why) => {
                    tracing::warn!(path = %cfg.font_path.display(), %why, "arabic: failed loading LAF1 font pack");
                    None
                }
            }
        })
        .as_ref()
}

/// Returns the active `LAF1` font pack if already initialized.
#[inline]
pub(crate) fn active_font_pack() -> Option<&'static LarFontPack> {
    ACTIVE_FONT.get().and_then(Option::as_ref)
}

/// Reads the effective game locale via the bound `GetUserDefaultLocaleName` IAT slot
/// (which reflects `LARP_GAME_LANGUAGE` when set by the launcher).
///
/// # Safety
/// `image_base` must point to the mapped `game_scarlett_master.exe` image with bound IAT.
unsafe fn query_effective_game_locale(image_base: usize, image_size: usize) -> String {
    if GET_USER_DEFAULT_LOCALE_IAT_RVA + size_of::<usize>() <= image_size {
        let iat_slot = image_base + GET_USER_DEFAULT_LOCALE_IAT_RVA;
        // SAFETY: IAT slot is inside the mapped title image.
        let bound_fn_addr = unsafe { *(iat_slot as *const usize) };
        if bound_fn_addr != 0 {
            type GetUserDefaultLocaleNameFn = unsafe extern "system" fn(out: *mut u16, cap: i32) -> i32;
            // SAFETY: bound IAT slot for `GetUserDefaultLocaleName`.
            let f: GetUserDefaultLocaleNameFn = unsafe { std::mem::transmute(bound_fn_addr) };
            let mut buf = [0u16; 128];
            // SAFETY: `buf` is a writable UTF-16 buffer of `buf.len()` code units.
            let n = unsafe { f(buf.as_mut_ptr(), buf.len() as i32) };
            if n > 0 {
                let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
                let s = String::from_utf16_lossy(&buf[..len]);
                if !s.is_empty() {
                    return s;
                }
            }
        }
    }
    std::env::var("LARP_GAME_LANGUAGE")
        .ok()
        .map(|s| s.trim().to_owned())
        .unwrap_or_default()
}

/// Installs the native Arabic font override and text-lookup hooks if `LARP_ARABIC_MODE`
/// is `subtitles` or `full`.
///
/// # Safety
/// `image_base..image_base + image_size` must be the mapped title image with IAT bound.
pub(crate) unsafe fn install(image_base: usize, image_size: usize) {
    let Some(cfg) = ArabicConfig::from_env() else {
        return;
    };
    let _ = init_font_override();
    // SAFETY: `image_base` and `image_size` describe the mapped title image.
    let locale = unsafe { query_effective_game_locale(image_base, image_size) };
    tracing::info!(
        mode = ?cfg.mode,
        font = %cfg.font,
        locale = %locale,
        pack = %cfg.pack_path.display(),
        "arabic: activating native text hooks"
    );
    match LarPack::load(&cfg.pack_path) {
        Ok(pack) => {
            tracing::info!(
                entries = pack.entries.len(),
                shape_rtl = pack.shape_rtl,
                "arabic: loaded LAR1 string pack"
            );
            // SAFETY: `image_base..+image_size` is the mapped title image before entry.
            match unsafe { text_hooks::install_text_hooks(image_base, image_size, pack, true) } {
                Ok(installed) => tracing::info!(installed, "arabic: native text hooks ready"),
                Err(why) => tracing::warn!(%why, "arabic: failed installing native text hooks"),
            }
        }
        Err(why) => {
            tracing::warn!(path = %cfg.pack_path.display(), %why, "arabic: failed loading LAR1 string pack");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::CStr;

    fn build_lar1(items: &[(u32, &str)], shape_rtl: bool) -> Vec<u8> {
        let mut sorted = items.to_vec();
        sorted.sort_by_key(|&(h, _)| h);
        let mut index = Vec::new();
        let mut blob = Vec::new();
        for (h, text) in &sorted {
            let off = blob.len() as u32;
            let raw = text.as_bytes();
            let ln = raw.len() as u32;
            index.extend_from_slice(&h.to_le_bytes());
            index.extend_from_slice(&off.to_le_bytes());
            index.extend_from_slice(&ln.to_le_bytes());
            blob.extend_from_slice(raw);
            blob.push(0);
        }
        let mut out = Vec::new();
        out.extend_from_slice(b"LAR1");
        out.extend_from_slice(&1u32.to_le_bytes());
        out.extend_from_slice(&(sorted.len() as u32).to_le_bytes());
        out.extend_from_slice(&(u32::from(shape_rtl)).to_le_bytes());
        out.extend_from_slice(&index);
        out.extend_from_slice(&blob);
        out
    }

    pub(crate) fn build_laf1(chunks: &[(u64, &[u8])]) -> Vec<u8> {
        let mut gfx = Vec::new();
        let mut table = Vec::new();
        for &(rpf_off, payload) in chunks {
            let gfx_off = gfx.len() as u32;
            let chunk_len = payload.len() as u32;
            table.extend_from_slice(&rpf_off.to_le_bytes());
            table.extend_from_slice(&gfx_off.to_le_bytes());
            table.extend_from_slice(&chunk_len.to_le_bytes());
            gfx.extend_from_slice(payload);
        }
        let mut out = Vec::new();
        out.extend_from_slice(b"LAF1");
        out.extend_from_slice(&1u32.to_le_bytes());
        out.extend_from_slice(&(chunks.len() as u32).to_le_bytes());
        out.extend_from_slice(&(gfx.len() as u32).to_le_bytes());
        out.extend_from_slice(&table);
        out.extend_from_slice(&gfx);
        out
    }

    #[test]
    fn lar1_round_trips_and_rejects_corrupt_tables() {
        let bytes = build_lar1(&[(0x200, "مرحبا"), (0x100, "سلام")], true);
        let pack = LarPack::from_bytes(bytes).unwrap();
        assert!(pack.shape_rtl);
        assert_eq!(pack.entries.len(), 2);
        let (p1, l1) = pack.lookup_cstr(0x100).unwrap();
        // SAFETY: `p1` points to a NUL-terminated UTF-8 slice inside `pack.blob`.
        assert_eq!(unsafe { CStr::from_ptr(p1.cast()).to_str().unwrap() }, "سلام");
        assert_eq!(l1, "سلام".len());
        assert!(pack.lookup_cstr(0x999).is_none());

        assert!(LarPack::from_bytes(b"BAD1".to_vec()).is_err());
        let mut dup = build_lar1(&[(0x100, "a"), (0x100, "b")], false);
        assert!(LarPack::from_bytes(std::mem::take(&mut dup)).is_err());
    }

    #[test]
    fn laf1_handles_exact_partial_and_overlapping_spans() {
        let mut c0 = b"GFX\x00".to_vec();
        c0.extend_from_slice(b"AAAAAAAAAAAA");
        let c1 = b"BBBBBBBBBBBBBBBB".to_vec();
        // Compressed offsets closer than chunk_len (0xadf3000 -> 0xadf3008, stored < unpacked)
        let compressed = build_laf1(&[(0xadf3000, &c0), (0xadf3008, &c1)]);
        let fp_comp = LarFontPack::from_bytes(compressed).unwrap();
        assert_eq!(fp_comp.chunk_for_offset(0xadf3000, c0.len()), Some(c0.as_slice()));
        assert_eq!(fp_comp.chunk_for_offset(0xadf3008, c1.len()), Some(c1.as_slice()));
        assert_eq!(fp_comp.chunk_for_offset(0xadf3000, c0.len() - 1), None);

        // Uncompressed contiguous chunks: partial and multi-chunk overlapping reads
        let linear = build_laf1(&[(0xadf3000, &c0), (0xadf3010, &c1)]);
        let fp_lin = LarFontPack::from_bytes(linear).unwrap();
        assert_eq!(fp_lin.coverage(0xadf3004, 16), (true, true));
        let mut buf = vec![0u8; 16];
        assert_eq!(fp_lin.patch_uncompressed(0xadf3004, &mut buf), 16);
        assert_eq!(&buf[..12], b"AAAAAAAAAAAA");
        assert_eq!(&buf[12..], b"BBBB");

        // Partially overlapping with non-font prefix/suffix
        assert_eq!(fp_lin.coverage(0xadf2ffc, 12), (true, false));
        let mut mixed = vec![0x55u8; 12];
        assert_eq!(fp_lin.patch_uncompressed(0xadf2ffc, &mut mixed), 8);
        assert_eq!(&mixed[..4], &[0x55; 4]);
        assert_eq!(&mixed[4..12], &c0[..8]);
    }

    #[test]
    fn arabic_config_resolves_v1_paths_from_env() {
        let env = |pairs: &[(&str, &str)]| {
            let map: std::collections::HashMap<String, String> = pairs.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect();
            move |k: &str| map.get(k).cloned()
        };
        assert!(ArabicConfig::from_lookup(env(&[]), None).is_none());
        assert!(ArabicConfig::from_lookup(env(&[("LARP_ARABIC_MODE", "off")]), None).is_none());

        let cfg = ArabicConfig::from_lookup(
            env(&[
                ("LARP_ARABIC_MODE", "subtitles"),
                ("LARP_ARABIC_FONT", "thmanyah_serif"),
                ("LARP_ARABIC_DIR", r"C:\Port\mods\arabic_data\v1"),
            ]),
            None,
        )
        .unwrap();
        assert_eq!(cfg.mode, ArabicMode::Subtitles);
        assert_eq!(cfg.pack_path, PathBuf::from(r"C:\Port\mods\arabic_data\v1\ar_subtitles_only.bin"));
        assert_eq!(cfg.font_path, PathBuf::from(r"C:\Port\mods\arabic_data\v1\fonts\ar_font_thmanyah_serif.bin"));

        let fallback = ArabicConfig::from_lookup(
            env(&[("LARP_ARABIC_MODE", "full")]),
            Some(PathBuf::from(r"C:\Port\mods")),
        )
        .unwrap();
        assert_eq!(fallback.pack_path, PathBuf::from(r"C:\Port\mods\arabic_data\v1\ar_strings_packed.bin"));
        assert_eq!(fallback.font_path, PathBuf::from(r"C:\Port\mods\arabic_data\v1\fonts\ar_font_ibm_plex.bin"));
    }

    #[cfg(all(windows, target_arch = "x86_64"))]
    #[test]
    fn site_a_b_c_hooks_patch_synthetic_page_and_format_subtitles() {
        use text_hooks::*;
        use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc, VirtualFree};
        // SAFETY: allocates a synthetic image region and installs Site A/B/C hooks on it.
        unsafe {
            let img_size = 0x580_0000usize;
            let base = VirtualAlloc(std::ptr::null(), img_size, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE) as usize;
            if base == 0 {
                return;
            }
            std::ptr::copy_nonoverlapping(SITE_A_SIG.as_ptr(), (base + SITE_A_RVA) as *mut u8, SITE_A_SIG.len());
            std::ptr::copy_nonoverlapping(SITE_B_SIG.as_ptr(), (base + SITE_B_RVA - SITE_B_SIG_OFFSET) as *mut u8, SITE_B_SIG.len());
            std::ptr::copy_nonoverlapping(SITE_C_SIG.as_ptr(), (base + SITE_C_RVA) as *mut u8, SITE_C_SIG.len());

            let pack = LarPack::from_bytes(build_lar1(&[(0x1234_5678, "مرحبا بالعالم")], true)).unwrap();
            let count = install_text_hooks(base, img_size, pack, true).unwrap();
            assert_eq!(count, 3);
            assert_eq!(*((base + SITE_A_RVA) as *const u8), 0xE9);
            assert_eq!(*((base + SITE_B_RVA) as *const u8), 0xE9);
            assert_eq!(*((base + SITE_C_RVA) as *const u8), 0xE9);
            assert!(contains_arabic_utf8("مرحبا".as_bytes()));
            assert!(!contains_arabic_utf8(b"Hello"));
            let _ = VirtualFree(base as *mut _, 0, MEM_RELEASE);
        }
    }
}

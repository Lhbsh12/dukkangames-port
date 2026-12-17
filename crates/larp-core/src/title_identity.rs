//! Shared title identity (`display_name`, `AppUserModelID`, `title-icon.ico`,
//! and Win32 `HICON` handles) parsed from each customer's own
//! `MicrosoftGame.Config` and logo PNGs at runtime.
//!
//! Kept in `larp-core` so `apps/larp`, `larp-gpu`, and `larp-hle` share one
//! identity source with zero circular dependencies and zero copyrighted assets
//! in the repository.

use std::path::PathBuf;
use std::sync::{Mutex, RwLock};

/// Default customer-facing title name when `MicrosoftGame.Config` is absent or
/// does not define a display name.
pub const DEFAULT_DISPLAY_NAME: &str = "Grand Theft Auto VI";

/// Explicit Windows AppUserModelID separating the game window & WASAPI audio
/// session from `DukkanGamesPort.exe`.
pub const DEFAULT_APP_USER_MODEL_ID: &str = "DukkanGames.GTAVI";

/// Embedded Win32 resource icon ID (`IDI_ICON1` in `apps/larp/resources/engine.rc`).
pub const IDI_ENGINE_ICON: u16 = 1;

/// Multi-resolution PNG-in-ICO sizes generated into `<cache_dir>\title-icon.ico`.
pub const ICO_SIZES: [u32; 4] = [256, 48, 32, 16];

const PNG_SIGNATURE: &[u8; 8] = b"\x89PNG\r\n\x1a\n";

/// Visual metadata parsed from a customer's `MicrosoftGame.Config`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ManifestVisuals {
    pub default_display_name: Option<String>,
    pub override_display_name: Option<String>,
    pub executable_overrides: Vec<(String, String)>,
    pub square_480_logo: Option<String>,
    pub square_150_logo: Option<String>,
    pub square_44_logo: Option<String>,
    pub store_logo: Option<String>,
}

impl ManifestVisuals {
    /// Resolves the customer-facing display name for `exe_name`, prioritizing a
    /// matching `<Executable OverrideDisplayName=...>` entry, then
    /// `OverrideDisplayName`, then `DefaultDisplayName`, and finally
    /// [`DEFAULT_DISPLAY_NAME`].
    #[must_use]
    pub fn resolve_display_name(&self, exe_name: Option<&str>) -> String {
        let valid = |value: &str| -> Option<String> {
            let trimmed = value.trim();
            if trimmed.is_empty() || trimmed.starts_with("ms-resource:") {
                None
            } else {
                Some(trimmed.to_owned())
            }
        };

        if let Some(target) = exe_name
            && let Some(target_file) = std::path::Path::new(target).file_name().and_then(|n| n.to_str())
        {
            for (name, override_name) in &self.executable_overrides {
                let entry_file = std::path::Path::new(name)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or(name);
                if entry_file.eq_ignore_ascii_case(target_file)
                    && let Some(resolved) = valid(override_name)
                {
                    return resolved;
                }
            }
        }

        self.override_display_name
            .as_deref()
            .and_then(valid)
            .or_else(|| self.default_display_name.as_deref().and_then(valid))
            .unwrap_or_else(|| DEFAULT_DISPLAY_NAME.to_owned())
    }

    /// Returns safe, deduplicated relative logo candidates inside `<game_dir>`,
    /// ordered from highest resolution to lowest.
    #[must_use]
    pub fn logo_candidates(&self) -> Vec<String> {
        let mut out = Vec::new();
        let mut push = |raw: &str| {
            if let Some(clean) = sanitize_relative_asset_path(raw)
                && !out.iter().any(|existing: &String| existing.eq_ignore_ascii_case(&clean))
            {
                out.push(clean);
            }
        };

        for field in [
            self.square_480_logo.as_deref(),
            self.square_150_logo.as_deref(),
            self.store_logo.as_deref(),
            self.square_44_logo.as_deref(),
        ]
        .into_iter()
        .flatten()
        {
            push(field);
        }

        for fallback in ["xbs_logo_480.png", "xbs_logo_150.png", "xbs_logo_44.png"] {
            push(fallback);
        }

        out
    }
}

/// Decodes `MicrosoftGame.Config` bytes (UTF-8 with/without BOM, or UTF-16 LE/BE BOM).
#[must_use]
pub fn decode_manifest_bytes(bytes: &[u8]) -> String {
    let decode_utf16 = |rest: &[u8], decode: fn([u8; 2]) -> u16| -> String {
        let words = rest.chunks_exact(2).map(|c| decode([c[0], c[1]]));
        char::decode_utf16(words)
            .map(|r| r.unwrap_or('\u{FFFD}'))
            .collect()
    };
    match bytes {
        [0xFF, 0xFE, rest @ ..] => decode_utf16(rest, u16::from_le_bytes),
        [0xFE, 0xFF, rest @ ..] => decode_utf16(rest, u16::from_be_bytes),
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        _ => String::from_utf8_lossy(bytes).into_owned(),
    }
}

/// Parses `<ShellVisuals>` and `<Executable>` display names and logo paths from
/// a `MicrosoftGame.Config` XML document.
#[must_use]
pub fn parse_microsoft_game_config(xml: &str) -> ManifestVisuals {
    let mut visuals = ManifestVisuals::default();
    let mut rest = xml.strip_prefix('\u{FEFF}').unwrap_or(xml);
    let mut tag_stack: Vec<String> = Vec::new();

    while let Some(open) = rest.find('<') {
        rest = &rest[open..];
        let end = if rest.starts_with("<!--") {
            rest.find("-->").map(|i| i + 3)
        } else if rest.starts_with("<![CDATA[") {
            rest.find("]]>").map(|i| i + 3)
        } else {
            find_tag_end(rest).map(|i| i + 1)
        };
        let Some(end) = end else { break };
        let inner = &rest[1..end - 1];
        rest = &rest[end..];

        if inner.starts_with(['!', '?']) {
            continue;
        }
        if let Some(closing) = inner.strip_prefix('/') {
            let local = strip_xml_namespace(closing.trim());
            if let Some(pos) = tag_stack.iter().rposition(|t| t.eq_ignore_ascii_case(local)) {
                tag_stack.truncate(pos);
            }
            continue;
        }

        let self_closing = inner.trim_end().ends_with('/');
        let tag_body = inner.trim_end().strip_suffix('/').unwrap_or(inner).trim();
        let name_end = tag_body
            .find(|c: char| c.is_ascii_whitespace())
            .unwrap_or(tag_body.len());
        let raw_name = &tag_body[..name_end];
        let tag_name = strip_xml_namespace(raw_name);
        let attr_str = &tag_body[name_end..];

        if tag_name.eq_ignore_ascii_case("ShellVisuals") {
            for (k, v) in parse_xml_attributes(attr_str) {
                let val = decode_xml_entities(&v);
                if k.eq_ignore_ascii_case("DefaultDisplayName") {
                    set_if_nonempty(&mut visuals.default_display_name, val);
                } else if k.eq_ignore_ascii_case("OverrideDisplayName") {
                    set_if_nonempty(&mut visuals.override_display_name, val);
                } else if k.eq_ignore_ascii_case("Square480x480Logo") {
                    set_if_nonempty(&mut visuals.square_480_logo, val);
                } else if k.eq_ignore_ascii_case("Square150x150Logo") {
                    set_if_nonempty(&mut visuals.square_150_logo, val);
                } else if k.eq_ignore_ascii_case("Square44x44Logo") {
                    set_if_nonempty(&mut visuals.square_44_logo, val);
                } else if k.eq_ignore_ascii_case("StoreLogo") {
                    set_if_nonempty(&mut visuals.store_logo, val);
                }
            }
        } else if tag_name.eq_ignore_ascii_case("Executable") {
            let mut exe_name = None;
            let mut override_name = None;
            for (k, v) in parse_xml_attributes(attr_str) {
                let val = decode_xml_entities(&v);
                if k.eq_ignore_ascii_case("Name") {
                    set_if_nonempty(&mut exe_name, val);
                } else if k.eq_ignore_ascii_case("OverrideDisplayName") {
                    set_if_nonempty(&mut override_name, val);
                }
            }
            if let Some(over) = override_name {
                if visuals.override_display_name.is_none() {
                    visuals.override_display_name = Some(over.clone());
                }
                if let Some(name) = exe_name {
                    visuals.executable_overrides.push((name, over));
                }
            }
        } else if !self_closing {
            let text_end = rest.find('<').unwrap_or(rest.len());
            let body = decode_xml_entities(rest[..text_end].trim());
            if !body.is_empty() {
                if tag_name.eq_ignore_ascii_case("DefaultDisplayName") && visuals.default_display_name.is_none() {
                    visuals.default_display_name = Some(body);
                } else if tag_name.eq_ignore_ascii_case("OverrideDisplayName")
                    && visuals.override_display_name.is_none()
                {
                    visuals.override_display_name = Some(body);
                } else if tag_name.eq_ignore_ascii_case("Square480x480Logo")
                    && visuals.square_480_logo.is_none()
                {
                    visuals.square_480_logo = Some(body);
                } else if tag_name.eq_ignore_ascii_case("Square150x150Logo")
                    && visuals.square_150_logo.is_none()
                {
                    visuals.square_150_logo = Some(body);
                } else if tag_name.eq_ignore_ascii_case("Square44x44Logo")
                    && visuals.square_44_logo.is_none()
                {
                    visuals.square_44_logo = Some(body);
                } else if tag_name.eq_ignore_ascii_case("StoreLogo") && visuals.store_logo.is_none() {
                    visuals.store_logo = Some(body);
                }
            }
        }

        if !self_closing && !tag_name.is_empty() {
            tag_stack.push(tag_name.to_owned());
        }
    }

    visuals
}

fn set_if_nonempty(slot: &mut Option<String>, value: String) {
    let trimmed = value.trim();
    if !trimmed.is_empty() {
        *slot = Some(trimmed.to_owned());
    }
}

fn strip_xml_namespace(name: &str) -> &str {
    name.rsplit_once(':').map_or(name, |(_, local)| local)
}

fn find_tag_end(s: &str) -> Option<usize> {
    let mut quote: Option<u8> = None;
    for (idx, b) in s.bytes().enumerate() {
        match (quote, b) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, b'"' | b'\'') => quote = Some(b),
            (None, b'>') => return Some(idx),
            (None, _) => {}
        }
    }
    None
}

fn parse_xml_attributes(mut input: &str) -> Vec<(&str, String)> {
    let mut attrs = Vec::new();
    loop {
        input = input.trim_start();
        if input.is_empty() {
            break;
        }
        let Some(eq) = input.find('=') else { break };
        let key = input[..eq].trim();
        input = input[eq + 1..].trim_start();
        let Some(quote) = input.as_bytes().first().copied().filter(|&b| b == b'"' || b == b'\'') else {
            // Unquoted or malformed attribute: skip past next whitespace.
            let skip = input.find(|c: char| c.is_ascii_whitespace()).unwrap_or(input.len());
            input = &input[skip..];
            continue;
        };
        let rest = &input[1..];
        let Some(close) = rest.find(quote as char) else { break };
        let val = rest[..close].to_owned();
        if !key.is_empty() {
            attrs.push((key, val));
        }
        input = &rest[close + 1..];
    }
    attrs
}

fn decode_xml_entities(input: &str) -> String {
    if !input.contains('&') {
        return input.to_owned();
    }
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        rest = &rest[amp..];
        let Some(semi) = rest.find(';') else {
            out.push_str(rest);
            return out;
        };
        let entity = &rest[1..semi];
        match entity {
            "amp" => out.push('&'),
            "lt" => out.push('<'),
            "gt" => out.push('>'),
            "quot" => out.push('"'),
            "apos" => out.push('\''),
            _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                if let Some(ch) = u32::from_str_radix(&entity[2..], 16)
                    .ok()
                    .and_then(char::from_u32)
                {
                    out.push(ch);
                } else {
                    out.push_str(&rest[..=semi]);
                }
            }
            _ if entity.starts_with('#') => {
                if let Some(ch) = entity[1..].parse::<u32>().ok().and_then(char::from_u32) {
                    out.push(ch);
                } else {
                    out.push_str(&rest[..=semi]);
                }
            }
            _ => out.push_str(&rest[..=semi]),
        }
        rest = &rest[semi + 1..];
    }
    out.push_str(rest);
    out
}

/// Validates and normalizes a relative asset path from `MicrosoftGame.Config` so
/// it cannot traverse out of `<game_dir>`.
#[must_use]
pub fn sanitize_relative_asset_path(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.contains('\0') {
        return None;
    }
    if trimmed.starts_with(['/', '\\']) {
        return None;
    }
    if trimmed.as_bytes().get(1) == Some(&b':') {
        return None;
    }
    let mut parts = Vec::new();
    for seg in trimmed.split(['/', '\\']) {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." || seg.contains(':') {
            return None;
        }
        parts.push(seg);
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// Packs `(pixel_size, png_bytes)` entries into a valid multi-resolution
/// Windows PNG-in-ICO container (`ICONDIR` + `ICONDIRENTRY[]` + PNG payloads).
pub fn encode_png_ico(entries: &[(u32, Vec<u8>)]) -> Result<Vec<u8>, &'static str> {
    if entries.is_empty() {
        return Err("at least one icon image is required");
    }
    let count = u16::try_from(entries.len()).map_err(|_| "too many icon entries")?;
    let header_len = 6usize
        .checked_add(entries.len() * 16)
        .ok_or("icon directory overflow")?;
    let total_payload: usize = entries.iter().try_fold(0usize, |acc, (size, png)| {
        if !(1..=256).contains(size) {
            return Err("icon dimension must be in 1..=256");
        }
        if !png.starts_with(PNG_SIGNATURE) {
            return Err("icon entry payload must be a valid PNG");
        }
        let _ = u32::try_from(png.len()).map_err(|_| "icon payload exceeds u32")?;
        acc.checked_add(png.len()).ok_or("icon total size overflow")
    })?;
    let total = header_len
        .checked_add(total_payload)
        .ok_or("icon total size overflow")?;

    let mut out = Vec::with_capacity(total);
    // ICONDIR: idReserved = 0, idType = 1 (ICO), idCount = entries.len()
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());

    let mut offset = u32::try_from(header_len).map_err(|_| "icon directory offset overflow")?;
    for (size, png) in entries {
        let dim = if *size == 256 { 0u8 } else { *size as u8 };
        let png_len = u32::try_from(png.len()).map_err(|_| "icon payload exceeds u32")?;
        out.push(dim); // bWidth
        out.push(dim); // bHeight
        out.push(0); // bColorCount (0 for 32bpp / PNG)
        out.push(0); // bReserved
        out.extend_from_slice(&1u16.to_le_bytes()); // wPlanes
        out.extend_from_slice(&32u16.to_le_bytes()); // wBitCount
        out.extend_from_slice(&png_len.to_le_bytes()); // dwBytesInRes
        out.extend_from_slice(&offset.to_le_bytes()); // dwImageOffset
        offset = offset
            .checked_add(png_len)
            .ok_or("icon offset overflow")?;
    }

    for (_, png) in entries {
        out.extend_from_slice(png);
    }
    Ok(out)
}

/// Extracts `(pixel_size, png_bytes)` PNG payloads from a Windows `.ico` file.
#[must_use]
pub fn extract_png_entries(ico: &[u8]) -> Vec<(u32, Vec<u8>)> {
    if ico.len() < 6 {
        return Vec::new();
    }
    let reserved = u16::from_le_bytes([ico[0], ico[1]]);
    let kind = u16::from_le_bytes([ico[2], ico[3]]);
    let count = usize::from(u16::from_le_bytes([ico[4], ico[5]]));
    if reserved != 0 || kind != 1 || count == 0 {
        return Vec::new();
    }
    let Some(dir_end) = 6usize.checked_add(count * 16) else {
        return Vec::new();
    };
    if dir_end > ico.len() {
        return Vec::new();
    }

    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let e = 6 + i * 16;
        let w = ico[e];
        let h = ico[e + 1];
        let len = u32::from_le_bytes([ico[e + 8], ico[e + 9], ico[e + 10], ico[e + 11]]) as usize;
        let offset = u32::from_le_bytes([ico[e + 12], ico[e + 13], ico[e + 14], ico[e + 15]]) as usize;
        let Some(end) = offset.checked_add(len) else {
            continue;
        };
        if end > ico.len() {
            continue;
        }
        let payload = &ico[offset..end];
        if !payload.starts_with(PNG_SIGNATURE) {
            continue;
        }
        let size = match (w, h) {
            (0, 0) => 256,
            (0, hh) => u32::from(hh),
            (ww, _) => u32::from(ww),
        };
        out.push((size, payload.to_vec()));
    }
    out
}

/// Active process-wide Windows shell identity for the launched title.
#[derive(Debug, Clone)]
pub struct TitleIdentity {
    pub display_name: String,
    pub app_user_model_id: String,
    pub ico_path: Option<PathBuf>,
    pub ico_bytes: Option<Vec<u8>>,
}

impl TitleIdentity {
    const fn empty() -> Self {
        Self {
            display_name: String::new(),
            app_user_model_id: String::new(),
            ico_path: None,
            ico_bytes: None,
        }
    }
}

impl Default for TitleIdentity {
    fn default() -> Self {
        Self {
            display_name: DEFAULT_DISPLAY_NAME.to_owned(),
            app_user_model_id: DEFAULT_APP_USER_MODEL_ID.to_owned(),
            ico_path: None,
            ico_bytes: None,
        }
    }
}

#[cfg(windows)]
#[derive(Clone, Copy)]
struct CachedIcon {
    handle: isize,
    owned: bool,
}

static STATE: RwLock<(u64, TitleIdentity)> = RwLock::new((0, TitleIdentity::empty()));
#[cfg(windows)]
static HICON_CACHE: Mutex<Option<(u64, CachedIcon, CachedIcon)>> = Mutex::new(None);

/// Publishes the resolved title identity for `apps/larp`, `larp-gpu`, and `larp-hle`.
pub fn set(identity: TitleIdentity) {
    let mut guard = STATE.write().unwrap_or_else(|e| e.into_inner());
    guard.0 = guard.0.saturating_add(1);
    guard.1 = identity;
}

/// Returns the customer-facing title display name (`"Grand Theft Auto VI"` fallback).
#[must_use]
pub fn display_name() -> String {
    let guard = STATE.read().unwrap_or_else(|e| e.into_inner());
    let name = guard.1.display_name.trim();
    if name.is_empty() {
        DEFAULT_DISPLAY_NAME.to_owned()
    } else {
        name.to_owned()
    }
}

/// Returns the explicit `AppUserModelID` (`"DukkanGames.GTAVI"` fallback).
#[must_use]
pub fn app_user_model_id() -> String {
    let guard = STATE.read().unwrap_or_else(|e| e.into_inner());
    let id = guard.1.app_user_model_id.trim();
    if id.is_empty() {
        DEFAULT_APP_USER_MODEL_ID.to_owned()
    } else {
        id.to_owned()
    }
}

/// Returns `<cache_dir>\title-icon.ico` if generated and present on disk.
#[must_use]
pub fn ico_path() -> Option<PathBuf> {
    let guard = STATE.read().unwrap_or_else(|e| e.into_inner());
    guard.1.ico_path.clone().filter(|p| p.is_file())
}

/// Returns the generated multi-resolution `.ico` bytes, if loaded.
#[must_use]
pub fn ico_bytes() -> Option<Vec<u8>> {
    let guard = STATE.read().unwrap_or_else(|e| e.into_inner());
    guard.1.ico_bytes.clone()
}

/// Returns the Win32 icon resource specifier (`"<ico_path>,0"` or `"<exe_path>,0"`)
/// for WASAPI `IAudioSessionControl::SetIconPath`.
#[must_use]
pub fn icon_resource_spec() -> Option<String> {
    if let Some(ico) = ico_path() {
        return Some(format!("{},0", ico.display()));
    }
    std::env::current_exe()
        .ok()
        .map(|exe| format!("{},0", exe.display()))
}

/// Returns cached `(ICON_BIG, ICON_SMALL)` Win32 `HICON` handles as `isize`,
/// decoded from the customer's logo PNGs (`CreateIconFromResourceEx`) or falling
/// back to the embedded `IDI_ICON1` resource (`LoadImageW`).
#[cfg(windows)]
#[must_use]
pub fn hicons() -> (isize, isize) {
    let (generation, bytes) = {
        let guard = STATE.read().unwrap_or_else(|e| e.into_inner());
        (guard.0, guard.1.ico_bytes.clone())
    };
    let mut cache = HICON_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((cached_gen, big, small)) = *cache
        && cached_gen == generation
    {
        return (big.handle, small.handle);
    }
    let (big, small) = win_imp::create_icons(bytes.as_deref());
    if let Some((_, old_big, old_small)) = cache.replace((generation, big, small)) {
        win_imp::destroy_if_owned(old_big);
        win_imp::destroy_if_owned(old_small);
    }
    (big.handle, small.handle)
}

#[cfg(not(windows))]
#[must_use]
pub fn hicons() -> (isize, isize) {
    (0, 0)
}

#[cfg(windows)]
mod win_imp {
    use super::IDI_ENGINE_ICON;
    use std::ffi::c_void;
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;

    const IMAGE_ICON: u32 = 1;
    const LR_SHARED: u32 = 0x8000;
    const SM_CXICON: i32 = 11;
    const SM_CXSMICON: i32 = 49;

    #[link(name = "user32")]
    unsafe extern "system" {
        fn CreateIconFromResourceEx(
            presbits: *const u8,
            dwressize: u32,
            ficon: i32,
            dwver: u32,
            cxdesired: i32,
            cydesired: i32,
            flags: u32,
        ) -> *mut c_void;
        fn LoadImageW(
            hinst: *mut c_void,
            name: *const u16,
            kind: u32,
            cx: i32,
            cy: i32,
            flags: u32,
        ) -> *mut c_void;
        fn GetSystemMetrics(index: i32) -> i32;
        fn DestroyIcon(hicon: *mut c_void) -> i32;
    }

    pub(super) fn destroy_if_owned(icon: super::CachedIcon) {
        if icon.owned && icon.handle != 0 {
            // SAFETY: `icon.handle` was created by `CreateIconFromResourceEx` (not `LR_SHARED`).
            unsafe {
                let _ = DestroyIcon(icon.handle as *mut c_void);
            }
        }
    }

    fn pick_png<'a>(entries: &'a [(u32, Vec<u8>)], preferred_order: &[u32]) -> Option<&'a [u8]> {
        for &size in preferred_order {
            if let Some((_, bytes)) = entries.iter().find(|(s, _)| *s == size) {
                return Some(bytes.as_slice());
            }
        }
        entries.first().map(|(_, bytes)| bytes.as_slice())
    }

    pub(super) fn create_icon_from_png(png: &[u8], desired_px: i32) -> isize {
        let Ok(len) = u32::try_from(png.len()) else {
            return 0;
        };
        if len == 0 {
            return 0;
        }
        // SAFETY: `png` points to `len` valid bytes; `dwVer = 0x00030000` is the Win32 icon format version.
        let handle = unsafe {
            CreateIconFromResourceEx(png.as_ptr(), len, 1, 0x0003_0000, desired_px, desired_px, 0)
        };
        if !handle.is_null() {
            return handle as isize;
        }
        if desired_px != 0 {
            // SAFETY: retry using the PNG's intrinsic dimensions when desired scaling fails.
            let handle =
                unsafe { CreateIconFromResourceEx(png.as_ptr(), len, 1, 0x0003_0000, 0, 0, 0) };
            return handle as isize;
        }
        0
    }

    fn load_embedded_icon(desired_px: i32) -> isize {
        // SAFETY: `GetModuleHandleW(null)` returns the current executable module; `MAKEINTRESOURCEW(IDI_ENGINE_ICON)`
        // refers to the compiled `IDI_ICON1` resource if linked into this binary.
        unsafe {
            let module = GetModuleHandleW(std::ptr::null());
            if module.is_null() {
                return 0;
            }
            let res_id = usize::from(IDI_ENGINE_ICON) as *const u16;
            LoadImageW(module, res_id, IMAGE_ICON, desired_px, desired_px, LR_SHARED) as isize
        }
    }

    pub(super) fn create_icons(ico_bytes: Option<&[u8]>) -> (super::CachedIcon, super::CachedIcon) {
        // SAFETY: standard Win32 metric queries.
        let (big_px, small_px) = unsafe {
            (
                GetSystemMetrics(SM_CXICON).max(32),
                GetSystemMetrics(SM_CXSMICON).max(16),
            )
        };
        let entries = ico_bytes.map(super::extract_png_entries).unwrap_or_default();

        let big_order: &[u32] = if big_px > 48 {
            &[256, 48, 32, 16]
        } else {
            &[48, 256, 32, 16]
        };
        let small_order: &[u32] = if small_px > 16 {
            &[32, 16, 48, 256]
        } else {
            &[16, 32, 48, 256]
        };

        let big = pick_png(&entries, big_order)
            .map_or(0, |png| create_icon_from_png(png, big_px));
        let big = if big != 0 {
            super::CachedIcon { handle: big, owned: true }
        } else {
            super::CachedIcon { handle: load_embedded_icon(big_px), owned: false }
        };

        let small = pick_png(&entries, small_order)
            .map_or(0, |png| create_icon_from_png(png, small_px));
        let small = if small != 0 {
            super::CachedIcon { handle: small, owned: true }
        } else {
            super::CachedIcon { handle: load_embedded_icon(small_px), owned: false }
        };

        (big, small)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake_png(tag: u8, len: usize) -> Vec<u8> {
        let mut out = PNG_SIGNATURE.to_vec();
        out.resize(len.max(PNG_SIGNATURE.len()), tag);
        out
    }

    #[test]
    fn parses_microsoft_game_config_display_names_and_logos() {
        let xml = r#"<?xml version="1.0" encoding="utf-8"?>
<Game configVersion="1">
  <!-- comment ignored -->
  <Identity Name="Rockstar.Americas" Publisher="CN=Rockstar" Version="1.0.2.1"/>
  <ExecutableList>
    <Executable Name="game_scarlett_master.exe" Id="Game" />
  </ExecutableList>
  <ShellVisuals
    DefaultDisplayName="Grand Theft Auto VI &amp; Online"
    PublisherDisplayName="Rockstar Games"
    Square150x150Logo="Assets\xbs_logo_150.png"
    Square44x44Logo="xbs_logo_44.png"
    Square480x480Logo="Assets\xbs_logo_480.png" />
</Game>"#;

        let parsed = parse_microsoft_game_config(xml);
        assert_eq!(parsed.default_display_name.as_deref(), Some("Grand Theft Auto VI & Online"));
        assert_eq!(parsed.override_display_name, None);
        assert_eq!(parsed.square_480_logo.as_deref(), Some("Assets\\xbs_logo_480.png"));
        assert_eq!(parsed.square_150_logo.as_deref(), Some("Assets\\xbs_logo_150.png"));
        assert_eq!(parsed.square_44_logo.as_deref(), Some("xbs_logo_44.png"));
        assert_eq!(parsed.resolve_display_name(Some("game_scarlett_master.exe")), "Grand Theft Auto VI & Online");
        assert_eq!(
            parsed.logo_candidates(),
            vec![
                "Assets/xbs_logo_480.png",
                "Assets/xbs_logo_150.png",
                "xbs_logo_44.png",
                "xbs_logo_480.png",
                "xbs_logo_150.png",
            ]
        );
    }

    #[test]
    fn override_display_name_wins_over_default_and_fallbacks_cleanly() {
        let xml = r#"<Game>
  <ExecutableList>
    <Executable Name="other.exe" OverrideDisplayName="Other Mode"/>
    <Executable Name="game_scarlett_master.exe" OverrideDisplayName="Grand Theft Auto VI: Custom"/>
  </ExecutableList>
  <ShellVisuals DefaultDisplayName="Default Title" OverrideDisplayName="Shell Override"/>
</Game>"#;
        let parsed = parse_microsoft_game_config(xml);
        assert_eq!(
            parsed.resolve_display_name(Some("C:\\Game\\game_scarlett_master.exe")),
            "Grand Theft Auto VI: Custom"
        );
        assert_eq!(parsed.resolve_display_name(Some("other.exe")), "Other Mode");
        assert_eq!(parsed.resolve_display_name(Some("unknown.exe")), "Shell Override");

        let ms_res = parse_microsoft_game_config(
            r#"<Game><ShellVisuals DefaultDisplayName="ms-resource:AppTitle" /></Game>"#,
        );
        assert_eq!(ms_res.resolve_display_name(None), DEFAULT_DISPLAY_NAME);
        assert_eq!(parse_microsoft_game_config("").resolve_display_name(None), DEFAULT_DISPLAY_NAME);
    }

    #[test]
    fn sanitize_relative_asset_path_rejects_traversal_and_absolute_paths() {
        assert_eq!(sanitize_relative_asset_path(r"images\xbs_logo_480.png").as_deref(), Some("images/xbs_logo_480.png"));
        assert_eq!(sanitize_relative_asset_path("./xbs_logo_44.png").as_deref(), Some("xbs_logo_44.png"));
        for bad in ["", "   ", "../secret.png", r"a\..\b.png", r"C:\x.png", "/etc/passwd", r"\\server\share\a.png", "a\0b.png"] {
            assert_eq!(sanitize_relative_asset_path(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn utf16_manifest_bytes_decode_for_xml_parsing() {
        let xml = r#"<Game><ShellVisuals DefaultDisplayName="Grand Theft Auto VI" /></Game>"#;
        let mut utf16le = vec![0xFF, 0xFE];
        utf16le.extend(xml.encode_utf16().flat_map(u16::to_le_bytes));
        let parsed = parse_microsoft_game_config(&decode_manifest_bytes(&utf16le));
        assert_eq!(parsed.resolve_display_name(None), "Grand Theft Auto VI");
    }

    #[test]
    fn multi_res_png_ico_header_directory_and_offsets_match_spec() {
        let entries = vec![
            (256, fake_png(0xAA, 100)),
            (48, fake_png(0xBB, 64)),
            (32, fake_png(0xCC, 48)),
            (16, fake_png(0xDD, 32)),
        ];
        let ico = encode_png_ico(&entries).expect("valid ico");

        // ICONDIR (6 bytes)
        assert_eq!(u16::from_le_bytes([ico[0], ico[1]]), 0);
        assert_eq!(u16::from_le_bytes([ico[2], ico[3]]), 1);
        assert_eq!(u16::from_le_bytes([ico[4], ico[5]]), 4);

        let expected_sizes = [(0u8, 100u32), (48, 64), (32, 48), (16, 32)];
        let mut expected_offset = 6u32 + 4 * 16;
        for (idx, (dim, payload_len)) in expected_sizes.into_iter().enumerate() {
            let e = 6 + idx * 16;
            assert_eq!(ico[e], dim);
            assert_eq!(ico[e + 1], dim);
            assert_eq!(ico[e + 2], 0);
            assert_eq!(ico[e + 3], 0);
            assert_eq!(u16::from_le_bytes([ico[e + 4], ico[e + 5]]), 1);
            assert_eq!(u16::from_le_bytes([ico[e + 6], ico[e + 7]]), 32);
            assert_eq!(u32::from_le_bytes([ico[e + 8], ico[e + 9], ico[e + 10], ico[e + 11]]), payload_len);
            assert_eq!(u32::from_le_bytes([ico[e + 12], ico[e + 13], ico[e + 14], ico[e + 15]]), expected_offset);
            assert_eq!(
                &ico[expected_offset as usize..expected_offset as usize + payload_len as usize],
                entries[idx].1.as_slice()
            );
            expected_offset += payload_len;
        }
        assert_eq!(ico.len(), expected_offset as usize);

        let roundtrip = extract_png_entries(&ico);
        assert_eq!(roundtrip, entries);
    }

    #[cfg(windows)]
    #[test]
    fn create_icon_from_real_png_succeeds_and_set_updates_identity() {
        // Valid 16x16 RGBA PNG bytes.
        const PNG_16X16: &[u8] = &[
            0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48,
            0x44, 0x52, 0x00, 0x00, 0x00, 0x10, 0x00, 0x00, 0x00, 0x10, 0x08, 0x06, 0x00, 0x00,
            0x00, 0x1F, 0xF3, 0xFF, 0x61, 0x00, 0x00, 0x00, 0x01, 0x73, 0x52, 0x47, 0x42, 0x00,
            0xAE, 0xCE, 0x1C, 0xE9, 0x00, 0x00, 0x00, 0x04, 0x67, 0x41, 0x4D, 0x41, 0x00, 0x00,
            0xB1, 0x8F, 0x0B, 0xFC, 0x61, 0x05, 0x00, 0x00, 0x00, 0x09, 0x70, 0x48, 0x59, 0x73,
            0x00, 0x00, 0x0E, 0xC3, 0x00, 0x00, 0x0E, 0xC3, 0x01, 0xC7, 0x6F, 0xA8, 0x64, 0x00,
            0x00, 0x00, 0x16, 0x49, 0x44, 0x41, 0x54, 0x38, 0x4F, 0x63, 0xE0, 0x6A, 0xF9, 0xFF,
            0x9F, 0x61, 0x14, 0x8C, 0x82, 0x51, 0x30, 0x0A, 0x18, 0x18, 0x00, 0x55, 0x5B, 0x02,
            0x8D, 0x32, 0x06, 0x34, 0x45, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE,
            0x42, 0x60, 0x82,
        ];
        #[link(name = "user32")]
        unsafe extern "system" {
            fn DestroyIcon(hicon: *mut std::ffi::c_void) -> i32;
        }
        let hicon = win_imp::create_icon_from_png(PNG_16X16, 16);
        assert_ne!(hicon, 0, "CreateIconFromResourceEx must accept PNG icon data");
        unsafe {
            let _ = DestroyIcon(hicon as *mut std::ffi::c_void);
        }

        let ico = encode_png_ico(&[
            (256, PNG_16X16.to_vec()),
            (48, PNG_16X16.to_vec()),
            (32, PNG_16X16.to_vec()),
            (16, PNG_16X16.to_vec()),
        ])
        .unwrap();
        set(TitleIdentity {
            display_name: "Grand Theft Auto VI".to_owned(),
            app_user_model_id: DEFAULT_APP_USER_MODEL_ID.to_owned(),
            ico_path: None,
            ico_bytes: Some(ico),
        });
        assert_eq!(display_name(), "Grand Theft Auto VI");
        assert_eq!(app_user_model_id(), DEFAULT_APP_USER_MODEL_ID);
        let (big, small) = hicons();
        assert_ne!(big, 0);
        assert_ne!(small, 0);
        set(TitleIdentity::default());
    }
}

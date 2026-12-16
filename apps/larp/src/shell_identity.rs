//! Windows shell identity setup for the running title:
//! 1. Registers an explicit `AppUserModelID` (`DukkanGames.GTAVI`) before any
//!    window or WASAPI session starts so Taskbar & Volume Mixer group cleanly
//!    away from `DukkanGamesPort.exe`.
//! 2. Reads each customer's own `<game_dir>\MicrosoftGame.Config` and logo PNGs
//!    (`xbs_logo_480.png`, `xbs_logo_150.png`, `xbs_logo_44.png`) at runtime,
//!    decodes/resizes them to RGBA32 `[256, 48, 32, 16]` PNG-in-ICO, writes
//!    `<cache_dir>\title-icon.ico` atomically, and publishes the result into
//!    [`larp_core::title_identity`].

use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use larp_core::title_identity::{
    DEFAULT_APP_USER_MODEL_ID, ICO_SIZES, TitleIdentity, decode_manifest_bytes, encode_png_ico,
    extract_png_entries, parse_microsoft_game_config,
};

const TITLE_ICON_FILE: &str = "title-icon.ico";
const TITLE_ICON_STAMP: &str = "title-icon.ico.stamp";
const MAX_LOGO_DIM: u32 = 8192;
const MAX_CUSTOM_ICO_BYTES: u64 = 16 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
struct RgbaImage {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}

/// Registers `DukkanGames.GTAVI` as the current process's explicit
/// `AppUserModelID` on Windows (safe to call multiple times; runs once).
pub fn apply_app_user_model_id() {
    #[cfg(windows)]
    {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            #[link(name = "shell32")]
            unsafe extern "system" {
                fn SetCurrentProcessExplicitAppUserModelID(app_id: *const u16) -> i32;
            }
            let wide: Vec<u16> = DEFAULT_APP_USER_MODEL_ID
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect();
            // SAFETY: `wide` is NUL-terminated UTF-16 valid for the call duration.
            let hr = unsafe { SetCurrentProcessExplicitAppUserModelID(wide.as_ptr()) };
            if hr >= 0 {
                tracing::debug!(aumid = DEFAULT_APP_USER_MODEL_ID, "shell identity: AppUserModelID registered");
            } else {
                tracing::warn!(
                    aumid = DEFAULT_APP_USER_MODEL_ID,
                    hr = format_args!("{hr:#x}"),
                    "shell identity: SetCurrentProcessExplicitAppUserModelID failed"
                );
            }
        });
    }
}

/// Initializes process AppUserModelID, reads `<game_dir>\MicrosoftGame.Config`,
/// ensures `<cache_dir>\title-icon.ico` is built from customer PNG assets, and
/// publishes [`larp_core::title_identity`].
pub fn init(exe: &Path, cache_dir: &Path) {
    apply_app_user_model_id();
    let identity = build_for_title(exe, cache_dir);
    tracing::info!(
        display_name = %identity.display_name,
        has_ico = identity.ico_path.is_some(),
        "shell identity ready"
    );
    larp_core::title_identity::set(identity);
}

fn read_manifest(title_dir: &Path) -> Option<String> {
    for candidate in ["MicrosoftGame.Config", "MicrosoftGame.config"] {
        let path = title_dir.join(candidate);
        if let Ok(bytes) = std::fs::read(&path) {
            return Some(decode_manifest_bytes(&bytes));
        }
    }
    None
}

/// Finds an optional customer override icon (`title-icon.ico` or
/// `title-icon.png`), then falls back to `<game_dir>\MicrosoftGame.Config`
/// visuals for non-GTA VI titles while keeping GTA VI on its clean built-in
/// Vice "VI" emblem by default.
fn build_for_title(exe: &Path, cache_dir: &Path) -> TitleIdentity {
    let mut roots = Vec::with_capacity(3);
    let title_dir = exe.parent().unwrap_or_else(|| Path::new("."));
    roots.push(title_dir.to_path_buf());
    if let Ok(cur_exe) = std::env::current_exe()
        && let Some(exe_dir) = cur_exe.parent()
    {
        roots.push(exe_dir.to_path_buf());
    }
    if let Some(data_root) = cache_dir.parent() {
        roots.push(data_root.to_path_buf());
    }
    build_for_title_with_roots(
        exe,
        cache_dir,
        std::env::var_os("LARP_TITLE_ICON")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .as_deref(),
        &roots,
    )
}

enum CustomIconSource {
    Ico(PathBuf),
    Png(PathBuf),
}

fn find_custom_icon(explicit: Option<&Path>, roots: &[PathBuf]) -> Option<CustomIconSource> {
    if let Some(path) = explicit {
        if path.is_file() {
            if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
                if ext.eq_ignore_ascii_case("ico") {
                    return Some(CustomIconSource::Ico(path.to_path_buf()));
                }
                if ext.eq_ignore_ascii_case("png") {
                    return Some(CustomIconSource::Png(path.to_path_buf()));
                }
            }
            tracing::warn!(path = %path.display(), "shell identity: LARP_TITLE_ICON must be .ico or .png");
        } else {
            tracing::warn!(path = %path.display(), "shell identity: LARP_TITLE_ICON path not found");
        }
    }
    for root in roots {
        let ico = root.join(TITLE_ICON_FILE);
        if ico.is_file() {
            return Some(CustomIconSource::Ico(ico));
        }
        let png = root.join("title-icon.png");
        if png.is_file() {
            return Some(CustomIconSource::Png(png));
        }
    }
    None
}

fn is_valid_ico(bytes: &[u8]) -> bool {
    if bytes.len() < 22 || bytes[0..4] != [0, 0, 1, 0] {
        return false;
    }
    let count = u16::from_le_bytes([bytes[4], bytes[5]]) as usize;
    let Some(dir_end) = count.checked_mul(16).and_then(|n| 6usize.checked_add(n)) else {
        return false;
    };
    if count == 0 || bytes.len() < dir_end {
        return false;
    }
    for i in 0..count {
        let base = 6 + i * 16;
        let res_len = u32::from_le_bytes([
            bytes[base + 8],
            bytes[base + 9],
            bytes[base + 10],
            bytes[base + 11],
        ]) as usize;
        let offset = u32::from_le_bytes([
            bytes[base + 12],
            bytes[base + 13],
            bytes[base + 14],
            bytes[base + 15],
        ]) as usize;
        let Some(end) = offset.checked_add(res_len) else {
            return false;
        };
        if res_len == 0 || offset < dir_end || end > bytes.len() {
            return false;
        }
    }
    true
}

fn ensure_copied_ico(src: &Path, cache_dir: &Path) -> Result<Option<(PathBuf, Vec<u8>)>, String> {
    larp_core::ensure_outside_repo(cache_dir).map_err(|e| e.to_string())?;
    let meta = std::fs::metadata(src).map_err(|e| format!("reading metadata for {}: {e}", src.display()))?;
    if meta.len() > MAX_CUSTOM_ICO_BYTES {
        return Err(format!("{} exceeds maximum custom icon size ({} bytes)", src.display(), MAX_CUSTOM_ICO_BYTES));
    }
    let ico_path = cache_dir.join(TITLE_ICON_FILE);
    let stamp_path = cache_dir.join(TITLE_ICON_STAMP);
    let sig = format!("custom-ico\n{}", source_signature(&[("custom-ico".to_owned(), src.to_path_buf())])?);
    if let (Ok(existing_stamp), Ok(existing_bytes)) =
        (std::fs::read_to_string(&stamp_path), std::fs::read(&ico_path))
        && existing_stamp == sig
        && is_valid_ico(&existing_bytes)
    {
        return Ok(Some((ico_path, existing_bytes)));
    }
    let bytes = std::fs::read(src).map_err(|e| format!("reading {}: {e}", src.display()))?;
    if !is_valid_ico(&bytes) {
        return Err(format!("invalid or truncated ICO directory in {}", src.display()));
    }
    std::fs::create_dir_all(cache_dir)
        .map_err(|e| format!("creating cache dir {}: {e}", cache_dir.display()))?;
    write_atomic(&ico_path, &bytes)?;
    write_atomic(&stamp_path, sig.as_bytes())?;
    Ok(Some((ico_path, bytes)))
}

fn build_for_title_with_roots(
    exe: &Path,
    cache_dir: &Path,
    explicit_icon: Option<&Path>,
    override_roots: &[PathBuf],
) -> TitleIdentity {
    let title_dir = exe.parent().unwrap_or_else(|| Path::new("."));
    let visuals = read_manifest(title_dir)
        .map(|xml| parse_microsoft_game_config(&xml))
        .unwrap_or_default();
    let display_name = visuals.resolve_display_name(exe.file_name().and_then(|n| n.to_str()));

    let (ico_path, ico_bytes) = match find_custom_icon(explicit_icon, override_roots) {
        Some(CustomIconSource::Ico(path)) => match ensure_copied_ico(&path, cache_dir) {
            Ok(Some((cached, bytes))) => (Some(cached), Some(bytes)),
            Ok(None) => (None, None),
            Err(err) => {
                tracing::warn!(error = %err, "shell identity: unable to load custom title-icon.ico; using embedded icon fallback");
                (None, None)
            }
        },
        Some(CustomIconSource::Png(path)) => {
            match ensure_title_ico(&[("custom-title-icon".to_owned(), path)], cache_dir) {
                Ok(Some((cached, bytes))) => (Some(cached), Some(bytes)),
                Ok(None) => (None, None),
                Err(err) => {
                    tracing::warn!(error = %err, "shell identity: unable to convert custom title-icon.png; using embedded icon fallback");
                    (None, None)
                }
            }
        }
        None => {
            if display_name.eq_ignore_ascii_case(larp_core::title_identity::DEFAULT_DISPLAY_NAME) {
                // Keep Grand Theft Auto VI on the crisp built-in Vice "VI" emblem (`IDI_ICON1`)
                // rather than overriding it with the cluttered multi-panel `xbs_logo` store collage.
                (None, None)
            } else {
                let logos: Vec<(String, PathBuf)> = visuals
                    .logo_candidates()
                    .into_iter()
                    .filter_map(|rel| {
                        let mut path = title_dir.to_path_buf();
                        for seg in rel.split('/') {
                            path.push(seg);
                        }
                        path.is_file().then_some((rel, path))
                    })
                    .collect();

                if logos.is_empty() {
                    (None, None)
                } else {
                    match ensure_title_ico(&logos, cache_dir) {
                        Ok(Some((path, bytes))) => (Some(path), Some(bytes)),
                        Ok(None) => (None, None),
                        Err(err) => {
                            tracing::warn!(error = %err, "shell identity: unable to build title-icon.ico; using embedded icon fallback");
                            (None, None)
                        }
                    }
                }
            }
        }
    };

    TitleIdentity {
        display_name,
        app_user_model_id: DEFAULT_APP_USER_MODEL_ID.to_owned(),
        ico_path,
        ico_bytes,
    }
}

fn source_signature(logos: &[(String, PathBuf)]) -> Result<String, String> {
    let mut sig = String::from("v1\n");
    for (rel, path) in logos {
        let meta = std::fs::metadata(path)
            .map_err(|e| format!("reading metadata for {}: {e}", path.display()))?;
        let modified = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or((0u64, 0u32), |d| (d.as_secs(), d.subsec_nanos()));
        sig.push_str(&format!("{rel}|{}|{}:{}\n", meta.len(), modified.0, modified.1));
    }
    Ok(sig)
}

fn is_ico_current(ico_path: &Path, stamp_path: &Path, expected_sig: &str) -> Option<Vec<u8>> {
    let stamp = std::fs::read_to_string(stamp_path).ok()?;
    if stamp != expected_sig {
        return None;
    }
    let bytes = std::fs::read(ico_path).ok()?;
    let entries = extract_png_entries(&bytes);
    let has_all = ICO_SIZES
        .iter()
        .all(|size| entries.iter().any(|(s, _)| s == size));
    has_all.then_some(bytes)
}

fn ensure_title_ico(
    logos: &[(String, PathBuf)],
    cache_dir: &Path,
) -> Result<Option<(PathBuf, Vec<u8>)>, String> {
    larp_core::ensure_outside_repo(cache_dir).map_err(|e| e.to_string())?;
    let ico_path = cache_dir.join(TITLE_ICON_FILE);
    let stamp_path = cache_dir.join(TITLE_ICON_STAMP);
    let sig = source_signature(logos)?;

    if let Some(cached) = is_ico_current(&ico_path, &stamp_path, &sig) {
        return Ok(Some((ico_path, cached)));
    }

    let mut decoded: Vec<RgbaImage> = Vec::new();
    for (_, path) in logos {
        match std::fs::read(path).map_err(|e| e.to_string()).and_then(|b| decode_png_rgba(&b)) {
            Ok(img) => decoded.push(img),
            Err(err) => {
                tracing::debug!(path = %path.display(), error = %err, "shell identity: skipping unreadable logo PNG");
            }
        }
    }
    if decoded.is_empty() {
        return Ok(None);
    }

    let mut entries = Vec::with_capacity(ICO_SIZES.len());
    for target in ICO_SIZES {
        let src = pick_source_image(&decoded, target);
        let resized = resize_rgba_square(src, target);
        let encoded = encode_png_rgba(&resized)?;
        entries.push((target, encoded));
    }

    let ico_bytes = encode_png_ico(&entries).map_err(str::to_owned)?;
    std::fs::create_dir_all(cache_dir)
        .map_err(|e| format!("creating cache dir {}: {e}", cache_dir.display()))?;
    write_atomic(&ico_path, &ico_bytes)?;
    write_atomic(&stamp_path, sig.as_bytes())?;
    Ok(Some((ico_path, ico_bytes)))
}

fn pick_source_image(sources: &[RgbaImage], target: u32) -> &RgbaImage {
    sources
        .iter()
        .filter(|img| img.width.min(img.height) >= target)
        .min_by_key(|img| img.width.min(img.height))
        .unwrap_or_else(|| {
            sources
                .iter()
                .max_by_key(|img| img.width.max(img.height))
                .expect("non-empty decoded logos")
        })
}

fn write_atomic(dest: &Path, bytes: &[u8]) -> Result<(), String> {
    let name = dest
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("asset");
    let tmp = dest.with_file_name(format!(".{name}.tmp.{}", std::process::id()));
    let write_res = (|| -> std::io::Result<()> {
        let mut file = std::fs::File::options()
            .write(true)
            .create(true)
            .truncate(true)
            .open(&tmp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        Ok(())
    })();
    if let Err(err) = write_res {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("writing {}: {err}", dest.display()));
    }
    if let Err(err) = std::fs::rename(&tmp, dest) {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("renaming {} to {}: {err}", tmp.display(), dest.display()));
    }
    Ok(())
}

fn decode_png_rgba(bytes: &[u8]) -> Result<RgbaImage, String> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().map_err(|e| format!("png header: {e}"))?;
    let info = reader.info();
    if info.width == 0 || info.height == 0 || info.width > MAX_LOGO_DIM || info.height > MAX_LOGO_DIM {
        return Err(format!("unsupported png dimensions {}x{}", info.width, info.height));
    }
    let buf_size = reader
        .output_buffer_size()
        .ok_or_else(|| "png output buffer size overflow".to_owned())?;
    let mut buf = vec![0u8; buf_size];
    let frame = reader
        .next_frame(&mut buf)
        .map_err(|e| format!("png decode: {e}"))?;
    buf.truncate(frame.buffer_size());

    let rgba = match frame.color_type {
        png::ColorType::Rgba => buf,
        png::ColorType::Rgb => buf
            .chunks_exact(3)
            .flat_map(|p| [p[0], p[1], p[2], 255])
            .collect(),
        png::ColorType::GrayscaleAlpha => buf
            .chunks_exact(2)
            .flat_map(|p| [p[0], p[0], p[0], p[1]])
            .collect(),
        png::ColorType::Grayscale => buf.into_iter().flat_map(|g| [g, g, g, 255]).collect(),
        png::ColorType::Indexed => return Err("unexpected unexpanded indexed png".to_owned()),
    };

    let expected = frame.width as usize * frame.height as usize * 4;
    if rgba.len() != expected {
        return Err(format!("unexpected rgba buffer size {} != {expected}", rgba.len()));
    }
    Ok(RgbaImage {
        width: frame.width,
        height: frame.height,
        rgba,
    })
}

fn encode_png_rgba(img: &RgbaImage) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, img.width, img.height);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
        let mut writer = enc.write_header().map_err(|e| format!("png header write: {e}"))?;
        writer
            .write_image_data(&img.rgba)
            .map_err(|e| format!("png pixel write: {e}"))?;
        writer.finish().map_err(|e| format!("png finish: {e}"))?;
    }
    Ok(out)
}

/// Progressive 2x box downsampling followed by premultiplied-alpha bilinear
/// scaling onto an aspect-preserving `target x target` RGBA32 canvas.
fn resize_rgba_square(src: &RgbaImage, target: u32) -> RgbaImage {
    debug_assert!(target > 0);
    let max_dim = src.width.max(src.height);
    let scale = f64::from(target) / f64::from(max_dim);
    let fit_w = ((f64::from(src.width) * scale).round() as u32).clamp(1, target);
    let fit_h = ((f64::from(src.height) * scale).round() as u32).clamp(1, target);

    let mut work = src.clone();
    while work.width >= fit_w * 2 && work.height >= fit_h * 2 {
        work = downsample_half(&work);
    }

    let scaled = if work.width == fit_w && work.height == fit_h {
        work
    } else {
        bilinear_rgba(&work, fit_w, fit_h)
    };

    if fit_w == target && fit_h == target {
        return scaled;
    }

    let mut canvas = vec![0u8; (target as usize) * (target as usize) * 4];
    let ox = (target - fit_w) / 2;
    let oy = (target - fit_h) / 2;
    for y in 0..fit_h {
        let src_row = (y as usize) * (fit_w as usize) * 4;
        let dst_row = ((oy + y) as usize * (target as usize) + ox as usize) * 4;
        let row_bytes = (fit_w as usize) * 4;
        canvas[dst_row..dst_row + row_bytes].copy_from_slice(&scaled.rgba[src_row..src_row + row_bytes]);
    }
    RgbaImage {
        width: target,
        height: target,
        rgba: canvas,
    }
}

fn downsample_half(src: &RgbaImage) -> RgbaImage {
    let nw = (src.width / 2).max(1);
    let nh = (src.height / 2).max(1);
    let mut out = vec![0u8; (nw as usize) * (nh as usize) * 4];
    for y in 0..nh {
        for x in 0..nw {
            let (mut pr, mut pg, mut pb, mut pa) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
            for dy in 0..2 {
                for dx in 0..2 {
                    let sx = (x * 2 + dx).min(src.width - 1) as usize;
                    let sy = (y * 2 + dy).min(src.height - 1) as usize;
                    let idx = (sy * src.width as usize + sx) * 4;
                    let a = f32::from(src.rgba[idx + 3]) / 255.0;
                    pr += f32::from(src.rgba[idx]) * a;
                    pg += f32::from(src.rgba[idx + 1]) * a;
                    pb += f32::from(src.rgba[idx + 2]) * a;
                    pa += a;
                }
            }
            let out_idx = (y as usize * nw as usize + x as usize) * 4;
            let avg_a = (pa * 0.25).clamp(0.0, 1.0);
            if pa > 1e-6 {
                out[out_idx] = (pr / pa).round().clamp(0.0, 255.0) as u8;
                out[out_idx + 1] = (pg / pa).round().clamp(0.0, 255.0) as u8;
                out[out_idx + 2] = (pb / pa).round().clamp(0.0, 255.0) as u8;
            }
            out[out_idx + 3] = (avg_a * 255.0).round().clamp(0.0, 255.0) as u8;
        }
    }
    RgbaImage {
        width: nw,
        height: nh,
        rgba: out,
    }
}

fn bilinear_rgba(src: &RgbaImage, dst_w: u32, dst_h: u32) -> RgbaImage {
    let mut out = vec![0u8; (dst_w as usize) * (dst_h as usize) * 4];
    let sw = src.width as usize;
    let sh = src.height as usize;

    let sample = |sx: usize, sy: usize| -> [f32; 4] {
        let idx = (sy * sw + sx) * 4;
        let a = f32::from(src.rgba[idx + 3]) / 255.0;
        [
            f32::from(src.rgba[idx]) * a,
            f32::from(src.rgba[idx + 1]) * a,
            f32::from(src.rgba[idx + 2]) * a,
            a,
        ]
    };

    for y in 0..dst_h {
        let fy = ((f64::from(y) + 0.5) * f64::from(src.height) / f64::from(dst_h) - 0.5)
            .clamp(0.0, f64::from(src.height - 1));
        let y0 = fy.floor() as usize;
        let y1 = (y0 + 1).min(sh - 1);
        let wy = (fy - y0 as f64) as f32;

        for x in 0..dst_w {
            let fx = ((f64::from(x) + 0.5) * f64::from(src.width) / f64::from(dst_w) - 0.5)
                .clamp(0.0, f64::from(src.width - 1));
            let x0 = fx.floor() as usize;
            let x1 = (x0 + 1).min(sw - 1);
            let wx = (fx - x0 as f64) as f32;

            let c00 = sample(x0, y0);
            let c10 = sample(x1, y0);
            let c01 = sample(x0, y1);
            let c11 = sample(x1, y1);

            let w00 = (1.0 - wx) * (1.0 - wy);
            let w10 = wx * (1.0 - wy);
            let w01 = (1.0 - wx) * wy;
            let w11 = wx * wy;

            let pr = c00[0] * w00 + c10[0] * w10 + c01[0] * w01 + c11[0] * w11;
            let pg = c00[1] * w00 + c10[1] * w10 + c01[1] * w01 + c11[1] * w11;
            let pb = c00[2] * w00 + c10[2] * w10 + c01[2] * w01 + c11[2] * w11;
            let pa = c00[3] * w00 + c10[3] * w10 + c01[3] * w01 + c11[3] * w11;

            let dst_idx = (y as usize * dst_w as usize + x as usize) * 4;
            if pa > 1e-6 {
                out[dst_idx] = (pr / pa).round().clamp(0.0, 255.0) as u8;
                out[dst_idx + 1] = (pg / pa).round().clamp(0.0, 255.0) as u8;
                out[dst_idx + 2] = (pb / pa).round().clamp(0.0, 255.0) as u8;
            }
            out[dst_idx + 3] = (pa * 255.0).round().clamp(0.0, 255.0) as u8;
        }
    }

    RgbaImage {
        width: dst_w,
        height: dst_h,
        rgba: out,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("dukkan-shell-id-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_solid_png(path: &Path, size: u32, color: [u8; 4], color_type: png::ColorType) {
        let mut out = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut out, size, size);
            enc.set_color(color_type);
            enc.set_depth(png::BitDepth::Eight);
            let pixels: Vec<u8> = match color_type {
                png::ColorType::Rgba => color.repeat((size * size) as usize),
                png::ColorType::Rgb => [color[0], color[1], color[2]].repeat((size * size) as usize),
                png::ColorType::Grayscale => vec![color[0]; (size * size) as usize],
                _ => unreachable!(),
            };
            let mut writer = enc.write_header().unwrap();
            writer.write_image_data(&pixels).unwrap();
            writer.finish().unwrap();
        }
        std::fs::write(path, out).unwrap();
    }

    #[test]
    fn decodes_rgb_rgba_and_grayscale_pngs_and_resizes_bilinearly() {
        let dir = scratch_dir("decode");
        for (name, ct, want) in [
            ("rgba.png", png::ColorType::Rgba, [10, 132, 255, 200]),
            ("rgb.png", png::ColorType::Rgb, [10, 132, 255, 255]),
            ("gray.png", png::ColorType::Grayscale, [77, 77, 77, 255]),
        ] {
            let p = dir.join(name);
            write_solid_png(&p, 64, [want[0], want[1], want[2], want[3]], ct);
            let decoded = decode_png_rgba(&std::fs::read(&p).unwrap()).unwrap();
            assert_eq!((decoded.width, decoded.height), (64, 64));
            assert_eq!(&decoded.rgba[..4], &want);
            let resized = resize_rgba_square(&decoded, 32);
            assert_eq!((resized.width, resized.height), (32, 32));
            assert_eq!(&resized.rgba[..4], &want);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn gta_vi_defaults_to_embedded_icon_while_custom_titles_and_local_overrides_build_ico() {
        let root = scratch_dir("build-ico");
        let game = root.join("game");
        let cache = root.join("cache");
        std::fs::create_dir_all(&game).unwrap();
        std::fs::create_dir_all(&cache).unwrap();

        std::fs::write(
            game.join("MicrosoftGame.Config"),
            r#"<Game>
  <ShellVisuals
    DefaultDisplayName="Other Title"
    Square480x480Logo="xbs_logo_480.png"
    Square150x150Logo="xbs_logo_150.png"
    Square44x44Logo="xbs_logo_44.png" />
</Game>"#,
        )
        .unwrap();
        write_solid_png(&game.join("xbs_logo_480.png"), 480, [10, 20, 30, 255], png::ColorType::Rgba);
        write_solid_png(&game.join("xbs_logo_150.png"), 150, [40, 50, 60, 255], png::ColorType::Rgba);
        write_solid_png(&game.join("xbs_logo_44.png"), 44, [70, 80, 90, 255], png::ColorType::Rgba);

        // Non-GTA VI title still builds title-icon.ico from customer manifest assets.
        let other_exe = game.join("custom_title.exe");
        let first = build_for_title_with_roots(&other_exe, &cache, None, std::slice::from_ref(&game));
        assert_eq!(first.display_name, "Other Title");
        let ico_path = first.ico_path.as_ref().expect("title-icon.ico created");
        assert_eq!(ico_path, &cache.join("title-icon.ico"));
        let ico_bytes = first.ico_bytes.as_ref().expect("ico bytes loaded");
        let entries = extract_png_entries(ico_bytes);
        let sizes: Vec<u32> = entries.iter().map(|(s, _)| *s).collect();
        assert_eq!(sizes, vec![256, 48, 32, 16]);
        assert_eq!(&decode_png_rgba(&entries[1].1).unwrap().rgba[..4], &[40, 50, 60, 255]);
        assert_eq!(&decode_png_rgba(&entries[3].1).unwrap().rgba[..4], &[70, 80, 90, 255]);

        // Unchanged sources reuse cached title-icon.ico cleanly.
        let stamp_before = std::fs::read_to_string(cache.join(TITLE_ICON_STAMP)).unwrap();
        let mtime_before = std::fs::metadata(ico_path).unwrap().modified().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(25));
        let second = build_for_title_with_roots(&other_exe, &cache, None, std::slice::from_ref(&game));
        let mtime_after = std::fs::metadata(ico_path).unwrap().modified().unwrap();
        assert_eq!(mtime_before, mtime_after);
        assert_eq!(second.ico_bytes.as_deref(), Some(ico_bytes.as_slice()));
        assert_eq!(std::fs::read_to_string(cache.join(TITLE_ICON_STAMP)).unwrap(), stamp_before);

        // Changing a source logo invalidates the stamp and rebuilds atomically.
        write_solid_png(&game.join("xbs_logo_44.png"), 44, [200, 100, 50, 255], png::ColorType::Rgba);
        let third = build_for_title_with_roots(&other_exe, &cache, None, std::slice::from_ref(&game));
        let updated_entries = extract_png_entries(third.ico_bytes.as_ref().unwrap());
        assert_eq!(&decode_png_rgba(&updated_entries[3].1).unwrap().rgba[..4], &[200, 100, 50, 255]);

        // A non-GTA VI title keeps its own xbs_logo visuals even if exe starts with game_scarlett.
        let gta_exe = game.join("game_scarlett_master.exe");
        let other_scarlett = build_for_title_with_roots(&gta_exe, &cache, None, std::slice::from_ref(&game));
        assert_eq!(other_scarlett.display_name, "Other Title");
        assert!(other_scarlett.ico_path.is_some());

        // Default Grand Theft Auto VI skips cluttered xbs_logo collage and keeps embedded icon.
        std::fs::write(
            game.join("MicrosoftGame.Config"),
            r#"<Game>
  <ShellVisuals
    DefaultDisplayName="Grand Theft Auto VI"
    Square480x480Logo="xbs_logo_480.png"
    Square150x150Logo="xbs_logo_150.png"
    Square44x44Logo="xbs_logo_44.png" />
</Game>"#,
        )
        .unwrap();
        let gta_default = build_for_title_with_roots(&gta_exe, &cache, None, std::slice::from_ref(&game));
        assert_eq!(gta_default.display_name, "Grand Theft Auto VI");
        assert!(gta_default.ico_path.is_none());
        assert!(gta_default.ico_bytes.is_none());

        // Local custom title-icon.png overrides even on Grand Theft Auto VI.
        let override_png = game.join("title-icon.png");
        write_solid_png(&override_png, 256, [12, 180, 240, 255], png::ColorType::Rgba);
        let gta_custom = build_for_title_with_roots(&gta_exe, &cache, None, std::slice::from_ref(&game));
        let custom_entries = extract_png_entries(gta_custom.ico_bytes.as_ref().unwrap());
        assert_eq!(&decode_png_rgba(&custom_entries[0].1).unwrap().rgba[..4], &[12, 180, 240, 255]);

        // Valid custom .ico via explicit path copies cleanly; malformed .ico falls back to None.
        let explicit_ico = root.join("explicit.ico");
        std::fs::write(&explicit_ico, ico_bytes).unwrap();
        let ico_override = build_for_title_with_roots(&gta_exe, &cache, Some(&explicit_ico), &[]);
        assert_eq!(ico_override.ico_bytes.as_deref(), Some(ico_bytes.as_slice()));

        let bad_ico = root.join("bad.ico");
        std::fs::write(&bad_ico, [0, 0, 1, 0, 1, 0, 16, 16, 0, 0, 1, 0, 32, 0, 255, 0, 0, 0, 22, 0, 0, 0]).unwrap();
        let bad_override = build_for_title_with_roots(&gta_exe, &cache, Some(&bad_ico), &[]);
        assert!(bad_override.ico_bytes.is_none());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn missing_manifest_and_logos_fall_back_gracefully() {
        let root = scratch_dir("fallback");
        let game = root.join("game");
        let cache = root.join("cache");
        std::fs::create_dir_all(&game).unwrap();
        let built = build_for_title_with_roots(&game.join("game_scarlett_master.exe"), &cache, None, &[]);
        assert_eq!(built.display_name, "Grand Theft Auto VI");
        assert!(built.ico_path.is_none());
        assert!(built.ico_bytes.is_none());
        let _ = std::fs::remove_dir_all(&root);
    }
}

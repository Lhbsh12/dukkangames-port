use std::collections::HashMap;
use std::sync::LazyLock;

use fontdue::{Font, FontSettings};

pub const ATLAS_SIZE: u32 = 2048;
const PAD: u32 = 1;

pub static INTER_REGULAR: &[u8] = include_bytes!("../assets/fonts/Inter-Regular.ttf");
pub static INTER_SEMIBOLD: &[u8] = include_bytes!("../assets/fonts/Inter-SemiBold.ttf");
pub static ARABIC_REGULAR: &[u8] =
    include_bytes!("../assets/fonts/IBMPlexSansArabic-Regular.ttf");
pub static ARABIC_SEMIBOLD: &[u8] =
    include_bytes!("../assets/fonts/IBMPlexSansArabic-SemiBold.ttf");

static ARABIC_FONT: LazyLock<Font> = LazyLock::new(|| {
    Font::from_bytes(
        ARABIC_REGULAR,
        FontSettings {
            scale: 64.0,
            ..FontSettings::default()
        },
    )
    .expect("embedded IBM Plex Sans Arabic parses")
});

static INTER_FONT: LazyLock<Font> = LazyLock::new(|| {
    Font::from_bytes(
        INTER_REGULAR,
        FontSettings {
            scale: 64.0,
            ..FontSettings::default()
        },
    )
    .expect("embedded Inter parses")
});

fn resolve_static_font(ch: char, px: f32) -> (&'static Font, f32) {
    let arabic = &*ARABIC_FONT;
    let inter = &*INTER_FONT;
    if crate::arabic::is_rtl_char(ch) {
        if arabic.lookup_glyph_index(ch) != 0 {
            (arabic, px * ARABIC_METRICS_SCALE)
        } else {
            (inter, px)
        }
    } else if inter.lookup_glyph_index(ch) != 0 {
        (inter, px)
    } else if arabic.lookup_glyph_index(ch) != 0 {
        (arabic, px * ARABIC_METRICS_SCALE)
    } else {
        (inter, px)
    }
}

/// Measures the total proportional advance width of a visually shaped run
/// using IBM Plex Sans Arabic (scaled by `ARABIC_METRICS_SCALE`) for Arabic
/// glyphs and Inter for Latin/ASCII/digits on a shared baseline.
pub fn measure_proportional_run(text: &str, px: f32) -> f32 {
    if text.is_empty() || px <= 0.0 {
        return 0.0;
    }
    let shaped = crate::arabic::shape_visual(text);
    let mut pen = 0.0f32;
    let mut prev: Option<char> = None;
    for &ch in shaped.as_slice() {
        let (font, effective_px) = resolve_static_font(ch, px);
        if let Some(p) = prev {
            if !crate::arabic::is_rtl_char(p) && !crate::arabic::is_rtl_char(ch) {
                let (prev_font, prev_px) = resolve_static_font(p, px);
                if std::ptr::eq(prev_font, font) {
                    pen += font.horizontal_kern(p, ch, prev_px).unwrap_or(0.0);
                }
            }
        }
        pen += font.metrics(ch, effective_px).advance_width;
        prev = Some(ch);
    }
    pen
}

/// Rasterizes a visually shaped run proportionally on a shared baseline inside
/// `height_px` rows. RTL glyphs use `floor()` x-origin placement to prevent 1px
/// seams between joined Arabic letters. Emits `(x, y, coverage)` only where
/// `coverage > 0`, `x >= 0`, and `0 <= y < height_px as i32`.
pub fn rasterize_proportional_run(
    text: &str,
    px: f32,
    height_px: usize,
    mut emit: impl FnMut(i32, i32, u8),
) {
    if text.is_empty() || px <= 0.0 || height_px == 0 {
        return;
    }
    let shaped = crate::arabic::shape_visual(text);
    let inter_metrics = INTER_FONT
        .horizontal_line_metrics(px)
        .expect("Inter has horizontal metrics");
    let arabic_metrics = ARABIC_FONT
        .horizontal_line_metrics(px * ARABIC_METRICS_SCALE)
        .expect("IBM Plex Sans Arabic has horizontal metrics");
    let ascent = inter_metrics.ascent.max(arabic_metrics.ascent);
    let descent = inter_metrics.descent.min(arabic_metrics.descent);
    let line_height = (ascent - descent).max(1.0);
    let baseline = (((height_px as f32 - line_height) * 0.5) + ascent).round() as i32;

    let mut pen = 0.0f32;
    let mut prev: Option<char> = None;
    for &ch in shaped.as_slice() {
        let (font, effective_px) = resolve_static_font(ch, px);
        let is_rtl = crate::arabic::is_rtl_char(ch);
        if let Some(p) = prev {
            if !crate::arabic::is_rtl_char(p) && !is_rtl {
                let (prev_font, prev_px) = resolve_static_font(p, px);
                if std::ptr::eq(prev_font, font) {
                    pen += font.horizontal_kern(p, ch, prev_px).unwrap_or(0.0);
                }
            }
        }
        let (metrics, coverage) = font.rasterize(ch, effective_px);
        if metrics.width > 0 && metrics.height > 0 {
            let origin_x = if is_rtl { pen.floor() } else { pen.round() } as i32 + metrics.xmin;
            let origin_y = baseline - metrics.ymin - metrics.height as i32;
            for row in 0..metrics.height as i32 {
                let y = origin_y + row;
                if y < 0 || y >= height_px as i32 {
                    continue;
                }
                let row_off = row as usize * metrics.width;
                for col in 0..metrics.width as i32 {
                    let x = origin_x + col;
                    if x < 0 {
                        continue;
                    }
                    let cov = coverage[row_off + col as usize];
                    if cov > 0 {
                        emit(x, y, cov);
                    }
                }
            }
        }
        pen += metrics.advance_width;
        prev = Some(ch);
    }
}

/// Rasterizes a single Arabic glyph (base letter or Presentation Form-B / ligature)
/// from the bundled IBM Plex Sans Arabic Regular font into a `cell_w x cell_h`
/// greyscale coverage mask centered horizontally on a shared baseline.
/// Returns `None` if `cell_w == 0`, `cell_h == 0`, or the glyph is absent.
pub fn rasterize_arabic_cell(ch: char, cell_w: u32, cell_h: u32) -> Option<Vec<u8>> {
    if cell_w == 0 || cell_h == 0 {
        return None;
    }
    let font = &*ARABIC_FONT;
    if font.lookup_glyph_index(ch) == 0 {
        return None;
    }
    let px = (cell_h as f32 * 0.82).min(cell_w as f32 * 1.15).max(8.0);
    let (metrics, coverage) = font.rasterize(ch, px);
    let mut out = vec![0u8; (cell_w * cell_h) as usize];
    if metrics.width == 0 || metrics.height == 0 {
        return Some(out);
    }
    // Place glyphs consistently relative to cell baseline (~74% down) so joined
    // initial/medial/final Arabic forms align horizontally across adjacent cells.
    let baseline = (cell_h as f32 * 0.74).round() as i32;
    let y0 = baseline - metrics.ymin - metrics.height as i32;
    let x0 = (cell_w as i32 - metrics.width as i32) / 2;
    for row in 0..metrics.height as i32 {
        let dy = y0 + row;
        if dy < 0 || dy >= cell_h as i32 {
            continue;
        }
        for col in 0..metrics.width as i32 {
            let dx = x0 + col;
            if dx < 0 || dx >= cell_w as i32 {
                continue;
            }
            let src = coverage[row as usize * metrics.width + col as usize];
            out[dy as usize * cell_w as usize + dx as usize] = src;
        }
    }
    Some(out)
}

/// Aligns IBM Plex Sans Arabic cap-height (0.698 em) and x-height (0.516 em)
/// visually alongside Inter (0.728 em / 0.546 em).
const ARABIC_METRICS_SCALE: f32 = 1.045;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Weight {
    Regular,
    Semibold,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AtlasGlyph {
    pub uv: [u16; 4],
    pub xmin: i32,
    pub ymin: i32,
    pub advance: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlacedGlyph {
    pub x: i32,
    pub y: i32,
    pub uv: [u16; 4],
}

#[derive(Debug)]
pub struct GlyphAtlas {
    pixels: Vec<u8>,
    cursor_x: u32,
    cursor_y: u32,
    row_h: u32,
    revision: u64,
    generation: u64,
    replacement: [u16; 4],
}

#[derive(Debug, PartialEq, Eq)]
pub struct AtlasFull;

pub const REPLACEMENT_W: u32 = 8;
pub const REPLACEMENT_H: u32 = 12;

fn replacement_box() -> [u8; (REPLACEMENT_W * REPLACEMENT_H) as usize] {
    let mut c = [0u8; (REPLACEMENT_W * REPLACEMENT_H) as usize];
    for y in 0..REPLACEMENT_H {
        for x in 0..REPLACEMENT_W {
            if x == 0 || y == 0 || x == REPLACEMENT_W - 1 || y == REPLACEMENT_H - 1 {
                c[(y * REPLACEMENT_W + x) as usize] = 255;
            }
        }
    }
    c
}

impl GlyphAtlas {
    fn new() -> Self {
        let mut a = Self {
            pixels: vec![0; (ATLAS_SIZE * ATLAS_SIZE) as usize],
            cursor_x: PAD,
            cursor_y: PAD,
            row_h: 0,
            revision: 0,
            generation: 0,
            replacement: [0; 4],
        };
        a.reserve_replacement();
        a
    }

    fn reserve_replacement(&mut self) {
        let boxed = replacement_box();
        self.replacement = self
            .insert(REPLACEMENT_W, REPLACEMENT_H, &boxed)
            .unwrap_or([0; 4]);
    }

    fn clear(&mut self) {
        self.pixels.fill(0);
        self.cursor_x = PAD;
        self.cursor_y = PAD;
        self.row_h = 0;
        self.revision += 1;
        self.generation += 1;
        self.reserve_replacement();
    }

    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn replacement_uv(&self) -> [u16; 4] {
        self.replacement
    }

    fn insert(&mut self, w: u32, h: u32, coverage: &[u8]) -> Result<[u16; 4], AtlasFull> {
        if self.cursor_x + w + PAD > ATLAS_SIZE {
            self.cursor_x = PAD;
            self.cursor_y += self.row_h + PAD;
            self.row_h = 0;
        }
        if self.cursor_y + h + PAD > ATLAS_SIZE || w + 2 * PAD > ATLAS_SIZE {
            return Err(AtlasFull);
        }
        let (x0, y0) = (self.cursor_x, self.cursor_y);
        for row in 0..h {
            let dst = ((y0 + row) * ATLAS_SIZE + x0) as usize;
            let src = (row * w) as usize;
            self.pixels[dst..dst + w as usize].copy_from_slice(&coverage[src..src + w as usize]);
        }
        self.cursor_x += w + PAD;
        self.row_h = self.row_h.max(h);
        self.revision += 1;
        Ok([x0 as u16, y0 as u16, (x0 + w) as u16, (y0 + h) as u16])
    }

    pub fn used_rows(&self) -> u32 {
        self.cursor_y + self.row_h + PAD
    }
}

pub struct TextSystem {
    fonts: [Font; 2],
    arabic_fonts: [Font; 2],
    cache: HashMap<(Weight, u32, char), AtlasGlyph>,
    atlas: GlyphAtlas,
    overflowed: bool,
    scale_key: u32,
}

fn quantize(px: f32) -> u32 {
    (px * 4.0).round() as u32
}

impl Default for TextSystem {
    fn default() -> Self {
        Self::new()
    }
}

impl TextSystem {
    pub fn new() -> Self {
        let load = |bytes: &[u8]| {
            Font::from_bytes(
                bytes,
                FontSettings {
                    scale: 64.0,
                    ..FontSettings::default()
                },
            )
            .expect("embedded Inter parses")
        };
        Self {
            fonts: [load(INTER_REGULAR), load(INTER_SEMIBOLD)],
            arabic_fonts: [load(ARABIC_REGULAR), load(ARABIC_SEMIBOLD)],
            cache: HashMap::with_capacity(1024),
            atlas: GlyphAtlas::new(),
            overflowed: false,
            scale_key: 0,
        }
    }

    pub fn atlas(&self) -> &GlyphAtlas {
        &self.atlas
    }

    pub fn overflowed(&self) -> bool {
        self.overflowed
    }

    pub fn start_generation(&mut self) {
        self.cache.clear();
        self.atlas.clear();
        self.overflowed = false;
    }

    pub fn set_scale(&mut self, scale: f32) {
        let key = quantize(scale * 64.0);
        if key != self.scale_key {
            if self.scale_key != 0 {
                self.start_generation();
            }
            self.scale_key = key;
        }
    }

    fn font(&self, weight: Weight) -> &Font {
        match weight {
            Weight::Regular => &self.fonts[0],
            Weight::Semibold => &self.fonts[1],
        }
    }

    fn arabic_font(&self, weight: Weight) -> &Font {
        match weight {
            Weight::Regular => &self.arabic_fonts[0],
            Weight::Semibold => &self.arabic_fonts[1],
        }
    }

    fn resolve_font(&self, weight: Weight, px: f32, c: char) -> (&Font, f32) {
        let primary = self.font(weight);
        if primary.lookup_glyph_index(c) != 0 {
            (primary, px)
        } else {
            let arabic = self.arabic_font(weight);
            if arabic.lookup_glyph_index(c) != 0 {
                (arabic, px * ARABIC_METRICS_SCALE)
            } else {
                (primary, px)
            }
        }
    }

    pub fn has_glyph(&self, weight: Weight, c: char) -> bool {
        c == ' '
            || self.font(weight).lookup_glyph_index(c) != 0
            || self.arabic_font(weight).lookup_glyph_index(c) != 0
    }

    pub fn missing_glyphs(&self, text: &str) -> Vec<char> {
        let mut out: Vec<char> = text
            .chars()
            .filter(|&c| {
                !self.has_glyph(Weight::Regular, c) || !self.has_glyph(Weight::Semibold, c)
            })
            .collect();
        out.sort_unstable();
        out.dedup();
        out
    }

    pub fn line_metrics(&self, weight: Weight, px: f32) -> (f32, f32) {
        let m = self
            .font(weight)
            .horizontal_line_metrics(px)
            .expect("Inter has horizontal metrics");
        let am = self
            .arabic_font(weight)
            .horizontal_line_metrics(px * ARABIC_METRICS_SCALE)
            .expect("IBM Plex Sans Arabic has horizontal metrics");
        (m.ascent.max(am.ascent), m.descent.min(am.descent))
    }

    pub fn glyph(&mut self, weight: Weight, px: f32, c: char) -> AtlasGlyph {
        let key = (weight, quantize(px), c);
        if let Some(g) = self.cache.get(&key) {
            return *g;
        }
        let (font, effective_px) = self.resolve_font(weight, key.1 as f32 / 4.0, c);
        let (metrics, coverage) = font.rasterize(c, effective_px);
        if metrics.width == 0 || metrics.height == 0 {
            let g = AtlasGlyph {
                uv: [0; 4],
                xmin: metrics.xmin,
                ymin: metrics.ymin,
                advance: metrics.advance_width,
            };
            self.cache.insert(key, g);
            return g;
        }
        match self
            .atlas
            .insert(metrics.width as u32, metrics.height as u32, &coverage)
        {
            Ok(uv) => {
                let g = AtlasGlyph {
                    uv,
                    xmin: metrics.xmin,
                    ymin: metrics.ymin,
                    advance: metrics.advance_width,
                };
                self.cache.insert(key, g);
                g
            }
            Err(AtlasFull) => {
                self.overflowed = true;
                AtlasGlyph {
                    uv: self.atlas.replacement,
                    xmin: 0,
                    ymin: 0,
                    advance: metrics.advance_width.max(REPLACEMENT_W as f32),
                }
            }
        }
    }

    fn tabular_advance(&mut self, weight: Weight, px: f32) -> f32 {
        let mut best: f32 = 0.0;
        for d in '0'..='9' {
            best = best.max(self.glyph(weight, px, d).advance);
        }
        best
    }

    fn kern(&self, weight: Weight, px: f32, a: char, b: char) -> f32 {
        if crate::arabic::is_rtl_char(a) || crate::arabic::is_rtl_char(b) {
            return 0.0;
        }
        let (fa, pa) = self.resolve_font(weight, px, a);
        let (fb, _) = self.resolve_font(weight, px, b);
        if std::ptr::eq(fa, fb) {
            fa.horizontal_kern(a, b, pa).unwrap_or(0.0)
        } else {
            0.0
        }
    }

    pub fn measure(&mut self, text: &str, weight: Weight, px: f32, tabular: bool) -> f32 {
        self.layout(text, weight, px, tabular, 0.0, 0.0, |_| {})
    }

    #[allow(clippy::too_many_arguments)]
    fn step_glyph(
        &mut self,
        weight: Weight,
        px: f32,
        tabular: bool,
        tab: f32,
        baseline: f32,
        c: char,
        pen: &mut f32,
        prev: &mut Option<char>,
        mut emit: impl FnMut(PlacedGlyph),
    ) {
        if let Some(p) = *prev {
            if !(tabular && p.is_ascii_digit() && c.is_ascii_digit()) {
                *pen += self.kern(weight, px, p, c);
            }
        }
        let g = self.glyph(weight, px, c);
        let (advance, shift) = if tabular && c.is_ascii_digit() {
            (tab, (tab - g.advance) * 0.5)
        } else {
            (g.advance, 0.0)
        };
        if g.uv[2] > g.uv[0] {
            let h = (g.uv[3] - g.uv[1]) as i32;
            let x_origin = if crate::arabic::is_rtl_char(c) {
                (*pen + shift).floor() as i32
            } else {
                (*pen + shift).round() as i32
            };
            emit(PlacedGlyph {
                x: x_origin + g.xmin,
                y: baseline.round() as i32 - g.ymin - h,
                uv: g.uv,
            });
        }
        *pen += advance;
        *prev = Some(c);
    }

    pub fn layout(
        &mut self,
        text: &str,
        weight: Weight,
        px: f32,
        tabular: bool,
        x: f32,
        baseline: f32,
        mut emit: impl FnMut(PlacedGlyph),
    ) -> f32 {
        let tab = if tabular {
            self.tabular_advance(weight, px)
        } else {
            0.0
        };
        let mut pen = x;
        let mut prev: Option<char> = None;
        if crate::arabic::needs_shaping(text) {
            let shaped = crate::arabic::shape_visual(text);
            for &c in shaped.as_slice() {
                self.step_glyph(weight, px, tabular, tab, baseline, c, &mut pen, &mut prev, &mut emit);
            }
        } else {
            for c in text.chars() {
                self.step_glyph(weight, px, tabular, tab, baseline, c, &mut pen, &mut prev, &mut emit);
            }
        }
        pen - x
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tabular_digits_share_one_advance() {
        let mut t = TextSystem::new();
        let a = t.measure("1111", Weight::Semibold, 28.0, true);
        let b = t.measure("8888", Weight::Semibold, 28.0, true);
        assert!((a - b).abs() < 1e-3, "{a} vs {b}");
        let pa = t.measure("1111", Weight::Semibold, 28.0, false);
        let pb = t.measure("8888", Weight::Semibold, 28.0, false);
        assert!(
            (pa - pb).abs() > 1.0,
            "Inter digits are proportional by default: {pa} vs {pb}"
        );
    }

    #[test]
    fn glyphs_are_cached_once_per_size() {
        let mut t = TextSystem::new();
        t.measure("Xbox Series Runtime", Weight::Semibold, 64.0, false);
        let rev = t.atlas().revision();
        t.measure("Xbox Series Runtime", Weight::Semibold, 64.0, false);
        assert_eq!(rev, t.atlas().revision());
        t.measure("Xbox Series Runtime", Weight::Semibold, 128.0, false);
        assert!(t.atlas().revision() > rev);
    }

    #[test]
    fn ascii_and_badge_punctuation_exist_in_both_weights() {
        let t = TextSystem::new();
        let ascii: String = (' '..='~').collect();
        assert!(t.missing_glyphs(&ascii).is_empty());
        assert!(t.missing_glyphs("·×~→%·").is_empty());
    }

    #[test]
    fn atlas_reports_full_instead_of_overwriting() {
        let mut a = GlyphAtlas::new();
        let big = vec![255u8; 1000 * 1000];
        assert!(a.insert(1000, 1000, &big).is_ok());
        assert!(a.insert(1000, 1000, &big).is_ok());
        assert!(a.insert(1000, 1000, &big).is_ok());
        assert!(a.insert(1000, 1000, &big).is_ok());
        assert_eq!(a.insert(1000, 1000, &big), Err(AtlasFull));
    }

    #[test]
    fn a_full_atlas_draws_the_replacement_box_and_a_new_generation_recovers() {
        let mut t = TextSystem::new();
        let mut px = 40.0;
        while !t.overflowed() {
            t.measure(
                "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789",
                Weight::Semibold,
                px,
                false,
            );
            px += 7.25;
        }
        let rep = t.atlas().replacement_uv();
        assert!(rep[2] > rep[0] && rep[3] > rep[1]);
        let mut seen = Vec::new();
        t.layout("Q", Weight::Regular, px + 500.0, false, 0.0, 100.0, |g| {
            seen.push(g.uv)
        });
        assert_eq!(seen, vec![rep]);
        let generation = t.atlas().generation();
        t.start_generation();
        assert!(!t.overflowed());
        assert_eq!(t.atlas().generation(), generation + 1);
        let mut fresh = Vec::new();
        t.layout("Q", Weight::Regular, 40.0, false, 0.0, 100.0, |g| {
            fresh.push(g.uv)
        });
        assert_eq!(fresh.len(), 1);
        assert_ne!(fresh[0], rep);
    }

    #[test]
    fn a_dpi_change_starts_a_new_generation() {
        let mut t = TextSystem::new();
        t.set_scale(1.0);
        t.measure("Graphics", Weight::Semibold, 28.0, false);
        let g0 = t.atlas().generation();
        t.set_scale(1.0);
        assert_eq!(t.atlas().generation(), g0);
        t.set_scale(2.0);
        assert_eq!(t.atlas().generation(), g0 + 1);
    }

    #[test]
    fn every_arabic_presentation_form_resolves_in_both_weights() {
        let t = TextSystem::new();
        for cp in 0xFE70u32..=0xFEFFu32 {
            // 0xFE75, 0xFEFD, 0xFEFE are unassigned in Unicode; 0xFEFF is BOM/ZWNBSP.
            if matches!(cp, 0xFE75 | 0xFEFD | 0xFEFE | 0xFEFF) {
                continue;
            }
            let c = char::from_u32(cp).unwrap();
            for weight in [Weight::Regular, Weight::Semibold] {
                assert_ne!(
                    t.arabic_font(weight).lookup_glyph_index(c),
                    0,
                    "missing Arabic glyph U+{cp:04X} in {weight:?}"
                );
                assert!(
                    t.has_glyph(weight, c),
                    "has_glyph must resolve U+{cp:04X} in {weight:?}"
                );
            }
        }
        for c in '\u{FEF5}'..='\u{FEFC}' {
            assert!(t.has_glyph(Weight::Regular, c));
            assert!(t.has_glyph(Weight::Semibold, c));
        }
        assert!(t.missing_glyphs("الإطار 60 FPS • DLSS 2×").is_empty());
        assert!(t.missing_glyphs("محرّك دكّان · تجهيز المظلّلات 37%").is_empty());
    }

    #[test]
    fn arabic_layout_and_measure_stay_consistent() {
        let mut t = TextSystem::new();
        let sample = "الإطار 60 FPS • DLSS 2×";
        let width = t.measure(sample, Weight::Semibold, 22.0, true);
        assert!(width > 40.0);
        let mut placed = Vec::new();
        let drawn_width = t.layout(sample, Weight::Semibold, 22.0, true, 12.0, 48.0, |g| {
            placed.push(g);
        });
        assert!((width - drawn_width).abs() < 1e-3);
        assert!(!placed.is_empty());
        assert!(!t.overflowed());
    }

    #[test]
    fn proportional_arabic_measures_narrower_than_fixed_cells() {
        let px = 16.0;
        for word in ["محرك", "دكان", "المسارات", "الرسوميات"] {
            let prop_w = measure_proportional_run(word, px);
            let fixed_w = word.chars().count() as f32 * px;
            assert!(
                prop_w > 0.0 && prop_w < fixed_w,
                "expected proportional width ({prop_w}) < fixed cells ({fixed_w}) for {word}"
            );
        }
    }

    #[test]
    fn proportional_arabic_rasterizes_without_clipping_or_seams() {
        let height_px = 32usize;
        for px in [14.0f32, 16.0, 18.0, 20.0] {
            for word in ["محرك", "دكان", "المسارات", "الرسوميات"] {
                let expected_w = measure_proportional_run(word, px);
                let mut count = 0usize;
                let mut max_x = -1i32;
                let mut min_y = i32::MAX;
                let mut max_y = -1i32;
                rasterize_proportional_run(word, px, height_px, |x, y, cov| {
                    assert!(cov > 0);
                    assert!(x >= 0, "negative x={x} for {word} at px={px}");
                    assert!(
                        y >= 0 && y < height_px as i32,
                        "y={y} out of bounds for {word} at px={px}"
                    );
                    max_x = max_x.max(x);
                    min_y = min_y.min(y);
                    max_y = max_y.max(y);
                    count += 1;
                });
                assert!(count > 0, "no pixels emitted for {word} at px={px}");
                assert!(
                    (max_x as f32) <= expected_w.ceil() + 2.0,
                    "max_x={max_x} exceeded measured width={expected_w} for {word} at px={px}"
                );
                assert!(min_y < max_y, "degenerate height for {word} at px={px}");
            }
        }
    }
}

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

static INTER_REGULAR_FONT: LazyLock<Font> = LazyLock::new(|| {
    Font::from_bytes(
        INTER_REGULAR,
        FontSettings {
            scale: 64.0,
            ..FontSettings::default()
        },
    )
    .expect("embedded Inter parses")
});

static ARABIC_REGULAR_FONT: LazyLock<Font> = LazyLock::new(|| {
    Font::from_bytes(
        ARABIC_REGULAR,
        FontSettings {
            scale: 64.0,
            ..FontSettings::default()
        },
    )
    .expect("embedded IBM Plex Sans Arabic parses")
});

fn resolve_proportional_font(c: char, px: f32) -> (&'static Font, f32) {
    let inter = &*INTER_REGULAR_FONT;
    if inter.lookup_glyph_index(c) != 0 {
        (inter, px)
    } else {
        let arabic = &*ARABIC_REGULAR_FONT;
        if arabic.lookup_glyph_index(c) != 0 {
            (arabic, px * ARABIC_METRICS_SCALE)
        } else {
            (inter, px)
        }
    }
}

fn proportional_baseline(px: f32, height_px: usize) -> i32 {
    let inter_m = INTER_REGULAR_FONT
        .horizontal_line_metrics(px)
        .expect("Inter has horizontal metrics");
    let arabic_m = ARABIC_REGULAR_FONT
        .horizontal_line_metrics(px * ARABIC_METRICS_SCALE)
        .expect("IBM Plex Sans Arabic has horizontal metrics");
    let ascent = inter_m.ascent.max(arabic_m.ascent);
    let descent = inter_m.descent.min(arabic_m.descent);
    let line_h = ascent - descent;
    let top_pad = (height_px as f32 - line_h) * 0.5;
    (top_pad + ascent).round() as i32
}

/// Measures a visually-shaped proportional run (cursive Arabic in `ARABIC_REGULAR`
/// scaled by `ARABIC_METRICS_SCALE`, Latin/ASCII/digits in `INTER_REGULAR`) using
/// exact proportional glyph advances with no fixed-width cell centering.
pub fn measure_proportional_run(text: &str, px: f32) -> f32 {
    let shaped = crate::arabic::shape_visual(text);
    let mut pen_x = 0.0f32;
    let mut prev: Option<char> = None;
    for &c in shaped.as_slice() {
        let (font, eff_px) = resolve_proportional_font(c, px);
        if let Some(p) = prev {
            if !crate::arabic::is_rtl_char(p) && !crate::arabic::is_rtl_char(c) {
                let (fp, _) = resolve_proportional_font(p, px);
                if std::ptr::eq(fp, font) {
                    pen_x += font.horizontal_kern(p, c, eff_px).unwrap_or(0.0);
                }
            }
        }
        pen_x += font.metrics(c, eff_px).advance_width;
        prev = Some(c);
    }
    pen_x
}

/// Rasterizes a visually-shaped proportional run onto a single shared baseline
/// inside `0..height_px`. Invokes `emit(x, y, coverage)` only for pixels where
/// `coverage > 0`, `x >= 0`, and `0 <= y < height_px as i32`.
pub fn rasterize_proportional_run(
    text: &str,
    px: f32,
    height_px: usize,
    mut emit: impl FnMut(i32, i32, u8),
) {
    if height_px == 0 || text.is_empty() {
        return;
    }
    let shaped = crate::arabic::shape_visual(text);
    let baseline = proportional_baseline(px, height_px);
    let h_limit = height_px as i32;
    let mut pen_x = 0.0f32;
    let mut prev: Option<char> = None;
    for &c in shaped.as_slice() {
        let (font, eff_px) = resolve_proportional_font(c, px);
        let rtl = crate::arabic::is_rtl_char(c);
        if let Some(p) = prev {
            if !rtl && !crate::arabic::is_rtl_char(p) {
                let (fp, _) = resolve_proportional_font(p, px);
                if std::ptr::eq(fp, font) {
                    pen_x += font.horizontal_kern(p, c, eff_px).unwrap_or(0.0);
                }
            }
        }
        let (metrics, coverage) = font.rasterize(c, eff_px);
        if metrics.width > 0 && metrics.height > 0 {
            let origin_x = if rtl {
                pen_x.floor() as i32 + metrics.xmin
            } else {
                pen_x.round() as i32 + metrics.xmin
            };
            let y0 = baseline - metrics.ymin - metrics.height as i32;
            for row in 0..metrics.height as i32 {
                let dy = y0 + row;
                if dy < 0 || dy >= h_limit {
                    continue;
                }
                for col in 0..metrics.width as i32 {
                    let dx = origin_x + col;
                    if dx < 0 {
                        continue;
                    }
                    let cov = coverage[row as usize * metrics.width + col as usize];
                    if cov > 0 {
                        emit(dx, dy, cov);
                    }
                }
            }
        }
        pen_x += metrics.advance_width;
        prev = Some(c);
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
    let font = &*ARABIC_REGULAR_FONT;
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
        let a = self
            .arabic_font(weight)
            .horizontal_line_metrics(px * ARABIC_METRICS_SCALE)
            .expect("IBM Plex Sans Arabic has horizontal metrics");
        (m.ascent.max(a.ascent), m.descent.min(a.descent))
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
            let origin_x = if crate::arabic::is_rtl_char(c) {
                (*pen + shift).floor() as i32 + g.xmin
            } else {
                (*pen + shift).round() as i32 + g.xmin
            };
            emit(PlacedGlyph {
                x: origin_x,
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
    fn proportional_run_measures_joined_arabic_narrower_than_fixed_cells() {
        let sample = "محرك دكان";
        let px = 18.0;
        let width = measure_proportional_run(sample, px);
        assert!(width > 0.0, "expected positive width, got {width}");
        let char_count = sample.chars().count() as f32;
        let fixed_cell_width = char_count * px * 0.85;
        assert!(
            width < fixed_cell_width,
            "proportional width {width} should be strictly narrower than fixed-cell width {fixed_cell_width}"
        );
    }

    #[test]
    fn proportional_run_rasterizes_arabic_words_without_clipping_or_seams() {
        let height_px = 32usize;
        for word in ["محرك", "دكان", "المسارات", "الرسوميات"] {
            for px in [14.0f32, 16.0, 18.0, 20.0] {
                let mut pixels = Vec::new();
                rasterize_proportional_run(word, px, height_px, |x, y, cov| {
                    assert!(cov > 0);
                    assert!(x >= 0, "negative x={x} for {word} at {px}px");
                    assert!(
                        (0..height_px as i32).contains(&y),
                        "y={y} out of bounds for {word} at {px}px"
                    );
                    pixels.push((x, y));
                });
                assert!(!pixels.is_empty(), "expected pixels for {word} at {px}px");

                if word == "محرك" {
                    let min_x = pixels.iter().map(|&(x, _)| x).min().unwrap();
                    let max_x = pixels.iter().map(|&(x, _)| x).max().unwrap();
                    let width = (max_x - min_x + 1) as usize;
                    let mut col_has_ink = vec![false; width];
                    for &(x, _) in &pixels {
                        col_has_ink[(x - min_x) as usize] = true;
                    }
                    // The connected core of "محرك" (مـحـر) precedes isolated ك;
                    // allow at most 1 inter-letter break for the non-joining ر|ك boundary.
                    let mut gaps = 0usize;
                    let mut in_gap = false;
                    for &ink in &col_has_ink {
                        if !ink && !in_gap {
                            gaps += 1;
                            in_gap = true;
                        } else if ink {
                            in_gap = false;
                        }
                    }
                    assert!(
                        gaps <= 1,
                        "unexpected internal seam(s) in \"محرك\" at {px}px: {gaps} gaps"
                    );
                }
            }
        }
    }
}

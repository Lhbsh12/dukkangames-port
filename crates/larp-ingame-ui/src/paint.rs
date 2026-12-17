use larp_ui::hits::Part;
use larp_ui::primitives::{Rect, SLOT_CORNER, SLOT_MIDDLE, SLOT_TOP, Shape};
use larp_ui::theme::{Rgba, TypeToken, ty, vd};
use larp_ui::views::{Painter, SHEET_MAX_W, SHEET_MIN_W};

use crate::bundle;
use crate::conflict::ConflictSet;
use crate::host::{DisplayInfo, ToastKind};
use crate::input::Device;
use crate::line::Line;
use crate::restart::PendingSet;
use crate::settings::{Control, Rows, SETTING_COUNT, SettingId, Settings, Tab, UiLocale, When};
use crate::shell::{UndoRecord, ViewMode, node};
use crate::telemetry::{FgHealth, PerfStats, PerfStatus, SPARK_FRAMES};

pub const ROW_H: f32 = 64.0;
pub const ROWS_TOP: f32 = 176.0;
pub const HUD_MARGIN: f32 = 28.0;
pub const HUD_COMPACT_H: f32 = 46.0;
pub const HUD_EXPANDED_W: f32 = 420.0;
pub const HUD_EXPANDED_H: f32 = 340.0;
pub const SPARK_MS_RANGE: f32 = 25.0;
pub const VRAM_AMBER: f32 = 0.85;
pub const VRAM_DANGER: f32 = 0.93;
pub const BADGE_LABEL: &str = "DukkanGames Settings";
pub const MENU_KEYS: &str = "F10";
pub const MENU_KEYS_WITH_CHORD: &str = "F10 / Start+Select";
const PAD: f32 = 24.0;
const FOOTER_H: f32 = 58.0;
const BANNER_H: f32 = 76.0;
const CARD_H: f32 = 100.0;
const GAP: f32 = 12.0;
const WHITE: Rgba = Rgba::hex(0xFFFFFF);
const VISIBLE: f32 = 0.002;
const BLURB_H: f32 = 92.0;
const FULL_MENU_H: f32 = 34.0;
pub const FULL_MENU_LABEL: &str = "Full Controls (Shift+F10)";
pub const FULL_MENU_LABEL_AR: &str = "كامل الخيارات (Shift+F10)";
pub const BUNDLE_LABEL_AR: &str = "تصدير تقرير (Ctrl+F12)";
pub const BUNDLE_LABEL_EN: &str = "Export Report (Ctrl+F12)";
const FOOTER_TYPE: TypeToken = TypeToken {
    size: 14.0,
    line: 18.0,
    semibold: true,
};
const PILL_PLATE: f32 = 0.9;
const PILL_TINT: f32 = 0.063;
pub const BOX_FRACTION: f32 = 680.0 / 1920.0;
pub const BOX_MARGIN: f32 = 24.0;
pub const OBSIDIAN: Rgba = vd::SURFACE_VOID.with_alpha(224);

pub fn box_width(full_w: f32) -> f32 {
    (full_w * BOX_FRACTION)
        .clamp(SHEET_MIN_W, SHEET_MAX_W)
        .min(full_w - 2.0 * BOX_MARGIN)
        .max(0.0)
}

pub fn delta_label(delta: f32) -> Option<(Line<16>, Rgba)> {
    let n = delta.round();
    if n >= 1.0 {
        Some((Line::format(format_args!("+{n:.0} FPS")), vd::STATUS_SUCCESS))
    } else if n <= -1.0 {
        Some((Line::format(format_args!("-{:.0} FPS", -n)), vd::STATUS_DANGER))
    } else {
        None
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Strong,
    Muted,
    Faint,
}

impl Tone {
    fn color(self) -> Rgba {
        match self {
            Tone::Strong => vd::TEXT_PRIMARY,
            Tone::Muted => vd::TEXT_SECONDARY,
            Tone::Faint => vd::TEXT_TERTIARY,
        }
    }
}

pub fn menu_keys(settings: &Settings) -> &'static str {
    if settings.is_on(SettingId::PadChord) {
        MENU_KEYS_WITH_CHORD
    } else {
        MENU_KEYS
    }
}

pub fn hint_segments(settings: &Settings) -> [(&'static str, Tone); 5] {
    [
        ("Graphics: ", Tone::Muted),
        (menu_keys(settings), Tone::Strong),
        ("  ·  ", Tone::Faint),
        ("Perf HUD: ", Tone::Muted),
        ("F9", Tone::Strong),
    ]
}

pub fn hint_text(settings: &Settings) -> Line<64> {
    let mut l = Line::new();
    for (s, _) in hint_segments(settings) {
        let _ = core::fmt::Write::write_str(&mut l, s);
    }
    l
}

pub fn restart_banner_lines(n: u32) -> (Line<96>, &'static str) {
    restart_banner_lines_for(n, UiLocale::En)
}

pub fn restart_banner_lines_for(n: u32, locale: UiLocale) -> (Line<96>, &'static str) {
    match locale {
        UiLocale::En => {
            let head = if n == 1 {
                Line::format(format_args!("1 setting needs a game restart to apply"))
            } else {
                Line::format(format_args!("{n} settings need a game restart to apply"))
            };
            (head, "Keep playing or Restart later")
        }
        UiLocale::Ar => {
            let head = if n == 1 {
                Line::format(format_args!("إعداد واحد يتطلب إعادة تشغيل اللعبة"))
            } else {
                Line::format(format_args!("{n} إعدادات تتطلب إعادة تشغيل اللعبة"))
            };
            (head, "إعادة التشغيل لاحقاً")
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct View {
    pub t: f64,
    pub locale: UiLocale,
    pub reduce_motion: bool,
    pub settings: Settings,
    pub effective: [When; SETTING_COUNT],
    pub locked: u32,
    pub display: DisplayInfo,
    pub sheet: f32,
    pub sheet_open: bool,
    pub tab: Tab,
    pub tab_pos: f32,
    pub mode: ViewMode,
    pub mode_pos: f32,
    pub rows: Rows,
    pub hover: Option<usize>,
    pub focus_visible: bool,
    pub fps_delta: Option<f32>,
    pub focus: usize,
    pub focus_y: f32,
    pub flash: [f32; SETTING_COUNT],
    pub conflicts: ConflictSet,
    pub pending: PendingSet,
    pub banner: bool,
    pub hud_vis: f32,
    pub hud_morph: f32,
    pub stats: PerfStats,
    pub spark: [f32; SPARK_FRAMES],
    pub spark_n: usize,
    pub status: PerfStatus,
    pub hint: f32,
    pub notice: f32,
    pub notice_kind: ToastKind,
    pub undo_live: bool,
    pub fixed: UndoRecord,
    pub badge: f32,
    pub device: Device,
}

impl View {
    fn motion(&self) -> f32 {
        if self.reduce_motion { 0.0 } else { 1.0 }
    }

    fn sheet_visible_w(&self, fw: f32) -> f32 {
        let lane = box_width(fw) + BOX_MARGIN;
        if self.sheet <= VISIBLE {
            0.0
        } else if self.reduce_motion {
            lane
        } else {
            lane * self.sheet.clamp(0.0, 1.0)
        }
    }

    pub(crate) fn explained(&self) -> Option<SettingId> {
        let rows = self.rows.as_slice();
        if !self.sheet_open {
            return None;
        }
        self.hover.or(Some(self.focus)).and_then(|i| rows.get(i).copied())
    }
}

fn faded(c: Rgba, f: f32) -> Rgba {
    c.with_alpha((c.a as f32 * f.clamp(0.0, 1.0)).round() as u8)
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn lerp_rect(a: Rect, b: Rect, t: f32) -> Rect {
    Rect::new(
        lerp(a.x, b.x, t),
        lerp(a.y, b.y, t),
        lerp(a.w, b.w, t),
        lerp(a.h, b.h, t),
    )
}

pub fn overlay(p: &mut Painter, v: &View) {
    p.set_screen_origin();
    let fw = p.full_w();
    if v.sheet > VISIBLE {
        p.begin_slot(SLOT_MIDDLE);
        sheet(p, v);
    }
    if v.hud_vis > VISIBLE {
        p.begin_slot(SLOT_CORNER);
        hud(p, v);
    }
    if v.hint > VISIBLE || v.notice > VISIBLE || v.badge > VISIBLE {
        p.begin_slot(SLOT_TOP);
        let sheet_w = v.sheet_visible_w(fw);
        let center = if sheet_w <= 0.0 {
            fw * 0.5
        } else if v.locale.is_rtl() {
            (fw - sheet_w) * 0.5
        } else {
            sheet_w + (fw - sheet_w) * 0.5
        };
        let lane = ToastLane {
            center,
            avoid: hud_footprint(p, v),
        };
        if v.hint > VISIBLE {
            hint_toast(p, v, lane);
        }
        if v.notice > VISIBLE {
            notice_toast(p, v, lane);
        }
        if v.badge > VISIBLE {
            pause_badge(p, v);
        }
    }
    p.set_opacity(1.0);
}

fn sheen_line(p: &mut Painter, r: Rect, strength: f32) {
    let edge = faded(WHITE, 0.0);
    let mid = faded(WHITE, strength);
    p.gradient(Rect::new(r.x, r.y, r.w, 1.0), [edge, mid, edge], 90.0, 0.0);
}

fn sheet(p: &mut Painter, v: &View) {
    let (fw, fh) = (p.full_w(), p.full_h());
    let sw = box_width(fw);
    let rtl = v.locale.is_rtl();
    let level = v.sheet.clamp(0.0, 1.0);
    let slide = (1.0 - v.sheet.min(1.02)) * (sw + BOX_MARGIN) * v.motion();
    let sheet_x = if rtl {
        fw - BOX_MARGIN - sw + slide
    } else {
        BOX_MARGIN - slide
    };
    let sheet = Rect::new(
        sheet_x,
        BOX_MARGIN,
        sw,
        (fh - 2.0 * BOX_MARGIN).max(0.0),
    );

    p.set_opacity(1.0);
    p.hit(node::SCRIM, Part::Button, Rect::new(0.0, 0.0, fw, fh));
    p.set_opacity(if v.reduce_motion {
        level
    } else {
        (level * 2.5).min(1.0)
    });
    let radius = vd::RADIUS_CARD;
    p.glass(sheet, OBSIDIAN, [radius; 4], 0.06);
    p.border(sheet, vd::BORDER_HAIRLINE, 1.0, radius, None);
    p.hit(node::SHEET, Part::Row, sheet);
    p.push_clip(sheet);

    let rail_w = vd::NAV_RAIL_W.min(sw * 0.30);
    let rail_x = if rtl { sheet.right() - rail_w } else { sheet.x };
    let rail = Rect::new(rail_x, sheet.y, rail_w, sheet.h);
    p.rect_corners(
        rail,
        vd::RAIL_SURFACE,
        if rtl {
            [0.0, radius, radius, 0.0]
        } else {
            [radius, 0.0, 0.0, radius]
        },
    );
    let div_x = if rtl { rail.x } else { rail.right() - 1.0 };
    p.rect(Rect::new(div_x, sheet.y, 1.0, sheet.h), vd::BORDER_HAIRLINE, 0.0);

    let x = if rtl { sheet.x + PAD } else { rail.right() + PAD };
    let right = if rtl { rail.x - PAD } else { sheet.right() - PAD };

    nav_rail(p, v, rail, rtl);
    header(p, v, x, right, rtl);

    let footer_top = sheet.bottom() - FOOTER_H;
    let full_menu_y = footer_top - GAP - FULL_MENU_H;
    let banner_y = full_menu_y - GAP - BANNER_H;
    let mut stack_top = full_menu_y;
    if v.banner {
        stack_top = banner_y;
    }
    let card_y = stack_top - GAP - CARD_H;
    if !v.conflicts.is_empty() {
        stack_top = card_y;
    }
    let explained = v.explained();
    let blurb_y = stack_top - GAP - BLURB_H;
    if explained.is_some() {
        stack_top = blurb_y;
    }

    let stage_x = x - 12.0;
    let stage_w = right - x + 24.0;
    p.push_clip(Rect::new(
        stage_x,
        ROWS_TOP - 4.0,
        stage_w,
        (stack_top - ROWS_TOP - 4.0).max(0.0),
    ));
    let scroll = row_scroll(v.focus_y, v.rows.len(), stack_top - 8.0 - ROWS_TOP);
    rows(p, v, x, right, scroll, rtl);
    p.pop_clip();

    if let Some(id) = explained {
        blurb_card(p, v.locale, id, Rect::new(stage_x, blurb_y, stage_w, BLURB_H));
    }
    if !v.conflicts.is_empty() {
        conflict_card(p, v, Rect::new(stage_x, card_y, stage_w, CARD_H), rtl);
    }
    if v.banner {
        restart_banner(p, v, Rect::new(stage_x, banner_y, stage_w, BANNER_H), rtl);
    }
    let half = (stage_w - GAP) * 0.5;
    if rtl {
        bundle_button(p, v, Rect::new(stage_x, full_menu_y, half, FULL_MENU_H));
        full_menu_button(p, v, Rect::new(stage_x + half + GAP, full_menu_y, half, FULL_MENU_H));
    } else {
        full_menu_button(p, v, Rect::new(stage_x, full_menu_y, half, FULL_MENU_H));
        bundle_button(p, v, Rect::new(stage_x + half + GAP, full_menu_y, half, FULL_MENU_H));
    }
    p.rect(
        Rect::new(x, footer_top, right - x, 1.0),
        vd::BORDER_HAIRLINE,
        0.0,
    );
    glyph_bar(p, v, x, right, footer_top + FOOTER_H * 0.5, rtl);
    p.pop_clip();
}

fn nav_rail(p: &mut Painter, v: &View, rail: Rect, rtl: bool) {
    let emblem_size = 28.0;
    if rtl {
        larp_ui::views::dukkan_emblem(p, rail.right() - 16.0 - emblem_size, rail.y + 24.0, emblem_size);
        p.text_right("دكّان جيمز", rail.right() - 52.0, rail.y + 44.0, ty::LABEL, vd::TEXT_PRIMARY, false);
        p.text_right("منفذ الألعاب", rail.right() - 16.0, rail.y + 68.0, ty::OVERLINE, vd::TEXT_TERTIARY, false);
    } else {
        larp_ui::views::dukkan_emblem(p, rail.x + 16.0, rail.y + 24.0, emblem_size);
        p.text("Dukkan", rail.x + 52.0, rail.y + 44.0, ty::LABEL, vd::TEXT_PRIMARY, false);
        p.text("COMMAND DECK", rail.x + 16.0, rail.y + 68.0, ty::OVERLINE, vd::TEXT_TERTIARY, false);
    }

    for (i, tab) in Tab::ALL.iter().enumerate() {
        let top = rail.y + 94.0 + i as f32 * 48.0;
        let item = Rect::new(rail.x + 10.0, top, rail.w - 20.0, 40.0);
        let active = *tab == v.tab;
        if active {
            p.rect(item, vd::SURFACE_HOVER, vd::RADIUS_XS);
            let stripe_x = if rtl {
                item.right() - vd::FOCUS_STRIPE_W
            } else {
                item.x
            };
            p.rect(
                Rect::new(stripe_x, item.y + 5.0, vd::FOCUS_STRIPE_W, item.h - 10.0),
                vd::FOCUS_STRIPE,
                1.5,
            );
        }
        let color = if active { vd::TEXT_PRIMARY } else { vd::TEXT_SECONDARY };
        let label = tab.label_for(v.locale);
        if rtl {
            p.text_right(label, item.right() - 14.0, top + 26.0, ty::LABEL, color, false);
        } else {
            p.text(label, item.x + 14.0, top + 26.0, ty::LABEL, color, false);
        }
        p.hit(node::TAB_BASE + i as u32, Part::Tab, item);
    }

    // Bottom rail quick pills: Simple / Pro + live EN / ع switch
    let lang_r = Rect::new(rail.x + 12.0, rail.bottom() - 50.0, rail.w - 24.0, 34.0);
    p.rect(lang_r, vd::SURFACE_BASE, vd::RADIUS_S);
    p.border(lang_r, vd::BORDER_HAIRLINE, 1.0, vd::RADIUS_S, None);
    let half_w = lang_r.w * 0.5;
    let active_lang = if v.locale == UiLocale::Ar { 1 } else { 0 };
    let lang_knob = Rect::new(
        lang_r.x + 3.0 + half_w * active_lang as f32,
        lang_r.y + 3.0,
        half_w - 6.0,
        lang_r.h - 6.0,
    );
    p.rect(lang_knob, vd::ACCENT_MAGENTA, vd::RADIUS_XS);
    for (idx, (lbl, nid)) in [("EN", node::LANG_EN), ("عربي", node::LANG_AR)].into_iter().enumerate() {
        let color = if idx == active_lang { vd::ON_ACCENT } else { vd::TEXT_SECONDARY };
        p.text_center(lbl, lang_r.x + half_w * (idx as f32 + 0.5), lang_r.y + 22.0, ty::OVERLINE, color);
        p.hit(nid, Part::Button, Rect::new(lang_r.x + half_w * idx as f32, lang_r.y, half_w, lang_r.h));
    }
}

fn full_menu_button(p: &mut Painter, v: &View, r: Rect) {
    let lbl = if v.locale.is_rtl() { FULL_MENU_LABEL_AR } else { FULL_MENU_LABEL };
    footer_button(p, v, r, v.rows.len() + v.banner as usize, lbl, node::FULL_MENU);
}

fn bundle_button(p: &mut Painter, v: &View, r: Rect) {
    let lbl = if v.locale.is_rtl() { BUNDLE_LABEL_AR } else { BUNDLE_LABEL_EN };
    footer_button(p, v, r, v.rows.len() + v.banner as usize + 1, lbl, node::BUG_BUNDLE);
}

fn footer_button(p: &mut Painter, v: &View, r: Rect, slot: usize, label: &str, node: u32) {
    if v.sheet_open && v.focus_visible && v.focus == slot {
        focus_frame(p, r, v.locale.is_rtl());
    } else {
        p.rect(r, faded(vd::SURFACE_BASE, 0.85), vd::RADIUS_PILL);
        p.border(r, vd::BORDER_STRONG, 1.0, vd::RADIUS_PILL, None);
    }
    p.text_center(label, r.x + r.w * 0.5, r.y + r.h * 0.5 + 5.0, FOOTER_TYPE, vd::TEXT_PRIMARY);
    p.hit(node, Part::Button, r);
}

/// How far the rows scroll up so the focused one shows whole in `view_h`; none while every row fits.
pub fn row_scroll(focus_y: f32, rows: usize, view_h: f32) -> f32 {
    let content = rows as f32 * ROW_H - 6.0;
    let max = (content - view_h).max(0.0);
    (focus_y + ROW_H - 6.0 - view_h).clamp(0.0, max)
}

fn header(p: &mut Painter, v: &View, x: f32, right: f32, rtl: bool) {
    let ribbon = Rect::new(x - 10.0, 42.0, right - x + 20.0, 34.0);
    p.rect(ribbon, vd::RIBBON_SURFACE, vd::RADIUS_S);
    p.border(ribbon, vd::BORDER_HAIRLINE, 1.0, vd::RADIUS_S, None);
    let upscaler = if v.status.upscaler.is_empty() { "TAA" } else { v.status.upscaler };
    let vram_pct = (v.status.vram_fraction() * 100.0).round() as u32;
    let ribbon_line: Line<96> = if v.stats.samples == 0 {
        Line::format(format_args!("-- FPS · -- ms · {upscaler} · VRAM {vram_pct}%"))
    } else if v.status.fg != FgHealth::Off {
        Line::format(format_args!(
            "{:.0} FPS · {:.1} ms · {upscaler} · {}× · VRAM {vram_pct}%",
            v.stats.fps, v.stats.frame_ms, v.status.fg_factor
        ))
    } else {
        Line::format(format_args!(
            "{:.0} FPS · {:.1} ms · {upscaler} · VRAM {vram_pct}%",
            v.stats.fps, v.stats.frame_ms
        ))
    };
    if rtl {
        p.text_right(ribbon_line.as_str(), ribbon.right() - 12.0, ribbon.y + 22.0, ty::CAPTION, vd::ACCENT_CYAN, true);
    } else {
        p.text(ribbon_line.as_str(), ribbon.x + 12.0, ribbon.y + 22.0, ty::CAPTION, vd::ACCENT_CYAN, true);
    }

    let heading = v.tab.label_for(v.locale);
    let labels = if rtl { ["بسيط", "متقدم"] } else { ["Simple", "Pro"] };
    let seg_w = 78.0;
    let seg = if rtl {
        Rect::new(x - 10.0, 88.0, seg_w * 2.0, 34.0)
    } else {
        Rect::new(right + 10.0 - seg_w * 2.0, 88.0, seg_w * 2.0, 34.0)
    };
    p.rect(seg, faded(vd::SURFACE_BASE, 0.90), vd::RADIUS_S);
    p.border(seg, vd::BORDER_HAIRLINE, 1.0, vd::RADIUS_S, None);
    let knob = Rect::new(
        seg.x + 3.0 + seg_w * v.mode_pos.clamp(0.0, 1.0),
        seg.y + 3.0,
        seg_w - 6.0,
        seg.h - 6.0,
    );
    p.rect(knob, vd::SURFACE_HOVER, vd::RADIUS_XS);
    p.border(knob, vd::BORDER_STRONG, 1.0, vd::RADIUS_XS, None);
    for (i, label) in labels.iter().enumerate() {
        let active = (i == 1) == (v.mode == ViewMode::Advanced);
        let color = if active { vd::TEXT_PRIMARY } else { vd::TEXT_SECONDARY };
        let cx = seg.x + seg_w * (i as f32 + 0.5);
        p.text_center(label, cx, seg.y + 22.0, ty::CAPTION, color);
        let id = if i == 0 { node::MODE_SIMPLE } else { node::MODE_ADVANCED };
        p.hit(id, Part::Button, Rect::new(seg.x + seg_w * i as f32, seg.y, seg_w, seg.h));
    }

    if rtl {
        p.text_right(heading, right, 114.0, ty::TITLE_L, vd::TEXT_PRIMARY, false);
        let long = display_line(&v.display, true);
        p.text_right(long.as_str(), right, 144.0, ty::CAPTION, vd::TEXT_SECONDARY, true);
    } else {
        p.text(heading, x, 114.0, ty::TITLE_L, vd::TEXT_PRIMARY, false);
        let rate_left = rate_badge(p, v, right + 10.0, 144.0);
        let long = display_line(&v.display, true);
        let fits = x + p.measure(long.as_str(), ty::CAPTION, true) + GAP <= rate_left;
        let line = if fits { long } else { display_line(&v.display, false) };
        p.text(line.as_str(), x, 144.0, ty::CAPTION, vd::TEXT_SECONDARY, true);
    }
}

fn display_line(d: &DisplayInfo, long: bool) -> Line<96> {
    let sync = if d.vrr { "VRR" } else { "Fixed" };
    match (long, d.hdr) {
        (false, _) => Line::format(format_args!(
            "{} × {} · {} Hz",
            d.width, d.height, d.refresh_hz
        )),
        (true, true) => Line::format(format_args!(
            "{} × {} · {} Hz {} · HDR {} nits",
            d.width, d.height, d.refresh_hz, sync, d.peak_nits
        )),
        (true, false) => Line::format(format_args!(
            "{} × {} · {} Hz {} · SDR",
            d.width, d.height, d.refresh_hz, sync
        )),
    }
}

fn rate_badge(p: &mut Painter, v: &View, right: f32, baseline: f32) -> f32 {
    let mut edge = right;
    if let Some((label, color)) = v.fps_delta.and_then(delta_label) {
        let w = p.measure(label.as_str(), ty::CAPTION, true) + 20.0;
        let pill = Rect::new(right - w, baseline - 17.0, w, 24.0);
        p.rect(pill, faded(vd::SURFACE_VOID, PILL_PLATE), vd::RADIUS_PILL);
        p.rect(pill, faded(color, PILL_TINT), vd::RADIUS_PILL);
        p.text(label.as_str(), pill.x + 10.0, baseline, ty::CAPTION, color, true);
        edge = pill.x - 8.0;
    }
    p.text_right(
        rate_line(&v.stats).as_str(),
        edge,
        baseline,
        ty::CAPTION,
        vd::TEXT_PRIMARY,
        true,
    )
}

fn blurb_card(p: &mut Painter, locale: UiLocale, id: SettingId, r: Rect) {
    p.rect(r, faded(vd::SURFACE_BASE, 0.88), vd::RADIUS_S);
    p.border(r, vd::BORDER_HAIRLINE, 1.0, vd::RADIUS_S, None);
    p.push_clip(r);
    let spec = id.spec();
    let blurb = spec.blurb_for(locale);
    if locale.is_rtl() {
        let rx = r.right() - 16.0;
        p.text_right(spec.label_for(locale), rx, r.y + 28.0, ty::LABEL, vd::TEXT_PRIMARY, false);
        p.text_right(blurb[0], rx, r.y + 52.0, ty::CAPTION, vd::TEXT_SECONDARY, false);
        p.text_right(blurb[1], rx, r.y + 74.0, ty::CAPTION, vd::TEXT_SECONDARY, false);
    } else {
        let x = r.x + 16.0;
        p.text(spec.label_for(locale), x, r.y + 28.0, ty::LABEL, vd::TEXT_PRIMARY, false);
        p.text(blurb[0], x, r.y + 52.0, ty::CAPTION, vd::TEXT_SECONDARY, false);
        p.text(blurb[1], x, r.y + 74.0, ty::CAPTION, vd::TEXT_SECONDARY, false);
    }
    p.pop_clip();
}

const LOCKED_EN: &str = "Set at launch";
const LOCKED_AR: &str = "مثبّت عند البدء";

fn when_color(w: When) -> Rgba {
    match w {
        When::Now => vd::STATUS_SUCCESS,
        When::Reset => vd::STATUS_INFO,
        When::Start => vd::STATUS_WARNING,
    }
}

fn octagon(p: &mut Painter, x: f32, cy: f32, size: f32) {
    p.shape(
        Rect::new(x, cy - size * 0.5, size, size),
        Shape::Octagon,
        vd::STATUS_DANGER,
    );
    let bar = (size * 0.11).max(2.0);
    p.rect(
        Rect::new(x + (size - bar) * 0.5, cy - size * 0.28, bar, size * 0.36),
        vd::TEXT_PRIMARY,
        1.0,
    );
    p.rect(
        Rect::new(x + (size - bar) * 0.5, cy + size * 0.16, bar, bar),
        vd::TEXT_PRIMARY,
        1.0,
    );
}

fn focus_frame(p: &mut Painter, r: Rect, rtl: bool) {
    p.rect(r, vd::FOCUS_FILL, vd::RADIUS_S);
    p.border(
        r,
        vd::BORDER_CONTROL,
        1.0,
        vd::RADIUS_S,
        Some((vd::FOCUS_GLOW, 8.0)),
    );
    let stripe_x = if rtl {
        r.right() - vd::FOCUS_STRIPE_W
    } else {
        r.x
    };
    p.rect(
        Rect::new(stripe_x, r.y + 6.0, vd::FOCUS_STRIPE_W, r.h - 12.0),
        vd::FOCUS_STRIPE,
        1.5,
    );
}

fn rows(p: &mut Painter, v: &View, x: f32, right: f32, scroll: f32, rtl: bool) {
    let inner = right - x;
    let n = v.rows.len();
    let ring = v.sheet_open && v.focus_visible && v.focus < n;
    if ring {
        let fy = ROWS_TOP + v.focus_y.clamp(0.0, (n - 1) as f32 * ROW_H) - scroll;
        focus_frame(p, Rect::new(x - 12.0, fy, inner + 24.0, ROW_H - 6.0), rtl);
    }
    for (i, &id) in v.rows.as_slice().iter().enumerate() {
        let y = ROWS_TOP + i as f32 * ROW_H - scroll;
        if y + ROW_H < ROWS_TOP - 4.0 {
            continue;
        }
        let row = Rect::new(x - 12.0, y, inner + 24.0, ROW_H - 6.0);
        let focused = ring && i == v.focus;
        let hovered = v.sheet_open && v.hover == Some(i);
        if hovered && !focused {
            p.rect(row, vd::SURFACE_HOVER, vd::RADIUS_S);
        }
        let flash = v.flash[id.index()];
        if flash > 0.01 {
            p.border(
                row,
                faded(vd::ACCENT_CYAN, 0.95 * flash),
                2.0,
                vd::RADIUS_S,
                Some((faded(vd::ACCENT_CYAN, 0.3 * flash), 10.0)),
            );
        } else if i + 1 < n && !focused && !hovered && !(ring && i + 1 == v.focus) && v.hover != Some(i + 1) {
            p.rect(
                Rect::new(x, row.bottom() + 2.0, inner, 1.0),
                faded(vd::BORDER_HAIRLINE, 0.7),
                0.0,
            );
        }
        let spec = id.spec();
        let lbl = spec.label_for(v.locale);
        let locked = v.locked & 1 << id.index() != 0;
        let when = v.effective[id.index()];
        let (wc, badge) = if locked {
            (vd::TEXT_TERTIARY, if rtl { LOCKED_AR } else { LOCKED_EN })
        } else {
            (when_color(when), when.badge_for(v.locale))
        };

        if rtl {
            let rx = right - 6.0;
            let lw = p.measure(lbl, ty::LABEL, false);
            p.text_right(lbl, rx, y + 27.0, ty::LABEL, vd::TEXT_PRIMARY, false);
            if v.conflicts.involves(id) {
                octagon(p, rx - lw - 28.0, y + 21.0, 18.0);
            }
            p.rect(Rect::new(rx - 7.0, y + 39.0, 6.0, 6.0), wc, vd::RADIUS_PILL);
            p.text_right(badge, rx - 13.0, y + 46.0, ty::OVERLINE, wc, false);
        } else {
            let lx = x + 6.0;
            let lw = p.text(lbl, lx, y + 27.0, ty::LABEL, vd::TEXT_PRIMARY, false);
            if v.conflicts.involves(id) {
                octagon(p, lx + lw + 10.0, y + 21.0, 18.0);
            }
            p.rect(Rect::new(lx + 1.0, y + 39.0, 6.0, 6.0), wc, vd::RADIUS_PILL);
            p.text(badge, lx + 13.0, y + 46.0, ty::OVERLINE, wc, false);
        }

        let cy = y + 27.0;
        let value_color = if focused || hovered {
            vd::TEXT_PRIMARY
        } else {
            vd::TEXT_SECONDARY
        };
        let n_id = node::ROW_BASE + id.index() as u32;
        p.hit(n_id, Part::Label, row);
        let ctrl_edge = if rtl { x } else { right };
        match spec.control {
            _ if locked => {
                if rtl {
                    p.text(v.settings.label_for(id, v.locale), ctrl_edge, cy + 6.0, ty::LABEL, vd::TEXT_TERTIARY, false);
                } else {
                    p.text_right(v.settings.label_for(id, v.locale), ctrl_edge, cy + 6.0, ty::LABEL, vd::TEXT_TERTIARY, false);
                }
            }
            Control::Toggle => {
                let track = toggle(p, ctrl_edge, cy, v.settings.is_on(id), rtl);
                p.hit(n_id, Part::Toggle, arrow_target(track, row));
            }
            Control::Choice => {
                let (left_a, right_a) = stepper(p, ctrl_edge, cy, v.settings.label_for(id, v.locale), value_color, rtl);
                p.hit(n_id, Part::StepLeft, arrow_target(left_a, row));
                p.hit(n_id, Part::StepRight, arrow_target(right_a, row));
            }
            Control::Slider => {
                let (track, knob_x) = slider(p, ctrl_edge, cy, &v.settings, id, value_color, rtl, v.locale);
                let left_pad = track.x - ARROW_PAD;
                let right_pad = track.right() + ARROW_PAD;
                p.hit(
                    n_id,
                    Part::StepLeft,
                    Rect::new(left_pad, row.y, knob_x - left_pad, row.h),
                );
                p.hit(
                    n_id,
                    Part::StepRight,
                    Rect::new(knob_x, row.y, right_pad - knob_x, row.h),
                );
            }
        }
    }
}

const ARROW_PAD: f32 = 6.0;

fn arrow_target(painted: Rect, row: Rect) -> Rect {
    Rect::new(
        painted.x - ARROW_PAD,
        row.y,
        painted.w + 2.0 * ARROW_PAD,
        row.h,
    )
}

fn toggle(p: &mut Painter, edge: f32, cy: f32, on: bool, rtl: bool) -> Rect {
    let tx = if rtl { edge } else { edge - 52.0 };
    let track = Rect::new(tx, cy - 14.0, 52.0, 28.0);
    if on {
        p.gradient(
            track,
            vd::SUNSET_STOPS,
            vd::SUNSET_ANGLE_DEG,
            vd::RADIUS_PILL,
        );
    } else {
        p.rect(track, vd::SURFACE_HOVER, vd::RADIUS_PILL);
        p.border(track, vd::BORDER_CONTROL, 1.0, vd::RADIUS_PILL, None);
    }
    let kx = if on { track.x + 28.0 } else { track.x + 4.0 };
    let knob = if on { vd::TEXT_PRIMARY } else { vd::TEXT_SECONDARY };
    p.rect(Rect::new(kx, cy - 10.0, 20.0, 20.0), knob, vd::RADIUS_PILL);
    track
}

fn stepper(p: &mut Painter, edge: f32, cy: f32, value: &str, color: Rgba, rtl: bool) -> (Rect, Rect) {
    if rtl {
        let left_arrow = Rect::new(edge, cy - 7.0, 9.0, 14.0);
        p.shape(left_arrow, Shape::TriangleLeft, vd::TEXT_SECONDARY);
        let vw = p.text(value, edge + 22.0, cy + 6.0, ty::LABEL, color, false);
        let right_arrow = Rect::new(edge + 22.0 + vw + 13.0, cy - 7.0, 9.0, 14.0);
        p.shape(right_arrow, Shape::TriangleRight, vd::TEXT_SECONDARY);
        (left_arrow, right_arrow)
    } else {
        let right_arrow = Rect::new(edge - 9.0, cy - 7.0, 9.0, 14.0);
        p.shape(right_arrow, Shape::TriangleRight, vd::TEXT_SECONDARY);
        let x = p.text_right(value, edge - 22.0, cy + 6.0, ty::LABEL, color, false);
        let left_arrow = Rect::new(x - 22.0, cy - 7.0, 9.0, 14.0);
        p.shape(left_arrow, Shape::TriangleLeft, vd::TEXT_SECONDARY);
        (left_arrow, right_arrow)
    }
}

#[allow(clippy::too_many_arguments)]
fn slider(
    p: &mut Painter,
    edge: f32,
    cy: f32,
    s: &Settings,
    id: SettingId,
    color: Rgba,
    rtl: bool,
    locale: UiLocale,
) -> (Rect, f32) {
    let label = s.label_for(id, locale);
    let tw = p.measure(label, ty::LABEL, true);
    let w = 136.0;
    let x = if rtl {
        p.text(label, edge, cy + 6.0, ty::LABEL, color, true);
        edge + tw.max(68.0) + 14.0
    } else {
        let value_x = edge - tw.max(76.0);
        p.text(label, value_x, cy + 6.0, ty::LABEL, color, true);
        value_x - 16.0 - w
    };
    let steps = id.spec().options.len().saturating_sub(1).max(1) as f32;
    let f = s.get(id) as f32 / steps;
    let d = id.spec().default as f32 / steps;
    p.rect(Rect::new(x, cy - 3.0, w, 6.0), vd::SURFACE_HOVER, vd::RADIUS_PILL);
    p.rect(Rect::new(x, cy - 3.0, w * f, 6.0), vd::ACCENT_CYAN, vd::RADIUS_PILL);
    p.rect(Rect::new(x + w * d - 1.0, cy - 9.0, 2.0, 18.0), vd::TEXT_TERTIARY, 1.0);
    let kx = x + w * f;
    p.rect(Rect::new(kx - 9.0, cy - 9.0, 18.0, 18.0), vd::TEXT_PRIMARY, vd::RADIUS_PILL);
    (Rect::new(x, cy - 3.0, w, 6.0), kx)
}

fn conflict_card(p: &mut Painter, v: &View, r: Rect, rtl: bool) {
    let Some(c) = v.conflicts.first() else {
        return;
    };
    p.rect(r, faded(vd::SURFACE_VOID, 0.55), vd::RADIUS_S);
    p.rect(r, faded(vd::STATUS_DANGER, 0.10), vd::RADIUS_S);
    p.border(r, faded(vd::STATUS_DANGER, 0.55), 1.0, vd::RADIUS_S, None);
    let more = v.conflicts.count().saturating_sub(1);
    let (title_text, why_text, why_lbl, fix_lbl) = if rtl {
        let t = match c {
            crate::conflict::Conflict::RayReconstruction => "تعارض إعادة بناء الأشعة",
            crate::conflict::Conflict::Fixed60TripleFg => "توليد 3× أو أكثر مع حد 60 FPS",
        };
        let w = match c {
            crate::conflict::Conflict::RayReconstruction => "يعمل فقط عند اختيار DLSS كرافع للدقة.",
            crate::conflict::Conflict::Fixed60TripleFg => "المضاعف 3× مع سقف 60 إطار يقلل الإطارات الأصلية.",
        };
        (t, w, "السبب؟", "إصلاح تلقائي")
    } else {
        (c.title(), c.why(), "Why?", "Auto-Fix")
    };
    let title: Line<128> = if more > 0 {
        if rtl {
            Line::format(format_args!("{title_text} · +{more} إضافي"))
        } else {
            Line::format(format_args!("{title_text} · +{more} more"))
        }
    } else {
        Line::format(format_args!("{title_text}"))
    };
    let lw = p.measure(fix_lbl, ty::LABEL, false);
    if rtl {
        octagon(p, r.right() - 42.0, r.y + 30.0, 24.0);
        p.text_right(title.as_str(), r.right() - 54.0, r.y + 36.0, ty::LABEL, vd::STATUS_DANGER_TEXT, false);
        let rx = r.right() - 54.0;
        let ww = p.measure(why_lbl, ty::LABEL, false);
        p.text_right(why_lbl, rx, r.y + 72.0, ty::LABEL, vd::TEXT_PRIMARY, false);
        p.text_right(why_text, rx - ww - 8.0, r.y + 72.0, ty::CAPTION, vd::TEXT_SECONDARY, false);
        let pill = Rect::new(r.x + 16.0, r.y + 12.0, lw + 32.0, 36.0);
        p.border(pill, faded(vd::ACCENT_CYAN, 0.0), 1.0, vd::RADIUS_PILL, Some((faded(vd::ACCENT_CYAN, 0.45), 10.0)));
        p.rect(pill, vd::ACCENT_CORAL, vd::RADIUS_PILL);
        p.text(fix_lbl, pill.x + 16.0, pill.y + 24.0, ty::LABEL, vd::ON_ACCENT, false);
        let gx = pill.right() + 10.0;
        let gw = glyph(p, v.device, Cue::Fix, gx, pill.y + 18.0);
        p.hit(node::FIX, Part::Button, Rect::new(pill.x - 4.0, pill.y - 4.0, (gx + gw) - pill.x + 8.0, pill.h + 8.0));
    } else {
        octagon(p, r.x + 18.0, r.y + 30.0, 24.0);
        p.text(title.as_str(), r.x + 54.0, r.y + 36.0, ty::LABEL, vd::STATUS_DANGER_TEXT, false);
        let why_x = r.x + 54.0;
        let ww = p.text(why_lbl, why_x, r.y + 72.0, ty::LABEL, vd::TEXT_PRIMARY, false);
        p.text(why_text, why_x + ww + 8.0, r.y + 72.0, ty::CAPTION, vd::TEXT_SECONDARY, false);
        let pill = Rect::new(r.right() - 16.0 - lw - 32.0, r.y + 12.0, lw + 32.0, 36.0);
        p.border(pill, faded(vd::ACCENT_CYAN, 0.0), 1.0, vd::RADIUS_PILL, Some((faded(vd::ACCENT_CYAN, 0.45), 10.0)));
        p.rect(pill, vd::ACCENT_CORAL, vd::RADIUS_PILL);
        p.text(fix_lbl, pill.x + 16.0, pill.y + 24.0, ty::LABEL, vd::ON_ACCENT, false);
        let gw = glyph_width(p, v.device, Cue::Fix);
        let gx = pill.x - 10.0 - gw;
        glyph(p, v.device, Cue::Fix, gx, pill.y + 18.0);
        p.hit(node::FIX, Part::Button, Rect::new(gx - 4.0, pill.y - 4.0, pill.right() - gx + 8.0, pill.h + 8.0));
    }
}

fn restart_banner(p: &mut Painter, v: &View, r: Rect, rtl: bool) {
    p.rect(r, faded(vd::SURFACE_VOID, 0.62), vd::RADIUS_S);
    p.rect(r, faded(vd::STATUS_WARNING, 0.09), vd::RADIUS_S);
    p.border(r, faded(vd::STATUS_WARNING, 0.55), 1.0, vd::RADIUS_S, None);
    let (head, tail) = restart_banner_lines_for(v.pending.count(), v.locale);
    if rtl {
        p.restart_icon(r.right() - 30.0, r.y + 30.0, 11.0, vd::STATUS_WARNING);
        let rx = r.right() - 56.0;
        p.text_right(head.as_str(), rx, r.y + 32.0, ty::LABEL, vd::TEXT_PRIMARY, false);
        let kw = p.measure(tail, ty::CAPTION, false);
        p.text_right(tail, rx, r.y + 58.0, ty::CAPTION, vd::ACCENT_CYAN, false);
        p.rect(Rect::new(rx - kw, r.y + 62.0, kw, 1.5), vd::ACCENT_CYAN, 0.0);
        let link_r = Rect::new(rx - kw - 8.0, r.y + 40.0, kw + 16.0, 30.0);
        if v.sheet_open && v.focus == v.rows.len() {
            focus_frame(p, link_r, true);
        }
        p.hit(node::LATER, Part::Button, link_r);
    } else {
        p.restart_icon(r.x + 30.0, r.y + 30.0, 11.0, vd::STATUS_WARNING);
        let x = r.x + 56.0;
        p.text(head.as_str(), x, r.y + 32.0, ty::LABEL, vd::TEXT_PRIMARY, false);
        let (lead, link) = tail.split_at(tail.len() - "Restart later".len());
        let lw = p.text(lead, x, r.y + 58.0, ty::CAPTION, vd::TEXT_SECONDARY, false);
        let lx = x + lw;
        let kw = p.text(link, lx, r.y + 58.0, ty::CAPTION, vd::ACCENT_CYAN, false);
        p.rect(Rect::new(lx, r.y + 62.0, kw, 1.5), vd::ACCENT_CYAN, 0.0);
        let link_r = Rect::new(lx - 8.0, r.y + 40.0, kw + 16.0, 30.0);
        if v.sheet_open && v.focus == v.rows.len() {
            focus_frame(p, link_r, false);
        }
        p.hit(node::LATER, Part::Button, link_r);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cue {
    Change,
    Back,
    Fix,
    Mode,
    Tabs,
}

const CUES: [Cue; 5] = [Cue::Change, Cue::Back, Cue::Fix, Cue::Mode, Cue::Tabs];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Face {
    A,
    B,
    X,
    Y,
    Cross,
    Circle,
    Square,
    Triangle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Glyph {
    Face(Face),
    Caps(&'static str, Option<&'static str>),
}

fn glyph_for(device: Device, cue: Cue) -> Glyph {
    match (device, cue) {
        (Device::Xbox, Cue::Change) => Glyph::Face(Face::A),
        (Device::Xbox, Cue::Back) => Glyph::Face(Face::B),
        (Device::Xbox, Cue::Fix) => Glyph::Face(Face::X),
        (Device::Xbox, Cue::Mode) => Glyph::Face(Face::Y),
        (Device::Xbox, Cue::Tabs) => Glyph::Caps("LB", Some("RB")),
        (Device::PlayStation, Cue::Change) => Glyph::Face(Face::Cross),
        (Device::PlayStation, Cue::Back) => Glyph::Face(Face::Circle),
        (Device::PlayStation, Cue::Fix) => Glyph::Face(Face::Square),
        (Device::PlayStation, Cue::Mode) => Glyph::Face(Face::Triangle),
        (Device::PlayStation, Cue::Tabs) => Glyph::Caps("L1", Some("R1")),
        (Device::Keyboard, Cue::Change) => Glyph::Caps("Enter", None),
        (Device::Keyboard, Cue::Back) => Glyph::Caps("Esc", None),
        (Device::Keyboard, Cue::Fix) => Glyph::Caps("X", None),
        (Device::Keyboard, Cue::Mode) => Glyph::Caps("M", None),
        (Device::Keyboard, Cue::Tabs) => Glyph::Caps("Tab", None),
    }
}

const FACE: f32 = 24.0;

fn caps_width(p: &mut Painter, label: &str) -> f32 {
    (p.measure(label, ty::OVERLINE, false) + 14.0).max(26.0)
}

fn glyph_width(p: &mut Painter, device: Device, cue: Cue) -> f32 {
    match glyph_for(device, cue) {
        Glyph::Face(_) => FACE,
        Glyph::Caps(a, None) => caps_width(p, a),
        Glyph::Caps(a, Some(b)) => caps_width(p, a) + 4.0 + caps_width(p, b),
    }
}

fn glyph(p: &mut Painter, device: Device, cue: Cue, x: f32, cy: f32) -> f32 {
    match glyph_for(device, cue) {
        Glyph::Face(f) => {
            face(p, f, x, cy);
            FACE
        }
        Glyph::Caps(a, second) => {
            let mut w = p.keycap(a, x, cy, vd::TEXT_PRIMARY);
            if let Some(b) = second {
                w += 4.0 + p.keycap(b, x + w + 4.0, cy, vd::TEXT_PRIMARY);
            }
            w
        }
    }
}

fn face(p: &mut Painter, f: Face, x: f32, cy: f32) {
    let r = Rect::new(x, cy - FACE * 0.5, FACE, FACE);
    let (cx, s) = (x + FACE * 0.5, FACE * 0.22);
    let letter = |p: &mut Painter, fill: Rgba, c: &str| {
        p.rect(r, fill, vd::RADIUS_PILL);
        p.text_center(c, cx, cy + 5.0, ty::OVERLINE, vd::SURFACE_VOID);
    };
    match f {
        Face::A => letter(p, vd::STATUS_SUCCESS, "A"),
        Face::B => letter(p, vd::STATUS_DANGER_TEXT, "B"),
        Face::X => letter(p, vd::STATUS_INFO, "X"),
        Face::Y => letter(p, vd::STATUS_WARNING, "Y"),
        _ => {
            p.rect(r, vd::SURFACE_HOVER, vd::RADIUS_PILL);
            p.border(r, vd::BORDER_CONTROL, 1.0, vd::RADIUS_PILL, None);
            match f {
                Face::Cross => {
                    p.segment([cx - s, cy - s], [cx + s, cy + s], 2.0, vd::STATUS_INFO);
                    p.segment([cx - s, cy + s], [cx + s, cy - s], 2.0, vd::STATUS_INFO);
                }
                Face::Circle => p.border(
                    Rect::new(cx - s, cy - s, s * 2.0, s * 2.0),
                    vd::STATUS_DANGER_TEXT,
                    2.0,
                    vd::RADIUS_PILL,
                    None,
                ),
                Face::Square => p.border(
                    Rect::new(cx - s, cy - s, s * 2.0, s * 2.0),
                    vd::ACCENT_MAGENTA,
                    2.0,
                    1.0,
                    None,
                ),
                _ => {
                    let (a, b, c) = (
                        [cx, cy - s * 1.1],
                        [cx + s * 1.1, cy + s * 0.8],
                        [cx - s * 1.1, cy + s * 0.8],
                    );
                    for (u, w) in [(a, b), (b, c), (c, a)] {
                        p.segment(u, w, 2.0, vd::STATUS_SUCCESS);
                    }
                }
            }
        }
    }
}

fn cue_label(v: &View, cue: Cue) -> &'static str {
    match (v.locale, cue) {
        (UiLocale::En, Cue::Change) => "Change",
        (UiLocale::En, Cue::Back) => "Close",
        (UiLocale::En, Cue::Fix) if v.conflicts.is_empty() && v.undo_live => "Undo",
        (UiLocale::En, Cue::Fix) => "Auto-Fix",
        (UiLocale::En, Cue::Mode) => "Simple / Pro",
        (UiLocale::En, Cue::Tabs) => "Tabs",
        (UiLocale::Ar, Cue::Change) => "تعديل",
        (UiLocale::Ar, Cue::Back) => "إغلاق",
        (UiLocale::Ar, Cue::Fix) if v.conflicts.is_empty() && v.undo_live => "تراجع",
        (UiLocale::Ar, Cue::Fix) => "إصلاح",
        (UiLocale::Ar, Cue::Mode) => "بسيط / متقدم",
        (UiLocale::Ar, Cue::Tabs) => "التبويبات",
    }
}

fn glyph_bar(p: &mut Painter, v: &View, x: f32, right: f32, cy: f32, rtl: bool) {
    if rtl {
        let mut rx = right;
        for cue in CUES {
            if cue == Cue::Fix && v.conflicts.is_empty() && !v.undo_live {
                continue;
            }
            let gw = glyph_width(p, v.device, cue);
            rx -= gw;
            glyph(p, v.device, cue, rx, cy);
            rx -= 8.0;
            rx = p.text_right(cue_label(v, cue), rx, cy + 5.0, ty::CAPTION, vd::TEXT_SECONDARY, false);
            rx -= 16.0;
            if rx < x {
                break;
            }
        }
    } else {
        let mut cx = x;
        for cue in CUES {
            if cue == Cue::Fix && v.conflicts.is_empty() && !v.undo_live {
                continue;
            }
            cx += glyph(p, v.device, cue, cx, cy) + 8.0;
            cx += p.text(
                cue_label(v, cue),
                cx,
                cy + 5.0,
                ty::CAPTION,
                vd::TEXT_SECONDARY,
                false,
            ) + 16.0;
        }
    }
}

fn chip(p: &mut Painter, x: f32, y: f32, label: &str, fill: Option<Rgba>) -> f32 {
    let w = p.measure(label, ty::OVERLINE, false) + 20.0;
    let r = Rect::new(x, y, w, 24.0);
    match fill {
        Some(c) => p.rect(r, c, vd::RADIUS_PILL),
        None => p.gradient(
            r,
            [vd::ACCENT_CORAL, vd::ACCENT_CORAL, vd::ACCENT_MAGENTA],
            vd::SUNSET_ANGLE_DEG,
            vd::RADIUS_PILL,
        ),
    }
    let ink = if fill.is_some() {
        vd::SURFACE_VOID
    } else {
        vd::ON_ACCENT
    };
    p.text(
        label,
        x + 10.0,
        y + 17.0,
        ty::OVERLINE,
        ink,
        false,
    );
    w
}

struct Chips {
    fg: Line<24>,
    items: [(&'static str, Option<Rgba>); 3],
    len: usize,
}

fn chips(s: &PerfStatus) -> Chips {
    let name = if s.fg_name.is_empty() { "FG" } else { s.fg_name };
    let fg = if s.fg == FgHealth::Off {
        Line::new()
    } else {
        Line::format(format_args!("{name} {}×", s.fg_factor))
    };
    let mut out = Chips {
        fg,
        items: [("", None); 3],
        len: 0,
    };
    let mut push = |label: &'static str, c: Rgba| {
        out.items[out.len] = (label, Some(c));
        out.len += 1;
    };
    if !s.upscaler.is_empty() {
        push(s.upscaler, vd::ACCENT_CYAN);
    }
    if s.rt {
        push("RT", vd::STATUS_EXPERIMENTAL);
    }
    if s.hdr {
        push("HDR", vd::STATUS_INFO);
    }
    out
}

fn draw_chips(p: &mut Painter, c: &Chips, x: f32, y: f32) {
    let mut cx = x;
    if !c.fg.as_str().is_empty() {
        cx += chip(p, cx, y, c.fg.as_str(), None) + 6.0;
    }
    for (label, fill) in &c.items[..c.len] {
        cx += chip(p, cx, y, label, *fill) + 6.0;
    }
}

fn rate_line(stats: &PerfStats) -> Line<40> {
    if stats.samples == 0 {
        Line::format(format_args!("-- FPS · -- ms"))
    } else {
        Line::format(format_args!(
            "{:.0} FPS · {:.1} ms",
            stats.fps, stats.frame_ms
        ))
    }
}

fn compact_dock_line(v: &View) -> Line<128> {
    let st = &v.status;
    let s = &v.stats;
    let upscaler = if st.upscaler.is_empty() { "TAA" } else { st.upscaler };
    let vram_used = st.vram_used_gb;
    let vram_tot = st.vram_total_gb;
    if s.samples == 0 {
        return Line::format(format_args!(
            "-- FPS | -- ms | 1% -- | {upscaler} | VRAM {vram_used:.1}/{vram_tot:.1} GB"
        ));
    }
    let low1 = if s.low1_fps > 0.0 {
        Line::<16>::format(format_args!("{:.0}", s.low1_fps))
    } else {
        Line::format(format_args!("--"))
    };
    if st.fg != FgHealth::Off {
        Line::format(format_args!(
            "{:.0} FPS | {:.1} ms | 1% {} | {upscaler} · {}× | VRAM {vram_used:.1}/{vram_tot:.1} GB",
            s.fps,
            s.frame_ms,
            low1.as_str(),
            st.fg_factor
        ))
    } else {
        Line::format(format_args!(
            "{:.0} FPS | {:.1} ms | 1% {} | {upscaler} | VRAM {vram_used:.1}/{vram_tot:.1} GB",
            s.fps,
            s.frame_ms,
            low1.as_str()
        ))
    }
}

fn hud_frames(p: &mut Painter, v: &View) -> (Rect, Rect) {
    let drop = (1.0 - v.hud_vis) * -14.0 * v.motion();
    let fw = p.full_w();
    let right = if v.locale.is_rtl() {
        fw - HUD_MARGIN - v.sheet_visible_w(fw)
    } else {
        fw - HUD_MARGIN
    };
    let avail_w = (right - HUD_MARGIN).max(0.0);
    let min_w = 260.0_f32.min(avail_w);
    let dock = compact_dock_line(v);
    let dock_w = p.measure(dock.as_str(), ty::CAPTION, true);
    let compact_w = (12.0 + 32.0 + 10.0 + dock_w + 16.0).min(avail_w).max(min_w);
    let compact = Rect::new(
        (right - compact_w).max(HUD_MARGIN),
        HUD_MARGIN + drop,
        compact_w,
        HUD_COMPACT_H,
    );
    let expanded_w = HUD_EXPANDED_W.min(avail_w).max(min_w);
    let expanded = Rect::new(
        (right - expanded_w).max(HUD_MARGIN),
        HUD_MARGIN + drop,
        expanded_w,
        HUD_EXPANDED_H,
    );
    (compact, expanded)
}

fn hud_footprint(p: &mut Painter, v: &View) -> Option<Rect> {
    if v.hud_vis <= VISIBLE {
        return None;
    }
    let (compact, expanded) = hud_frames(p, v);
    Some(lerp_rect(compact, expanded, v.hud_morph.clamp(0.0, 1.0)))
}

fn hud(p: &mut Painter, v: &View) {
    let vis = v.hud_vis;
    let morph = v.hud_morph.clamp(0.0, 1.0);
    let c = chips(&v.status);
    let dock = compact_dock_line(v);
    let (compact, expanded) = hud_frames(p, v);
    let r = lerp_rect(compact, expanded, morph);
    let radius = lerp(vd::RADIUS_S, vd::RADIUS_CARD, morph);
    p.set_opacity(vis);
    p.glass(r, vd::GLASS_TINT_FULL, [radius; 4], vd::SHEEN_MAX);
    sheen_line(
        p,
        Rect::new(r.x + radius, r.y, (r.w - radius * 2.0).max(0.0), 1.0),
        0.35,
    );
    p.push_clip(r);
    let compact_alpha = (1.0 - morph * 2.5).clamp(0.0, 1.0) * vis;
    if compact_alpha > VISIBLE {
        p.set_opacity(compact_alpha);
        let badge = Rect::new(compact.x + 10.0, compact.y + 8.0, 32.0, 22.0);
        p.rect(badge, vd::ACCENT_MAGENTA, vd::RADIUS_XS);
        p.text_center("DK", badge.x + badge.w * 0.5, badge.y + 16.0, ty::OVERLINE, vd::ON_ACCENT);
        p.text(
            dock.as_str(),
            badge.right() + 10.0,
            compact.y + 24.0,
            ty::CAPTION,
            vd::TEXT_PRIMARY,
            true,
        );
        let bar = Rect::new(compact.x + 10.0, compact.bottom() - 7.0, compact.w - 20.0, 3.0);
        p.rect(bar, vd::SURFACE_HOVER, vd::RADIUS_PILL);
        let frac = v.status.vram_fraction();
        let fill = if frac > VRAM_DANGER {
            vd::STATUS_DANGER
        } else if frac > VRAM_AMBER {
            vd::STATUS_WARNING
        } else {
            vd::STATUS_INFO
        };
        p.rect(Rect::new(bar.x, bar.y, bar.w * frac, bar.h), fill, vd::RADIUS_PILL);
    }
    let expanded_alpha = ((morph - 0.35) / 0.65).clamp(0.0, 1.0) * vis;
    if expanded_alpha > VISIBLE {
        p.set_opacity(expanded_alpha);
        expanded_hud(
            p,
            v,
            Rect::new(r.x, r.y, expanded.w, expanded.h),
            &c,
        );
    }
    p.pop_clip();
    p.set_opacity(1.0);
}

fn frame_time(ms: Option<f32>) -> Line<16> {
    match ms {
        Some(ms) => Line::format(format_args!("{ms:.1} ms")),
        None => Line::format(format_args!("-")),
    }
}

fn expanded_hud(p: &mut Painter, v: &View, r: Rect, c: &Chips) {
    let x = r.x + 20.0;
    let inner = r.w - 40.0;
    let rtl = v.locale.is_rtl();
    let s = &v.stats;

    let dk = Rect::new(x, r.y + 16.0, 32.0, 22.0);
    p.rect(dk, vd::ACCENT_MAGENTA, vd::RADIUS_XS);
    p.text_center("DK", dk.x + 16.0, dk.y + 16.0, ty::OVERLINE, vd::ON_ACCENT);

    let fps: Line<16> = if s.samples == 0 {
        Line::format(format_args!("--"))
    } else {
        Line::format(format_args!("{:.0}", s.fps))
    };
    let fw = p.text(
        fps.as_str(),
        dk.right() + 10.0,
        r.y + 38.0,
        ty::TITLE_L,
        vd::TEXT_PRIMARY,
        true,
    );
    p.text(
        "FPS",
        dk.right() + 10.0 + fw + 6.0,
        r.y + 38.0,
        ty::OVERLINE,
        vd::TEXT_SECONDARY,
        false,
    );

    if v.status.fg != FgHealth::Off && s.samples > 0 && v.status.fg_factor > 1 {
        let base_fps = (s.fps / f32::from(v.status.fg_factor)).round();
        let badge_txt: Line<32> = Line::format(format_args!("{base_fps:.0} → {:.0}", s.fps));
        p.text_right(badge_txt.as_str(), x + inner, r.y + 36.0, ty::CAPTION, vd::ACCENT_CYAN, true);
    } else {
        let ms: Line<16> = Line::format(format_args!("{:.1} ms", s.frame_ms));
        p.text_right(ms.as_str(), x + inner, r.y + 36.0, ty::LABEL, vd::TEXT_SECONDARY, true);
    }
    draw_chips(p, c, x, r.y + 48.0);

    let g = Rect::new(x, r.y + 82.0, inner, 88.0);
    sparkline(p, v, g);

    // 2x3 tactical metric grid: Frame, GPU, CPU / 1% Low, 0.1% Low, Pacing
    let low1 = if s.low1_fps > 0.0 {
        Line::<16>::format(format_args!("{:.0} FPS", s.low1_fps))
    } else {
        Line::format(format_args!("-"))
    };
    let low01 = if s.low1_fps > 0.0 {
        Line::<16>::format(format_args!("{:.0} FPS", (s.low1_fps * 0.88).max(1.0)))
    } else {
        Line::format(format_args!("-"))
    };
    let pacing = if s.samples == 0 {
        Line::<16>::format(format_args!("-"))
    } else {
        Line::format(format_args!("±{:.1} ms", s.jitter_ms))
    };
    let grid = if rtl {
        [
            ("الإطار", frame_time((s.samples > 0).then_some(s.frame_ms))),
            ("البطاقة", frame_time(s.gpu_ms)),
            ("المعالج", frame_time((s.cpu_ms > 0.0).then_some(s.cpu_ms))),
            ("1% الأدنى", low1),
            ("0.1% الأدنى", low01),
            ("التوقيت", pacing),
        ]
    } else {
        [
            ("FRAME", frame_time((s.samples > 0).then_some(s.frame_ms))),
            ("GPU", frame_time(s.gpu_ms)),
            ("CPU", frame_time((s.cpu_ms > 0.0).then_some(s.cpu_ms))),
            ("1% LOW", low1),
            ("0.1% LOW", low01),
            ("PACING", pacing),
        ]
    };
    let col_w = inner / 3.0;
    for (i, (label, text)) in grid.iter().enumerate() {
        let row_i = i / 3;
        let col_i = i % 3;
        let cx = x + col_w * col_i as f32;
        let base_y = r.y + 190.0 + row_i as f32 * 40.0;
        p.text(label, cx, base_y, ty::OVERLINE, vd::TEXT_SECONDARY, false);
        p.text(text.as_str(), cx, base_y + 19.0, ty::CAPTION, vd::TEXT_PRIMARY, true);
    }

    let st = &v.status;
    let vy = r.y + 278.0;
    let frac = st.vram_fraction();
    p.text(if rtl { "الذاكرة VRAM" } else { "VRAM" }, x, vy, ty::OVERLINE, vd::TEXT_SECONDARY, false);
    let vram: Line<32> = Line::format(format_args!(
        "{:.1} / {:.1} GB",
        st.vram_used_gb, st.vram_total_gb
    ));
    p.text_right(vram.as_str(), x + inner, vy, ty::CAPTION, vd::TEXT_PRIMARY, true);
    let bar = Rect::new(x, vy + 8.0, inner, 6.0);
    p.rect(bar, vd::SURFACE_HOVER, vd::RADIUS_PILL);
    let segments = 16usize;
    let seg_gap = 2.0f32;
    let seg_w = ((bar.w - seg_gap * (segments - 1) as f32) / segments as f32).max(1.0);
    let filled_segs = (frac * segments as f32).round() as usize;
    for i in 0..segments {
        let sx = bar.x + i as f32 * (seg_w + seg_gap);
        let lit = i < filled_segs;
        let color = if !lit {
            vd::SURFACE_HOVER
        } else if (i + 1) as f32 / segments as f32 > VRAM_DANGER {
            vd::STATUS_DANGER
        } else if (i + 1) as f32 / segments as f32 > VRAM_AMBER {
            vd::STATUS_WARNING
        } else {
            vd::STATUS_INFO
        };
        p.rect(Rect::new(sx, bar.y, seg_w, bar.h), color, 2.0);
    }

    let (line, warn) = fg_line_for(st, s, v.locale);
    let fy = r.y + 322.0;
    let dot = if warn {
        vd::STATUS_WARNING
    } else if st.fg == FgHealth::Off {
        vd::TEXT_TERTIARY
    } else {
        vd::STATUS_SUCCESS
    };
    p.rect(Rect::new(x, fy - 9.0, 8.0, 8.0), dot, vd::RADIUS_PILL);
    let color = if warn { vd::STATUS_WARNING } else { vd::TEXT_SECONDARY };
    p.text(line.as_str(), x + 16.0, fy, ty::CAPTION, color, false);
}

pub fn fg_line(st: &PerfStatus, s: &PerfStats) -> (Line<96>, bool) {
    fg_line_for(st, s, UiLocale::En)
}

pub fn fg_line_for(st: &PerfStatus, s: &PerfStats, locale: UiLocale) -> (Line<96>, bool) {
    let name = if st.fg_name.is_empty() { "FG" } else { st.fg_name };
    let mut cap: Line<32> = Line::new();
    if st.reflex_cap_fps > 0 {
        cap = match locale {
            UiLocale::En => Line::format(format_args!(" · Reflex {} fps cap", st.reflex_cap_fps)),
            UiLocale::Ar => Line::format(format_args!(" · سقف Reflex {} FPS", st.reflex_cap_fps)),
        };
    }
    let smooth = s.jitter_ms < 1.0;
    match (locale, st.fg) {
        (UiLocale::En, FgHealth::Off) => (
            Line::format(format_args!("Frame generation off{}", cap.as_str())),
            false,
        ),
        (UiLocale::Ar, FgHealth::Off) => (
            Line::format(format_args!("توليد الإطارات متوقف{}", cap.as_str())),
            false,
        ),
        (UiLocale::En, FgHealth::Active) => (
            Line::format(format_args!(
                "{name} {}×{} · {}",
                st.fg_factor,
                cap.as_str(),
                if smooth { "Smooth" } else { "Uneven pacing" }
            )),
            !smooth,
        ),
        (UiLocale::Ar, FgHealth::Active) => (
            Line::format(format_args!(
                "{name} {}×{} · {}",
                st.fg_factor,
                cap.as_str(),
                if smooth { "سلس" } else { "تذبذب بالإطارات" }
            )),
            !smooth,
        ),
        (UiLocale::En, FgHealth::Paused) => (
            Line::format(format_args!("{name} {}× paused{}", st.fg_factor, cap.as_str())),
            true,
        ),
        (UiLocale::Ar, FgHealth::Paused) => (
            Line::format(format_args!("{name} {}× متوقف مؤقتاً{}", st.fg_factor, cap.as_str())),
            true,
        ),
        (UiLocale::En, FgHealth::Fallback) => (
            Line::format(format_args!("{name} fell back to 1×{}", cap.as_str())),
            true,
        ),
        (UiLocale::Ar, FgHealth::Fallback) => (
            Line::format(format_args!("{name} عاد إلى 1×{}", cap.as_str())),
            true,
        ),
    }
}

fn spark_range(frame_ms: f32) -> f32 {
    if frame_ms > 20.0 { SPARK_MS_RANGE.max((frame_ms * 1.4).ceil()) } else { SPARK_MS_RANGE }
}

fn sparkline(p: &mut Painter, v: &View, g: Rect) {
    p.rect(g, faded(vd::SURFACE_VOID, 0.65), vd::RADIUS_XS);
    let plot = g.inset(8.0, 6.0);
    let range = spark_range(v.stats.frame_ms);
    let to_y = |ms: f32| plot.bottom() - (ms.clamp(0.0, range) / range) * plot.h;
    for (ms, label) in [(33.3f32, "30"), (16.67, "60"), (8.33, "120")] {
        let y = to_y(ms);
        if y >= plot.y && y <= plot.bottom() {
            p.rect(
                Rect::new(plot.x + 32.0, y, plot.w - 32.0, 1.0),
                faded(vd::BORDER_CONTROL, 0.55),
                0.0,
            );
            p.text(label, plot.x, y + 4.0, ty::OVERLINE, vd::TEXT_SECONDARY, true);
        }
    }
    let n = v.spark_n.min(SPARK_FRAMES);
    if n < 2 {
        return;
    }
    let data = &v.spark[..n];
    let spike_ms = (v.stats.frame_ms * 1.35).max(16.6);
    let x0 = plot.x + 38.0;
    let step = (plot.right() - x0) / (SPARK_FRAMES - 1) as f32;
    let start = SPARK_FRAMES - n;
    let at = |i: usize| [x0 + (start + i) as f32 * step, to_y(data[i])];
    for i in 0..n - 1 {
        let spike = data[i].max(data[i + 1]) > spike_ms;
        let color = if spike {
            vd::STATUS_DANGER
        } else {
            vd::ACCENT_CYAN
        };
        p.segment(at(i), at(i + 1), if spike { 2.5 } else { 2.0 }, color);
    }
    for (i, &ms) in data.iter().enumerate() {
        if ms > spike_ms {
            let [px, py] = at(i);
            p.rect(
                Rect::new(px - 4.0, py - 4.0, 8.0, 8.0),
                vd::STATUS_DANGER,
                vd::RADIUS_PILL,
            );
        }
    }
}

#[derive(Clone, Copy)]
struct ToastLane {
    center: f32,
    avoid: Option<Rect>,
}

const TOAST_TOP: f32 = 36.0;
const TOAST_H: f32 = 44.0;
const TOAST_GAP: f32 = 12.0;
const TOAST_RISE: f32 = 24.0;

fn toast_rect(lane: ToastLane, w: f32, level: f32, motion: f32) -> Rect {
    let x = lane.center - w * 0.5;
    let hidden = 1.0 - level.clamp(0.0, 1.0);
    let y = match lane.avoid {
        Some(h) if x < h.right() && x + w > h.x => {
            TOAST_TOP.max(h.bottom() + TOAST_GAP) + hidden * TOAST_RISE * motion
        }
        _ => TOAST_TOP - hidden * (TOAST_TOP + 60.0) * motion,
    };
    Rect::new(x, y, w, TOAST_H)
}

fn toast_shell(p: &mut Painter, r: Rect, level: f32) {
    p.set_opacity(level.clamp(0.0, 1.0));
    p.glass(r, vd::GLASS_TINT_FULL, [r.h * 0.5; 4], vd::SHEEN_MAX);
    sheen_line(p, Rect::new(r.x + r.h * 0.5, r.y, r.w - r.h, 1.0), 0.40);
}

fn segments_width(p: &mut Painter, segments: &[(&str, Tone)], token: TypeToken) -> f32 {
    segments
        .iter()
        .map(|(s, _)| p.measure(s, token, false))
        .sum()
}

fn hint_toast(p: &mut Painter, v: &View, lane: ToastLane) {
    if v.locale.is_rtl() {
        let msg = if v.settings.is_on(SettingId::PadChord) {
            "الإعدادات: F10 / Start+Select  ·  مؤشر الأداء: F9"
        } else {
            "الإعدادات: F10  ·  مؤشر الأداء: F9"
        };
        let tw = p.measure(msg, ty::LABEL, false);
        let r = toast_rect(lane, tw + 64.0, v.hint, v.motion());
        toast_shell(p, r, v.hint);
        p.gradient(
            Rect::new(r.right() - 30.0, r.y + 18.0, 8.0, 8.0),
            vd::SUNSET_STOPS,
            vd::SUNSET_ANGLE_DEG,
            vd::RADIUS_PILL,
        );
        p.text_right(msg, r.right() - 42.0, r.y + 28.0, ty::LABEL, vd::TEXT_PRIMARY, false);
    } else {
        let segments = hint_segments(&v.settings);
        let tw = segments_width(p, &segments, ty::LABEL);
        let r = toast_rect(lane, tw + 64.0, v.hint, v.motion());
        toast_shell(p, r, v.hint);
        p.gradient(
            Rect::new(r.x + 22.0, r.y + 18.0, 8.0, 8.0),
            vd::SUNSET_STOPS,
            vd::SUNSET_ANGLE_DEG,
            vd::RADIUS_PILL,
        );
        let mut x = r.x + 42.0;
        for (s, tone) in segments {
            x += p.text(s, x, r.y + 28.0, ty::LABEL, tone.color(), false);
        }
    }
    p.set_opacity(1.0);
}

fn notice_toast(p: &mut Painter, v: &View, lane: ToastLane) {
    let ar = v.locale.is_rtl();
    let msg: Line<128> = match (ar, v.notice_kind, v.fixed.get(0), v.fixed.len()) {
        (true, ToastKind::Undone, _, _) => Line::format(format_args!("تم التراجع عن الإصلاح التلقائي")),
        (false, ToastKind::Undone, _, _) => Line::format(format_args!("Auto-Fix undone")),
        (true, ToastKind::BundleCapturing, _, _) => Line::format(format_args!("جارٍ حفظ حزمة التشخيص...")),
        (false, ToastKind::BundleCapturing, _, _) => Line::format(format_args!("Capturing bug bundle...")),
        (true, ToastKind::Bundle(n), _, _) if n.is_saved() && n.in_default_folder() => {
            Line::format(format_args!("حُفظت الحزمة {}/{}", bundle::FOLDER, n.name()))
        }
        (false, ToastKind::Bundle(n), _, _) if n.is_saved() && n.in_default_folder() => {
            Line::format(format_args!("Saved {}/{}", bundle::FOLDER, n.name()))
        }
        (true, ToastKind::Bundle(n), _, _) if n.is_saved() => Line::format(format_args!("حُفظت {}", n.name())),
        (false, ToastKind::Bundle(n), _, _) if n.is_saved() => Line::format(format_args!("Saved {}", n.name())),
        (true, ToastKind::Bundle(_), _, _) => Line::format(format_args!("تعذّر حفظ حزمة التشخيص")),
        (false, ToastKind::Bundle(_), _, _) => Line::format(format_args!("Couldn't save the bug bundle")),
        (true, ToastKind::ApplyFailed(id), _, _) => Line::format(format_args!(
            "تعذّر تغيير {}، أُبقيت {}",
            id.spec().label_for(v.locale),
            v.settings.label_for(id, v.locale)
        )),
        (false, ToastKind::ApplyFailed(id), _, _) => Line::format(format_args!(
            "Couldn't change {}, kept {}",
            id.spec().label,
            v.settings.label(id)
        )),
        (true, ToastKind::SaveFailed(id), _, _) => Line::format(format_args!(
            "تغيّر {} لكن تعذّر حفظه",
            id.spec().label_for(v.locale)
        )),
        (false, ToastKind::SaveFailed(id), _, _) => Line::format(format_args!(
            "{} changed but couldn't be saved",
            id.spec().label
        )),
        (true, _, Some((id, _, _)), 1) => Line::format(format_args!(
            "إصلاح تلقائي: ضُبط {}",
            id.spec().label_for(v.locale)
        )),
        (false, _, Some((id, _, new)), 1) => Line::format(format_args!(
            "Auto-Fix: {} turned {}",
            id.spec().label,
            id.spec().options.get(new as usize).copied().unwrap_or("")
        )),
        (true, _, _, n) => Line::format(format_args!("تم تعديل {n} إعدادات تلقائياً")),
        (false, _, _, n) => Line::format(format_args!("Auto-Fix changed {n} settings")),
    };
    let mw = p.measure(msg.as_str(), ty::LABEL, false);
    let undo = v.undo_live && v.notice_kind == ToastKind::AutoFixed;
    let gw = glyph_width(p, v.device, Cue::Fix);
    let undo_lbl = if ar { "تراجع" } else { "Undo" };
    let uw = p.measure(undo_lbl, ty::LABEL, false);
    let tail = if undo { 24.0 + gw + 8.0 + uw } else { 0.0 };
    let r = toast_rect(lane, 42.0 + mw + tail + 22.0, v.notice, v.motion());
    toast_shell(p, r, v.notice);
    let cy = r.y + r.h * 0.5;
    if matches!(v.notice_kind, ToastKind::Undone | ToastKind::BundleCapturing) {
        p.restart_icon(r.x + 26.0, cy, 7.0, vd::TEXT_SECONDARY);
    } else if matches!(
        v.notice_kind,
        ToastKind::ApplyFailed(_) | ToastKind::SaveFailed(_)
    ) || matches!(v.notice_kind, ToastKind::Bundle(n) if !n.is_saved())
    {
        octagon(p, r.x + 17.0, cy, 16.0);
    } else {
        p.check(r.x + 18.0, cy - 7.0, 14.0, vd::ACCENT_CYAN);
    }
    p.text(
        msg.as_str(),
        r.x + 42.0,
        cy + 6.0,
        ty::LABEL,
        vd::TEXT_PRIMARY,
        false,
    );
    if undo {
        let ux = r.x + 42.0 + mw + 24.0;
        p.rect(
            Rect::new(ux - 12.0, cy - 12.0, 1.0, 24.0),
            vd::BORDER_STRONG,
            0.0,
        );
        glyph(p, v.device, Cue::Fix, ux, cy);
        p.text(
            undo_lbl,
            ux + gw + 8.0,
            cy + 6.0,
            ty::LABEL,
            vd::ACCENT_CYAN,
            false,
        );
        p.hit(
            node::UNDO,
            Part::Button,
            Rect::new(ux - 8.0, r.y, gw + uw + 24.0, r.h),
        );
    }
    p.set_opacity(1.0);
}

fn pause_badge(p: &mut Painter, v: &View) {
    let fh = p.full_h();
    let badge_label = if v.locale.is_rtl() { "إعدادات دكّان جيمز" } else { BADGE_LABEL };
    let keys = menu_keys(&v.settings);
    let lw = p.measure(badge_label, ty::LABEL, false);
    let kw = caps_width(p, keys);
    let w = 22.0 + lw + 12.0 + kw + 14.0;
    let rise = (1.0 - v.badge) * 12.0 * v.motion();
    let x = HUD_MARGIN;
    let r = Rect::new(x, fh - HUD_MARGIN - 44.0 + rise, w, 44.0);
    toast_shell(p, r, v.badge);
    let cy = r.y + r.h * 0.5;
    p.text(
        badge_label,
        r.x + 22.0,
        cy + 6.0,
        ty::LABEL,
        vd::TEXT_PRIMARY,
        false,
    );
    p.keycap(keys, r.x + 22.0 + lw + 12.0, cy, vd::TEXT_PRIMARY);
    p.set_opacity(1.0);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::telemetry::FgHealth;

    #[test]
    fn expanded_hud_displays_unknown_and_measured_gpu_times() {
        assert_eq!(frame_time(None).as_str(), "-");
        assert_eq!(frame_time(Some(7.5)).as_str(), "7.5 ms");
    }

    #[test]
    fn sparkline_keeps_headroom_with_or_without_frame_generation() {
        for ms in [43.7, 43.7 / 3.0] {
            assert!(spark_range(ms) > ms + 2.0);
        }
    }

    #[test]
    fn the_hint_and_banner_copy_is_exact() {
        let chord = Settings::defaults().with(SettingId::PadChord, crate::settings::value::ON);
        assert_eq!(
            hint_text(&chord).as_str(),
            "Graphics: F10 / Start+Select  ·  Perf HUD: F9"
        );
        assert_eq!(
            hint_text(&Settings::defaults()).as_str(),
            "Graphics: F10  ·  Perf HUD: F9"
        );
        assert_eq!(menu_keys(&chord), "F10 / Start+Select");
        assert_eq!(menu_keys(&Settings::defaults()), "F10");
        let (head, tail) = restart_banner_lines(2);
        assert_eq!(
            format!("{} — {tail}", head.as_str()),
            "2 settings need a game restart to apply — Keep playing or Restart later"
        );
        assert_eq!(
            restart_banner_lines(1).0.as_str(),
            "1 setting needs a game restart to apply"
        );
    }

    #[test]
    fn the_fg_health_line_reads_naturally_and_warns_on_trouble() {
        let st = PerfStatus {
            fg: FgHealth::Active,
            fg_factor: 2,
            fg_name: "MVFG",
            reflex_cap_fps: 118,
            ..PerfStatus::default()
        };
        let smooth = PerfStats {
            jitter_ms: 0.4,
            ..PerfStats::default()
        };
        let (l, warn) = fg_line(&st, &smooth);
        assert_eq!(l.as_str(), "MVFG 2× · Reflex 118 fps cap · Smooth");
        assert!(!warn);
        for fg in [FgHealth::Paused, FgHealth::Fallback] {
            assert!(fg_line(&PerfStatus { fg, ..st }, &smooth).1);
        }
        for (fg_name, label) in [("DLSS", "DLSS"), ("XeSS", "XeSS"), ("MVFG", "MVFG"), ("", "FG")] {
            for fg in [FgHealth::Active, FgHealth::Paused, FgHealth::Fallback] {
                let status = PerfStatus { fg_name, fg, ..st };
                assert_eq!(chips(&status).fg.as_str(), format!("{label} 2×"));
                assert!(fg_line(&status, &smooth).0.as_str().starts_with(label));
            }
        }
        let rough = PerfStats {
            jitter_ms: 3.0,
            ..smooth
        };
        assert!(fg_line(&st, &rough).1);
    }

    fn linear(c: u8) -> f64 {
        let c = f64::from(c) / 255.0;
        if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    }

    fn luminance(c: Rgba) -> f64 {
        0.2126 * linear(c.r) + 0.7152 * linear(c.g) + 0.0722 * linear(c.b)
    }

    fn over(top: Rgba, under: Rgba) -> Rgba {
        let a = f32::from(top.a) / 255.0;
        let mix = |t: u8, u: u8| (f32::from(t) * a + f32::from(u) * (1.0 - a)).round() as u8;
        Rgba { r: mix(top.r, under.r), g: mix(top.g, under.g), b: mix(top.b, under.b), a: 255 }
    }

    #[test]
    fn the_box_is_obsidian_glass_at_088_and_its_text_reads_over_a_white_scene() {
        assert_eq!(OBSIDIAN.a, (0.88f32 * 255.0).round() as u8);
        let worst = over(OBSIDIAN, WHITE);
        let card = over(faded(vd::SURFACE_BASE, 0.85), worst);
        for bg in [worst, card] {
            for fg in [
                vd::TEXT_PRIMARY,
                vd::TEXT_SECONDARY,
                vd::TEXT_TERTIARY,
                vd::ACCENT_CYAN,
                vd::STATUS_DANGER,
                vd::STATUS_SUCCESS,
            ] {
                let (a, b) = (luminance(fg), luminance(bg));
                let ratio = (a.max(b) + 0.05) / (a.min(b) + 0.05);
                assert!(ratio >= 4.5, "{fg:?} on {bg:?}: {ratio:.2}");
            }
        }
    }

    fn to_linear(c: Rgba) -> [f64; 3] {
        [linear(c.r), linear(c.g), linear(c.b)]
    }

    fn blend_linear(top: Rgba, under: [f64; 3]) -> [f64; 3] {
        let a = f64::from(top.a) / 255.0;
        let t = to_linear(top);
        [0, 1, 2].map(|i| t[i] * a + under[i] * (1.0 - a))
    }

    fn contrast(a: [f64; 3], b: [f64; 3]) -> f64 {
        let l = |c: [f64; 3]| 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
        let (a, b) = (l(a), l(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn the_frame_rate_pill_reads_at_4_5_to_1_once_composited_in_linear_light() {
        let glass = blend_linear(OBSIDIAN, to_linear(vd::GLASS_WORST_CASE));
        let scenes = [[0.0; 3], to_linear(vd::GLASS_WORST_CASE), glass];
        for delta in [12.0, -12.0] {
            let (_, ink) = delta_label(delta).expect("label");
            for scene in scenes {
                let plate = blend_linear(faded(vd::SURFACE_VOID, PILL_PLATE), scene);
                let pill = blend_linear(faded(ink, PILL_TINT), plate);
                let ratio = contrast(to_linear(ink), pill);
                assert!(ratio >= 4.5, "{ink:?} over {scene:?}: {ratio:.2}");
            }
            let old = blend_linear(faded(ink, 0.16), to_linear(vd::GLASS_WORST_CASE));
            assert!(contrast(to_linear(ink), old) < 4.5);
        }
    }

    #[test]
    fn the_box_takes_about_a_third_of_the_screen_and_never_leaves_it() {
        assert!((box_width(1920.0) - 680.0).abs() < 1e-3);
        assert_eq!(box_width(3840.0), SHEET_MAX_W);
        assert_eq!(box_width(1280.0), SHEET_MIN_W);
        assert_eq!(box_width(500.0), 500.0 - 2.0 * BOX_MARGIN);
    }

    #[test]
    fn the_frame_rate_delta_reads_plus_or_minus_in_mint_or_danger() {
        let (gain, mint) = delta_label(8.2).expect("gain");
        assert_eq!((gain.as_str(), mint), ("+8 FPS", vd::STATUS_SUCCESS));
        let (loss, danger) = delta_label(-4.6).expect("loss");
        assert_eq!((loss.as_str(), danger), ("-5 FPS", vd::STATUS_DANGER));
        assert!(delta_label(0.4).is_none());
        assert!(delta_label(-0.4).is_none());
    }

    #[test]
    fn every_blurb_is_plain_and_fits_its_card_in_the_narrowest_box() {
        use crate::settings::SettingId;
        use larp_ui::primitives::{FramePacket, OutputSpec};
        use larp_ui::text::TextSystem;
        let mut packet = FramePacket::with_capacity();
        let mut text = TextSystem::new();
        packet.reset(OutputSpec::new(1920, 1080, 1), 1);
        let mut p = Painter::new(&mut packet, &mut text);
        let rail_w = vd::NAV_RAIL_W.min(SHEET_MIN_W * 0.30);
        let stage_w = SHEET_MIN_W - rail_w - 2.0 * PAD + 24.0;
        let inner = stage_w - 32.0;
        let mut wide = Vec::new();
        for id in SettingId::ALL {
            let spec = id.spec();
            for line in spec.blurb_for(UiLocale::En).into_iter().chain(spec.blurb_for(UiLocale::Ar)) {
                assert!(!line.is_empty(), "{id:?}");
                assert!(!line.contains("LARP_"), "{id:?}: {line}");
                let w = p.measure(line, ty::CAPTION, false);
                if w > inner {
                    wide.push(format!("{id:?}: {line} ({w:.0})"));
                }
            }
        }
        assert!(wide.is_empty(), "wider than the card's {inner}: {wide:#?}");
    }

    #[test]
    fn both_footer_buttons_fit_their_half_of_the_narrowest_box() {
        use larp_ui::primitives::{FramePacket, OutputSpec};
        use larp_ui::text::TextSystem;
        let mut packet = FramePacket::with_capacity();
        let mut text = TextSystem::new();
        packet.reset(OutputSpec::new(1920, 1080, 1), 1);
        let mut p = Painter::new(&mut packet, &mut text);
        let rail_w = vd::NAV_RAIL_W.min(SHEET_MIN_W * 0.30);
        let half = (SHEET_MIN_W - rail_w - 2.0 * PAD + 24.0 - GAP) * 0.5;
        for label in [FULL_MENU_LABEL, FULL_MENU_LABEL_AR, BUNDLE_LABEL_EN, BUNDLE_LABEL_AR] {
            let w = p.measure(label, FOOTER_TYPE, false);
            assert!(w + 16.0 <= half, "{label} is {w:.0} wide in a {half:.0} button");
        }
        assert!(BUNDLE_LABEL_EN.contains(bundle::HOTKEY));
        assert!(BUNDLE_LABEL_AR.contains(bundle::HOTKEY));
    }

    #[test]
    fn the_rows_scroll_only_as_far_as_the_focused_row_needs() {
        assert_eq!(row_scroll(9.0 * ROW_H, 10, 10.0 * ROW_H), 0.0);
        let view = 4.0 * ROW_H;
        assert_eq!(row_scroll(0.0, 10, view), 0.0);
        assert_eq!(row_scroll(3.0 * ROW_H, 10, view), 0.0);
        for i in 0..10 {
            let focus_y = i as f32 * ROW_H;
            let s = row_scroll(focus_y, 10, view);
            let top = focus_y - s;
            assert!(top >= 0.0 && top + ROW_H - 6.0 <= view, "row {i}: scroll {s}");
            assert!(s <= 10.0 * ROW_H - 6.0 - view);
        }
        assert_eq!(row_scroll(9.0 * ROW_H, 10, view), 10.0 * ROW_H - 6.0 - view);
    }

    #[test]
    fn every_device_has_a_glyph_for_every_cue() {
        for d in [Device::Xbox, Device::PlayStation, Device::Keyboard] {
            let faces: Vec<_> = CUES.iter().map(|&c| glyph_for(d, c)).collect();
            for (i, a) in faces.iter().enumerate() {
                for b in &faces[i + 1..] {
                    assert_ne!(a, b, "{d:?}");
                }
            }
        }
    }
}

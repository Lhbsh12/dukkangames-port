use larp_ui::hits::Part;
use larp_ui::primitives::{Rect, SLOT_CORNER, SLOT_MIDDLE, SLOT_TOP, Shape};
use larp_ui::theme::{Rgba, TypeToken, ty, vd};
use larp_ui::views::{Painter, SHEET_MAX_W, SHEET_MIN_W};

use crate::achievements::{
    AchievementFilter, AchievementNotice, AchievementRowView, AchievementTier,
    AchievementToastPosition, AchievementToastsMode, AchievementsSnapshot,
};
use crate::bundle;
use crate::conflict::ConflictSet;
use crate::host::{DisplayInfo, ScreenshotNotice, ToastKind};
use crate::input::Device;
use crate::line::Line;
use crate::prewarm::{self, PrewarmLook, PrewarmView};
use crate::restart::PendingSet;
use crate::settings::{Control, Rows, SETTING_COUNT, SettingId, Settings, Tab, UiLocale, When, row_disabled_reason_for};
use crate::shell::{UndoRecord, ViewMode, node};
use crate::telemetry::{FgHealth, PerfStats, PerfStatus, base_and_output_fps};

pub const ROW_H: f32 = 64.0;
pub const ACH_ROW_H: f32 = 64.0;
pub const ROWS_TOP: f32 = 176.0;
pub const HUD_MARGIN: f32 = 4.0;
pub const HUD_COMPACT_H: f32 = 25.0;
const HUD_DETAIL_ROW_H: f32 = 19.0;
const HUD_RADIUS: f32 = 3.0;
const HUD_PLATE: Rgba = Rgba::hex(0x101318).with_alpha(252);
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
pub const EXIT_GAME_LABEL: &str = "Exit Game";
pub const EXIT_GAME_LABEL_AR: &str = "خروج من اللعبة";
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
    pub locked: u64,
    pub lock_reasons: [Option<crate::host::LockReason>; crate::settings::SETTING_COUNT],
    pub clamped: u64,
    pub display: DisplayInfo,
    pub sheet: f32,
    pub sheet_open: bool,
    pub native_pause: bool,
    pub exit_confirm: bool,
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
    pub status: PerfStatus,
    pub hint: f32,
    pub notice: f32,
    pub notice_kind: ToastKind,
    pub undo_live: bool,
    pub fixed: UndoRecord,
    pub device: Device,
    pub prewarm: Option<PrewarmView>,
    pub achievements_enabled: bool,
    pub ach_filter: AchievementFilter,
    pub ach_scroll_px: f32,
    pub ach_scroll_manual: bool,
    pub ach_toast: Option<AchievementNotice>,
    pub ach_toast_level: f32,
    pub footer_slot_base: usize,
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

pub fn overlay(p: &mut Painter, v: &View) {
    overlay_with_achievements(p, v, None);
}

pub fn overlay_with_achievements(
    p: &mut Painter,
    v: &View,
    achievements: Option<&AchievementsSnapshot>,
) {
    p.set_screen_origin();
    let fw = p.full_w();
    let boot = v.prewarm.filter(|w| w.look == PrewarmLook::Boot && w.level > VISIBLE);
    let banner = v.prewarm.filter(|w| w.look == PrewarmLook::Banner && w.level > VISIBLE);
    if v.sheet > VISIBLE || boot.is_some() {
        p.begin_slot(SLOT_MIDDLE);
        if let Some(w) = boot {
            prewarm::paint_boot(p, &w);
        }
        if v.sheet > VISIBLE {
            sheet(p, v, achievements);
        }
    }
    if v.hud_vis > VISIBLE {
        p.begin_slot(SLOT_CORNER);
        hud(p, v);
    }
    let has_ach_toast = v.ach_toast.is_some() && v.ach_toast_level > VISIBLE;
    if v.hint > VISIBLE || v.notice > VISIBLE || has_ach_toast || banner.is_some() {
        p.begin_slot(SLOT_TOP);
        if let Some(w) = banner {
            prewarm::paint_banner(p, &w);
        }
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
        let other_top = v.hint > VISIBLE || v.notice > VISIBLE;
        if v.hint > VISIBLE {
            hint_toast(p, v, lane);
        }
        if v.notice > VISIBLE {
            notice_toast(p, v, lane);
        }
        if let Some(notice) = v.ach_toast.filter(|_| v.ach_toast_level > VISIBLE) {
            achievement_toast(p, v, notice, lane, sheet_w, other_top);
        }
    }
    p.set_opacity(1.0);
}

fn sheen_line(p: &mut Painter, r: Rect, strength: f32) {
    let edge = faded(WHITE, 0.0);
    let mid = faded(WHITE, strength);
    p.gradient(Rect::new(r.x, r.y, r.w, 1.0), [edge, mid, edge], 90.0, 0.0);
}

fn sheet(p: &mut Painter, v: &View, achievements: Option<&AchievementsSnapshot>) {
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
    let stage_x = x - 12.0;
    let stage_w = right - x + 24.0;
    if v.tab == Tab::Achievements {
        achievements_tab(p, v, achievements, sheet, x, right, full_menu_y);
    } else {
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
    }
    let third = (stage_w - GAP * 2.0) / 3.0;
    if rtl {
        exit_game_button(p, v, Rect::new(stage_x, full_menu_y, third, FULL_MENU_H));
        bundle_button(p, v, Rect::new(stage_x + third + GAP, full_menu_y, third, FULL_MENU_H));
        full_menu_button(p, v, Rect::new(stage_x + (third + GAP) * 2.0, full_menu_y, third, FULL_MENU_H));
    } else {
        full_menu_button(p, v, Rect::new(stage_x, full_menu_y, third, FULL_MENU_H));
        bundle_button(p, v, Rect::new(stage_x + third + GAP, full_menu_y, third, FULL_MENU_H));
        exit_game_button(p, v, Rect::new(stage_x + (third + GAP) * 2.0, full_menu_y, third, FULL_MENU_H));
    }
    p.rect(
        Rect::new(x, footer_top, right - x, 1.0),
        vd::BORDER_HAIRLINE,
        0.0,
    );
    let cy = footer_top + FOOTER_H * 0.5;
    if v.exit_confirm {
        let msg = if rtl {
            "الخروج لسطح المكتب؟ اضغط Enter/A للتأكيد"
        } else {
            "Exit to Desktop? Press Enter/A again to confirm"
        };
        if rtl {
            p.text_right(msg, right, cy + 5.0, FOOTER_TYPE, vd::TEXT_PRIMARY, false);
        } else {
            p.text(msg, x, cy + 5.0, FOOTER_TYPE, vd::TEXT_PRIMARY, false);
        }
    } else {
        glyph_bar(p, v, x, right, cy, rtl);
    }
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

    let first_tab = usize::from(v.native_pause);
    let end_tab = if v.achievements_enabled {
        Tab::ALL.len()
    } else {
        Tab::ALL.len() - 1
    };
    let tabs = &Tab::ALL[first_tab..end_tab];
    for (i, tab) in tabs.iter().enumerate() {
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
        p.hit(node::TAB_BASE + tab.index() as u32, Part::Tab, item);
    }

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
    footer_button(p, v, r, v.footer_slot_base, lbl, node::FULL_MENU);
}

fn bundle_button(p: &mut Painter, v: &View, r: Rect) {
    let lbl = if v.locale.is_rtl() { BUNDLE_LABEL_AR } else { BUNDLE_LABEL_EN };
    footer_button(p, v, r, v.footer_slot_base + 1, lbl, node::BUG_BUNDLE);
}

fn exit_game_button(p: &mut Painter, v: &View, r: Rect) {
    let lbl = if v.locale.is_rtl() { EXIT_GAME_LABEL_AR } else { EXIT_GAME_LABEL };
    footer_button(p, v, r, v.footer_slot_base + 2, lbl, node::EXIT_GAME);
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
        let rate_right = rate_badge_rtl(p, v, x - 10.0, 144.0);
        let long = display_line(&v.display, true);
        let fits = right - p.measure(long.as_str(), ty::CAPTION, true) - GAP >= rate_right;
        let line = if fits { long } else { display_line(&v.display, false) };
        p.text_right(line.as_str(), right, 144.0, ty::CAPTION, vd::TEXT_SECONDARY, true);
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

fn rate_badge_rtl(p: &mut Painter, v: &View, left: f32, baseline: f32) -> f32 {
    let mut edge = left;
    if let Some((label, color)) = v.fps_delta.and_then(delta_label) {
        let w = p.measure(label.as_str(), ty::CAPTION, true) + 20.0;
        let pill = Rect::new(left, baseline - 17.0, w, 24.0);
        p.rect(pill, faded(vd::SURFACE_VOID, PILL_PLATE), vd::RADIUS_PILL);
        p.rect(pill, faded(color, PILL_TINT), vd::RADIUS_PILL);
        p.text(label.as_str(), pill.x + 10.0, baseline, ty::CAPTION, color, true);
        edge = pill.right() + 8.0;
    }
    let line = rate_line(&v.stats);
    let lw = p.text(line.as_str(), edge, baseline, ty::CAPTION, vd::TEXT_PRIMARY, true);
    edge + lw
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
        let clamped = v.clamped & 1 << id.index() != 0;
        let disabled_reason = row_disabled_reason_for(&v.settings, id, v.locale);
        let when = v.effective[id.index()];
        let (wc, badge) = if locked {
            (vd::TEXT_TERTIARY, v.lock_reasons[id.index()].unwrap_or(crate::host::LockReason::Launch).label_for(v.locale))
        } else if let Some(reason) = disabled_reason {
            (vd::TEXT_TERTIARY, reason)
        } else if clamped {
            (vd::STATUS_WARNING, if rtl { "(مقيّد)" } else { "(clamped)" })
        } else if when == When::Start {
            if v.pending.contains(id) {
                (vd::STATUS_WARNING, if rtl { "يتطلب إعادة التشغيل" } else { "Restart required" })
            } else {
                (vd::TEXT_SECONDARY, if rtl { "إعادة التشغيل" } else { "Restart" })
            }
        } else if id == SettingId::FrameGen && v.status.fg_name == "Streamline" {
            (when_color(when), if rtl { "مباشر · Streamline" } else { "Live · Streamline" })
        } else if id == SettingId::FrameGen && v.status.fg_name == "NGX" {
            (when_color(when), if rtl { "مباشر · NGX" } else { "Live · NGX" })
        } else {
            (when_color(when), when.badge_for(v.locale))
        };

        if rtl {
            let rx = right - 6.0;
            let ctrl_reserve = if matches!(spec.control, Control::Slider) { 248.0 } else { 190.0 };
            let clip_left = (x + ctrl_reserve).min(rx - 20.0);
            let label_clip = Rect::new(clip_left, row.y, rx - clip_left + 8.0, row.h);
            p.push_clip(label_clip);
            let lw = p.measure(lbl, ty::LABEL, false);
            p.text_right(lbl, rx, y + 27.0, ty::LABEL, vd::TEXT_PRIMARY, false);
            if v.conflicts.involves(id) {
                octagon(p, rx - lw - 28.0, y + 21.0, 18.0);
            }
            p.rect(Rect::new(rx - 7.0, y + 39.0, 6.0, 6.0), wc, vd::RADIUS_PILL);
            p.text_right(badge, rx - 13.0, y + 46.0, ty::OVERLINE, wc, false);
            p.pop_clip();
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
            _ if locked || disabled_reason.is_some() => {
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

pub fn rate_line_with_status(stats: &PerfStats, status: &PerfStatus) -> Line<96> {
    use core::fmt::Write;
    let mut line = if stats.samples == 0 {
        Line::format(format_args!("-- FPS | -- ms"))
    } else if let Some((base, out)) = base_and_output_fps(stats, status) {
        Line::format(format_args!(
            "{:.0}->{:.0} FPS ({}x) | {:.1} ms",
            base, out, status.fg_factor, stats.frame_ms
        ))
    } else {
        Line::format(format_args!(
            "{:.0} FPS | {:.1} ms",
            stats.fps, stats.frame_ms
        ))
    };
    let (used, total) = (status.vram_used_gb, status.vram_total_gb);
    if used.is_finite() && used >= 0.0 && total.is_finite() && total > 0.0 {
        let whole = total.round();
        let _ = if (total - whole).abs() < 0.05 {
            write!(line, " | VRAM {used:.1}/{whole:.0}G")
        } else {
            write!(line, " | VRAM {used:.1}/{total:.1}G")
        };
    }
    let ram = status.ram_used_gb;
    if ram.is_finite() && ram > 0.0 {
        let _ = write!(line, " | RAM {ram:.1}G");
    }
    line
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

fn hud_layout(p: &mut Painter, v: &View, rate: &str, details: &[Line<128>]) -> Rect {
    let base = p.measure(rate, ty::CAPTION, true);
    let detail = details.iter().fold(base, |width, line| {
        width.max(p.measure(line.as_str(), ty::CAPTION, true))
    });
    let morph = v.hud_morph.clamp(0.0, 1.0);
    let w = (lerp(base, detail, morph) + 20.0).min(p.full_w() - 2.0 * HUD_MARGIN);
    let h = HUD_COMPACT_H + details.len() as f32 * HUD_DETAIL_ROW_H * morph;
    let (x, y) = match v.status.hud_corner {
        1 => ((p.full_w() - HUD_MARGIN - w).max(HUD_MARGIN), HUD_MARGIN),
        2 => (HUD_MARGIN, (p.full_h() - HUD_MARGIN - h).max(HUD_MARGIN)),
        3 => (
            (p.full_w() - HUD_MARGIN - w).max(HUD_MARGIN),
            (p.full_h() - HUD_MARGIN - h).max(HUD_MARGIN),
        ),
        _ => (HUD_MARGIN, HUD_MARGIN),
    };
    Rect::new(x, y, w, h)
}

fn hud_details(v: &View) -> ([Line<128>; 4], usize) {
    let status = &v.status;
    let ar = v.locale.is_rtl();
    let low: Line<16> = if v.stats.low1_fps > 0.0 {
        Line::format(format_args!("{:.0} FPS", v.stats.low1_fps))
    } else {
        Line::format(format_args!("--"))
    };
    let cpu = frame_time((v.stats.cpu_ms > 0.0).then_some(v.stats.cpu_ms));
    let timing = match (ar, v.stats.gpu_ms) {
        (true, Some(gpu_ms)) => {
            let gpu = frame_time(Some(gpu_ms));
            Line::format(format_args!("البطاقة  {}  |  المعالج  {}", gpu.as_str(), cpu.as_str()))
        }
        (true, None) => Line::format(format_args!("المعالج  {}", cpu.as_str())),
        (false, Some(gpu_ms)) => {
            let gpu = frame_time(Some(gpu_ms));
            Line::format(format_args!("GPU  {}  |  CPU  {}", gpu.as_str(), cpu.as_str()))
        }
        (false, None) => Line::format(format_args!("CPU  {}", cpu.as_str())),
    };
    let (fg, _) = fg_line_for(status, v.locale);
    let upscaler = if status.upscaler.is_empty() {
        if ar { "أصلي" } else { "Native" }
    } else {
        status.upscaler
    };
    let specs = status.specs.as_str();
    let low_line = if ar {
        Line::format(format_args!("1% الأدنى  {}", low.as_str()))
    } else {
        Line::format(format_args!("1% low  {}", low.as_str()))
    };
    ([
        low_line,
        timing,
        Line::format(format_args!("{upscaler}  |  {}", fg.as_str())),
        Line::format(format_args!("{specs}")),
    ], if specs.is_empty() { 3 } else { 4 })
}

fn hud_footprint(p: &mut Painter, v: &View) -> Option<Rect> {
    if v.hud_vis <= VISIBLE {
        return None;
    }
    let rate = rate_line_with_status(&v.stats, &v.status);
    let (details, len) = hud_details(v);
    Some(hud_layout(p, v, rate.as_str(), &details[..len]))
}

fn hud(p: &mut Painter, v: &View) {
    let rate = rate_line_with_status(&v.stats, &v.status);
    let (details, len) = hud_details(v);
    let details = &details[..len];
    let r = hud_layout(p, v, rate.as_str(), details);
    p.set_opacity(v.hud_vis);
    p.glass(r, HUD_PLATE, [HUD_RADIUS; 4], 0.0);
    p.border(r, vd::BORDER_CONTROL, 1.0, HUD_RADIUS, None);
    p.push_clip(r);
    let baseline = r.y + 17.0;
    p.text(rate.as_str(), r.x + 10.0, baseline, ty::CAPTION, WHITE, true);
    let detail_color = if v.display.hdr { WHITE } else { vd::TEXT_SECONDARY };
    for (index, line) in details.iter().enumerate() {
        let y = baseline + HUD_DETAIL_ROW_H * (index + 1) as f32;
        if y > r.bottom() - 3.0 {
            break;
        }
        p.text(line.as_str(), r.x + 10.0, y, ty::CAPTION, detail_color, true);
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

pub fn fg_line(st: &PerfStatus) -> (Line<96>, bool) {
    fg_line_for(st, UiLocale::En)
}

pub fn fg_line_for(st: &PerfStatus, locale: UiLocale) -> (Line<96>, bool) {
    let name = if st.fg_name.is_empty() { "FG" } else { st.fg_name };
    let mut cap: Line<32> = Line::new();
    if st.reflex_cap_fps > 0 {
        cap = match locale {
            UiLocale::En => Line::format(format_args!(" · Reflex {} fps cap", st.reflex_cap_fps)),
            UiLocale::Ar => Line::format(format_args!(" · سقف Reflex {} FPS", st.reflex_cap_fps)),
        };
    }
    match (locale, st.fg) {
        (UiLocale::En, FgHealth::Off) => (
            Line::format(format_args!("Frame generation off{}", cap.as_str())),
            false,
        ),
        (UiLocale::Ar, FgHealth::Off) => (
            Line::format(format_args!("توليد الإطارات متوقف{}", cap.as_str())),
            false,
        ),
        (UiLocale::En, FgHealth::Active) | (UiLocale::Ar, FgHealth::Active) => (
            Line::format(format_args!("{name} {}×{}", st.fg_factor, cap.as_str())),
            false,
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

#[cfg(test)]
fn notice_message(kind: ToastKind, first_fixed: Option<(SettingId, u8, u8)>, fixed_len: usize, settings: &Settings) -> Line<224> {
    notice_message_for(kind, first_fixed, fixed_len, settings, UiLocale::En)
}

fn notice_message_for(
    kind: ToastKind,
    first_fixed: Option<(SettingId, u8, u8)>,
    fixed_len: usize,
    settings: &Settings,
    locale: UiLocale,
) -> Line<224> {
    let ar = locale.is_rtl();
    match (ar, kind, first_fixed, fixed_len) {
        (true, ToastKind::Screenshot(ScreenshotNotice::Saved(path)), _, _) =>
            Line::format(format_args!("تم حفظ لقطة الشاشة في {}", path.as_str())),
        (false, ToastKind::Screenshot(ScreenshotNotice::Saved(path)), _, _) =>
            Line::format(format_args!("Screenshot saved to {}", path.as_str())),
        (true, ToastKind::Screenshot(ScreenshotNotice::Failed(error)), _, _) =>
            Line::format(format_args!("تعذّر حفظ لقطة الشاشة: {}", error.as_str())),
        (false, ToastKind::Screenshot(ScreenshotNotice::Failed(error)), _, _) =>
            Line::format(format_args!("Couldn't save screenshot: {}", error.as_str())),
        (true, ToastKind::SettingSaved(SettingId::FrameGen, When::Start), _, _) =>
            Line::format(format_args!("تم الحفظ — أعد تشغيل اللعبة لتفعيل توليد الإطارات")),
        (false, ToastKind::SettingSaved(SettingId::FrameGen, When::Start), _, _) =>
            Line::format(format_args!("Saved — restart the game to start Streamline Frame Generation")),
        (true, ToastKind::SettingSaved(_, When::Start), _, _) =>
            Line::format(format_args!("تم الحفظ — أعد التشغيل للتطبيق")),
        (false, ToastKind::SettingSaved(_, When::Start), _, _) =>
            Line::format(format_args!("Saved — restart to apply")),
        (true, ToastKind::SettingSaved(_, When::Reset), _, _) =>
            Line::format(format_args!("تم الحفظ — يُطبَّق عند إعادة ضبط الإطار التالي")),
        (false, ToastKind::SettingSaved(_, When::Reset), _, _) =>
            Line::format(format_args!("Saved — applies at the next frame reset")),
        (true, ToastKind::SettingSaved(_, When::Now), _, _) =>
            Line::format(format_args!("تم التطبيق فوراً")),
        (false, ToastKind::SettingSaved(_, When::Now), _, _) =>
            Line::format(format_args!("Applied live")),
        (true, ToastKind::Undone, _, _) => Line::format(format_args!("تم التراجع عن الإصلاح التلقائي")),
        (false, ToastKind::Undone, _, _) => Line::format(format_args!("Auto-Fix undone")),
        (true, ToastKind::BundleCapturing, _, _) => Line::format(format_args!("جارٍ حفظ حزمة التشخيص...")),
        (false, ToastKind::BundleCapturing, _, _) => Line::format(format_args!("Capturing bug bundle...")),
        (true, ToastKind::Bundle(n), _, _) if n.is_saved() && n.in_default_folder() => {
            Line::format(format_args!("حُفظت الحزمة {}\\{} — محفوظة محلياً، لا يُرفع شيء تلقائياً.", bundle::FOLDER, n.name()))
        }
        (false, ToastKind::Bundle(n), _, _) if n.is_saved() && n.in_default_folder() => {
            Line::format(format_args!("Saved {}\\{} — Saved locally, nothing is uploaded automatically.", bundle::FOLDER, n.name()))
        }
        (true, ToastKind::Bundle(n), _, _) if n.is_saved() => {
            Line::format(format_args!("حُفظت {} — محفوظة محلياً، لا يُرفع شيء تلقائياً.", n.name()))
        }
        (false, ToastKind::Bundle(n), _, _) if n.is_saved() => {
            Line::format(format_args!("Saved {} — Saved locally, nothing is uploaded automatically.", n.name()))
        }
        (true, ToastKind::Bundle(_), _, _) => Line::format(format_args!("تعذّر حفظ حزمة التشخيص")),
        (false, ToastKind::Bundle(_), _, _) => Line::format(format_args!("Couldn't save the bug bundle")),
        (_, ToastKind::Achievement(n), _, _) => Line::format(format_args!("{}", n.title.as_str())),
        (true, ToastKind::ApplyFailed(id), _, _) => Line::format(format_args!(
            "تعذّر تغيير {}، أُبقيت {}",
            id.spec().label_for(locale),
            settings.label_for(id, locale)
        )),
        (false, ToastKind::ApplyFailed(id), _, _) => Line::format(format_args!(
            "Couldn't change {}, kept {}",
            id.spec().label,
            settings.label(id)
        )),
        (true, ToastKind::SaveFailed(id), _, _) => Line::format(format_args!(
            "تغيّر {} لكن تعذّر حفظه",
            id.spec().label_for(locale)
        )),
        (false, ToastKind::SaveFailed(id), _, _) => Line::format(format_args!(
            "{} changed but couldn't be saved",
            id.spec().label
        )),
        (true, _, Some((id, _, _)), 1) => Line::format(format_args!(
            "إصلاح تلقائي: ضُبط {}",
            id.spec().label_for(locale)
        )),
        (false, _, Some((id, _, new)), 1) => Line::format(format_args!(
            "Auto-Fix: {} turned {}",
            id.spec().label,
            id.spec().options.get(new as usize).copied().unwrap_or("")
        )),
        (true, _, _, n) => Line::format(format_args!("تم تعديل {n} إعدادات تلقائياً")),
        (false, _, _, n) => Line::format(format_args!("Auto-Fix changed {n} settings")),
    }
}

fn notice_toast(p: &mut Painter, v: &View, lane: ToastLane) {
    let msg = notice_message_for(v.notice_kind, v.fixed.get(0), v.fixed.len(), &v.settings, v.locale);
    let mw = p.measure(msg.as_str(), ty::LABEL, false);
    let undo = v.undo_live && v.notice_kind == ToastKind::AutoFixed;
    let gw = glyph_width(p, v.device, Cue::Fix);
    let undo_lbl = if v.locale.is_rtl() { "تراجع" } else { "Undo" };
    let uw = p.measure(undo_lbl, ty::LABEL, false);
    let tail = if undo { 24.0 + gw + 8.0 + uw } else { 0.0 };
    let r = toast_rect(lane, 42.0 + mw + tail + 22.0, v.notice, v.motion());
    toast_shell(p, r, v.notice);
    let cy = r.y + r.h * 0.5;
    if matches!(v.notice_kind, ToastKind::Undone | ToastKind::BundleCapturing) {
        p.restart_icon(r.x + 26.0, cy, 7.0, vd::TEXT_SECONDARY);
    } else if matches!(
        v.notice_kind,
        ToastKind::ApplyFailed(_) | ToastKind::SaveFailed(_) | ToastKind::Screenshot(ScreenshotNotice::Failed(_))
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

const ACH_GOLD: Rgba = Rgba::hex(0xF5C451);
const ACH_GOLD_LIGHT: Rgba = Rgba::hex(0xFFE58F);
const ACH_GOLD_DEEP: Rgba = Rgba::hex(0xC99326);
const ACH_EMERALD: Rgba = Rgba::hex(0x2ECC8F);
const ACH_SILVER: Rgba = Rgba::hex(0xD4DCE6);
const ACH_GRAPHITE: Rgba = Rgba::hex(0x11131A).with_alpha(242);

fn tier_accent(tier: AchievementTier) -> Rgba {
    match tier {
        AchievementTier::Gold => ACH_GOLD,
        AchievementTier::Mythic => ACH_GOLD_LIGHT,
        AchievementTier::Silver => ACH_SILVER,
        AchievementTier::Bronze => ACH_EMERALD,
    }
}

fn draw_trophy_emblem(
    p: &mut Painter,
    cx: f32,
    cy: f32,
    r: f32,
    tier: AchievementTier,
    unlocked: bool,
    secret_masked: bool,
) {
    let medallion = Rect::new(cx - r, cy - r, r * 2.0, r * 2.0);
    let accent = if unlocked {
        tier_accent(tier)
    } else {
        vd::TEXT_DISABLED
    };
    let fill = if !unlocked {
        faded(vd::SURFACE_BASE, 0.92)
    } else if tier.is_rare() {
        Rgba::hex(0x241C0E).with_alpha(244)
    } else if tier == AchievementTier::Silver {
        Rgba::hex(0x181E28).with_alpha(244)
    } else {
        Rgba::hex(0x0E211A).with_alpha(244)
    };
    let rim = if unlocked {
        faded(accent, 0.85)
    } else {
        vd::BORDER_HAIRLINE
    };
    p.rect(medallion, fill, r);
    p.border(medallion, rim, 1.5, r, None);

    let s = r / 20.0;
    if secret_masked {
        // Minimal SDF padlock silhouette for masked secret achievements.
        p.border(
            Rect::new(cx - 4.5 * s, cy - 8.5 * s, 9.0 * s, 9.0 * s),
            vd::TEXT_TERTIARY,
            2.0 * s,
            4.5 * s,
            None,
        );
        p.rect(
            Rect::new(cx - 6.5 * s, cy - 1.5 * s, 13.0 * s, 10.0 * s),
            vd::TEXT_TERTIARY,
            2.2 * s,
        );
        p.rect(
            Rect::new(cx - 1.4 * s, cy + 1.5 * s, 2.8 * s, 4.2 * s),
            vd::SURFACE_BASE,
            1.2 * s,
        );
        return;
    }

    // Left and right curved trophy handles.
    let handle_y = cy - 6.5 * s;
    let handle_w = 4.2 * s;
    let handle_h = 7.0 * s;
    p.border(
        Rect::new(cx - 9.4 * s, handle_y, handle_w, handle_h),
        accent,
        1.5 * s,
        2.2 * s,
        None,
    );
    p.border(
        Rect::new(cx + 5.2 * s, handle_y, handle_w, handle_h),
        accent,
        1.5 * s,
        2.2 * s,
        None,
    );
    // Trophy cup bowl (rounded bottom chalice).
    let cup = Rect::new(cx - 6.2 * s, cy - 8.2 * s, 12.4 * s, 10.2 * s);
    p.rect_corners(cup, accent, [1.8 * s, 1.8 * s, 6.2 * s, 6.2 * s]);
    // Top rim highlight.
    p.rect(
        Rect::new(cx - 6.8 * s, cy - 8.8 * s, 13.6 * s, 1.8 * s),
        if unlocked { faded(WHITE, 0.80) } else { accent },
        0.9 * s,
    );
    // Star/diamond center emblem on rare tiers.
    if unlocked && tier.is_rare() {
        p.shape(
            Rect::new(cx - 2.4 * s, cy - 5.2 * s, 4.8 * s, 4.8 * s),
            Shape::Octagon,
            Rgba::hex(0x241C0E).with_alpha(220),
        );
    }
    // Narrow stem + tiered pedestal base.
    p.rect(Rect::new(cx - 1.6 * s, cy + 1.4 * s, 3.2 * s, 5.2 * s), accent, 0.8 * s);
    p.rect(Rect::new(cx - 4.4 * s, cy + 5.8 * s, 8.8 * s, 2.0 * s), accent, 1.0 * s);
    p.rect(Rect::new(cx - 6.6 * s, cy + 7.6 * s, 13.2 * s, 2.4 * s), accent, 1.2 * s);
}

fn achievement_toast_rect(
    lane: ToastLane,
    fw: f32,
    fh: f32,
    sheet_w: f32,
    w: f32,
    h: f32,
    pos: AchievementToastPosition,
    level: f32,
    motion: f32,
    other_top_toast: bool,
) -> Rect {
    let hidden = 1.0 - level.clamp(0.0, 1.0);
    let top_pad = if other_top_toast { TOAST_H + TOAST_GAP } else { 0.0 };
    let margin = 28.0;
    match pos {
        AchievementToastPosition::TopCenter => {
            let x = (lane.center - w * 0.5).clamp(margin, (fw - w - margin).max(margin));
            let base_y = match lane.avoid {
                Some(hud) if x < hud.right() && x + w > hud.x => {
                    TOAST_TOP.max(hud.bottom() + TOAST_GAP)
                }
                _ => TOAST_TOP,
            } + top_pad;
            let y = base_y - hidden * (h + 48.0) * motion;
            Rect::new(x, y, w, h)
        }
        AchievementToastPosition::BottomCenter => {
            let x = (lane.center - w * 0.5).clamp(margin, (fw - w - margin).max(margin));
            let base_y = (fh - 36.0 - h).max(margin);
            let y = base_y + hidden * (h + 48.0) * motion;
            Rect::new(x, y, w, h)
        }
        AchievementToastPosition::TopRight => {
            let x = (fw - sheet_w - margin - w).max(margin);
            let base_y = match lane.avoid {
                Some(hud) if x < hud.right() && x + w > hud.x => {
                    TOAST_TOP.max(hud.bottom() + TOAST_GAP)
                }
                _ => TOAST_TOP,
            };
            let y = base_y - hidden * (h + 48.0) * motion;
            Rect::new(x, y, w, h)
        }
        AchievementToastPosition::BottomRight => {
            let x = (fw - sheet_w - margin - w).max(margin);
            let base_y = (fh - 36.0 - h).max(margin);
            let y = base_y + hidden * (h + 48.0) * motion;
            Rect::new(x, y, w, h)
        }
    }
}

fn achievement_toast(
    p: &mut Painter,
    v: &View,
    notice: AchievementNotice,
    lane: ToastLane,
    sheet_w: f32,
    other_top_toast: bool,
) {
    let badge_text = if notice.tier == AchievementTier::Mythic && notice.gamerscore == 0 {
        Line::<16>::format(format_args!("MYTHIC"))
    } else if notice.gamerscore > 0 {
        Line::<16>::format(format_args!("{}G", notice.gamerscore))
    } else {
        Line::<16>::new()
    };
    let badge_w = if badge_text.as_str().is_empty() {
        0.0
    } else {
        p.measure(badge_text.as_str(), ty::CAPTION, true) + 22.0
    };
    let title_w = p.measure(notice.title.as_str(), ty::LABEL, false);
    let sub_w = p.measure(notice.subtitle.as_str(), ty::CAPTION, false);
    let text_w = title_w.max(sub_w);
    let card_h = 68.0;
    let card_w = (76.0 + text_w + if badge_w > 0.0 { badge_w + 20.0 } else { 0.0 } + 22.0)
        .clamp(320.0, 520.0);

    let r = achievement_toast_rect(
        lane,
        p.full_w(),
        p.full_h(),
        sheet_w,
        card_w,
        card_h,
        notice.position,
        v.ach_toast_level,
        v.motion(),
        other_top_toast,
    );

    let level = v.ach_toast_level.clamp(0.0, 1.0);
    let accent = if notice.tier.is_rare() {
        ACH_GOLD
    } else {
        ACH_EMERALD
    };
    p.set_opacity(level);
    p.glass(r, ACH_GRAPHITE, [14.0; 4], vd::SHEEN_MAX);
    p.border(r, faded(accent, 0.55), 1.0, 14.0, None);
    sheen_line(p, Rect::new(r.x + 14.0, r.y, r.w - 28.0, 1.0), 0.42);

    // Left vertical accent bar (gold for Gold/Mythic, emerald for Bronze/Silver).
    let bar = Rect::new(r.x + 7.0, r.y + 10.0, 4.0, r.h - 20.0);
    if notice.tier.is_rare() {
        p.gradient(bar, [ACH_GOLD_LIGHT, ACH_GOLD, ACH_GOLD_DEEP], 180.0, 2.0);
    } else {
        p.rect(bar, ACH_EMERALD, 2.0);
    }

    // Procedural SDF trophy medallion.
    draw_trophy_emblem(
        p,
        r.x + 39.0,
        r.y + r.h * 0.5,
        19.0,
        notice.tier,
        !notice.progress_only,
        false,
    );

    // Achievement title + unlock subtitle (clipped cleanly before badge).
    let text_x = r.x + 70.0;
    let text_right = if badge_w > 0.0 {
        r.right() - badge_w - 22.0
    } else {
        r.right() - 18.0
    };
    p.push_clip(Rect::new(text_x, r.y + 4.0, (text_right - text_x).max(0.0), r.h - 8.0));
    p.text(
        notice.title.as_str(),
        text_x,
        r.y + 30.0,
        ty::LABEL,
        vd::TEXT_PRIMARY,
        false,
    );
    p.text(
        notice.subtitle.as_str(),
        text_x,
        r.y + 51.0,
        ty::CAPTION,
        if notice.tier.is_rare() { ACH_GOLD_LIGHT } else { vd::TEXT_SECONDARY },
        false,
    );
    p.pop_clip();

    // Right Gamerscore / Mythic pill badge.
    if badge_w > 0.0 {
        let badge_r = Rect::new(r.right() - badge_w - 14.0, r.y + (r.h - 28.0) * 0.5, badge_w, 28.0);
        p.rect(badge_r, faded(vd::SURFACE_VOID, 0.90), vd::RADIUS_PILL);
        p.rect(badge_r, faded(accent, 0.14), vd::RADIUS_PILL);
        p.border(badge_r, faded(accent, 0.50), 1.0, vd::RADIUS_PILL, None);
        p.text_center(
            badge_text.as_str(),
            badge_r.x + badge_r.w * 0.5,
            badge_r.y + 19.0,
            ty::CAPTION,
            if notice.tier.is_rare() { ACH_GOLD_LIGHT } else { vd::TEXT_PRIMARY },
        );
    }

    p.set_opacity(1.0);
}

fn achievements_tab(
    p: &mut Painter,
    v: &View,
    achievements: Option<&AchievementsSnapshot>,
    sheet: Rect,
    x: f32,
    right: f32,
    full_menu_y: f32,
) {
    let default_snap = AchievementsSnapshot::default();
    let ach = achievements.unwrap_or(&default_snap);
    let inner = right - x;
    let card_x = x - 12.0;
    let card_w = inner + 24.0;

    // 1. Summary header card (+ optional external-mod coexistence pill).
    let has_ext = !ach.external_mod.as_str().is_empty();
    let summary_h = if has_ext { 92.0 } else { 66.0 };
    let summary_r = Rect::new(card_x, ROWS_TOP, card_w, summary_h);
    p.rect(summary_r, faded(vd::SURFACE_BASE, 0.88), vd::RADIUS_M);
    p.border(summary_r, vd::BORDER_HAIRLINE, 1.0, vd::RADIUS_M, None);

    let count_line = Line::<48>::format(format_args!(
        "{} / {} Unlocked",
        ach.unlocked_base, ach.total_base
    ));
    let gs_line = Line::<48>::format(format_args!(
        "{} / {} G",
        ach.earned_gamerscore, ach.total_gamerscore
    ));
    p.text(count_line.as_str(), x, ROWS_TOP + 28.0, ty::LABEL, vd::TEXT_PRIMARY, true);
    p.text_right(gs_line.as_str(), right, ROWS_TOP + 28.0, ty::LABEL, ACH_GOLD_LIGHT, true);

    // Overall progress bar.
    let bar_y = ROWS_TOP + 42.0;
    let bar_r = Rect::new(x, bar_y, inner, 8.0);
    p.rect(bar_r, vd::SURFACE_VOID, 4.0);
    let frac = if ach.total_base > 0 {
        (f32::from(ach.unlocked_base) / f32::from(ach.total_base)).clamp(0.0, 1.0)
    } else {
        0.0
    };
    if frac > 0.001 {
        let fill_w = (inner * frac).max(8.0);
        p.gradient(
            Rect::new(x, bar_y, fill_w, 8.0),
            [ACH_EMERALD, ACH_GOLD, ACH_GOLD_LIGHT],
            90.0,
            4.0,
        );
    }

    if has_ext {
        let pill_r = Rect::new(x, ROWS_TOP + 58.0, inner, 24.0);
        p.rect(pill_r, faded(vd::STATUS_WARNING, 0.14), vd::RADIUS_PILL);
        p.border(pill_r, faded(vd::STATUS_WARNING, 0.45), 1.0, vd::RADIUS_PILL, None);
        let note = match ach.settings.toasts {
            AchievementToastsMode::Auto => Line::<96>::format(format_args!(
                "External mod active ({}) — Dukkan toasts paused (Auto)",
                ach.external_mod.as_str()
            )),
            AchievementToastsMode::On => Line::<96>::format(format_args!(
                "External mod active ({}) — Dukkan toasts forced On",
                ach.external_mod.as_str()
            )),
            AchievementToastsMode::Off => Line::<96>::format(format_args!(
                "External mod active ({}) — Dukkan toasts Off",
                ach.external_mod.as_str()
            )),
        };
        p.push_clip(pill_r);
        p.text(
            note.as_str(),
            pill_r.x + 12.0,
            pill_r.y + 16.0,
            ty::OVERLINE,
            vd::STATUS_WARNING,
            false,
        );
        p.pop_clip();
    }

    // 2. Filter chips row (focus slot 0).
    let filter_y = summary_r.bottom() + 10.0;
    let filter_h = 34.0;
    let chip_gap = 8.0;
    let chip_w = (card_w - chip_gap * 2.0) / 3.0;
    let filter_ring = v.sheet_open && v.focus_visible && v.focus == 0;
    if filter_ring {
        focus_frame(p, Rect::new(card_x - 3.0, filter_y - 3.0, card_w + 6.0, filter_h + 6.0), v.locale.is_rtl());
    }
    let filter_specs = [
        (AchievementFilter::All, ach.rows().len(), node::ACH_FILTER_ALL),
        (AchievementFilter::Unlocked, ach.unlocked_count(), node::ACH_FILTER_UNLOCKED),
        (AchievementFilter::Locked, ach.locked_count(), node::ACH_FILTER_LOCKED),
    ];
    for (i, (filt, cnt, hit_node)) in filter_specs.iter().enumerate() {
        let cr = Rect::new(card_x + (chip_w + chip_gap) * i as f32, filter_y, chip_w, filter_h);
        let active = v.ach_filter == *filt;
        let bg = if active {
            vd::SURFACE_HOVER
        } else {
            faded(vd::SURFACE_BASE, 0.85)
        };
        let border = if active {
            vd::ACCENT_CYAN
        } else {
            vd::BORDER_HAIRLINE
        };
        p.rect(cr, bg, vd::RADIUS_PILL);
        p.border(cr, border, 1.0, vd::RADIUS_PILL, None);
        let lbl = Line::<32>::format(format_args!("{} ({cnt})", filt.label()));
        p.text_center(
            lbl.as_str(),
            cr.x + cr.w * 0.5,
            cr.y + 22.0,
            ty::CAPTION,
            if active { vd::TEXT_PRIMARY } else { vd::TEXT_SECONDARY },
        );
        p.hit(*hit_node, Part::Button, cr);
    }

    // 3. Settings & Test Strip pinned above footer buttons.
    let strip_h = 112.0;
    let strip_y = full_menu_y - GAP - strip_h;
    let strip_r = Rect::new(card_x, strip_y, card_w, strip_h);
    p.rect(strip_r, faded(vd::SURFACE_BASE, 0.88), vd::RADIUS_M);
    p.border(strip_r, vd::BORDER_HAIRLINE, 1.0, vd::RADIUS_M, None);

    let filtered_count = ach.filtered_count(v.ach_filter);
    let ctrl_base = 1 + filtered_count;
    let pad_in = 10.0;
    let col_gap = 8.0;
    let row_gap = 8.0;
    let cell_w = (strip_r.w - pad_in * 2.0 - col_gap * 2.0) / 3.0;
    let cell_h = (strip_r.h - pad_in * 2.0 - row_gap) / 2.0;
    let cfg = ach.settings;

    let ctrl_labels = [
        (
            "TOASTS",
            Line::<24>::format(format_args!("{}", cfg.toasts.label())),
            node::ACH_CTRL_TOASTS,
            false,
            false,
        ),
        (
            "SOUND",
            Line::<24>::format(format_args!("{}", if cfg.sound { "On" } else { "Off" })),
            node::ACH_CTRL_SOUND,
            false,
            false,
        ),
        (
            "VOLUME",
            Line::<24>::format(format_args!("{}%", cfg.volume)),
            node::ACH_CTRL_VOLUME,
            true,
            false,
        ),
        (
            "POSITION",
            Line::<24>::format(format_args!("{}", cfg.position.short_label())),
            node::ACH_CTRL_POSITION,
            false,
            false,
        ),
        (
            "SECRETS",
            Line::<24>::format(format_args!("{}", if cfg.hide_secrets { "Hidden" } else { "Shown" })),
            node::ACH_CTRL_SECRETS,
            false,
            false,
        ),
        (
            "PREVIEW",
            Line::<24>::format(format_args!("Test Toast")),
            node::ACH_CTRL_TEST_TOAST,
            false,
            true,
        ),
    ];

    for (i, (k, val, hit_node, is_stepper, is_action)) in ctrl_labels.iter().enumerate() {
        let col = i % 3;
        let row = i / 3;
        let cr = Rect::new(
            strip_r.x + pad_in + (cell_w + col_gap) * col as f32,
            strip_r.y + pad_in + (cell_h + row_gap) * row as f32,
            cell_w,
            cell_h,
        );
        let focused = v.sheet_open && v.focus_visible && v.focus == ctrl_base + i;
        if focused {
            focus_frame(p, cr, v.locale.is_rtl());
        } else if *is_action {
            p.rect(cr, faded(ACH_GOLD, 0.16), vd::RADIUS_M);
            p.border(cr, faded(ACH_GOLD, 0.55), 1.0, vd::RADIUS_M, None);
        } else {
            p.rect(cr, faded(vd::SURFACE_RAISED, 0.90), vd::RADIUS_M);
            p.border(cr, vd::BORDER_HAIRLINE, 1.0, vd::RADIUS_M, None);
        }
        p.push_clip(cr);
        if *is_action {
            p.text_center(
                val.as_str(),
                cr.x + cr.w * 0.5,
                cr.y + cr.h * 0.5 + 5.0,
                ty::CAPTION,
                ACH_GOLD_LIGHT,
            );
        } else {
            p.text(k, cr.x + 10.0, cr.y + 14.0, ty::OVERLINE, vd::TEXT_TERTIARY, false);
            p.text(val.as_str(), cr.x + 10.0, cr.y + 33.0, ty::CAPTION, vd::TEXT_PRIMARY, true);
        }
        p.pop_clip();
        if *is_stepper {
            p.hit_stepper(*hit_node, cr, cr.x + cr.w * 0.5);
        } else {
            p.hit(*hit_node, Part::Button, cr);
        }
    }

    // 4. Scrollable achievements list viewport.
    let list_top = filter_y + filter_h + 10.0;
    let list_h = (strip_y - 10.0 - list_top).max(ACH_ROW_H);
    let list_clip = Rect::new(sheet.x, list_top, sheet.w, list_h);
    p.push_clip(list_clip);

    if filtered_count == 0 {
        let empty = match v.ach_filter {
            AchievementFilter::Unlocked => "No achievements unlocked yet.",
            AchievementFilter::Locked => "All achievements unlocked!",
            AchievementFilter::All => "No achievements recorded for this title.",
        };
        p.text_center(
            empty,
            sheet.x + sheet.w * 0.5,
            list_top + list_h * 0.45,
            ty::LABEL,
            vd::TEXT_SECONDARY,
        );
    } else {
        let content_h = filtered_count as f32 * ACH_ROW_H - 6.0;
        let max_scroll = (content_h - list_h).max(0.0);
        let mut scroll = v.ach_scroll_px.clamp(0.0, max_scroll);
        if v.focus_visible && !v.ach_scroll_manual && v.focus >= 1 && v.focus <= filtered_count {
            let fy = (v.focus - 1) as f32 * ACH_ROW_H;
            if fy < scroll {
                scroll = fy;
            } else if fy + ACH_ROW_H - 6.0 > scroll + list_h {
                scroll = (fy + ACH_ROW_H - 6.0 - list_h).clamp(0.0, max_scroll);
            }
        }

        let mut visible_idx = 0usize;
        for row in ach.rows() {
            if !AchievementsSnapshot::matches_filter(row, v.ach_filter) {
                continue;
            }
            let row_idx = visible_idx;
            visible_idx += 1;
            let y = list_top + row_idx as f32 * ACH_ROW_H - scroll;
            if y + ACH_ROW_H < list_top || y > list_top + list_h {
                continue;
            }
            paint_achievement_row(
                p,
                v,
                row,
                row_idx,
                Rect::new(card_x, y, card_w - 6.0, ACH_ROW_H - 6.0),
                cfg.hide_secrets,
            );
        }

        // Thin scrollbar indicator on the right edge when content overflows.
        if max_scroll > 1.0 {
            let track = Rect::new(card_x + card_w - 3.0, list_top + 2.0, 3.0, list_h - 4.0);
            p.rect(track, faded(vd::BORDER_HAIRLINE, 0.5), 1.5);
            let thumb_h = (track.h * (list_h / content_h)).clamp(24.0, track.h);
            let thumb_y = track.y + (track.h - thumb_h) * (scroll / max_scroll);
            p.rect(Rect::new(track.x, thumb_y, track.w, thumb_h), vd::BORDER_CONTROL, 1.5);
        }
    }

    p.pop_clip();
}

fn paint_achievement_row(
    p: &mut Painter,
    v: &View,
    row: &AchievementRowView,
    row_idx: usize,
    r: Rect,
    hide_secrets: bool,
) {
    let focused = v.sheet_open && v.focus_visible && v.focus == 1 + row_idx;
    if focused {
        focus_frame(p, r, v.locale.is_rtl());
    } else {
        p.rect(
            r,
            if row.unlocked() {
                faded(vd::SURFACE_RAISED, 0.85)
            } else {
                faded(vd::SURFACE_BASE, 0.72)
            },
            vd::RADIUS_M,
        );
        p.border(
            r,
            if row.unlocked() {
                faded(tier_accent(row.tier), 0.30)
            } else {
                faded(vd::BORDER_HAIRLINE, 0.65)
            },
            1.0,
            vd::RADIUS_M,
            None,
        );
    }

    let masked = row.masked(hide_secrets);
    draw_trophy_emblem(
        p,
        r.x + 26.0,
        r.y + r.h * 0.5,
        16.0,
        row.tier,
        row.unlocked(),
        masked,
    );

    let right_col_w = 88.0;
    let text_x = r.x + 52.0;
    let text_w = (r.w - 52.0 - right_col_w - 10.0).max(40.0);

    p.push_clip(Rect::new(text_x, r.y + 2.0, text_w, r.h - 4.0));
    let title = if masked {
        "Secret Achievement"
    } else {
        row.title.as_str()
    };
    p.text(
        title,
        text_x,
        r.y + 23.0,
        ty::LABEL,
        if row.unlocked() { vd::TEXT_PRIMARY } else { vd::TEXT_SECONDARY },
        false,
    );

    if masked {
        p.text(
            "Continue playing to unlock this secret achievement.",
            text_x,
            r.y + 44.0,
            ty::CAPTION,
            vd::TEXT_TERTIARY,
            false,
        );
    } else if !row.unlocked() && row.max_value > 1 {
        let cur = row.current_value();
        let prog = Line::<48>::format(format_args!(
            "{cur} / {} · {}%",
            row.max_value, row.percent
        ));
        let bar_w = (text_w * 0.44).clamp(60.0, 130.0);
        let bar_y = r.y + 38.0;
        p.rect(Rect::new(text_x, bar_y, bar_w, 6.0), vd::SURFACE_VOID, 3.0);
        if row.percent > 0 {
            let fill = (bar_w * (f32::from(row.percent) / 100.0)).max(6.0);
            p.rect(Rect::new(text_x, bar_y, fill, 6.0), tier_accent(row.tier), 3.0);
        }
        p.text(
            prog.as_str(),
            text_x + bar_w + 10.0,
            r.y + 45.0,
            ty::CAPTION,
            vd::TEXT_TERTIARY,
            true,
        );
    } else {
        p.text(
            row.description.as_str(),
            text_x,
            r.y + 44.0,
            ty::CAPTION,
            vd::TEXT_TERTIARY,
            false,
        );
    }
    p.pop_clip();

    // Right column: Gamerscore + local unlock date / Imported / Locked.
    let badge = if row.tier == AchievementTier::Mythic && row.gamerscore == 0 {
        Line::<16>::format(format_args!("MYTHIC"))
    } else if row.gamerscore > 0 {
        Line::<16>::format(format_args!("{}G", row.gamerscore))
    } else {
        Line::<16>::new()
    };
    if !badge.as_str().is_empty() {
        p.text_right(
            badge.as_str(),
            r.right() - 12.0,
            r.y + 23.0,
            ty::CAPTION,
            if row.unlocked() {
                tier_accent(row.tier)
            } else {
                vd::TEXT_TERTIARY
            },
            true,
        );
    }
    let status = if row.unlocked() {
        if row.unlocked_date.as_str().is_empty() {
            Line::<24>::format(format_args!("Unlocked"))
        } else {
            row.unlocked_date
        }
    } else if row.percent > 0 {
        Line::<24>::format(format_args!("{}%", row.percent))
    } else {
        Line::<24>::format(format_args!("Locked"))
    };
    p.text_right(
        status.as_str(),
        r.right() - 12.0,
        r.y + 44.0,
        ty::OVERLINE,
        if row.unlocked() {
            ACH_EMERALD
        } else {
            vd::TEXT_DISABLED
        },
        true,
    );

    p.hit(node::ACH_ROW_BASE + row_idx as u32, Part::Row, r);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::telemetry::FgHealth;

    #[test]
    fn expanded_hud_displays_unknown_and_measured_gpu_times() {
        use crate::settings::value;
        use crate::shell::OverlayShell;
        use crate::showcase::display_4k;

        assert_eq!(frame_time(None).as_str(), "-");
        assert_eq!(frame_time(Some(7.5)).as_str(), "7.5 ms");

        let boot = Settings::defaults().with(SettingId::PerfHud, value::HUD_EXPANDED);
        let mut v = OverlayShell::new(boot, display_4k(), 0.0).view();
        v.stats = PerfStats {
            samples: 60,
            fps: 120.0,
            low1_fps: 95.0,
            frame_ms: 8.3,
            cpu_ms: 4.2,
            gpu_ms: None,
            jitter_ms: 0.2,
        };
        let (details, len) = hud_details(&v);
        assert!(details[..len].iter().all(|l| !l.as_str().contains("GPU")));
        assert!(details[..len].iter().any(|l| l.as_str().contains("CPU  4.2 ms")));

        v.stats.gpu_ms = Some(7.5);
        let (details, len) = hud_details(&v);
        assert!(details[..len].iter().any(|l| l.as_str().contains("GPU  7.5 ms") && l.as_str().contains("CPU  4.2 ms")));
    }

    #[test]
    fn a_saved_choice_reports_the_actual_apply_timing() {
        let message = |id, when| notice_message(ToastKind::SettingSaved(id, when), None, 0, &Settings::defaults());
        assert_eq!(message(SettingId::Vsync, When::Now).as_str(), "Applied live");
        assert_eq!(message(SettingId::Hdr, When::Start).as_str(), "Saved — restart to apply");
        assert!(message(SettingId::FrameGen, When::Start).as_str().contains("restart the game to start Streamline"));
    }

    #[test]
    fn the_hint_and_banner_copy_is_exact() {
        let chord = Settings::defaults();
        let solo = chord.with(SettingId::PadChord, crate::settings::value::OFF);
        assert_eq!(
            hint_text(&chord).as_str(),
            "Graphics: F10 / Start+Select  ·  Perf HUD: F9"
        );
        assert_eq!(
            hint_text(&solo).as_str(),
            "Graphics: F10  ·  Perf HUD: F9"
        );
        assert_eq!(menu_keys(&chord), "F10 / Start+Select");
        assert_eq!(menu_keys(&solo), "F10");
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
            fg_name: "Skodar",
            reflex_cap_fps: 118,
            ..PerfStatus::default()
        };
        let (l, warn) = fg_line(&st);
        assert_eq!(l.as_str(), "Skodar 2× · Reflex 118 fps cap");
        assert!(!warn);
        let (uncapped, uncapped_warn) = fg_line(&PerfStatus { reflex_cap_fps: 0, ..st });
        assert_eq!((uncapped.as_str(), uncapped_warn), ("Skodar 2×", false));
        for fg in [FgHealth::Paused, FgHealth::Fallback] {
            assert!(fg_line(&PerfStatus { fg, ..st }).1);
        }
        assert!(!fg_line(&PerfStatus { fg: FgHealth::Off, ..st }).1);
        for (fg_name, label) in [("DLSS", "DLSS"), ("XeSS", "XeSS"), ("Skodar", "Skodar"), ("", "FG")] {
            for fg in [FgHealth::Off, FgHealth::Active, FgHealth::Paused, FgHealth::Fallback] {
                let status = PerfStatus { fg_name, fg, ..st };
                let line = fg_line(&status).0;
                if fg != FgHealth::Off {
                    assert!(line.as_str().starts_with(label));
                }
                assert!(!line.as_str().contains("Smooth") && !line.as_str().contains("Uneven"), "{}", line.as_str());
            }
        }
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
    fn the_boot_screen_reads_over_the_slate_boot_backdrop_in_sdr_and_hdr() {
        use crate::prewarm::{COUNT_INK, FILL, HEADING_INK, PERCENT_INK, TRACK};
        let slate = Rgba::hex(0x353643);
        for scene_over_paper in [1.0, 203.0 / 80.0, 203.0 / 300.0] {
            let bg = to_linear(slate).map(|c| c * scene_over_paper);
            for fg in [HEADING_INK, PERCENT_INK, COUNT_INK] {
                let ratio = contrast(blend_linear(fg, bg), bg);
                assert!(ratio >= 4.5, "{fg:?} with the scene at {scene_over_paper:.2}x paper white: {ratio:.2}");
            }
            let ratio = contrast(blend_linear(FILL, bg), blend_linear(TRACK, bg));
            assert!(ratio >= 3.0, "fill over track with the scene at {scene_over_paper:.2}x paper white: {ratio:.2}");
        }
    }

    #[test]
    fn the_gameplay_pill_reads_over_a_thousand_nit_sky() {
        use crate::prewarm::{HEADING_INK, PERCENT_INK, PILL_PLATE};
        assert!(PILL_PLATE.a >= HUD_PLATE.a);
        for paper in [80.0, 150.0, 203.0, 300.0] {
            let sky = [1000.0 / paper; 3];
            let plate = blend_linear(PILL_PLATE, sky);
            for fg in [HEADING_INK, PERCENT_INK] {
                let ratio = contrast(blend_linear(fg, plate), plate);
                assert!(ratio >= 4.5, "{fg:?} at {paper} nit paper white: {ratio:.2}");
            }
        }
    }

    #[test]
    fn hud_paper_white_reads_over_a_thousand_nit_sky() {
        for paper in [80.0, 150.0, 203.0, 300.0] {
            let sky = [1000.0 / paper; 3];
            assert!(contrast(to_linear(WHITE), blend_linear(HUD_PLATE, sky)) >= 4.5);
        }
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
    fn the_fallback_tab_labels_fit_the_narrowest_sheet() {
        use larp_ui::primitives::{FramePacket, OutputSpec};
        use larp_ui::text::TextSystem;
        let mut packet = FramePacket::with_capacity();
        let mut text = TextSystem::new();
        packet.reset(OutputSpec::new(1280, 720, 1), 1);
        let mut p = Painter::new(&mut packet, &mut text);
        let width: f32 = Tab::ALL.iter()
            .map(|tab| p.measure(tab.short_label(), ty::CAPTION, false) + 12.0)
            .sum();
        assert!(width <= SHEET_MIN_W - 2.0 * PAD);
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
    fn f9_hud_shows_base_to_output_fps_split_specs_strip_and_local_bug_toast() {
        use crate::bundle::BundleNotice;
        use crate::line::Line;
        use crate::telemetry::{FgHealth, PerfStats, PerfStatus};

        let mut status = PerfStatus::default();
        status.fg = FgHealth::Active;
        status.fg_factor = 4;
        status.fg_name = "Skodar";
        status.specs = Line::format(format_args!("RTX 5090 | drv 621.01 | v0.7.0 | 3840x2160 | DLSS + Skodar 4x"));

        let stats = PerfStats {
            samples: 60,
            fps: 240.0,
            low1_fps: 200.0,
            frame_ms: 4.16,
            cpu_ms: 3.0,
            gpu_ms: Some(3.5),
            jitter_ms: 0.2,
        };
        let line = rate_line_with_status(&stats, &status);
        assert_eq!(line.as_str(), "60->240 FPS (4x) | 4.2 ms");
        assert_eq!(rate_line_with_status(&stats, &PerfStatus::default()).as_str(), "240 FPS | 4.2 ms");
        assert!(status.specs.as_str().contains("Skodar 4x"), "got: {}", status.specs.as_str());

        let msg = notice_message(
            ToastKind::Bundle(BundleNotice::saved("bug-repro-20261216.zip")),
            None,
            0,
            &Settings::defaults(),
        );
        assert!(msg.as_str().contains("bug-repro-20261216.zip"), "got: {}", msg.as_str());
        assert!(msg.as_str().contains("nothing is uploaded automatically"), "got: {}", msg.as_str());
    }

    fn mini_status(vram_used_gb: f32, vram_total_gb: f32, ram_used_gb: f32) -> PerfStatus {
        PerfStatus { vram_used_gb, vram_total_gb, ram_used_gb, ..PerfStatus::default() }
    }

    fn mini_stats(fps: f32, frame_ms: f32) -> PerfStats {
        PerfStats { samples: 60, fps, frame_ms, ..PerfStats::default() }
    }

    #[test]
    fn the_mini_pill_appends_compact_vram_and_ram_to_the_rate() {
        let generated = PerfStatus { fg: FgHealth::Active, fg_factor: 2, ..mini_status(14.2, 32.0, 18.4) };
        assert_eq!(
            rate_line_with_status(&mini_stats(131.0, 7.6), &generated).as_str(),
            "66->131 FPS (2x) | 7.6 ms | VRAM 14.2/32G | RAM 18.4G"
        );
        assert_eq!(
            rate_line_with_status(&mini_stats(65.0, 15.4), &mini_status(8.4, 11.8, 12.0)).as_str(),
            "65 FPS | 15.4 ms | VRAM 8.4/11.8G | RAM 12.0G"
        );
        assert_eq!(
            rate_line_with_status(&PerfStats::default(), &mini_status(14.2, 32.0, 18.4)).as_str(),
            "-- FPS | -- ms | VRAM 14.2/32G | RAM 18.4G"
        );
        for (total, shown) in [
            (32.0, "32G"),
            (31.96, "32G"),
            (24.04, "24G"),
            (16.0, "16G"),
            (0.97, "1G"),
            (31.4, "31.4G"),
            (23.94, "23.9G"),
            (11.8, "11.8G"),
            (0.5, "0.5G"),
        ] {
            let line = rate_line_with_status(&mini_stats(65.0, 15.4), &mini_status(0.0, total, 0.0));
            assert_eq!(line.as_str(), format!("65 FPS | 15.4 ms | VRAM 0.0/{shown}"), "{total}");
        }
    }

    #[test]
    fn the_mini_pill_leaves_out_vram_and_ram_it_has_no_reading_for() {
        let stats = mini_stats(65.0, 15.4);
        let bare = "65 FPS | 15.4 ms";
        assert_eq!(rate_line_with_status(&stats, &PerfStatus::default()).as_str(), bare);
        for total in [0.0, -1.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert_eq!(rate_line_with_status(&stats, &mini_status(14.2, total, 0.0)).as_str(), bare, "total {total}");
            assert_eq!(
                rate_line_with_status(&stats, &mini_status(14.2, total, 18.4)).as_str(),
                "65 FPS | 15.4 ms | RAM 18.4G",
                "total {total}"
            );
        }
        for used in [-0.1, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert_eq!(rate_line_with_status(&stats, &mini_status(used, 32.0, 0.0)).as_str(), bare, "used {used}");
        }
        for ram in [0.0, -1.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert_eq!(
                rate_line_with_status(&stats, &mini_status(14.2, 32.0, ram)).as_str(),
                "65 FPS | 15.4 ms | VRAM 14.2/32G",
                "ram {ram}"
            );
            assert_eq!(rate_line_with_status(&stats, &mini_status(14.2, 0.0, ram)).as_str(), bare, "ram {ram}");
        }
    }

    #[test]
    fn the_mini_pill_holds_its_widest_line_unclipped_at_1080p_1440p_and_4k() {
        use crate::host::DisplayInfo;
        use crate::settings::value;
        use crate::shell::OverlayShell;
        use crate::showcase::display_4k;
        use larp_ui::primitives::{FramePacket, OutputSpec};
        use larp_ui::text::TextSystem;

        let widest = "240->960 FPS (4x) | 104.2 ms | VRAM 123.4/127.5G | RAM 255.9G";
        let status = PerfStatus { fg: FgHealth::Active, fg_factor: 4, ..mini_status(123.4, 127.5, 255.9) };
        let stats = mini_stats(960.0, 104.2);
        assert_eq!(rate_line_with_status(&stats, &status).as_str(), widest);
        let launch = "66->131 FPS (2x) | 7.6 ms | VRAM 14.2/32G | RAM 18.4G";
        let mut packet = FramePacket::with_capacity();
        let mut text = TextSystem::new();
        for (width, height) in [(1920, 1080), (2560, 1440), (3840, 2160)] {
            let display = DisplayInfo { width, height, ..display_4k() };
            let boot = Settings::defaults().with(SettingId::PerfHud, value::HUD_COMPACT);
            let mut v = OverlayShell::new(boot, display, 0.0).view();
            v.hud_vis = 1.0;
            v.hud_morph = 0.0;
            v.stats = stats;
            v.status = status;
            packet.reset(OutputSpec::new(width, height, 1), 1);
            let mut p = Painter::new(&mut packet, &mut text);
            let line = p.measure(widest, ty::CAPTION, true);
            assert!(line > p.measure(launch, ty::CAPTION, true), "{width}x{height}");
            let r = hud_footprint(&mut p, &v).expect("a shown pill has a footprint");
            assert_eq!(r.w, line + 20.0, "{width}x{height}: the pill is narrower than its line and padding");
            assert_eq!(r.h, HUD_COMPACT_H, "{width}x{height}: the line wrapped");
            assert_eq!((r.x, r.y), (HUD_MARGIN, HUD_MARGIN), "{width}x{height}");
            assert!(r.right() <= p.full_w() - HUD_MARGIN, "{width}x{height}: {} of {}", r.right(), p.full_w());
            overlay(&mut p, &v);
            assert!(p.error().is_none(), "{width}x{height}");
        }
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

    #[test]
    fn f9_hud_respects_hud_corner_and_omits_duplicate_or_zero_vram() {
        use crate::settings::value;
        use crate::shell::OverlayShell;
        use crate::showcase::display_4k;
        use larp_ui::primitives::{FramePacket, OutputSpec};
        use larp_ui::text::TextSystem;

        let mut packet = FramePacket::with_capacity();
        let mut text = TextSystem::new();
        packet.reset(OutputSpec::new(1920, 1080, 1), 1);
        let mut p = Painter::new(&mut packet, &mut text);

        let boot = Settings::defaults().with(SettingId::PerfHud, value::HUD_EXPANDED);
        let mut v = OverlayShell::new(boot, display_4k(), 0.0).view();
        v.hud_vis = 1.0;
        v.hud_morph = 1.0;
        v.stats = mini_stats(120.0, 8.3);
        v.status = PerfStatus {
            vram_used_gb: 8.4,
            vram_total_gb: 16.0,
            ..PerfStatus::default()
        };

        let (details, len) = hud_details(&v);
        assert_eq!(len, 3);
        assert!(details[..len].iter().all(|l| !l.as_str().contains("VRAM")));

        let zero_vram = PerfStatus::default();
        assert!(!rate_line_with_status(&v.stats, &zero_vram).as_str().contains("VRAM"));

        let expected = [
            (0u8, true, true),
            (1u8, false, true),
            (2u8, true, false),
            (3u8, false, false),
        ];
        for (corner, left, top) in expected {
            v.status.hud_corner = corner;
            let r = hud_footprint(&mut p, &v).expect("hud footprint");
            let ex = if left { HUD_MARGIN } else { p.full_w() - HUD_MARGIN - r.w };
            let ey = if top { HUD_MARGIN } else { p.full_h() - HUD_MARGIN - r.h };
            assert!((r.x - ex).abs() < 1e-3, "corner {corner}: x {} vs {ex}", r.x);
            assert!((r.y - ey).abs() < 1e-3, "corner {corner}: y {} vs {ey}", r.y);
        }
    }

    #[test]
    fn arabic_locale_strings_and_reduce_motion_are_wired_for_hud_and_toasts() {
        use crate::bundle::BundleNotice;

        let st = PerfStatus {
            fg: FgHealth::Off,
            fg_factor: 2,
            fg_name: "DLSS",
            reflex_cap_fps: 120,
            ..PerfStatus::default()
        };
        assert!(fg_line_for(&st, UiLocale::Ar).0.as_str().contains("توليد الإطارات متوقف"));
        assert!(fg_line_for(&PerfStatus { fg: FgHealth::Paused, ..st }, UiLocale::Ar).0.as_str().contains("متوقف مؤقتاً"));
        assert!(fg_line_for(&PerfStatus { fg: FgHealth::Fallback, ..st }, UiLocale::Ar).0.as_str().contains("عاد إلى 1×"));

        let s = Settings::defaults();
        assert_eq!(notice_message_for(ToastKind::Undone, None, 0, &s, UiLocale::Ar).as_str(), "تم التراجع عن الإصلاح التلقائي");
        assert!(notice_message_for(ToastKind::Bundle(BundleNotice::saved("r.zip")), None, 0, &s, UiLocale::Ar).as_str().contains("حُفظت"));

        let lane = ToastLane { center: 960.0, avoid: None };
        let still_hidden = toast_rect(lane, 300.0, 0.0, 0.0);
        let still_shown = toast_rect(lane, 300.0, 1.0, 0.0);
        assert_eq!(still_hidden.y, still_shown.y);
    }

    #[test]
    fn rtl_rate_badge_advances_right_without_zero_width() {
        use crate::shell::OverlayShell;
        use crate::showcase::display_4k;
        use larp_ui::primitives::{FramePacket, OutputSpec};
        use larp_ui::text::TextSystem;

        let mut packet = FramePacket::with_capacity();
        let mut text = TextSystem::new();
        packet.reset(OutputSpec::new(1920, 1080, 1), 1);
        let mut p = Painter::new(&mut packet, &mut text);

        let mut v = OverlayShell::new(Settings::defaults(), display_4k(), 0.0).view();
        v.locale = UiLocale::Ar;
        v.stats = mini_stats(90.0, 11.1);
        let left = 24.0;
        let right_edge = rate_badge_rtl(&mut p, &v, left, 144.0);
        assert!(right_edge > left, "rate_badge_rtl should advance past left edge");
        assert!(!include_str!("paint.rs").contains(concat!("LMB", " toasts")));
    }
}

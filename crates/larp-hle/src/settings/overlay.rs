use larp_game::settings::When;
use larp_ingame_ui::settings::value;
use larp_ingame_ui::{BundleNotice, DisplayInfo, HostError, OverlayHost, SettingId, Settings, ToastKind, When as Takes};

use larp_ingame_ui::host::LockReason;

use super::lmb_config::{self, LmbDocument};
use super::{Opt, Pick, State, extra, menu, share, state};

enum Link {
    Opt { key: &'static str, picks: &'static [&'static str] },
    Kept { key: &'static str, var: Option<&'static str>, values: &'static [&'static str], takes: Takes },
    Upscaler,
    RayReconstruction,
    MotionBlur,
    MenuStyle,
    KbmEnabled,
    KeyboardDriving,
}

const UPSCALERS: [&str; 5] = ["dlss", "fsr", "xess", "off", "dlss-rr"];
const DLSS: &str = "dlss";
const DLSS_RR: &str = "dlss-rr";
const UPSCALER: &str = "upscaler";
const PAD_CHORD: &str = "overlay_pad_chord";
const DLSS_PRESET: &str = "dlss_preset";
const MOTION_BLUR: &str = "motion_blur";
const MOTION_BLUR_SCALE: &str = "motion_blur_scale";
const BLUR_STEPS: [&str; 7] = ["off", "0.25", "0.5", "0.75", "1", "1.5", "2"];
const HDR_BRIGHTNESS: &str = "hdr_brightness";
const HDR_BRIGHTNESS_STEPS: [&str; 31] = [
    "0.50", "0.55", "0.60", "0.65", "0.70", "0.75", "0.80", "0.85", "0.90", "0.95", "1.00", "1.05", "1.10", "1.15", "1.20",
    "1.25", "1.30", "1.35", "1.40", "1.45", "1.50", "1.55", "1.60", "1.65", "1.70", "1.75", "1.80", "1.85", "1.90", "1.95",
    "2.00",
];
const SHARPEN_MODES: [&str; 2] = ["nis", "cas"];

fn link(id: SettingId) -> Link {
    match id {
        SettingId::Upscaler => Link::Upscaler,
        SettingId::RayReconstruction => Link::RayReconstruction,
        SettingId::DlssPreset => Link::Kept {
            key: DLSS_PRESET,
            var: Some("LARP_DLSS_PRESET"),
            values: &["", "j", "k", "l", "m"],
            takes: Takes::Reset,
        },
        SettingId::RrMode => Link::Opt {
            key: "rr_mode",
            picks: &["", "native", "quality", "balanced", "performance", "ultra performance"],
        },
        SettingId::UpscaleQuality => {
            Link::Opt { key: "upscaler_mode", picks: &["performance", "balanced", "quality", "native"] }
        }
        SettingId::FrameGen => {
            Link::Opt { key: "frame_generation", picks: &["off", "2x", "3x", "4x", "5x", "6x"] }
        }
        SettingId::StreamlineFg => Link::Kept {
            key: "fg_backend",
            var: Some("LARP_FG_BACKEND"),
            values: &["", "streamline"],
            takes: Takes::Start,
        },
        SettingId::Reflex => Link::Opt { key: "reflex", picks: &["off", "on", "boost"] },
        SettingId::Refresh => Link::Opt { key: "frame_rate", picks: &["unlimited", "30", "60", "120", "240"] },
        SettingId::TextureDetail => {
            Link::Opt { key: "texture_detail", picks: &["full", "1 level down", "2 levels down"] }
        }
        SettingId::MotionBlur => Link::MotionBlur,
        SettingId::HdrPeak => Link::Opt {
            key: "hdr_peak_nits",
            picks: &[
                "400", "500", "600", "700", "800", "900", "1000", "1100", "1200", "1300", "1400", "1500",
                "1600", "1700", "1800", "1900", "2000", "2100", "2200", "2300", "2400", "2500", "2600", "2700",
                "2800", "2900", "3000", "3100", "3200", "3300", "3400", "3500", "3600", "3700", "3800", "3900",
                "4000", "4100", "4200", "4300", "4400", "4500", "4600", "4700", "4800", "4900", "5000", "5100",
                "5200", "5300", "5400", "5500", "5600", "5700", "5800", "5900", "6000", "6100", "6200", "6300",
                "6400", "6500", "6600", "6700", "6800", "6900", "7000", "7100", "7200", "7300", "7400", "7500",
                "7600", "7700", "7800", "7900", "8000", "8100", "8200", "8300", "8400", "8500", "8600", "8700",
                "8800", "8900", "9000", "9100", "9200", "9300", "9400", "9500", "9600", "9700", "9800", "9900",
                "10000",
            ],
        },
        SettingId::Sharpening => Link::Opt {
            key: "upscaler_sharpening",
            picks: &["off", "0.1", "0.2", "0.3", "0.4", "0.5", "0.6", "0.7", "0.8", "0.9", "1"],
        },
        SettingId::RtQuality => {
            Link::Kept { key: "rt_ultra", var: Some("LARP_RT_ULTRA"), values: &["", "crisp", "max", "auto"], takes: Takes::Start }
        }
        SettingId::Hdr => Link::Kept { key: "hdr", var: Some("LARP_HDR"), values: &["", "1"], takes: Takes::Start },
        SettingId::Prompts => Link::Kept {
            key: "prompts",
            var: Some("LARP_PROMPTS"),
            values: &["", "xbox", "playstation", "keys", "steam"],
            takes: Takes::Now,
        },
        SettingId::PerfHud => {
            Link::Kept { key: "overlay_hud", var: None, values: &["off", "compact", "expanded"], takes: Takes::Now }
        }
        SettingId::ReduceMotion => {
            Link::Kept { key: "overlay_reduce_motion", var: None, values: &["", "1"], takes: Takes::Now }
        }
        SettingId::BootHint => Link::Kept { key: "overlay_hint", var: None, values: &["0", ""], takes: Takes::Now },
        SettingId::MenuStyle => Link::MenuStyle,
        SettingId::PadChord => Link::Kept {
            key: PAD_CHORD,
            var: Some("LARP_OVERLAY_PAD_CHORD"),
            values: &["0", "1"],
            takes: Takes::Now,
        },
        SettingId::FrameWarp => Link::Kept {
            key: "frame_warp",
            var: Some("LARP_FRAME_WARP"),
            values: &["", "on"],
            takes: Takes::Start,
        },
        SettingId::DlssNr => Link::Kept {
            key: "dlss_nr",
            var: Some("LARP_DLSS_NR"),
            values: &["", "1"],
            takes: Takes::Start,
        },
        SettingId::HdrPaperWhite => Link::Opt {
            key: "hdr_game_nits",
            picks: &["80", "100", "120", "150", "180", "200", "220", "250", "300", "350", "400", "450", "500"],
        },
        SettingId::KbmEnabled => Link::KbmEnabled,
        SettingId::KeyboardDriving => Link::KeyboardDriving,
        SettingId::HeatHaze => Link::Kept { key: "heatwave", var: None, values: &["0", "1"], takes: Takes::Start },
        SettingId::DepthOfField => Link::Kept { key: "depth_of_field", var: Some("LARP_DOF"), values: &["off", "on"], takes: Takes::Now },
        SettingId::Vignette => Link::Kept { key: "vignette", var: Some("LARP_VIGNETTE"), values: &["0", "1"], takes: Takes::Start },
        SettingId::Resolution => Link::Opt {
            key: "resolution",
            picks: &["", "5120x2160", "3840x2160", "5120x1440", "3840x1600", "3440x1440", "2560x1440", "2560x1080", "1920x1080", "1664x936", "1280x720"],
        },
        SettingId::Vsync => Link::Kept { key: "vsync", var: Some("LARP_VSYNC"), values: &["0", "1"], takes: Takes::Now },
        SettingId::RtGiUltra => Link::Kept { key: "rt_gi_ultra", var: Some("LARP_RT_GI_ULTRA"), values: &["0", "1"], takes: Takes::Start },
        SettingId::ControlPreset => Link::Kept { key: "preset", var: None, values: &["default", "vodka", "classic"], takes: Takes::Now },
        SettingId::FirstPerson => Link::Opt { key: "first_person", picks: &["off", "on"] },
        SettingId::TouchpadMap => Link::Kept { key: "ds_touchpad_map", var: Some("LARP_DS_TOUCHPAD_MAP"), values: &["0", "1"], takes: Takes::Now },
        SettingId::PadFirstPerson => Link::Kept {
            key: "pad_first_person", var: Some("LARP_PAD_FIRST_PERSON"), values: &["off", "stick_clicks", "steam_grip"], takes: Takes::Now,
        },
        SettingId::WindowMode => Link::Kept {
            key: "display_mode", var: Some("LARP_DISPLAY_MODE"), values: &["borderless", "fullscreen", "windowed"], takes: Takes::Now,
        },
        SettingId::HdrBrightness => Link::Kept {
            key: HDR_BRIGHTNESS, var: Some("LARP_HDR_BRIGHTNESS"), values: &HDR_BRIGHTNESS_STEPS, takes: Takes::Now,
        },
        SettingId::SharpenMode => Link::Kept {
            key: "sharpen_mode", var: Some("LARP_SHARPEN_MODE"), values: &SHARPEN_MODES, takes: Takes::Now,
        },
        SettingId::DsTriggers => Link::Kept { key: "ds_triggers", var: Some("LARP_DS_TRIGGERS"), values: &["0", "1"], takes: Takes::Now },
        SettingId::DsHaptics => Link::Kept { key: "ds_haptics", var: Some("LARP_DS_HAPTICS"), values: &["0", "1"], takes: Takes::Now },
        SettingId::Language => Link::Kept { key: "language", var: Some("LARP_LANGUAGE"), values: &["en", "ar"], takes: Takes::Now },
    }
}

fn takes(when: When) -> Takes {
    match when {
        When::Now => Takes::Now,
        When::Reset => Takes::Reset,
        When::Start(_) => Takes::Start,
    }
}

fn opt(s: &State, key: &str) -> Result<usize, HostError> {
    s.opts.iter().position(|o| o.def.key == key).ok_or(HostError::Unavailable)
}

fn pick_of(s: &State, o: usize, text: Option<&str>) -> Result<Pick, HostError> {
    match text {
        None => Ok(None),
        Some(t) => s.opts[o].def.choices.iter().position(|c| c.text == t).map(Some).ok_or(HostError::Unavailable),
    }
}

fn chosen(o: &Opt) -> Option<&str> {
    match &o.env {
        Some((text, number)) => o.def.choices.iter().find(|c| c.value == *number).map_or(Some(text.trim()), |c| Some(c.text)),
        None => o.wanted.map(|i| o.def.choices[i].text),
    }
}

fn effective(o: &Opt) -> Option<&str> {
    chosen(o)
        .or_else(|| o.title.and_then(|v| o.def.choices.iter().find(|c| c.value == v)).map(|c| c.text))
        .or_else(|| o.def.target.layer_default())
}

fn set_pick(s: &mut State, o: usize, text: Option<&str>) -> Result<Takes, HostError> {
    if menu::opt_lock(s, o).is_some() {
        return Err(HostError::Rejected);
    }
    let pick = pick_of(s, o, text)?;
    if s.opts[o].env.is_none() && s.opts[o].wanted == pick {
        return Ok(takes(s.opts[o].when(s.live)));
    }
    Ok(takes(menu::apply_pick(s, o, pick)))
}

fn upscaler_text(_s: &State, v: u8) -> Result<&'static str, HostError> {
    match UPSCALERS.get(usize::from(v)) {
        Some(t) => Ok(*t),
        None => Err(HostError::Rejected),
    }
}

fn rr_text(s: &State, v: u8) -> Result<Option<&'static str>, HostError> {
    let o = opt(s, UPSCALER)?;
    let now = chosen(&s.opts[o]);
    let dlss = matches!(now, Some(DLSS | DLSS_RR));
    match (v, now) {
        (value::OFF, Some(DLSS_RR)) => Ok(Some(DLSS)),
        (value::OFF, _) => Ok(None),
        (value::ON, None) => Ok(Some(DLSS_RR)),
        (value::ON, _) if dlss => Ok(Some(DLSS_RR)),
        _ => Err(HostError::Rejected),
    }
}

fn blur_choice(v: usize) -> Option<(&'static str, Option<&'static str>)> {
    BLUR_STEPS.get(v).map(|&step| if step == "off" { ("off", None) } else { ("on", Some(step)) })
}

fn apply_blur(s: &mut State, v: u8) -> Result<Takes, HostError> {
    let (enabled, scale) = blur_choice(usize::from(v)).ok_or(HostError::Rejected)?;
    let blur = opt(s, MOTION_BLUR)?;
    let strength = opt(s, MOTION_BLUR_SCALE)?;
    if fixed(s, SettingId::MotionBlur) {
        return Err(HostError::Rejected);
    }

    // Resolve both picks before changing either. Off retains the saved strength.
    let enabled = pick_of(s, blur, Some(enabled))?;
    if let Some(scale) = scale {
        let scale = pick_of(s, strength, Some(scale))?;
        if s.opts[strength].env.is_some() || s.opts[strength].wanted != scale {
            menu::apply_pick(s, strength, scale);
        }
    }
    if s.opts[blur].env.is_some() || s.opts[blur].wanted != enabled {
        menu::apply_pick(s, blur, enabled);
    }
    Ok(takes(s.opts[blur].when(s.live)))
}

fn shown_blur(s: &State) -> Option<u8> {
    let blur = &s.opts[opt(s, MOTION_BLUR).ok()?];
    let enabled = chosen(blur).map_or_else(
        || blur.title.is_none_or(|v| v != 0.0),
        |text| text.eq_ignore_ascii_case("on"),
    );
    if !enabled {
        return Some(value::OFF);
    }
    let strength = &s.opts[opt(s, MOTION_BLUR_SCALE).ok()?];
    let scale = match chosen(strength) {
        Some(text) => text.parse::<f64>().ok()?,
        None => strength.title.unwrap_or(1.0),
    };
    BLUR_STEPS[1..].iter()
        .position(|text| text.parse::<f64>().is_ok_and(|step| (step - scale).abs() < 0.001))
        .map(|i| i as u8 + 1)
}

fn apply(s: &mut State, id: SettingId, v: u8) -> Result<Takes, HostError> {
    if fixed(s, id) {
        return Err(HostError::Rejected);
    }
    match link(id) {
        Link::Opt { key, picks } => {
            let o = opt(s, key)?;
            let text = *picks.get(usize::from(v)).ok_or(HostError::Rejected)?;
            set_pick(s, o, Some(text).filter(|t| !t.is_empty()))
        }
        Link::MotionBlur => apply_blur(s, v),
        Link::Upscaler => {
            let o = opt(s, UPSCALER)?;
            let text = upscaler_text(s, v)?;
            set_pick(s, o, Some(text))
        }
        Link::RayReconstruction => {
            let o = opt(s, UPSCALER)?;
            match rr_text(s, v)? {
                Some(text) => set_pick(s, o, Some(text)),
                None => Ok(takes(s.opts[o].when(s.live))),
            }
        }
        Link::Kept { key, values, takes, .. } => {
            let kept = values.get(usize::from(v)).ok_or(HostError::Rejected)?;
            match id {
                SettingId::WindowMode => {
                    if !larp_gpu::set_borderless(matches!(v, 0 | 1)) {
                        s.menu.edited.insert(key);
                        return Ok(Takes::Start);
                    }
                }
                SettingId::PerfHud => {
                    larp_gpu::overlay::ingame::set_hud_mode(v);
                    if larp_gpu::overlay::ingame::classic() {
                        larp_gpu::overlay::perf::set_size(larp_gpu::overlay::perf::Size::of(u32::from(v)));
                    }
                }
                SettingId::Vsync => larp_gpu::set_vsync(v == value::ON),
                SettingId::DlssPreset => larp_gpu::dlss::set_sr_preset(kept),
                SettingId::ControlPreset => {
                    use crate::modules::gameinput::mouse::{Profile, set_profile};
                    set_profile(Profile::parse(kept).ok_or(HostError::Rejected)?).map_err(|_| HostError::Io)?;
                }
                SettingId::Prompts => larp_game::prompts::hook::set_mode(v),
                SettingId::DsTriggers => crate::modules::gameinput::set_adaptive_triggers(v == value::ON),
                SettingId::DsHaptics => crate::modules::gameinput::set_haptics(v == value::ON),
                SettingId::Language => larp_core::i18n::set_language(Some(kept)),
                SettingId::DepthOfField => super::set_dof_enabled(v == value::ON),
                SettingId::TouchpadMap => crate::modules::gameinput::set_touchpad_map(v == value::ON),
                SettingId::PadFirstPerson => crate::modules::gameinput::set_pad_first_person(v),
                SettingId::Vignette if vignette_live() => larp_gpu::tonemap::set_vignette_off(v == value::OFF),
                SettingId::HdrBrightness => {
                    larp_gpu::tonemap::set_brightness(kept.parse().map_err(|_| HostError::Rejected)?);
                }
                SettingId::SharpenMode => larp_gpu::sharpen::set_mode(sharpen_mode(v).ok_or(HostError::Rejected)?),
                _ => {}
            }
            s.menu.edited.insert(key);
            Ok(kept_timing(id, takes))
        }
        Link::MenuStyle => match v {
            _ if larp_gpu::overlay::ingame::legacy_forced() => Err(HostError::Rejected),
            value::STYLE_QUICK | value::STYLE_CLASSIC => {
                let classic = v == value::STYLE_CLASSIC;
                larp_gpu::overlay::ingame::set_style(larp_gpu::overlay::ingame::classic_style(
                    larp_gpu::overlay::ingame::legacy_forced(),
                    classic,
                ));
                if classic && let Some(hud) = shown(s, SettingId::PerfHud) {
                    larp_gpu::overlay::perf::set_size(larp_gpu::overlay::perf::Size::of(u32::from(hud)));
                }
                Ok(Takes::Now)
            }
            _ => Err(HostError::Rejected),
        },
        Link::KbmEnabled => match v {
            value::OFF | value::ON => {
                use crate::modules::gameinput::mouse;
                if mouse::controls_mode() == mouse::ControlsMode::Pad {
                    Err(HostError::Rejected)
                } else {
                    mouse::set_live_enabled(v == value::ON)
                        .map(|_| Takes::Now)
                        .map_err(|_| HostError::Io)
                }
            }
            _ => Err(HostError::Rejected),
        },
        Link::KeyboardDriving => match v {
            value::OFF | value::ON => {
                crate::modules::gameinput::mouse::set_keyboard_driving(v == value::ON)
                    .map(|_| Takes::Now)
                    .map_err(|_| HostError::Io)
            }
            _ => Err(HostError::Rejected),
        },
    }
}

fn persist(s: &mut State, id: SettingId, v: u8) -> Result<(), HostError> {
    let o = match link(id) {
        Link::Kept { key, values, .. } => {
            let kept = values.get(usize::from(v)).ok_or(HostError::Rejected)?;
            return menu::write_value(s, key, (!kept.is_empty()).then_some(*kept)).map_err(|_| HostError::Io);
        }
        Link::MenuStyle => {
            return super::write_overlay_style(s, v == value::STYLE_CLASSIC).map_err(|_| HostError::Io);
        }
        Link::KbmEnabled | Link::KeyboardDriving => return Ok(()),
        Link::MotionBlur => {
            let (_, scale) = blur_choice(usize::from(v)).ok_or(HostError::Rejected)?;
            let blur = opt(s, MOTION_BLUR)?;
            let result = if scale.is_some() {
                menu::persist_picks(s, &[blur, opt(s, MOTION_BLUR_SCALE)?])
            } else {
                menu::persist_pick(s, blur)
            };
            return result.map_err(|_| HostError::Io);
        }
        Link::Opt { key, .. } => opt(s, key)?,
        Link::Upscaler | Link::RayReconstruction => opt(s, UPSCALER)?,
    };
    menu::persist_pick(s, o).map_err(|_| HostError::Io)
}

fn nearest_numeric_pick(picks: &[&str], text: &str) -> Option<usize> {
    let value: f64 = text.trim().parse().ok().filter(|v: &f64| v.is_finite())?;
    let mut best: Option<(usize, f64)> = None;
    for (i, pick) in picks.iter().enumerate() {
        let stop: f64 = pick.parse().ok()?;
        let dist = (stop - value).abs();
        if best.is_none_or(|(_, best_dist)| dist < best_dist) {
            best = Some((i, dist));
        }
    }
    best.map(|(i, _)| i)
}

/// Baseline for settings whose files describe the next launch. Sample the same switches
/// their consumers read, before a native edit can change the saved value.
pub(super) struct StartupSwitches {
    hdr: bool,
    frame_warp: bool,
    neural_rendering: bool,
    gi_ultra: bool,
}

impl StartupSwitches {
    pub(super) fn read() -> Self {
        Self {
            hdr: larp_gpu::hdr::hdr_enabled(),
            frame_warp: larp_gpu::framewarp::wanted(),
            neural_rendering: larp_gpu::nr::wanted(),
            gi_ultra: super::gi_ultra_allowed(std::env::var("LARP_RT_GI_ULTRA").ok().as_deref()),
        }
    }

    fn choice(&self, id: SettingId) -> Option<u8> {
        Some(u8::from(match id {
            SettingId::Hdr => self.hdr,
            SettingId::FrameWarp => self.frame_warp,
            SettingId::DlssNr => self.neural_rendering,
            SettingId::RtGiUltra => self.gi_ultra,
            _ => return None,
        }))
    }
}

fn shown(s: &State, id: SettingId) -> Option<u8> {
    let index = |i: usize| u8::try_from(i).ok();
    match link(id) {
        Link::Opt { key, picks } => {
            let o = &s.opts[opt(s, key).ok()?];
            if id == SettingId::Resolution && chosen(o).is_none() {
                return Some(id.spec().default);
            }
            let text = effective(o).unwrap_or("");
            let unset = chosen(o).is_none() && o.title.is_none();
            picks
                .iter()
                .position(|p| p.eq_ignore_ascii_case(text))
                .or_else(|| picks.iter().position(|p| p.is_empty()).filter(|_| unset))
                .or_else(|| nearest_numeric_pick(picks, text))
                .and_then(index)
        }
        Link::Upscaler => {
            let o = opt(s, UPSCALER).ok()?;
            // Show the user's selection in the editor. The performance panel separately
            // reports what the current device can actually run.
            match chosen(&s.opts[o]) {
                Some(selection) => upscaler_row(selection),
                None => upscaler_index(larp_gpu::dlss::effective_upscaler()),
            }
        }
        Link::RayReconstruction => {
            let text = chosen(&s.opts[opt(s, UPSCALER).ok()?]);
            Some(u8::from(text.is_some_and(|t| t.eq_ignore_ascii_case(DLSS_RR))))
        }
        Link::MotionBlur => shown_blur(s),
        Link::MenuStyle => Some(u8::from(super::overlay_style_classic(s))),
        Link::KbmEnabled => Some(u8::from(crate::modules::gameinput::mouse::live_enabled())),
        Link::KeyboardDriving => Some(u8::from(crate::modules::gameinput::mouse::keyboard_driving_wanted())),
        Link::Kept { key, var, values, .. } => {
            if !s.menu.edited.contains(key) && let Some(v) = s.menu.startup_switches.as_ref().and_then(|boot| boot.choice(id)) {
                return Some(v);
            }
            if id == SettingId::PerfHud && !s.menu.edited.contains(key) && extra::launch_seed("LARP_PERF_OVERLAY") {
                return Some(inherited_hud(std::env::var("LARP_PERF_OVERLAY").ok().as_deref()));
            }
            let env = var.filter(|v| !s.menu.edited.contains(key) && (extra::launch_seed(v) || extra::explicit_override(v))).map(|var| std::env::var(var).ok());
            let kept = kept_text(key, env, menu::value(s, key));
            // Inherit the former F9 counter until the user chooses a HUD mode.
            // An explicit off must survive the next settings snapshot.
            if id == SettingId::PerfHud && kept.is_none() {
                let legacy = std::env::var("LARP_PERF_OVERLAY").ok().or_else(|| menu::value(s, "perf_overlay"));
                return Some(inherited_hud(legacy.as_deref()));
            }
            match kept.as_deref() {
                Some(text) if key == HDR_BRIGHTNESS => brightness_index(text).and_then(index),
                Some(text) => {
                    let text = if key == "fg_backend" { text.trim() } else { env_alias(key, text.trim()) };
                    kept_index(key, values, text).and_then(index)
                }
                None if id == SettingId::SharpenMode => Some(sharpen_index(larp_gpu::sharpen::mode())),
                None => Some(id.spec().default),
            }
        }
    }
}

fn brightness_index(text: &str) -> Option<usize> {
    let wanted: f64 = text.trim().parse().ok()?;
    HDR_BRIGHTNESS_STEPS
        .iter()
        .position(|step| step.parse::<f64>().is_ok_and(|step| (step - wanted).abs() < 0.001))
}

fn sharpen_mode(v: u8) -> Option<larp_gpu::sharpen::Mode> {
    use larp_gpu::sharpen::Mode;
    match v {
        value::SHARPEN_NIS => Some(Mode::Nis),
        value::SHARPEN_CAS => Some(Mode::Cas),
        _ => None,
    }
}

fn sharpen_index(mode: larp_gpu::sharpen::Mode) -> u8 {
    match mode {
        larp_gpu::sharpen::Mode::Nis => value::SHARPEN_NIS,
        larp_gpu::sharpen::Mode::Cas => value::SHARPEN_CAS,
    }
}

fn inherited_hud(legacy: Option<&str>) -> u8 {
    use larp_gpu::overlay::perf::Size;
    match legacy.map(Size::from_setting) {
        Some(Size::Off) => value::HUD_OFF,
        None | Some(Size::Small) => value::HUD_COMPACT,
        Some(Size::Medium) => value::HUD_EXPANDED,
    }
}

fn upscaler_index(upscaler: u32) -> Option<u8> {
    use larp_gpu::dlss;
    let text = match upscaler {
        dlss::DLSS => DLSS,
        dlss::DLSS_RR => DLSS_RR,
        dlss::FSR => "fsr",
        dlss::XESS => "xess",
        dlss::OWN => "off",
        _ => return None,
    };
    upscaler_row(text)
}

fn upscaler_row(text: &str) -> Option<u8> {
    UPSCALERS.iter().position(|u| u.eq_ignore_ascii_case(text)).and_then(|i| u8::try_from(i).ok())
}

fn kept_text(key: &str, env: Option<Option<String>>, saved: Option<String>) -> Option<String> {
    match env {
        Some(env) => env.map(|v| env_alias(key, v.trim()).to_owned()),
        None => saved,
    }
}

fn env_alias<'a>(key: &str, kept: &'a str) -> &'a str {
    match key {
        "fg_backend" if kept.eq_ignore_ascii_case("auto") => "",
        "fg_backend" if kept.eq_ignore_ascii_case("sl") => "streamline",
        "ds_triggers" | "ds_haptics" if kept.eq_ignore_ascii_case("auto") => "1",
        "vsync" | "rt_gi_ultra" | "vignette" | "heatwave" | "ds_touchpad_map" | "ds_triggers" | "ds_haptics" => {
            match super::lmb_config::parse_tolerant_bool(kept) {
                Some(true) => "1",
                Some(false) => "0",
                None => kept,
            }
        }
        "depth_of_field" => match super::lmb_config::parse_tolerant_bool(kept) {
            Some(true) => "on",
            Some(false) => "off",
            None => kept,
        },
        "prompts" => super::lmb_config::prompt_choice(kept).unwrap_or(kept),
        "overlay_hud" => match kept.to_ascii_lowercase().as_str() {
            "0" | "off" | "false" | "no" | "none" => "off",
            "compact" | "mini" | "small" => "compact",
            "1" | "medium" | "detail" | "detailed" | "full" | "2" => "expanded",
            _ => kept,
        },
        "overlay_reduce_motion" => match super::lmb_config::parse_tolerant_bool(kept) {
            Some(true) => "1",
            Some(false) => "",
            None => kept,
        },
        "frame_warp" => match kept.to_ascii_lowercase().as_str() {
            "1" | "on" | "true" | "native" | "ngx" | "yes" | "reflex2" => "on",
            "0" | "off" | "false" | "no" => "",
            _ => kept,
        },
        "hdr" | "dlss_nr" => match kept.to_ascii_lowercase().as_str() {
            "1" | "on" | "true" | "yes" => "1",
            "0" | "off" | "false" | "no" => "",
            _ => kept,
        },
        "pad_first_person" => match kept.to_ascii_lowercase().as_str() {
            "0" | "false" | "no" | "none" => "off",
            "1" => "stick_clicks",
            _ => kept,
        },
        "sharpen_mode" => super::lmb_config::sharpen_mode_choice(kept).unwrap_or(kept),
        "display_mode" if kept.eq_ignore_ascii_case("exclusive") => "fullscreen",
        DLSS_PRESET => super::lmb_config::dlss_preset_choice(kept).unwrap_or(kept),
        _ => kept,
    }
}

fn fixed(s: &State, id: SettingId) -> bool {
    lock_reason(s, id).is_some()
}

fn lock_reason(s: &State, id: SettingId) -> Option<LockReason> {
    let by_env = |key| opt(s, key).ok().and_then(|o| menu::opt_lock(s, o));
    let by_var = |var: &str| s.menu.lock_policy.reason(var, extra::launch_seed(var));
    match link(id) {
        Link::Kept { .. } if id == SettingId::PerfHud => by_var("LARP_PERF_OVERLAY"),
        Link::Kept { var, .. } => var.and_then(by_var),
        Link::Opt { key, .. } => by_env(key),
        Link::MotionBlur => by_env(MOTION_BLUR).or_else(|| by_env(MOTION_BLUR_SCALE)),
        Link::Upscaler | Link::RayReconstruction => by_env(UPSCALER),
        Link::MenuStyle => larp_gpu::overlay::ingame::legacy_forced().then_some(LockReason::Launch),
        Link::KbmEnabled => (crate::modules::gameinput::mouse::controls_mode() == crate::modules::gameinput::mouse::ControlsMode::Pad).then_some(LockReason::Launch),
        Link::KeyboardDriving => None,
    }
}

fn hinted(settings: Settings) -> Settings {
    static HINT_DISABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let disabled = *HINT_DISABLED.get_or_init(|| {
        larp_gpu::overlay::ingame::hint_disabled(std::env::vars())
    });
    if disabled {
        settings.with(SettingId::BootHint, value::OFF)
    } else {
        settings
    }
}

fn kept_index(key: &str, values: &[&str], kept: &str) -> Option<usize> {
    values.iter().position(|v| v.eq_ignore_ascii_case(kept)).or_else(|| {
        let start = extra::STARTS.iter().find(|st| st.key == key)?;
        let default = start.values.first()?.0;
        if default.eq_ignore_ascii_case(kept) { values.iter().position(|v| v.is_empty()) } else { None }
    })
}

fn boot_from(s: &State) -> Settings {
    SettingId::ALL.into_iter().fold(Settings::defaults(), |settings, id| match shown(s, id) {
        Some(v) => settings.with(id, v),
        None => settings.with_unknown(id),
    })
}

fn vignette_live() -> bool {
    larp_gpu::tonemap::vignette_switchable_at_runtime()
}

fn kept_timing(id: SettingId, takes: Takes) -> Takes {
    if id == SettingId::Vignette && vignette_live() {
        Takes::Now
    } else { takes }
}

fn timing(s: &State, id: SettingId) -> Takes {
    if id == SettingId::FrameGen
        && (super::frame_generation_needs_streamline_restart() || super::frame_generator_awaits_restart())
    {
        return Takes::Start;
    }
    match link(id) {
        Link::Kept { takes, .. } => kept_timing(id, takes),
        Link::MenuStyle | Link::KbmEnabled | Link::KeyboardDriving => Takes::Now,
        Link::Opt { key, .. } => opt(s, key).map_or(id.spec().when, |o| takes(s.opts[o].when(s.live))),
        Link::MotionBlur => opt(s, MOTION_BLUR).map_or(id.spec().when, |o| takes(s.opts[o].when(s.live))),
        Link::Upscaler | Link::RayReconstruction => opt(s, UPSCALER).map_or(id.spec().when, |o| takes(s.opts[o].when(s.live))),
    }
}

/// The overlay's settings as the settings file, the menu's own file and the
/// environment have them; the catalog's defaults before the file is read.
pub fn overlay_boot() -> Settings {
    hinted(state().as_ref().map_or_else(Settings::defaults, boot_from))
}

const PRESET_SETTINGS: [SettingId; 9] = [
    SettingId::Upscaler,
    SettingId::UpscaleQuality,
    SettingId::FrameGen,
    SettingId::Reflex,
    SettingId::RayReconstruction,
    SettingId::DlssPreset,
    SettingId::RtQuality,
    SettingId::RtGiUltra,
    SettingId::Refresh,
];

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Preset {
    choice: u8,
    start: Vec<(String, String)>,
}

impl Preset {
    pub(super) fn read(doc: &LmbDocument) -> Self {
        Self { choice: lmb_config::graphics_preset_choice(doc), start: lmb_config::graphics_preset_start(doc) }
    }
}

fn preset_opts(s: &State) -> Vec<usize> {
    let mut owned: Vec<usize> = Vec::new();
    for o in lmb_config::graphics_preset_game_keys().filter_map(|key| opt(s, key).ok()) {
        if !owned.contains(&o) {
            owned.push(o);
        }
    }
    owned.sort_by_key(|&o| super::startup_apply_rank(s.opts[o].def.target));
    owned
}

fn adopt_preset(s: &mut State, doc: &LmbDocument) {
    let saved: std::collections::BTreeMap<String, String> = lmb_config::read_game_settings(doc).into_iter().collect();
    for o in preset_opts(s) {
        let def = s.opts[o].def;
        let pick = saved.get(def.key).and_then(|text| super::parse(def, text)).unwrap_or(None);
        let locked = menu::opt_lock(s, o).is_some();
        if s.opts[o].wanted == pick && (locked || s.opts[o].env.is_none()) {
            continue;
        }
        s.file.set(def.key, pick.map_or("default", |i| def.choices[i].text), def.page);
        let when = s.opts[o].when_for(s.live, pick);
        if locked {
            s.opts[o].wanted = pick;
            s.opts[o].running = pick;
        } else if share::defer_bulk_import(def, when) {
            menu::release_seed(&mut s.opts[o]);
            s.opts[o].wanted = pick;
            super::await_start(def, pick);
        } else {
            menu::apply_pick(s, o, pick);
        }
    }
    let before = PRESET_SETTINGS.map(|id| shown(s, id));
    menu::replace_values(s, lmb_config::read_menu_values(doc));
    adopt_kept_preset_values(s, before);
}

fn adopt_kept_preset_values(s: &mut State, before: [Option<u8>; PRESET_SETTINGS.len()]) {
    for (id, before) in PRESET_SETTINGS.into_iter().zip(before) {
        let Link::Kept { key, values, .. } = link(id) else {
            continue;
        };
        if fixed(s, id) {
            continue;
        }
        s.menu.edited.insert(key);
        let Some(now) = shown(s, id).filter(|&now| Some(now) != before) else {
            continue;
        };
        if id == SettingId::DlssPreset
            && shown(s, SettingId::Upscaler).is_some_and(|u| u != value::UPSCALER_DLSS)
        {
            if let Some(model) = values.get(usize::from(now)) {
                larp_gpu::dlss::stage_sr_preset(model);
            }
            continue;
        }
        if let Err(error) = apply(s, id, now) {
            tracing::warn!(?id, ?error, "settings: graphics preset value not applied");
        }
    }
}

fn preset_waits_for_restart(s: &State, doc: &LmbDocument) -> bool {
    let console = !menu::console_fixed()
        && menu::series_s(s) != (crate::console::current() == crate::console::Console::SeriesS);
    let start = s.menu.preset.as_ref().is_some_and(|boot| boot.start != lmb_config::graphics_preset_start(doc));
    let opts = preset_opts(s).into_iter().any(|o| {
        let opt = &s.opts[o];
        opt.env.is_none() && opt.wanted != opt.running && opt.queued != Some(opt.wanted)
    });
    console || start || opts
}

#[cfg(test)]
fn apply_preset(s: &mut State, lmb: &std::path::Path, choice: u8) -> Result<Takes, HostError> {
    let name = *lmb_config::GRAPHICS_PRESETS.get(usize::from(choice)).ok_or(HostError::Rejected)?;
    if s.menu.preset.is_none() {
        return Err(HostError::Unavailable);
    }
    let mut saved = None;
    lmb_config::update_atomic(lmb, |doc| {
        lmb_config::apply_graphics_preset(doc, name);
        saved = Some(doc.clone());
    })
    .map_err(|_| HostError::Io)?;
    let doc = saved.ok_or(HostError::Io)?;
    if choice != 0 {
        adopt_preset(s, &doc);
    }
    if let Some(preset) = &mut s.menu.preset {
        preset.choice = choice;
    }
    Ok(if preset_waits_for_restart(s, &doc) { Takes::Start } else { Takes::Now })
}

#[cfg(test)]
fn leave_preset(s: &mut State, lmb: &std::path::Path, id: SettingId) {
    if !(PRESET_SETTINGS.contains(&id) || id == SettingId::RrMode) || s.menu.preset.as_ref().is_none_or(|preset| preset.choice == 0) {
        return;
    }
    let renamed = lmb_config::update_atomic(lmb, |doc| {
        lmb_config::apply_graphics_preset(doc, lmb_config::GRAPHICS_PRESETS[0]);
    });
    match renamed {
        Ok(()) => s.menu.preset.iter_mut().for_each(|preset| preset.choice = 0),
        Err(error) => tracing::warn!(?id, %error, "settings: graphics preset not marked custom"),
    }
}

fn shown_preset(s: &State) -> Option<u8> {
    s.menu.preset.as_ref().map(|preset| preset.choice)
}

enum PendingLmbEdit {
    MenuValue { key: &'static str, value: Option<&'static str> },
    GameSettings(Vec<(&'static str, &'static str)>),
}

fn apply_pending_lmb_edit(doc: &mut LmbDocument, edit: Option<PendingLmbEdit>, mark_custom: bool) {
    match edit {
        Some(PendingLmbEdit::MenuValue { key, value }) => {
            lmb_config::set_menu_value(doc, key, value);
        }
        Some(PendingLmbEdit::GameSettings(entries)) => {
            for (key, text) in entries {
                lmb_config::set_game_setting(doc, key, text);
            }
        }
        None => {}
    }
    if mark_custom {
        lmb_config::apply_graphics_preset(doc, lmb_config::GRAPHICS_PRESETS[0]);
    }
}

fn should_leave_preset(s: &State, id: SettingId) -> bool {
    (PRESET_SETTINGS.contains(&id) || id == SettingId::RrMode)
        && s.menu.preset.as_ref().is_some_and(|preset| preset.choice != 0)
}

fn stage_lmb_persist(s: &mut State, id: SettingId, v: u8) -> Result<Option<PendingLmbEdit>, HostError> {
    let picks: Vec<usize> = match link(id) {
        Link::Kept { key, values, .. } => {
            let kept = values.get(usize::from(v)).ok_or(HostError::Rejected)?;
            let to = (!kept.is_empty()).then_some(*kept);
            menu::set_cached_value(s, key, to);
            return Ok(Some(PendingLmbEdit::MenuValue { key, value: to }));
        }
        Link::MenuStyle => {
            let classic = v == value::STYLE_CLASSIC;
            larp_gpu::overlay::ingame::set_style(larp_gpu::overlay::ingame::classic_style(
                larp_gpu::overlay::ingame::legacy_forced(),
                classic,
            ));
            let val = if classic { "full" } else { "quick" };
            s.file.set(
                super::OVERLAY_STYLE,
                if classic { "classic" } else { "quick" },
                super::Page::Picture,
            );
            return Ok(Some(PendingLmbEdit::MenuValue {
                key: super::OVERLAY_STYLE,
                value: Some(val),
            }));
        }
        Link::KbmEnabled | Link::KeyboardDriving => return Ok(None),
        Link::MotionBlur => {
            let (_, scale) = blur_choice(usize::from(v)).ok_or(HostError::Rejected)?;
            let blur = opt(s, MOTION_BLUR)?;
            if scale.is_some() {
                vec![blur, opt(s, MOTION_BLUR_SCALE)?]
            } else {
                vec![blur]
            }
        }
        Link::Opt { key, .. } => vec![opt(s, key)?],
        Link::Upscaler | Link::RayReconstruction => vec![opt(s, UPSCALER)?],
    };
    let mut entries = Vec::with_capacity(picks.len());
    for o in picks {
        let opt = &s.opts[o];
        let unset = if opt.def.key == "resolution" { "match_monitor" } else { "default" };
        let text = opt.wanted.map_or(unset, |i| opt.def.choices[i].text);
        s.file.set(opt.def.key, text, opt.def.page);
        entries.push((opt.def.key, text));
    }
    Ok(Some(PendingLmbEdit::GameSettings(entries)))
}

/// Applies and persists a native settings edit, offloading `lmb.toml` I/O to the
/// coalescing background writer outside the `STATE` mutex.
pub(crate) fn commit_native_setting(id: SettingId, value: u8) -> Result<Takes, HostError> {
    let lmb = lmb_config::active_path();
    let (when, pending) = {
        let mut guard = state();
        let s = guard.as_mut().ok_or(HostError::Unavailable)?;
        if fixed(s, id) {
            return Err(HostError::Rejected);
        }
        if larp_ingame_ui::settings::row_disabled_reason(&boot_from(s), id).is_some() {
            return Err(HostError::Rejected);
        }
        let when = apply(s, id, value)?;
        if lmb.is_some() {
            let edit = stage_lmb_persist(s, id, value)?;
            let leave = should_leave_preset(s, id);
            if leave {
                s.menu.preset.iter_mut().for_each(|preset| preset.choice = 0);
            }
            (when, Some((edit, leave)))
        } else {
            persist(s, id, value)?;
            (when, None)
        }
    };
    if let (Some(lmb), Some((edit, leave))) = (lmb, pending) {
        if edit.is_some() || leave {
            lmb_config::update_async(&lmb, |doc| apply_pending_lmb_edit(doc, edit, leave))
                .map_err(|_| HostError::Io)?;
        }
    }
    Ok(when)
}

pub(crate) fn commit_native_preset(choice: u8) -> Result<Takes, HostError> {
    let lmb = lmb_config::active_path().ok_or(HostError::Unavailable)?;
    let name = *lmb_config::GRAPHICS_PRESETS.get(usize::from(choice)).ok_or(HostError::Rejected)?;
    {
        let guard = state();
        let s = guard.as_ref().ok_or(HostError::Unavailable)?;
        if s.menu.preset.is_none() {
            return Err(HostError::Unavailable);
        }
    }
    let doc = lmb_config::update_async_returning(&lmb, |doc| {
        lmb_config::apply_graphics_preset(doc, name);
        doc.clone()
    })
    .map_err(|_| HostError::Io)?;
    let mut guard = state();
    let s = guard.as_mut().ok_or(HostError::Unavailable)?;
    if choice != 0 {
        adopt_preset(s, &doc);
    }
    if let Some(preset) = &mut s.menu.preset {
        preset.choice = choice;
    }
    Ok(if preset_waits_for_restart(s, &doc) { Takes::Start } else { Takes::Now })
}

pub(crate) fn native_preset() -> Option<u8> {
    lmb_config::active_path()?;
    state().as_ref().and_then(shown_preset)
}

/// The in-game overlay's view of the layer's settings: changes go through
/// the same paths as the menu and are kept in the same files.
pub struct OverlaySettings;

impl OverlayHost for OverlaySettings {
    fn apply_live_setting(&mut self, id: SettingId, value: u8, _when: Takes) -> Result<Takes, HostError> {
        let mut guard = state();
        let s = guard.as_mut().ok_or(HostError::Unavailable)?;
        let result = apply(s, id, value);
        if let Err(e) = result {
            tracing::warn!(?id, value, ?e, "in-game overlay: setting not applied");
        }
        result
    }

    fn persist_setting(&mut self, id: SettingId, value: u8) -> Result<(), HostError> {
        let lmb = lmb_config::active_path();
        if let Some(lmb) = lmb {
            let staged = {
                let mut guard = state();
                let s = guard.as_mut().ok_or(HostError::Unavailable)?;
                match stage_lmb_persist(s, id, value) {
                    Ok(edit) => {
                        let leave = should_leave_preset(s, id);
                        if leave {
                            s.menu.preset.iter_mut().for_each(|preset| preset.choice = 0);
                        }
                        Ok((edit, leave))
                    }
                    Err(e) => Err(e),
                }
            };
            return match staged {
                Ok((edit, leave)) => {
                    if edit.is_some() || leave {
                        if let Err(e) = lmb_config::update_async(&lmb, |doc| {
                            apply_pending_lmb_edit(doc, edit, leave);
                        }) {
                            tracing::warn!(?id, value, %e, "in-game overlay: setting not saved");
                            return Err(HostError::Io);
                        }
                    }
                    Ok(())
                }
                Err(e) => {
                    tracing::warn!(?id, value, ?e, "in-game overlay: setting not saved");
                    Err(e)
                }
            };
        }
        let mut guard = state();
        let s = guard.as_mut().ok_or(HostError::Unavailable)?;
        let result = persist(s, id, value);
        if let Err(e) = result {
            tracing::warn!(?id, value, ?e, "in-game overlay: setting not saved");
        }
        result
    }

    fn undo_last(&mut self, restored: &[(SettingId, u8)]) {
        println!("settings       overlay: undid {} change(s)", restored.len());
    }

    fn current_display_info(&self) -> DisplayInfo {
        let (width, height) = super::requested_resolution().unwrap_or((1920, 1080));
        let hdr = larp_gpu::hdr::hdr_active();
        let peak_nits = larp_gpu::tonemap::explicit_peak_nits()
            .or_else(|| larp_gpu::hdr::display_info().map(|[_, max, _]| max))
            .map_or(0, |max| max.clamp(0.0, f32::from(u16::MAX)) as u16);
        DisplayInfo {
            width,
            height,
            refresh_hz: refresh_hz(),
            vrr: larp_gpu::overlay::ingame::variable_refresh(),
            hdr,
            peak_nits,
        }
    }

    fn trigger_toast(&mut self, kind: ToastKind) {
        tracing::debug!(?kind, "in-game overlay: toast");
    }

    fn timing(&self, id: SettingId) -> Takes {
        state().as_ref().map_or(id.spec().when, |s| timing(s, id))
    }

    fn current(&self, id: SettingId) -> Option<u8> {
        state().as_ref().and_then(|s| shown(s, id))
    }

    fn open_full_menu(&mut self) -> bool {
        menu::ask_full()
    }

    fn snapshot(&self) -> Option<Settings> {
        state().as_ref().map(boot_from).map(hinted)
    }

    fn fixed(&self, id: SettingId) -> bool {
        state().as_ref().is_some_and(|s| fixed(s, id))
    }

    fn lock_reason(&self, id: SettingId) -> Option<LockReason> {
        state().as_ref().and_then(|s| lock_reason(s, id))
    }

    fn request_bug_bundle(&mut self) -> Result<(), HostError> {
        if larp_gpu::bug_bundle::request() { Ok(()) } else { Err(HostError::Rejected) }
    }

    fn poll_bundle_toast(&mut self) -> Option<BundleNotice> {
        larp_gpu::bug_bundle::take_notice()
    }

    fn poll_screenshot_toast(&mut self) -> Option<larp_ingame_ui::host::ScreenshotNotice> {
        larp_gpu::hdrshot::take_notice()
    }

    fn poll_achievement_toast(&mut self) -> Option<larp_ingame_ui::achievements::AchievementNotice> {
        crate::achievements::poll_toast()
    }

    fn achievements_snapshot(&self) -> Option<larp_ingame_ui::achievements::AchievementsSnapshot> {
        Some(crate::achievements::ui_snapshot())
    }

    fn set_achievement_settings(
        &mut self,
        settings: larp_ingame_ui::achievements::AchievementSettingsView,
    ) -> Result<(), HostError> {
        let cfg = crate::achievements::AchievementsConfig::from_ui_view(settings);
        crate::achievements::update_config(cfg).map_err(|e| {
            tracing::warn!(error = %e, "in-game overlay: could not persist [achievements]");
            HostError::Io
        })
    }

    fn trigger_test_achievement_toast(&mut self) -> Result<(), HostError> {
        if crate::achievements::trigger_test_toast() {
            Ok(())
        } else {
            Err(HostError::Rejected)
        }
    }

    fn clamped(&self, id: SettingId) -> bool {
        state().as_ref().is_some_and(|s| match link(id) {
            Link::Opt { key, .. } => opt(s, key).is_ok_and(|o| s.opts[o].is_clamped()),
            _ => false,
        })
    }

    fn exit_game(&mut self) -> bool {
        crate::modules::lifecycle::end_title("exit game", Box::new(|| {}));
        true
    }
}

fn refresh_hz() -> u16 {
    use windows_sys::Win32::Graphics::Gdi::{DEVMODEW, ENUM_CURRENT_SETTINGS, EnumDisplaySettingsW};
    let mut mode = DEVMODEW { dmSize: std::mem::size_of::<DEVMODEW>() as u16, ..Default::default() };
    let read = unsafe { EnumDisplaySettingsW(std::ptr::null(), ENUM_CURRENT_SETTINGS, &mut mode) };
    if read != 0 && mode.dmDisplayFrequency > 1 { u16::try_from(mode.dmDisplayFrequency).unwrap_or(u16::MAX) } else { 0 }
}

#[cfg(test)]
mod tests;

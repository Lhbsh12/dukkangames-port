#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum When {
    Now,
    Reset,
    Start,
}

impl When {
    pub fn badge(self) -> &'static str {
        match self {
            When::Now => "Live",
            When::Reset => "Resets frame",
            When::Start => "Restart needed",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tab {
    Quick,
    Upscaling,
    Display,
    Controls,
    Visuals,
    Achievements,
}

impl Tab {
    pub const ALL: [Tab; 6] = [
        Tab::Quick,
        Tab::Upscaling,
        Tab::Display,
        Tab::Controls,
        Tab::Visuals,
        Tab::Achievements,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Tab::Quick => "Quick",
            Tab::Upscaling => "Graphics & Upscaling",
            Tab::Display => "Display & HDR",
            Tab::Controls => "Controls & Audio",
            Tab::Visuals => "Visuals & Post-FX",
            Tab::Achievements => "Achievements",
        }
    }

    pub(crate) fn short_label(self) -> &'static str {
        match self {
            Tab::Quick => "Quick",
            Tab::Upscaling => "Graphics",
            Tab::Display => "Display",
            Tab::Controls => "Controls",
            Tab::Visuals => "Visuals",
            Tab::Achievements => "Achievements",
        }
    }

    pub fn index(self) -> usize {
        self as usize
    }

    pub fn step(self, delta: i32) -> Tab {
        let n = Tab::ALL.len() as i32;
        Tab::ALL[(self.index() as i32 + delta).rem_euclid(n) as usize]
    }
}

#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SettingId {
    Upscaler,
    UpscaleQuality,
    DlssPreset,
    RayReconstruction,
    RrMode,
    FrameGen,
    StreamlineFg,
    Reflex,
    RtQuality,
    Refresh,
    Hdr,
    HdrPeak,
    Sharpening,
    TextureDetail,
    MotionBlur,
    PerfHud,
    Prompts,
    ReduceMotion,
    BootHint,
    MenuStyle,
    PadChord,
    FrameWarp,
    DlssNr,
    HdrPaperWhite,
    KbmEnabled,
    KeyboardDriving,
    HeatHaze,
    DepthOfField,
    Vignette,
    Resolution,
    Vsync,
    RtGiUltra,
    ControlPreset,
    FirstPerson,
    TouchpadMap,
    PadFirstPerson,
    WindowMode,
    HdrBrightness,
    SharpenMode,
    DsTriggers,
    DsHaptics,
}

pub const SETTING_COUNT: usize = 41;

impl SettingId {
    pub const ALL: [SettingId; SETTING_COUNT] = [
        SettingId::Upscaler,
        SettingId::UpscaleQuality,
        SettingId::DlssPreset,
        SettingId::RayReconstruction,
        SettingId::RrMode,
        SettingId::FrameGen,
        SettingId::StreamlineFg,
        SettingId::Reflex,
        SettingId::RtQuality,
        SettingId::Refresh,
        SettingId::Hdr,
        SettingId::HdrPeak,
        SettingId::Sharpening,
        SettingId::TextureDetail,
        SettingId::MotionBlur,
        SettingId::PerfHud,
        SettingId::Prompts,
        SettingId::ReduceMotion,
        SettingId::BootHint,
        SettingId::MenuStyle,
        SettingId::PadChord,
        SettingId::FrameWarp,
        SettingId::DlssNr,
        SettingId::HdrPaperWhite,
        SettingId::KbmEnabled,
        SettingId::KeyboardDriving,
        SettingId::HeatHaze,
        SettingId::DepthOfField,
        SettingId::Vignette,
        SettingId::Resolution,
        SettingId::Vsync,
        SettingId::RtGiUltra,
        SettingId::ControlPreset,
        SettingId::FirstPerson,
        SettingId::TouchpadMap,
        SettingId::PadFirstPerson,
        SettingId::WindowMode,
        SettingId::HdrBrightness,
        SettingId::SharpenMode,
        SettingId::DsTriggers,
        SettingId::DsHaptics,
    ];

    pub const fn index(self) -> usize {
        self as usize
    }

    pub const fn spec(self) -> &'static SettingSpec {
        &CATALOG[self.index()]
    }

    pub fn listed(self) -> bool {
        !UNLISTED.contains(&self)
    }
}

pub const UNLISTED: [SettingId; 1] = [SettingId::DlssNr];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Control {
    Toggle,
    Choice,
    Slider,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SettingSpec {
    pub id: SettingId,
    pub label: &'static str,
    pub home: Tab,
    pub quick: bool,
    pub advanced: bool,
    pub when: When,
    pub control: Control,
    pub options: &'static [&'static str],
    pub default: u8,
    pub blurb: [&'static str; 2],
}

pub mod value {
    pub const OFF: u8 = 0;
    pub const ON: u8 = 1;
    pub const UPSCALER_DLSS: u8 = 0;
    pub const UPSCALER_DLSS_RR: u8 = 4;
    pub const FG_OFF: u8 = 0;
    pub const FG_2X: u8 = 1;
    pub const FG_3X: u8 = 2;
    pub const FG_4X: u8 = 3;
    pub const FG_6X: u8 = 5;
    pub const RT_STOCK: u8 = 0;
    pub const RT_CRISP: u8 = 1;
    pub const RT_MAX: u8 = 2;
    pub const RT_AUTO: u8 = 3;
    pub const FPS_UNLIMITED: u8 = 0;
    pub const FPS_30: u8 = 1;
    pub const FPS_60: u8 = 2;
    pub const FPS_120: u8 = 3;
    pub const FPS_240: u8 = 4;
    pub const HUD_OFF: u8 = 0;
    pub const HUD_COMPACT: u8 = 1;
    pub const HUD_EXPANDED: u8 = 2;
    pub const PROMPTS_AUTO: u8 = 0;
    pub const PROMPTS_XBOX: u8 = 1;
    pub const PROMPTS_PLAYSTATION: u8 = 2;
    pub const PROMPTS_KEYBOARD: u8 = 3;
    pub const PROMPTS_STEAM: u8 = 4;
    pub const STYLE_QUICK: u8 = 0;
    pub const STYLE_CLASSIC: u8 = 1;
    pub const STYLE_FULL: u8 = 1;
    pub const WINDOW_BORDERLESS: u8 = 0;
    pub const WINDOW_FULLSCREEN: u8 = 1;
    pub const WINDOW_WINDOWED: u8 = 2;
    pub const SHARPEN_NIS: u8 = 0;
    pub const SHARPEN_CAS: u8 = 1;
    pub const PAD_FIRST_PERSON_OFF: u8 = 0;
    pub const PAD_FIRST_PERSON_STICKS: u8 = 1;
    pub const PAD_FIRST_PERSON_GRIP: u8 = 2;
    pub const HDR_BRIGHTNESS_NEUTRAL: u8 = 10;
}

const OFF_ON: &[&str] = &["Off", "On"];
pub const CUSTOM: &str = "Custom";

pub const CATALOG: [SettingSpec; SETTING_COUNT] = [
    SettingSpec {
        id: SettingId::Upscaler,
        label: "Upscaler",
        home: Tab::Upscaling,
        quick: true,
        advanced: false,
        when: When::Reset,
        control: Control::Choice,
        options: &["DLSS", "FSR", "XeSS", "Off", "DLSS RR"],
        default: 0,
        blurb: [
            "Draws fewer pixels, then rebuilds a sharp full-size image.",
            "Off keeps the game's own scaler; DLSS suits NVIDIA.",
        ],
    },
    SettingSpec {
        id: SettingId::UpscaleQuality,
        label: "Upscale Quality",
        home: Tab::Upscaling,
        quick: true,
        advanced: false,
        when: When::Reset,
        control: Control::Choice,
        options: &["Performance", "Balanced", "Quality", "Native"],
        default: 0,
        blurb: [
            "How far below your screen's resolution the game is drawn.",
            "Performance gives the most frames; Native keeps every pixel.",
        ],
    },
    SettingSpec {
        id: SettingId::DlssPreset,
        label: "DLSS Preset",
        home: Tab::Upscaling,
        quick: false,
        advanced: true,
        when: When::Reset,
        control: Control::Choice,
        options: &["Auto", "Preset J", "Preset K", "Preset L", "Preset M"],
        default: 0,
        blurb: [
            "Picks which NVIDIA image model cleans up the picture.",
            "Auto chooses a preset based on the DLSS quality mode.",
        ],
    },
    SettingSpec {
        id: SettingId::RayReconstruction,
        label: "Ray Reconstruction",
        home: Tab::Upscaling,
        quick: false,
        advanced: true,
        when: When::Reset,
        control: Control::Toggle,
        options: OFF_ON,
        default: 0,
        blurb: [
            "Uses NVIDIA's AI to clean up ray-traced light and reflections.",
            "Needs DLSS as the upscaler.",
        ],
    },
    SettingSpec {
        id: SettingId::RrMode,
        label: "Ray Reconstruction Mode",
        home: Tab::Upscaling,
        quick: false,
        advanced: true,
        when: When::Reset,
        control: Control::Choice,
        options: &["Auto", "Native", "Quality", "Balanced", "Performance", "Ultra Perf"],
        default: 0,
        blurb: [
            "How sharp the picture is while Ray Reconstruction runs.",
            "Auto follows Upscale Quality.",
        ],
    },
    SettingSpec {
        id: SettingId::FrameGen,
        label: "Frame Generation",
        home: Tab::Upscaling,
        quick: true,
        advanced: false,
        when: When::Reset,
        control: Control::Choice,
        options: &["Off", "2×", "3×", "4×", "5×", "6×"],
        default: 0,
        blurb: [
            "Adds extra frames between real ones so motion looks smoother.",
            "Adds a little input delay, so it works best above 60 FPS.",
        ],
    },
    SettingSpec {
        id: SettingId::StreamlineFg,
        label: "Frame Gen Backend",
        home: Tab::Upscaling,
        quick: false,
        advanced: false,
        when: When::Start,
        control: Control::Choice,
        options: &["Auto", "NVIDIA Streamline"],
        default: 0,
        blurb: [
            "Chooses which backend runs frame generation.",
            "Takes effect the next time the game starts.",
        ],
    },
    SettingSpec {
        id: SettingId::Reflex,
        label: "NVIDIA Reflex",
        home: Tab::Upscaling,
        quick: true,
        advanced: false,
        when: When::Now,
        control: Control::Choice,
        options: &["Off", "On", "On + Boost"],
        default: 1,
        blurb: [
            "Cuts the delay between pressing a button and seeing it happen.",
            "Boost goes a bit further at the cost of a little more power.",
        ],
    },
    SettingSpec {
        id: SettingId::RtQuality,
        label: "RT denoiser tuning",
        home: Tab::Display,
        quick: false,
        advanced: false,
        when: When::Start,
        control: Control::Choice,
        options: &["Default (stock)", "Crisp", "Max", "Auto"],
        default: 0,
        blurb: [
            "Fine-tunes how ray-traced lighting is cleaned up each frame.",
            "Default keeps the stock look; Crisp and Max look sharper.",
        ],
    },
    SettingSpec {
        id: SettingId::Refresh,
        label: "Frame Rate Limit",
        home: Tab::Display,
        quick: true,
        advanced: false,
        when: When::Now,
        control: Control::Choice,
        options: &["Unlimited", "30 FPS", "60 FPS", "120 FPS", "240 FPS"],
        default: 0,
        blurb: [
            "Caps how many frames the game draws each second.",
            "A cap keeps motion steady and fans quieter.",
        ],
    },
    SettingSpec {
        id: SettingId::Hdr,
        label: "HDR Output",
        home: Tab::Display,
        quick: false,
        advanced: false,
        when: When::Start,
        control: Control::Toggle,
        options: OFF_ON,
        default: 0,
        blurb: [
            "Brighter highlights and richer colour on an HDR screen.",
            "Turn it on only if your display supports HDR.",
        ],
    },
    SettingSpec {
        id: SettingId::HdrPeak,
        label: "HDR Peak Brightness",
        home: Tab::Display,
        quick: true,
        advanced: false,
        when: When::Now,
        control: Control::Slider,
        options: &[
            "400 nits", "500 nits", "600 nits", "700 nits", "800 nits", "900 nits", "1000 nits", "1100 nits",
            "1200 nits", "1300 nits", "1400 nits", "1500 nits", "1600 nits", "1700 nits", "1800 nits", "1900 nits",
            "2000 nits", "2100 nits", "2200 nits", "2300 nits", "2400 nits", "2500 nits", "2600 nits", "2700 nits",
            "2800 nits", "2900 nits", "3000 nits", "3100 nits", "3200 nits", "3300 nits", "3400 nits", "3500 nits",
            "3600 nits", "3700 nits", "3800 nits", "3900 nits", "4000 nits", "4100 nits", "4200 nits", "4300 nits",
            "4400 nits", "4500 nits", "4600 nits", "4700 nits", "4800 nits", "4900 nits", "5000 nits", "5100 nits",
            "5200 nits", "5300 nits", "5400 nits", "5500 nits", "5600 nits", "5700 nits", "5800 nits", "5900 nits",
            "6000 nits", "6100 nits", "6200 nits", "6300 nits", "6400 nits", "6500 nits", "6600 nits", "6700 nits",
            "6800 nits", "6900 nits", "7000 nits", "7100 nits", "7200 nits", "7300 nits", "7400 nits", "7500 nits",
            "7600 nits", "7700 nits", "7800 nits", "7900 nits", "8000 nits", "8100 nits", "8200 nits", "8300 nits",
            "8400 nits", "8500 nits", "8600 nits", "8700 nits", "8800 nits", "8900 nits", "9000 nits", "9100 nits",
            "9200 nits", "9300 nits", "9400 nits", "9500 nits", "9600 nits", "9700 nits", "9800 nits", "9900 nits",
            "10000 nits",
        ],
        default: 6,
        blurb: [
            "Tells the game how bright your screen can get.",
            "Match your display so highlights neither clip nor look dull.",
        ],
    },
    SettingSpec {
        id: SettingId::Sharpening,
        label: "Sharpening",
        home: Tab::Display,
        quick: true,
        advanced: false,
        when: When::Now,
        control: Control::Slider,
        options: &["Off", "0.1", "0.2", "0.3", "0.4", "0.5", "0.6", "0.7", "0.8", "0.9", "1.0"],
        default: 0,
        blurb: [
            "Makes the upscaled picture look crisper.",
            "Too much can make edges look harsh.",
        ],
    },
    SettingSpec {
        id: SettingId::TextureDetail,
        label: "Texture Detail",
        home: Tab::Display,
        quick: true,
        advanced: false,
        when: When::Now,
        control: Control::Choice,
        options: &["Full", "1 level down", "2 levels down"],
        default: 0,
        blurb: [
            "Lower detail frees video memory and steadies the frame rate.",
            "Full keeps the highest texture detail.",
        ],
    },
    SettingSpec {
        id: SettingId::MotionBlur,
        label: "Motion Blur",
        home: Tab::Visuals,
        quick: true,
        advanced: false,
        when: When::Reset,
        control: Control::Choice,
        options: &["Off", "25%", "50%", "75%", "100%", "150%", "200%"],
        default: 4,
        blurb: [
            "Controls how much fast movement blurs.",
            "100% is the game's standard strength.",
        ],
    },
    SettingSpec {
        id: SettingId::PerfHud,
        label: "Performance Overlay",
        home: Tab::Controls,
        quick: true,
        advanced: false,
        when: When::Now,
        control: Control::Choice,
        options: &["Off", "Compact", "Detailed"],
        default: value::HUD_COMPACT,
        blurb: [
            "Shows frame rate and frame time on screen while you play.",
            "Press F9 to cycle it at any time.",
        ],
    },
    SettingSpec {
        id: SettingId::Prompts,
        label: "Button Prompts",
        home: Tab::Controls,
        quick: false,
        advanced: false,
        when: When::Now,
        control: Control::Choice,
        options: &["Auto", "Xbox", "PlayStation", "Keyboard", "Steam"],
        default: 0,
        blurb: [
            "Chooses which button icons the game shows.",
            "Auto follows the controller or keyboard you used last.",
        ],
    },
    SettingSpec {
        id: SettingId::ReduceMotion,
        label: "Reduce Motion",
        home: Tab::Controls,
        quick: false,
        advanced: false,
        when: When::Now,
        control: Control::Toggle,
        options: OFF_ON,
        default: 0,
        blurb: [
            "Turns off the sliding and fading animations in this menu.",
            "Changes apply straight away.",
        ],
    },
    SettingSpec {
        id: SettingId::BootHint,
        label: "Boot Hint",
        home: Tab::Controls,
        quick: false,
        advanced: true,
        when: When::Now,
        control: Control::Toggle,
        options: OFF_ON,
        default: 1,
        blurb: [
            "Shows a short reminder of the menu keys when the game starts.",
            "It hides itself after a few seconds.",
        ],
    },
    SettingSpec {
        id: SettingId::MenuStyle,
        label: "In-game menu style",
        home: Tab::Controls,
        quick: false,
        advanced: false,
        when: When::Now,
        control: Control::Choice,
        options: &["Quick Panel", "Full Menu"],
        default: 0,
        blurb: [
            "Picks which menu F10 and the controller chord open.",
            "Full Menu opens every game and layer setting.",
        ],
    },
    SettingSpec {
        id: SettingId::PadChord,
        label: "Controller Menu Chord",
        home: Tab::Controls,
        quick: false,
        advanced: false,
        when: When::Now,
        control: Control::Toggle,
        options: OFF_ON,
        default: 1,
        blurb: [
            "Off: Start and Select act instantly; F10 opens this menu.",
            "On: Start+Select also opens it, with a short wait on each press.",
        ],
    },
    SettingSpec {
        id: SettingId::FrameWarp,
        label: "Reflex 2 Frame Warp (Exp.)",
        home: Tab::Upscaling,
        quick: false,
        advanced: true,
        when: When::Start,
        control: Control::Toggle,
        options: OFF_ON,
        default: 0,
        blurb: [
            "Experimental: warps the view with late input before display.",
            "Uses native presenter (no Streamline/XeSS FG). Restart needed.",
        ],
    },
    SettingSpec {
        id: SettingId::DlssNr,
        label: "DLSS 5 Neural Rendering (Exp.)",
        home: Tab::Upscaling,
        quick: false,
        advanced: true,
        when: When::Start,
        control: Control::Toggle,
        options: OFF_ON,
        default: 0,
        blurb: [
            "Experimental: relights upscaled frames with NVIDIA DLSS 5.",
            "Needs DLSS or RR and a supported driver; falls back if absent.",
        ],
    },
    SettingSpec {
        id: SettingId::HdrPaperWhite,
        label: "HDR Paper White",
        home: Tab::Display,
        quick: false,
        advanced: false,
        when: When::Now,
        control: Control::Slider,
        options: &[
            "80 nits", "100 nits", "120 nits", "150 nits", "180 nits", "200 nits",
            "220 nits", "250 nits", "300 nits", "350 nits", "400 nits", "450 nits", "500 nits",
        ],
        default: 5,
        blurb: [
            "Controls midtone and non-peak brightness in HDR.",
            "200 nits is reference; adjust live to match room lighting.",
        ],
    },
    SettingSpec {
        id: SettingId::KbmEnabled,
        label: "Mouse & Keyboard",
        home: Tab::Controls,
        quick: false,
        advanced: false,
        when: When::Now,
        control: Control::Toggle,
        options: OFF_ON,
        default: 1,
        blurb: [
            "Enables PC mouse and keyboard input alongside controllers.",
            "Changes apply live without restarting the game.",
        ],
    },
    SettingSpec {
        id: SettingId::KeyboardDriving,
        label: "Keyboard Driving",
        home: Tab::Controls,
        quick: false,
        advanced: false,
        when: When::Now,
        control: Control::Toggle,
        options: OFF_ON,
        default: 0,
        blurb: [
            "Uses W/S for gas/brake and Space for handbrake while driving.",
            "Changes apply live without restarting the game.",
        ],
    },
    SettingSpec {
        id: SettingId::HeatHaze,
        label: "Heat haze",
        home: Tab::Visuals,
        quick: false,
        advanced: false,
        when: When::Start,
        control: Control::Toggle,
        options: OFF_ON,
        default: 1,
        blurb: ["Enables the heat distortion effect.", "Applies to heat shimmer around vehicles and scenery."],
    },
    SettingSpec {
        id: SettingId::DepthOfField,
        label: "Depth of field",
        home: Tab::Visuals,
        quick: false,
        advanced: false,
        when: When::Now,
        control: Control::Toggle,
        options: OFF_ON,
        default: 1,
        blurb: ["Enables scene depth-of-field blur.", "May change focus effects in cutscenes and gameplay."],
    },
    SettingSpec {
        id: SettingId::Vignette,
        label: "Vignette",
        home: Tab::Visuals,
        quick: false,
        advanced: false,
        when: When::Start,
        control: Control::Toggle,
        options: OFF_ON,
        default: 1,
        blurb: ["Enables screen-edge darkening.", "Turn it off to brighten the corners."],
    },
    SettingSpec {
        id: SettingId::Resolution,
        label: "Resolution",
        home: Tab::Display,
        quick: false,
        advanced: false,
        when: When::Start,
        control: Control::Choice,
        options: &["Match monitor", "5120x2160", "3840x2160", "5120x1440", "3840x1600", "3440x1440", "2560x1440", "2560x1080", "1920x1080", "1664x936", "1280x720"],
        default: 0,
        blurb: ["Sets the title display size at startup.", "Match monitor uses the launcher display size."],
    },
    SettingSpec {
        id: SettingId::Vsync,
        label: "VSync",
        home: Tab::Display,
        quick: false,
        advanced: false,
        when: When::Now,
        control: Control::Toggle,
        options: OFF_ON,
        default: 0,
        blurb: ["Synchronizes presentation to display refresh.", "Changes apply immediately."],
    },
    SettingSpec {
        id: SettingId::RtGiUltra,
        label: "RT GI Ultra",
        home: Tab::Upscaling,
        quick: false,
        advanced: false,
        when: When::Start,
        control: Control::Toggle,
        options: OFF_ON,
        default: 0,
        blurb: ["Enables the higher ray-traced GI preset.", "Takes effect the next time you launch."],
    },
    SettingSpec {
        id: SettingId::ControlPreset,
        label: "Keyboard & Mouse Preset",
        home: Tab::Controls,
        quick: false,
        advanced: false,
        when: When::Now,
        control: Control::Choice,
        options: &["Stock", "Vodka", "Classic"],
        default: 0,
        blurb: ["Selects the keyboard and mouse layout.", "Changes apply immediately."],
    },
    SettingSpec {
        id: SettingId::FirstPerson,
        label: "First-person view",
        home: Tab::Controls,
        quick: false,
        advanced: false,
        when: When::Now,
        control: Control::Toggle,
        options: OFF_ON,
        default: 0,
        blurb: ["Switches the title camera. F7 also toggles it.", "Applies on foot and while driving."],
    },
    SettingSpec {
        id: SettingId::TouchpadMap,
        label: "DualSense map gestures",
        home: Tab::Controls,
        quick: false,
        advanced: false,
        when: When::Now,
        control: Control::Toggle,
        options: OFF_ON,
        default: 1,
        blurb: ["Swipe to pan and pinch to zoom on the map.", "Touchpad clicks keep their normal controls."],
    },
    SettingSpec {
        id: SettingId::PadFirstPerson,
        label: "First-Person Shortcut",
        home: Tab::Controls,
        quick: false,
        advanced: false,
        when: When::Now,
        control: Control::Choice,
        options: &["Off", "L3 + R3", "Steam Right Grip"],
        default: value::PAD_FIRST_PERSON_STICKS,
        blurb: ["Switches between first and third person on a controller.", "Changes apply straight away."],
    },
    SettingSpec {
        id: SettingId::WindowMode,
        label: "Window Mode",
        home: Tab::Display,
        quick: false,
        advanced: false,
        when: When::Now,
        control: Control::Choice,
        options: &["Borderless", "Fullscreen", "Windowed"],
        default: value::WINDOW_BORDERLESS,
        blurb: ["Chooses how the game window fills the screen.", "Changes apply immediately."],
    },
    SettingSpec {
        id: SettingId::HdrBrightness,
        label: "HDR Brightness",
        home: Tab::Display,
        quick: false,
        advanced: false,
        when: When::Now,
        control: Control::Slider,
        options: &[
            "0.50", "0.55", "0.60", "0.65", "0.70", "0.75", "0.80", "0.85", "0.90", "0.95", "1.00",
            "1.05", "1.10", "1.15", "1.20", "1.25", "1.30", "1.35", "1.40", "1.45", "1.50", "1.55",
            "1.60", "1.65", "1.70", "1.75", "1.80", "1.85", "1.90", "1.95", "2.00",
        ],
        default: value::HDR_BRIGHTNESS_NEUTRAL,
        blurb: [
            "Scales HDR brightness below the peak.",
            "Changes apply straight away.",
        ],
    },
    SettingSpec {
        id: SettingId::SharpenMode,
        label: "Sharpening Mode",
        home: Tab::Upscaling,
        quick: false,
        advanced: false,
        when: When::Now,
        control: Control::Choice,
        options: &["NVIDIA NIS", "FidelityFX CAS"],
        default: value::SHARPEN_NIS,
        blurb: ["Chooses the filter that sharpens the upscaled image.", "Changes apply straight away."],
    },
    SettingSpec {
        id: SettingId::DsTriggers,
        label: "DualSense Adaptive Triggers",
        home: Tab::Controls,
        quick: false,
        advanced: false,
        when: When::Now,
        control: Control::Toggle,
        options: OFF_ON,
        default: 1,
        blurb: ["Adds trigger resistance and effects on a DualSense.", "Changes apply immediately."],
    },
    SettingSpec {
        id: SettingId::DsHaptics,
        label: "DualSense Haptics",
        home: Tab::Controls,
        quick: false,
        advanced: false,
        when: When::Now,
        control: Control::Toggle,
        options: OFF_ON,
        default: 1,
        blurb: ["Plays game audio through the DualSense haptic motors.", "Changes apply immediately."],
    },
];

/// Returns `Some(reason)` when a row does not apply to the currently active upscaler
/// (e.g. normal DLSS-only controls under DLSS RR, or `RrMode` when DLSS RR is off).
fn rr_active(settings: &Settings) -> bool {
    let upscaler = settings.known(SettingId::Upscaler);
    upscaler == Some(value::UPSCALER_DLSS_RR)
        || (upscaler == Some(value::UPSCALER_DLSS)
            && settings.known(SettingId::RayReconstruction) == Some(value::ON))
}

pub fn rr_controls(settings: &Settings, id: SettingId) -> bool {
    rr_active(settings) && match id {
        SettingId::DlssPreset => true,
        SettingId::UpscaleQuality => settings.known(SettingId::RrMode).is_some_and(|m| m != 0),
        _ => false,
    }
}

pub fn row_disabled_reason(settings: &Settings, id: SettingId) -> Option<&'static str> {
    let upscaler = settings.known(SettingId::Upscaler);
    match id {
        SettingId::RrMode if !rr_active(settings) => Some("Needs DLSS RR"),
        SettingId::DlssPreset if rr_controls(settings, id)
            || upscaler.is_some_and(|u| u != value::UPSCALER_DLSS) => Some("DLSS only"),
        SettingId::UpscaleQuality if rr_controls(settings, id) => Some("Using RR Mode"),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Settings {
    values: [u8; SETTING_COUNT],
    unknown: u64,
}

impl Default for Settings {
    fn default() -> Self {
        Self::defaults()
    }
}

impl Settings {
    pub fn defaults() -> Self {
        Self {
            values: CATALOG.map(|s| s.default),
            unknown: 0,
        }
    }

    pub fn get(&self, id: SettingId) -> u8 {
        self.values[id.index()]
    }

    /// The value the host is known to hold, or `None` when it holds a choice this menu cannot show.
    pub fn known(&self, id: SettingId) -> Option<u8> {
        self.is_known(id).then(|| self.get(id))
    }

    pub fn is_known(&self, id: SettingId) -> bool {
        self.unknown & (1 << id.index()) == 0
    }

    /// Marks the host's value as a choice outside this menu's options, so it is shown and kept as is.
    pub fn with_unknown(mut self, id: SettingId) -> Self {
        self.values[id.index()] = 0;
        self.unknown |= 1 << id.index();
        self
    }

    pub fn is_on(&self, id: SettingId) -> bool {
        self.get(id) != value::OFF
    }

    pub fn set(&mut self, id: SettingId, v: u8) -> bool {
        let max = id.spec().options.len() as u8 - 1;
        let v = v.min(max);
        let changed = self.values[id.index()] != v || !self.is_known(id);
        self.values[id.index()] = v;
        self.unknown &= !(1 << id.index());
        changed
    }

    pub fn with(mut self, id: SettingId, v: u8) -> Self {
        self.set(id, v);
        self
    }

    pub fn label(&self, id: SettingId) -> &'static str {
        if !self.is_known(id) {
            return CUSTOM;
        }
        id.spec().options[self.get(id) as usize]
    }

    pub fn stepped(&self, id: SettingId, delta: i32, wrap: bool) -> u8 {
        let n = id.spec().options.len() as i32;
        if !self.is_known(id) {
            return if delta > 0 { 0 } else { (n - 1) as u8 };
        }
        let v = self.get(id) as i32 + delta;
        if wrap {
            v.rem_euclid(n) as u8
        } else {
            v.clamp(0, n - 1) as u8
        }
    }
}

pub const MAX_ROWS: usize = SETTING_COUNT;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rows {
    ids: [SettingId; MAX_ROWS],
    len: usize,
}

impl Rows {
    pub fn for_tab(tab: Tab, advanced: bool) -> Self {
        let mut ids = [SettingId::Upscaler; MAX_ROWS];
        let mut len = 0;
        for s in &CATALOG {
            let on_tab = match tab {
                Tab::Quick => s.quick,
                t => s.home == t,
            };
            if on_tab && (advanced || !s.advanced) && s.id.listed() {
                ids[len] = s.id;
                len += 1;
            }
        }
        Self { ids, len }
    }

    pub fn as_slice(&self) -> &[SettingId] {
        &self.ids[..self.len]
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_is_indexed_by_id() {
        for (i, s) in CATALOG.iter().enumerate() {
            assert_eq!(s.id.index(), i);
            assert_eq!(SettingId::ALL[i], s.id);
            assert!((s.default as usize) < s.options.len());
            if s.control == Control::Toggle {
                assert_eq!(s.options, OFF_ON);
            }
        }
    }

    #[test]
    fn every_tab_has_rows_and_quick_holds_ten() {
        for tab in Tab::ALL {
            if tab == Tab::Achievements {
                continue;
            }
            for advanced in [false, true] {
                let rows = Rows::for_tab(tab, advanced);
                assert!(!rows.is_empty(), "{tab:?} {advanced}");
                assert!(rows.len() <= MAX_ROWS, "{tab:?} {advanced}");
            }
        }
        assert_eq!(Rows::for_tab(Tab::Quick, false).len(), 10);
    }

    #[test]
    fn the_quick_tab_holds_only_rows_that_apply_without_a_restart() {
        for advanced in [false, true] {
            for &id in Rows::for_tab(Tab::Quick, advanced).as_slice() {
                assert_ne!(id.spec().when, When::Start, "{id:?}");
            }
        }
        let quick = Rows::for_tab(Tab::Quick, false);
        assert_eq!(
            quick.as_slice(),
            &[
                SettingId::Upscaler,
                SettingId::UpscaleQuality,
                SettingId::FrameGen,
                SettingId::Reflex,
                SettingId::Refresh,
                SettingId::HdrPeak,
                SettingId::Sharpening,
                SettingId::TextureDetail,
                SettingId::MotionBlur,
                SettingId::PerfHud,
            ]
        );
        assert!(Rows::for_tab(Tab::Upscaling, false).as_slice().contains(&SettingId::StreamlineFg));
        assert!(Rows::for_tab(Tab::Display, false).as_slice().contains(&SettingId::RtQuality));
        assert!(Rows::for_tab(Tab::Upscaling, true).as_slice().contains(&SettingId::RrMode));
        assert!(!Rows::for_tab(Tab::Upscaling, false).as_slice().contains(&SettingId::RrMode));
    }

    #[test]
    fn the_new_live_rows_carry_their_choices_and_timing() {
        assert_eq!(SettingId::TextureDetail.spec().options, &["Full", "1 level down", "2 levels down"]);
        assert_eq!(SettingId::TextureDetail.spec().when, When::Now);
        assert_eq!(SettingId::MotionBlur.spec().when, When::Reset);
        assert_eq!(SettingId::MotionBlur.spec().control, Control::Choice);
        assert_eq!(SettingId::RrMode.spec().options.len(), 6);
        assert_eq!(SettingId::RrMode.spec().home, Tab::Upscaling);
        assert_eq!(SettingId::Refresh.spec().when, When::Now);
        assert_eq!(SettingId::Reflex.spec().when, When::Now);
        assert_eq!(SettingId::UpscaleQuality.spec().when, When::Reset);
    }

    #[test]
    fn simple_mode_hides_only_advanced_rows() {
        let simple = Rows::for_tab(Tab::Upscaling, false);
        let advanced = Rows::for_tab(Tab::Upscaling, true);
        assert!(!simple.as_slice().contains(&SettingId::DlssPreset));
        assert!(advanced.as_slice().contains(&SettingId::DlssPreset));
        assert!(simple.as_slice().contains(&SettingId::StreamlineFg));
    }

    #[test]
    fn set_clamps_and_steps_wrap_or_stop() {
        let mut s = Settings::defaults();
        assert!(s.set(SettingId::FrameGen, 9));
        assert_eq!(s.get(SettingId::FrameGen), value::FG_6X);
        assert_eq!(s.stepped(SettingId::FrameGen, 1, true), value::FG_OFF);
        assert_eq!(s.stepped(SettingId::FrameGen, 1, false), value::FG_6X);
        assert!(!s.set(SettingId::FrameGen, value::FG_6X));
    }

    #[test]
    fn frame_generation_steps_live_from_2x_to_4x_and_up_to_6x() {
        let mut s = Settings::defaults().with(SettingId::FrameGen, value::FG_2X);
        assert_eq!(s.label(SettingId::FrameGen), "2×");
        let to = s.stepped(SettingId::FrameGen, 2, false);
        assert_eq!(to, value::FG_4X);
        assert!(s.set(SettingId::FrameGen, to));
        assert_eq!(s.label(SettingId::FrameGen), "4×");
        assert_eq!(s.stepped(SettingId::FrameGen, 9, false), value::FG_6X);
        assert_eq!(SettingId::FrameGen.spec().options, &["Off", "2×", "3×", "4×", "5×", "6×"]);
    }

    #[test]
    fn an_unknown_host_value_reads_custom_and_any_edit_replaces_it() {
        let s = Settings::defaults().with_unknown(SettingId::Refresh);
        assert_eq!(s.label(SettingId::Refresh), CUSTOM);
        assert_eq!(s.known(SettingId::Refresh), None);
        assert_eq!(s.stepped(SettingId::Refresh, 1, false), 0);
        assert_eq!(s.stepped(SettingId::Refresh, -1, false), value::FPS_240);
        let mut edited = s;
        assert!(edited.set(SettingId::Refresh, s.get(SettingId::Refresh)));
        assert_eq!(edited.known(SettingId::Refresh), Some(value::FPS_UNLIMITED));
        assert_eq!(edited.label(SettingId::Refresh), "Unlimited");
        assert_ne!(s, edited);
    }

    #[test]
    fn defaults_match_what_the_game_runs_with_nothing_saved() {
        let s = Settings::defaults();
        assert_eq!(s.label(SettingId::FrameGen), "Off");
        assert_eq!(s.label(SettingId::UpscaleQuality), "Performance");
        assert_eq!(s.label(SettingId::MenuStyle), "Quick Panel");
        assert_eq!(SettingId::Upscaler.spec().options[3], "Off");
        assert_eq!(s.get(SettingId::PadChord), value::ON, "Start and Select open the quick panel");
        assert_eq!(s.label(SettingId::PadFirstPerson), "L3 + R3");
        assert_eq!(s.label(SettingId::WindowMode), "Borderless");
        assert_eq!(s.label(SettingId::HdrBrightness), "1.00");
        assert_eq!(s.label(SettingId::SharpenMode), "NVIDIA NIS");
        assert_eq!((s.get(SettingId::DsTriggers), s.get(SettingId::DsHaptics)), (value::ON, value::ON));
    }

    #[test]
    fn pc_port_rows_are_honest_about_when_they_apply() {
        for (id, when) in [
            (SettingId::WindowMode, When::Now),
            (SettingId::HdrBrightness, When::Now),
            (SettingId::SharpenMode, When::Now),
            (SettingId::PadFirstPerson, When::Now),
            (SettingId::DsTriggers, When::Now),
            (SettingId::DsHaptics, When::Now),
        ] {
            assert_eq!(id.spec().when, when, "{id:?}");
        }
        let brightness = SettingId::HdrBrightness.spec();
        assert_eq!(brightness.control, Control::Slider);
        assert_eq!((brightness.options.len(), brightness.options[0], brightness.options[30]), (31, "0.50", "2.00"));
    }

    #[test]
    fn the_controller_chord_is_a_live_controls_toggle() {
        let spec = SettingId::PadChord.spec();
        assert_eq!(spec.label, "Controller Menu Chord");
        assert_eq!((spec.home, spec.when, spec.control), (Tab::Controls, When::Now, Control::Toggle));
        assert!(Rows::for_tab(Tab::Controls, false).as_slice().contains(&SettingId::PadChord));
        assert!(!Rows::for_tab(Tab::Quick, true).as_slice().contains(&SettingId::PadChord));
        assert!(spec.blurb[0].contains("F10") && spec.blurb[1].contains("Start+Select"));
    }

    #[test]
    fn badges_never_promise_instant_apply_for_reset_or_start() {
        assert_eq!(When::Now.badge(), "Live");
        assert_eq!(When::Reset.badge(), "Resets frame");
        assert_eq!(When::Start.badge(), "Restart needed");
        assert_eq!(SettingId::StreamlineFg.spec().when, When::Start);
        assert_eq!(SettingId::RtQuality.spec().when, When::Start);
        assert_eq!(SettingId::FrameWarp.spec().when, When::Start);
        assert_eq!(SettingId::DlssNr.spec().when, When::Start);
        assert!(Rows::for_tab(Tab::Upscaling, true).as_slice().contains(&SettingId::FrameWarp));
        assert!(!Rows::for_tab(Tab::Upscaling, false).as_slice().contains(&SettingId::FrameWarp));
    }

    #[test]
    fn dlss5_neural_rendering_is_listed_on_no_tab_in_either_view() {
        assert_eq!(UNLISTED, [SettingId::DlssNr]);
        for tab in Tab::ALL {
            for advanced in [false, true] {
                let expected: Vec<SettingId> = CATALOG
                    .iter()
                    .filter(|s| match tab {
                        Tab::Quick => s.quick,
                        t => s.home == t,
                    })
                    .filter(|s| advanced || !s.advanced)
                    .map(|s| s.id)
                    .filter(|&id| id != SettingId::DlssNr)
                    .collect();
                assert_eq!(Rows::for_tab(tab, advanced).as_slice(), expected.as_slice(), "{tab:?} {advanced}");
            }
        }
        assert!(SettingId::ALL.into_iter().filter(|&id| !id.listed()).eq([SettingId::DlssNr]));
    }
}

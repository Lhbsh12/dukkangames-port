#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum UiLocale {
    #[default]
    En,
    Ar,
}

impl UiLocale {
    pub fn is_rtl(self) -> bool {
        matches!(self, UiLocale::Ar)
    }

    pub fn toggle(self) -> Self {
        match self {
            UiLocale::En => UiLocale::Ar,
            UiLocale::Ar => UiLocale::En,
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            UiLocale::En => "en",
            UiLocale::Ar => "ar",
        }
    }

    pub fn tag(self) -> &'static str {
        self.code()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum When {
    Now,
    Reset,
    Start,
}

impl When {
    pub fn badge(self) -> &'static str {
        self.badge_for(UiLocale::En)
    }

    pub fn badge_for(self, locale: UiLocale) -> &'static str {
        match (locale, self) {
            (UiLocale::En, When::Now) => "Live",
            (UiLocale::En, When::Reset) => "Resets frame",
            (UiLocale::En, When::Start) => "Restart needed",
            (UiLocale::Ar, When::Now) => "فوري",
            (UiLocale::Ar, When::Reset) => "إعادة ضبط الإطار",
            (UiLocale::Ar, When::Start) => "يتطلب إعادة التشغيل",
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
        self.label_for(UiLocale::En)
    }

    pub fn label_for(self, locale: UiLocale) -> &'static str {
        match (locale, self) {
            (UiLocale::En, Tab::Quick) => "Quick",
            (UiLocale::En, Tab::Upscaling) => "Graphics",
            (UiLocale::En, Tab::Display) => "Display & HDR",
            (UiLocale::En, Tab::Controls) => "Controls & Audio",
            (UiLocale::En, Tab::Visuals) => "Visuals & Post-FX",
            (UiLocale::En, Tab::Achievements) => "Achievements",
            (UiLocale::Ar, Tab::Quick) => "سريع",
            (UiLocale::Ar, Tab::Upscaling) => "الرسوميات والدقة",
            (UiLocale::Ar, Tab::Display) => "العرض وHDR",
            (UiLocale::Ar, Tab::Controls) => "التحكم والصوت",
            (UiLocale::Ar, Tab::Visuals) => "المؤثرات البصرية",
            (UiLocale::Ar, Tab::Achievements) => "الإنجازات",
        }
    }

    pub(crate) fn short_label(self) -> &'static str {
        self.short_label_for(UiLocale::En)
    }

    pub fn short_label_for(self, locale: UiLocale) -> &'static str {
        match (locale, self) {
            (UiLocale::En, Tab::Quick) => "Quick",
            (UiLocale::En, Tab::Upscaling) => "Graphics",
            (UiLocale::En, Tab::Display) => "Display",
            (UiLocale::En, Tab::Controls) => "Controls",
            (UiLocale::En, Tab::Visuals) => "Visuals",
            (UiLocale::En, Tab::Achievements) => "Achievements",
            (UiLocale::Ar, Tab::Quick) => "سريع",
            (UiLocale::Ar, Tab::Upscaling) => "الرسوميات",
            (UiLocale::Ar, Tab::Display) => "العرض",
            (UiLocale::Ar, Tab::Controls) => "التحكم",
            (UiLocale::Ar, Tab::Visuals) => "المؤثرات",
            (UiLocale::Ar, Tab::Achievements) => "الإنجازات",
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
    Language,
}

pub const SETTING_COUNT: usize = 42;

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
        SettingId::Language,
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

impl SettingSpec {
    pub fn label_for(&self, locale: UiLocale) -> &'static str {
        match locale {
            UiLocale::En => self.label,
            UiLocale::Ar => arabic_setting_label(self.id).unwrap_or(self.label),
        }
    }

    pub fn blurb_for(&self, locale: UiLocale) -> [&'static str; 2] {
        match locale {
            UiLocale::En => self.blurb,
            UiLocale::Ar => arabic_setting_blurb(self.id),
        }
    }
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
    pub const LANG_EN: u8 = 0;
    pub const LANG_AR: u8 = 1;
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
            "Renders lower and rebuilds a sharp image.",
            "Off uses the game scaler; DLSS suits NVIDIA.",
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
            "Sets internal render scale below screen size.",
            "Performance boosts FPS; Native keeps every pixel.",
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
            "Selects which NVIDIA AI model cleans the frame.",
            "Most players can leave this alone.",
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
            "Uses NVIDIA AI to denoise ray-traced lighting.",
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
            "Sets render scale while Ray Reconstruction runs.",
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
            "Generates extra frames for smoother motion.",
            "Best above 60 FPS; adds slight input delay.",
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
            "Cuts input lag between action and display.",
            "Boost pushes clocks higher for extra power use.",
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
            "Tunes ray-traced lighting cleanup per frame.",
            "Crisp and Max sharpen fine details.",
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
            "Caps maximum frames rendered per second.",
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
            "Unlocks brighter highlights and HDR colour.",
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
            "Match your screen to avoid clipped highlights.",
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
            "Lower detail saves VRAM and steadies pacing.",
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
            "Shows live frame rate and latency on screen.",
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
            "Auto tracks your active gamepad or keyboard.",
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
            "Disables slide and fade animations here.",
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
            "Shows a brief hotkey hint at game startup.",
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
            "Off: Start/Select act instantly; F10 opens menu.",
            "On: Start+Select also opens it (slight delay).",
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
            "Warps frames with late input before display.",
            "Uses native presenter only; restart needed.",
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
            "Experimental: relights frames with DLSS 5.",
            "Needs DLSS or RR and a supported GPU driver.",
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
            "200 nits is reference; adjusts brightness live.",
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
            "Enables mouse and keyboard alongside gamepads.",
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
            "Uses W/S to drive and Space for handbrake.",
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
        blurb: ["Enables the heat distortion effect.", "Controls heat shimmer on cars and scenery."],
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
        blurb: ["Enables scene depth-of-field blur.", "Affects focus blur in scenes and cutscenes."],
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
        blurb: ["Toggles 1st and 3rd person on a controller.", "Changes apply straight away."],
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
        blurb: ["Plays game audio via DualSense haptics.", "Changes apply immediately."],
    },
    SettingSpec {
        id: SettingId::Language,
        label: "Language",
        home: Tab::Controls,
        quick: false,
        advanced: false,
        when: When::Now,
        control: Control::Choice,
        options: &["English", "العربية"],
        default: 0,
        blurb: [
            "Switches the overlay between English and Arabic.",
            "Applies live without restarting the game.",
        ],
    },
];

fn arabic_setting_label(id: SettingId) -> Option<&'static str> {
    Some(match id {
        SettingId::Upscaler => "رافع الدقة",
        SettingId::UpscaleQuality => "جودة رفع الدقة",
        SettingId::DlssPreset => "إعداد DLSS المسبق",
        SettingId::RayReconstruction => "إعادة بناء الأشعة",
        SettingId::RrMode => "وضع إعادة بناء الأشعة",
        SettingId::FrameGen => "توليد الإطارات",
        SettingId::StreamlineFg => "محرك توليد الإطارات",
        SettingId::Reflex => "NVIDIA Reflex",
        SettingId::RtQuality => "جودة تتبع الأشعة",
        SettingId::Refresh => "حد معدل الإطارات",
        SettingId::Hdr => "إخراج HDR",
        SettingId::HdrPeak => "ذروة سطوع HDR",
        SettingId::Sharpening => "الحدّة",
        SettingId::TextureDetail => "تفاصيل الخامات",
        SettingId::MotionBlur => "ضبابية الحركة",
        SettingId::PerfHud => "شاشة الأداء (F9)",
        SettingId::Prompts => "أيقونات الأزرار",
        SettingId::ReduceMotion => "تقليل الحركة",
        SettingId::BootHint => "تلميح البدء",
        SettingId::MenuStyle => "نمط القائمة",
        SettingId::PadChord => "اختصار قائمة يد التحكم",
        SettingId::FrameWarp => "Reflex 2 Frame Warp (تجريبي)",
        SettingId::DlssNr => "DLSS 5 Neural Rendering (تجريبي)",
        SettingId::HdrPaperWhite => "بياض الورق لـ HDR",
        SettingId::KbmEnabled => "لوحة المفاتيح والفأرة",
        SettingId::KeyboardDriving => "القيادة بلوحة المفاتيح",
        SettingId::HeatHaze => "تموّج الحرارة",
        SettingId::DepthOfField => "عمق المجال",
        SettingId::Vignette => "تعتيم الحواف",
        SettingId::Resolution => "الدقة",
        SettingId::Vsync => "المزامنة العمودية",
        SettingId::RtGiUltra => "RT GI Ultra",
        SettingId::ControlPreset => "تخطيط المفاتيح والفأرة",
        SettingId::FirstPerson => "منظور الشخص الأول",
        SettingId::TouchpadMap => "إيماءات لوحة اللمس للخريطة",
        SettingId::PadFirstPerson => "اختصار منظور الشخص الأول",
        SettingId::WindowMode => "وضع النافذة",
        SettingId::HdrBrightness => "سطوع HDR",
        SettingId::SharpenMode => "نمط الحدّة",
        SettingId::DsTriggers => "الأزرار التكيفية DualSense",
        SettingId::DsHaptics => "الاهتزاز اللمسي DualSense",
        SettingId::Language => "اللغة",
    })
}

fn arabic_setting_blurb(id: SettingId) -> [&'static str; 2] {
    match id {
        SettingId::Upscaler => [
            "يرفع دقة الصورة بوضوح عالٍ وأداء أعلى.",
            "إيقاف يُبقي رافع اللعبة؛ DLSS لبطاقات NVIDIA.",
        ],
        SettingId::UpscaleQuality => [
            "يضبط دقة التصيير مقارنة بحجم الشاشة.",
            "أداء لأعلى إطارات؛ أصلي يحفظ كل بكسل.",
        ],
        SettingId::DlssPreset => [
            "يختار نموذج الذكاء لتحسين صورة DLSS.",
            "تلقائي يختار الإعداد الأنسب حسب الجودة.",
        ],
        SettingId::RayReconstruction => [
            "ينقّي إضاءة وانعكاس الأشعة بالذكاء.",
            "يتطلب تفعيل DLSS كرافع دقة.",
        ],
        SettingId::RrMode => [
            "يحدد دقة الصورة مع إعادة بناء الأشعة.",
            "تلقائي يتبع جودة رفع الدقة تلقائياً.",
        ],
        SettingId::FrameGen => [
            "يولّد إطارات إضافية لحركة أكثر سلاسة.",
            "يفضّل فوق 60 إطاراً لتقليل التأخير.",
        ],
        SettingId::StreamlineFg => [
            "يختار المحرك المسؤول عن توليد الإطارات.",
            "يُطبّق في المرة القادمة عند تشغيل اللعبة.",
        ],
        SettingId::Reflex => [
            "يقلّل زمن الاستجابة بين الزر والشاشة.",
            "وضع المعزّز يرفع التردد لطاقة أعلى.",
        ],
        SettingId::RtQuality => [
            "يضبط جودة تنقية إضاءة تتبع الأشعة.",
            "الوضع الحاد والأقصى يمنحان تفاصيل أوضح.",
        ],
        SettingId::Refresh => [
            "يحدّد سقف الإطارات بالثانية للاستقرار.",
            "تثبيت المعدل يقلّل تقلب الأداء وحرارة المراوح.",
        ],
        SettingId::Hdr => [
            "سطوع أقوى وألوان أغنى لشاشات HDR.",
            "فعّله فقط إذا كانت شاشتك تدعم HDR.",
        ],
        SettingId::HdrPeak => [
            "يحدد ذروة سطوع شاشتك بوحدة nit.",
            "طابقه مع مواصفات الشاشة لمنع قص السطوع.",
        ],
        SettingId::Sharpening => [
            "يبرز التفاصيل الدقيقة في الصورة المرفوعة.",
            "القيم المرتفعة جداً قد تجعل الحواف حادة.",
        ],
        SettingId::TextureDetail => [
            "خفض التفاصيل يوفّر VRAM ويثبّت الإطارات.",
            "خفّضه عند امتلاء الذاكرة؛ كامل أوضح جودة.",
        ],
        SettingId::MotionBlur => [
            "يضبط شدة التمويه أثناء الحركة السريعة.",
            "100% هي الشدة القياسية للعبة.",
        ],
        SettingId::PerfHud => [
            "يعرض الإطارات وVRAM وزمن الإطار.",
            "اضغط F9 في أي وقت للتبديل بين الأوضاع.",
        ],
        SettingId::Prompts => [
            "يختار شكل أيقونات الأزرار الظاهرة داخل اللعبة.",
            "تلقائي يتبع يد التحكم أو لوحة المفاتيح.",
        ],
        SettingId::ReduceMotion => [
            "يعطّل حركات الانزلاق والتلاشي بالقائمة.",
            "يُطبّق فوراً عند التغيير.",
        ],
        SettingId::BootHint => [
            "يعرض تذكير مفاتيح القائمة عند البدء.",
            "يختفي تلقائياً بعد بضع ثوانٍ.",
        ],
        SettingId::MenuStyle => [
            "يحدد القائمة عند الضغط على F10 أو اختصار اليد.",
            "القائمة الكاملة تعرض جميع إعدادات اللعبة والطبقة.",
        ],
        SettingId::PadChord => [
            "إيقاف: Start وSelect يعملان فوراً؛ F10 للقائمة.",
            "تشغيل: Start+Select يفتح القائمة بتأخير طفيف.",
        ],
        SettingId::FrameWarp => [
            "تجريبي: يعدّل المشهد بآخر إدخال قبل العرض.",
            "يتطلب إعادة التشغيل ولا يدعم Streamline/XeSS FG.",
        ],
        SettingId::DlssNr => [
            "تجريبي: يعيد إضاءة الإطارات عبر DLSS 5.",
            "يتطلب DLSS أو RR وتحديث تعريف داعم.",
        ],
        SettingId::HdrPaperWhite => [
            "يضبط سطوع الدرجات المتوسطة في وضع HDR.",
            "200 nits قيمة مرجعية؛ عدّلها حسب إضاءة الغرفة.",
        ],
        SettingId::KbmEnabled => [
            "يفعّل لوحة المفاتيح والفأرة مع يد التحكم.",
            "يُطبّق فوراً دون إعادة تشغيل اللعبة.",
        ],
        SettingId::KeyboardDriving => [
            "يستخدم W/S للقيادة وSpace لفرامل اليد.",
            "يُطبّق فوراً دون إعادة تشغيل اللعبة.",
        ],
        SettingId::HeatHaze => [
            "يفعّل تأثير تموّج الحرارة في المشهد.",
            "يظهر حول المركبات والمناطق الحارة.",
        ],
        SettingId::DepthOfField => [
            "يفعّل ضبابية عمق المجال في المشهد.",
            "قد يؤثر على تركيز الكاميرا بالمشاهد واللعب.",
        ],
        SettingId::Vignette => [
            "يفعّل تعتيم حواف الشاشة لإبراز الوسط.",
            "أوقفه لتفتيح زوايا الصورة.",
        ],
        SettingId::Resolution => [
            "يحدد دقة عرض اللعبة عند البدء.",
            "مطابقة الشاشة تستخدم حجم شاشة المشغّل.",
        ],
        SettingId::Vsync => [
            "يزامن عرض الإطارات مع تحديث الشاشة.",
            "يُطبّق فوراً عند التغيير.",
        ],
        SettingId::RtGiUltra => [
            "يفعّل المستوى الأعلى للإضاءة الشاملة RT GI.",
            "يُطبّق في المرة القادمة عند تشغيل اللعبة.",
        ],
        SettingId::ControlPreset => [
            "يختار تخطيط أزرار لوحة المفاتيح والفأرة.",
            "يُطبّق فوراً عند التغيير.",
        ],
        SettingId::FirstPerson => [
            "يبدّل كاميرا اللعب للمنظور الأول (أو F7).",
            "يُطبّق سيراً على الأقدام وأثناء القيادة.",
        ],
        SettingId::TouchpadMap => [
            "اسحب للتحريك وقرّب بالإصبعين على الخريطة.",
            "تبقى نقرات لوحة اللمس على وظيفتها المعتادة.",
        ],
        SettingId::PadFirstPerson => [
            "يبدّل بين المنظور الأول والثالث عبر يد التحكم.",
            "يُطبّق فوراً عند التغيير.",
        ],
        SettingId::WindowMode => [
            "يحدد طريقة ملء نافذة اللعبة للشاشة.",
            "يُطبّق فوراً عند التغيير.",
        ],
        SettingId::HdrBrightness => [
            "يعدّل مقياس سطوع HDR دون ذروة الإضاءة.",
            "يُطبّق فوراً عند التغيير.",
        ],
        SettingId::SharpenMode => [
            "يختار المرشّح المستخدم لزيادة حدّة الصورة.",
            "يُطبّق فوراً عند التغيير.",
        ],
        SettingId::DsTriggers => [
            "يفعّل مقاومة الأزرار التكيفية في DualSense.",
            "يُطبّق فوراً عند التغيير.",
        ],
        SettingId::DsHaptics => [
            "يبث تأثيرات الصوت عبر الاهتزاز اللمسي في DualSense.",
            "يُطبّق فوراً عند التغيير.",
        ],
        SettingId::Language => [
            "يبدّل لغة الواجهة بين الإنجليزية والعربية.",
            "يُطبّق فوراً دون إعادة تشغيل اللعبة.",
        ],
    }
}

fn arabic_option_label(_id: SettingId, _value_idx: u8, fallback: &'static str) -> &'static str {
    match fallback {
        "Off" => "إيقاف",
        "On" => "تشغيل",
        "On + Boost" => "تشغيل + معزّز",
        "Performance" => "أداء",
        "Balanced" => "متوازن",
        "Quality" => "جودة",
        "Native" => "أصلي",
        "Auto" => "تلقائي",
        "Ultra Perf" => "أداء فائق",
        "Preset J" => "نموذج J",
        "Preset K" => "نموذج K",
        "Preset L" => "نموذج L",
        "Preset M" => "نموذج M",
        "Default (stock)" => "الافتراضي",
        "Crisp" => "حاد",
        "Max" => "أقصى",
        "Unlimited" => "بلا حد",
        "Full" => "كامل",
        "1 level down" => "أقل بمستوى 1",
        "2 levels down" => "أقل بمستويين",
        "Compact" => "مختصر",
        "Expanded" => "موسّع",
        "Detailed" => "مفصّل",
        "Keyboard" => "لوحة المفاتيح",
        "Quick Panel" => "اللوحة السريعة",
        "Full Menu" => "القائمة الكاملة",
        "Match monitor" => "مطابقة الشاشة",
        "Stock" => "قياسي",
        "Vodka" => "فودكا",
        "Classic" => "كلاسيكي",
        "NVIDIA Streamline" => "إنفيديا Streamline",
        "30 FPS" => "30 إطار/ث",
        "60 FPS" => "60 إطار/ث",
        "120 FPS" => "120 إطار/ث",
        "240 FPS" => "240 إطار/ث",
        "80 nits" => "80 شمعة",
        "100 nits" => "100 شمعة",
        "120 nits" => "120 شمعة",
        "150 nits" => "150 شمعة",
        "180 nits" => "180 شمعة",
        "200 nits" => "200 شمعة",
        "220 nits" => "220 شمعة",
        "250 nits" => "250 شمعة",
        "300 nits" => "300 شمعة",
        "350 nits" => "350 شمعة",
        "400 nits" => "400 شمعة",
        "450 nits" => "450 شمعة",
        "500 nits" => "500 شمعة",
        "600 nits" => "600 شمعة",
        "700 nits" => "700 شمعة",
        "800 nits" => "800 شمعة",
        "900 nits" => "900 شمعة",
        "1000 nits" => "1000 شمعة",
        "1100 nits" => "1100 شمعة",
        "1200 nits" => "1200 شمعة",
        "1300 nits" => "1300 شمعة",
        "1400 nits" => "1400 شمعة",
        "1500 nits" => "1500 شمعة",
        "1600 nits" => "1600 شمعة",
        "1700 nits" => "1700 شمعة",
        "1800 nits" => "1800 شمعة",
        "1900 nits" => "1900 شمعة",
        "2000 nits" => "2000 شمعة",
        "2100 nits" => "2100 شمعة",
        "2200 nits" => "2200 شمعة",
        "2300 nits" => "2300 شمعة",
        "2400 nits" => "2400 شمعة",
        "2500 nits" => "2500 شمعة",
        "2600 nits" => "2600 شمعة",
        "2700 nits" => "2700 شمعة",
        "2800 nits" => "2800 شمعة",
        "2900 nits" => "2900 شمعة",
        "3000 nits" => "3000 شمعة",
        "3100 nits" => "3100 شمعة",
        "3200 nits" => "3200 شمعة",
        "3300 nits" => "3300 شمعة",
        "3400 nits" => "3400 شمعة",
        "3500 nits" => "3500 شمعة",
        "3600 nits" => "3600 شمعة",
        "3700 nits" => "3700 شمعة",
        "3800 nits" => "3800 شمعة",
        "3900 nits" => "3900 شمعة",
        "4000 nits" => "4000 شمعة",
        "4100 nits" => "4100 شمعة",
        "4200 nits" => "4200 شمعة",
        "4300 nits" => "4300 شمعة",
        "4400 nits" => "4400 شمعة",
        "4500 nits" => "4500 شمعة",
        "4600 nits" => "4600 شمعة",
        "4700 nits" => "4700 شمعة",
        "4800 nits" => "4800 شمعة",
        "4900 nits" => "4900 شمعة",
        "5000 nits" => "5000 شمعة",
        "5100 nits" => "5100 شمعة",
        "5200 nits" => "5200 شمعة",
        "5300 nits" => "5300 شمعة",
        "5400 nits" => "5400 شمعة",
        "5500 nits" => "5500 شمعة",
        "5600 nits" => "5600 شمعة",
        "5700 nits" => "5700 شمعة",
        "5800 nits" => "5800 شمعة",
        "5900 nits" => "5900 شمعة",
        "6000 nits" => "6000 شمعة",
        "6100 nits" => "6100 شمعة",
        "6200 nits" => "6200 شمعة",
        "6300 nits" => "6300 شمعة",
        "6400 nits" => "6400 شمعة",
        "6500 nits" => "6500 شمعة",
        "6600 nits" => "6600 شمعة",
        "6700 nits" => "6700 شمعة",
        "6800 nits" => "6800 شمعة",
        "6900 nits" => "6900 شمعة",
        "7000 nits" => "7000 شمعة",
        "7100 nits" => "7100 شمعة",
        "7200 nits" => "7200 شمعة",
        "7300 nits" => "7300 شمعة",
        "7400 nits" => "7400 شمعة",
        "7500 nits" => "7500 شمعة",
        "7600 nits" => "7600 شمعة",
        "7700 nits" => "7700 شمعة",
        "7800 nits" => "7800 شمعة",
        "7900 nits" => "7900 شمعة",
        "8000 nits" => "8000 شمعة",
        "8100 nits" => "8100 شمعة",
        "8200 nits" => "8200 شمعة",
        "8300 nits" => "8300 شمعة",
        "8400 nits" => "8400 شمعة",
        "8500 nits" => "8500 شمعة",
        "8600 nits" => "8600 شمعة",
        "8700 nits" => "8700 شمعة",
        "8800 nits" => "8800 شمعة",
        "8900 nits" => "8900 شمعة",
        "9000 nits" => "9000 شمعة",
        "9100 nits" => "9100 شمعة",
        "9200 nits" => "9200 شمعة",
        "9300 nits" => "9300 شمعة",
        "9400 nits" => "9400 شمعة",
        "9500 nits" => "9500 شمعة",
        "9600 nits" => "9600 شمعة",
        "9700 nits" => "9700 شمعة",
        "9800 nits" => "9800 شمعة",
        "9900 nits" => "9900 شمعة",
        "10000 nits" => "10000 شمعة",
        "Borderless" => "بلا حدود",
        "Fullscreen" => "ملء الشاشة",
        "Windowed" => "نافذة",
        "Steam Right Grip" => "مقبض Steam الأيمن",
        _ => fallback,
    }
}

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
    row_disabled_reason_for(settings, id, UiLocale::En)
}

pub fn row_disabled_reason_for(
    settings: &Settings,
    id: SettingId,
    locale: UiLocale,
) -> Option<&'static str> {
    let upscaler = settings.known(SettingId::Upscaler);
    match (locale, id) {
        (UiLocale::Ar, SettingId::RrMode) if !rr_active(settings) => Some("يتطلب DLSS RR"),
        (UiLocale::Ar, SettingId::DlssPreset)
            if rr_controls(settings, id)
                || upscaler.is_some_and(|u| u != value::UPSCALER_DLSS) =>
        {
            Some("لـ DLSS فقط")
        }
        (UiLocale::Ar, SettingId::UpscaleQuality) if rr_controls(settings, id) => {
            Some("يستخدم وضع RR")
        }
        (UiLocale::En, SettingId::RrMode) if !rr_active(settings) => Some("Needs DLSS RR"),
        (UiLocale::En, SettingId::DlssPreset)
            if rr_controls(settings, id)
                || upscaler.is_some_and(|u| u != value::UPSCALER_DLSS) =>
        {
            Some("DLSS only")
        }
        (UiLocale::En, SettingId::UpscaleQuality) if rr_controls(settings, id) => {
            Some("Using RR Mode")
        }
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

    pub fn label_for(&self, id: SettingId, locale: UiLocale) -> &'static str {
        if !self.is_known(id) {
            return match locale {
                UiLocale::En => CUSTOM,
                UiLocale::Ar => "مخصّص",
            };
        }
        let fallback = id.spec().options[self.get(id) as usize];
        match locale {
            UiLocale::En => fallback,
            UiLocale::Ar => arabic_option_label(id, self.get(id), fallback),
        }
    }

    pub fn label(&self, id: SettingId) -> &'static str {
        self.label_for(id, UiLocale::En)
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

    #[test]
    fn arabic_lock_and_option_labels_localize_non_ascii() {
        let s_fsr = Settings::defaults().with(SettingId::Upscaler, 1); // FSR
        assert_eq!(row_disabled_reason(&s_fsr, SettingId::DlssPreset), Some("DLSS only"));
        let ar_reason = row_disabled_reason_for(&s_fsr, SettingId::DlssPreset, UiLocale::Ar).unwrap();
        assert!(!ar_reason.is_ascii());

        let ar_lock = crate::host::LockReason::Override.label_for(UiLocale::Ar);
        assert!(!ar_lock.is_ascii());
        assert_eq!(crate::host::LockReason::Override.label(), "Locked by [overrides]");

        for (id, val) in [
            (SettingId::ControlPreset, 1), // Vodka
            (SettingId::StreamlineFg, 1),  // NVIDIA Streamline
            (SettingId::Refresh, value::FPS_60),
            (SettingId::HdrPeak, 6),       // 1000 nits
        ] {
            let s = Settings::defaults().with(id, val);
            assert!(!s.label_for(id, UiLocale::Ar).is_ascii(), "{id:?}");
        }
    }
}

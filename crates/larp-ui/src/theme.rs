#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Rgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Rgba {
    pub const fn hex(v: u32) -> Self {
        Self {
            r: (v >> 16) as u8,
            g: (v >> 8) as u8,
            b: v as u8,
            a: 255,
        }
    }

    pub const fn with_alpha(self, a: u8) -> Self {
        Self { a, ..self }
    }

    pub fn alpha(self, a: f32) -> Self {
        Self {
            a: (a.clamp(0.0, 1.0) * 255.0).round() as u8,
            ..self
        }
    }

    pub const fn pack(self) -> u32 {
        self.r as u32 | (self.g as u32) << 8 | (self.b as u32) << 16 | (self.a as u32) << 24
    }

    pub const fn unpack(v: u32) -> Self {
        Self {
            r: v as u8,
            g: (v >> 8) as u8,
            b: (v >> 16) as u8,
            a: (v >> 24) as u8,
        }
    }

    pub fn mix_srgb(self, other: Rgba, t: f32) -> Rgba {
        let m = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t).round() as u8;
        Rgba {
            r: m(self.r, other.r),
            g: m(self.g, other.g),
            b: m(self.b, other.b),
            a: m(self.a, other.a),
        }
    }

    pub fn relative_luminance(self) -> f64 {
        let l = |c: u8| srgb_to_linear_f64(c as f64 / 255.0);
        0.2126 * l(self.r) + 0.7152 * l(self.g) + 0.0722 * l(self.b)
    }
}

pub fn srgb_to_linear_f64(c: f64) -> f64 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

pub fn contrast_ratio(a: Rgba, b: Rgba) -> f64 {
    let (la, lb) = (a.relative_luminance(), b.relative_luminance());
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

pub mod vd {
    use super::Rgba;

    pub const SURFACE_VOID: Rgba = Rgba::hex(0x070B14);
    pub const SURFACE_BASE: Rgba = Rgba::hex(0x0B1428);
    pub const SURFACE_RAISED: Rgba = Rgba::hex(0x101A2A);
    pub const SURFACE_OVERLAY: Rgba = Rgba::hex(0x142136);
    pub const SURFACE_HOVER: Rgba = Rgba::hex(0x162237);

    pub const TEXT_PRIMARY: Rgba = Rgba::hex(0xF3F6FC);
    pub const TEXT_SECONDARY: Rgba = Rgba::hex(0xA8B7CC);
    pub const TEXT_TERTIARY: Rgba = Rgba::hex(0x8BA0BC);
    pub const TEXT_DISABLED: Rgba = Rgba::hex(0x5C6F8A);

    pub const BORDER_HAIRLINE: Rgba = Rgba::hex(0x28384F);
    pub const BORDER_STRONG: Rgba = Rgba::hex(0x3B5273);
    pub const BORDER_CONTROL: Rgba = Rgba::hex(0x4F6E99);
    pub const BORDER_CONTROL_GLASS: Rgba = Rgba::hex(0x6484B2);

    pub const FOCUS_RING: Rgba = Rgba::hex(0x83B6FF);

    pub const ACCENT_SUNSET: Rgba = Rgba::hex(0x5FA0FF);
    pub const ACCENT_CORAL: Rgba = Rgba::hex(0x1F65F2);
    pub const ACCENT_MAGENTA: Rgba = Rgba::hex(0x164BC4);
    pub const ACCENT_CYAN: Rgba = Rgba::hex(0x83B6FF);
    pub const ON_ACCENT: Rgba = Rgba::hex(0xFFFFFF);

    pub const SUNSET_STOPS: [Rgba; 3] = [ACCENT_SUNSET, ACCENT_CORAL, ACCENT_MAGENTA];
    pub const SUNSET_ANGLE_DEG: f32 = 135.0;

    pub const STATUS_SUCCESS: Rgba = Rgba::hex(0x7ADDBB);
    pub const STATUS_INFO: Rgba = Rgba::hex(0x83B6FF);
    pub const STATUS_WARNING: Rgba = Rgba::hex(0xF3C18A);
    pub const STATUS_DANGER: Rgba = Rgba::hex(0xFF647C);
    pub const STATUS_DANGER_TEXT: Rgba = Rgba::hex(0xFF8598);
    pub const STATUS_EXPERIMENTAL: Rgba = Rgba::hex(0x9AB4FF);

    pub const GLASS_DIM: f32 = 0.35;
    pub const GLASS_TINT_SHEET: Rgba = Rgba {
        r: 0x0B,
        g: 0x14,
        b: 0x28,
        a: 224,
    };
    pub const GLASS_TINT_FULL: Rgba = Rgba {
        r: 0x07,
        g: 0x0B,
        b: 0x14,
        a: 224,
    };
    pub const GLASS_TINT_ALPHA: f32 = 0.88;
    pub const GLASS_EDGE: Rgba = Rgba {
        r: 255,
        g: 255,
        b: 255,
        a: 20,
    };
    pub const GLASS_WORST_CASE: Rgba = Rgba::hex(0x1D2A3F);
    pub const SHEEN_MIN: f32 = 0.04;
    pub const SHEEN_MAX: f32 = 0.10;
    pub const FOCUS_FILL: Rgba = Rgba {
        r: 31,
        g: 101,
        b: 242,
        a: 36,
    };
    pub const FOCUS_GLOW: Rgba = Rgba {
        r: 131,
        g: 182,
        b: 255,
        a: 96,
    };
    pub const PLAY_GLOW: Rgba = Rgba {
        r: 31,
        g: 101,
        b: 242,
        a: 102,
    };

    pub const RADIUS_XS: f32 = 6.0;
    pub const RADIUS_S: f32 = 10.0;
    pub const RADIUS_CARD: f32 = 12.0;
    pub const RADIUS_M: f32 = 14.0;
    pub const RADIUS_L: f32 = 20.0;
    pub const RADIUS_PILL: f32 = 999.0;

    pub const DECK_MIN_W: f32 = 600.0;
    pub const DECK_MAX_W: f32 = 720.0;
    pub const DECK_TARGET_W: f32 = 680.0;
    pub const NAV_RAIL_W: f32 = 168.0;
    pub const FOCUS_STRIPE_W: f32 = 3.0;
    pub const FOCUS_STRIPE: Rgba = Rgba::hex(0x3B82F6);
    pub const RAIL_SURFACE: Rgba = Rgba {
        r: 0x08,
        g: 0x0F,
        b: 0x20,
        a: 238,
    };
    pub const RIBBON_SURFACE: Rgba = Rgba::hex(0x0D182F);
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpringToken {
    pub name: &'static str,
    pub k: f64,
    pub zeta: f64,
}

pub const SPRING_FOCUS: SpringToken = SpringToken {
    name: "vd.spring.focus",
    k: 1400.0,
    zeta: 1.0,
};
pub const SPRING_SNAP: SpringToken = SpringToken {
    name: "vd.spring.snap",
    k: 900.0,
    zeta: 0.82,
};
pub const SPRING_TOGGLE: SpringToken = SpringToken {
    name: "vd.spring.toggle",
    k: 1000.0,
    zeta: 0.70,
};
pub const SPRING_SHEET: SpringToken = SpringToken {
    name: "vd.spring.sheet",
    k: 380.0,
    zeta: 0.90,
};
pub const SPRING_TOAST: SpringToken = SpringToken {
    name: "vd.spring.toast",
    k: 520.0,
    zeta: 0.72,
};
pub const SPRING_PAGE: SpringToken = SpringToken {
    name: "vd.spring.page",
    k: 260.0,
    zeta: 1.0,
};
pub const SPRING_GENTLE: SpringToken = SpringToken {
    name: "vd.spring.gentle",
    k: 170.0,
    zeta: 1.0,
};

pub const SPRINGS: [SpringToken; 7] = [
    SPRING_FOCUS,
    SPRING_SNAP,
    SPRING_TOGGLE,
    SPRING_SHEET,
    SPRING_TOAST,
    SPRING_PAGE,
    SPRING_GENTLE,
];

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TypeToken {
    pub size: f32,
    pub line: f32,
    pub semibold: bool,
}

pub mod ty {
    use super::TypeToken;

    pub const DISPLAY: TypeToken = TypeToken {
        size: 48.0,
        line: 52.0,
        semibold: true,
    };
    pub const TITLE_L: TypeToken = TypeToken {
        size: 28.0,
        line: 34.0,
        semibold: true,
    };
    pub const TITLE_M: TypeToken = TypeToken {
        size: 21.0,
        line: 28.0,
        semibold: true,
    };
    pub const LABEL: TypeToken = TypeToken {
        size: 17.0,
        line: 24.0,
        semibold: true,
    };
    pub const BODY: TypeToken = TypeToken {
        size: 16.0,
        line: 24.0,
        semibold: false,
    };
    pub const CAPTION: TypeToken = TypeToken {
        size: 15.0,
        line: 20.0,
        semibold: false,
    };
    pub const OVERLINE: TypeToken = TypeToken {
        size: 13.0,
        line: 16.0,
        semibold: true,
    };

    pub const TV_DISPLAY: TypeToken = TypeToken {
        size: 72.0,
        line: 76.0,
        semibold: true,
    };
    pub const TV_TITLE_L: TypeToken = TypeToken {
        size: 44.0,
        line: 50.0,
        semibold: true,
    };
    pub const TV_TITLE_M: TypeToken = TypeToken {
        size: 34.0,
        line: 40.0,
        semibold: true,
    };
    pub const TV_LABEL: TypeToken = TypeToken {
        size: 30.0,
        line: 36.0,
        semibold: true,
    };
    pub const TV_BODY: TypeToken = TypeToken {
        size: 28.0,
        line: 36.0,
        semibold: false,
    };
    pub const TV_CAPTION: TypeToken = TypeToken {
        size: 28.0,
        line: 34.0,
        semibold: false,
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn report_04_hex_values_are_exact() {
        assert_eq!(vd::SURFACE_VOID, Rgba::hex(0x070B14));
        assert_eq!(vd::SURFACE_BASE, Rgba::hex(0x0B1428));
        assert_eq!(vd::SURFACE_RAISED, Rgba::hex(0x101A2A));
        assert_eq!(vd::SURFACE_OVERLAY, Rgba::hex(0x142136));
        assert_eq!(vd::SURFACE_HOVER, Rgba::hex(0x162237));
        assert_eq!(vd::TEXT_PRIMARY, Rgba::hex(0xF3F6FC));
        assert_eq!(vd::TEXT_SECONDARY, Rgba::hex(0xA8B7CC));
        assert_eq!(vd::TEXT_TERTIARY, Rgba::hex(0x8BA0BC));
        assert_eq!(vd::TEXT_DISABLED, Rgba::hex(0x5C6F8A));
        assert_eq!(vd::BORDER_HAIRLINE, Rgba::hex(0x28384F));
        assert_eq!(vd::BORDER_STRONG, Rgba::hex(0x3B5273));
        assert_eq!(vd::BORDER_CONTROL, Rgba::hex(0x4F6E99));
        assert_eq!(vd::BORDER_CONTROL_GLASS, Rgba::hex(0x6484B2));
        assert_eq!(vd::FOCUS_RING, Rgba::hex(0x83B6FF));
        assert_eq!(
            vd::SUNSET_STOPS,
            [
                Rgba::hex(0x5FA0FF),
                Rgba::hex(0x1F65F2),
                Rgba::hex(0x164BC4)
            ]
        );
        assert_eq!(vd::ACCENT_CYAN, Rgba::hex(0x83B6FF));
        assert_eq!(vd::ON_ACCENT, Rgba::hex(0xFFFFFF));
        assert_eq!(vd::GLASS_WORST_CASE, Rgba::hex(0x1D2A3F));
        assert_eq!(
            [
                vd::STATUS_SUCCESS,
                vd::STATUS_INFO,
                vd::STATUS_WARNING,
                vd::STATUS_DANGER,
                vd::STATUS_DANGER_TEXT,
                vd::STATUS_EXPERIMENTAL
            ],
            [
                Rgba::hex(0x7ADDBB),
                Rgba::hex(0x83B6FF),
                Rgba::hex(0xF3C18A),
                Rgba::hex(0xFF647C),
                Rgba::hex(0xFF8598),
                Rgba::hex(0x9AB4FF)
            ]
        );
    }

    #[test]
    fn glass_tint_alpha_is_088() {
        assert_eq!(
            (vd::GLASS_TINT_ALPHA * 255.0).round() as u8,
            vd::GLASS_TINT_SHEET.a
        );
        assert_eq!(vd::GLASS_TINT_SHEET.a, vd::GLASS_TINT_FULL.a);
        assert_eq!(vd::GLASS_TINT_SHEET.a, 224);
    }

    #[test]
    fn spring_tokens_match_report_05() {
        let table: Vec<(f64, f64)> = SPRINGS.iter().map(|s| (s.k, s.zeta)).collect();
        assert_eq!(
            table,
            vec![
                (1400.0, 1.0),
                (900.0, 0.82),
                (1000.0, 0.70),
                (380.0, 0.90),
                (520.0, 0.72),
                (260.0, 1.0),
                (170.0, 1.0)
            ]
        );
    }

    #[test]
    fn report_04_contrast_claims_hold() {
        let raised = vd::SURFACE_RAISED;
        let primary = contrast_ratio(vd::TEXT_PRIMARY, raised);
        let secondary = contrast_ratio(vd::TEXT_SECONDARY, raised);
        let tertiary = contrast_ratio(vd::TEXT_TERTIARY, raised);
        let worst_tertiary = contrast_ratio(vd::TEXT_TERTIARY, vd::GLASS_WORST_CASE);
        assert!((primary - 16.12).abs() < 0.05 && primary >= 7.0);
        assert!((secondary - 8.57).abs() < 0.05 && secondary >= 7.0);
        assert!((tertiary - 6.53).abs() < 0.05 && tertiary >= 4.5);
        assert!((worst_tertiary - 5.40).abs() < 0.05 && worst_tertiary >= 4.5);
        assert!(contrast_ratio(vd::ON_ACCENT, vd::ACCENT_CORAL) >= 4.5);
        assert!(contrast_ratio(vd::ON_ACCENT, vd::ACCENT_MAGENTA) >= 7.0);
    }

    #[test]
    fn dukkan_architectural_tokens_clear_wcag_aa() {
        let opaque_rail = Rgba::hex(0x080F20);
        assert!(contrast_ratio(vd::TEXT_PRIMARY, opaque_rail) >= 7.0);
        assert!(contrast_ratio(vd::TEXT_SECONDARY, opaque_rail) >= 7.0);
        assert!(contrast_ratio(vd::TEXT_PRIMARY, vd::RIBBON_SURFACE) >= 7.0);
        assert!(contrast_ratio(vd::TEXT_SECONDARY, vd::RIBBON_SURFACE) >= 7.0);
        assert!(contrast_ratio(vd::TEXT_TERTIARY, vd::RIBBON_SURFACE) >= 4.5);
        assert!(contrast_ratio(vd::ON_ACCENT, vd::ACCENT_MAGENTA) >= 7.0);
    }


    #[test]
    fn pack_round_trips() {
        let c = Rgba {
            r: 1,
            g: 2,
            b: 3,
            a: 4,
        };
        assert_eq!(Rgba::unpack(c.pack()), c);
        assert_eq!(c.pack(), 0x04030201);
    }
}

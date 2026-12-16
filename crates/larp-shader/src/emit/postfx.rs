//! Runtime PostFX GFX10 stripping for `dark_edges` (`LARP_DARK_EDGES=0`) and
//! `heat_haze` (`LARP_HEAT_HAZE=0`).
//!
//! Ported from VODKA `crates/larp-shader/src/emit/postfx.rs` (originally
//! Darner/VI-Patch, GPL-3.0). A program a code rule by hash applies to
//! ([`super::by_hash`]) is left untouched because the rule keys on unmodified
//! console code. Strips are always restored when translation unwinds.

use super::Container;
use crate::dxbc::FourCC;
use crate::gfx10::{self, Fields, Operand};
use crate::native::{HwStage, NativeProgram};

/// Which PostFX effects a translation leaves out.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Strips {
    pub gradient: bool,
    pub heat_haze: bool,
}

impl Strips {
    pub fn any(self) -> bool {
        self != Strips::default()
    }
}

thread_local! {
    static STRIPS: std::cell::Cell<Strips> = const {
        std::cell::Cell::new(Strips {
            gradient: false,
            heat_haze: false,
        })
    };
}

/// Runs `f` with `strips` left out of what it translates. The strips before
/// are restored when `f` returns or unwinds.
pub fn with_postfx_strips<R>(strips: Strips, f: impl FnOnce() -> R) -> R {
    crate::with_translation_setting(&STRIPS, strips, f)
}

/// Whether `i` may write VGPR `r` (conservative on memory loads).
fn writes_vgpr(i: &gfx10::Instruction, r: u32) -> bool {
    let Some(&w) = i.words.first() else {
        return false;
    };
    let w1 = i.words.get(1).copied().unwrap_or(0);
    let span = |base: u32, n: u32| (base..base + n).contains(&r);
    if w >> 31 == 0 {
        return match w >> 25 {
            0x3e => false,
            0x3f => (w >> 9) & 0xff != 2 && (w >> 17) & 0xff == r,
            _ => (w >> 17) & 0xff == r,
        };
    }
    match w >> 26 {
        0x35 => (w >> 16) & 0x3ff >= 0x100 && w & 0xff == r,
        0x33 => w & 0xff == r,
        0x32 => (w >> 18) & 0xff == r,
        0x3c => span((w1 >> 8) & 0xff, ((w >> 8) & 0xf).count_ones().max(1)),
        0x38 => span((w1 >> 8) & 0xff, 4),
        0x36 | 0x37 => span(w1 >> 24, 4),
        _ => false,
    }
}

/// The PostFX composite's screen gradient (`LARP_DARK_EDGES=0`) in `PS_Composite*`.
fn find_postfx_gradient_muls(native: &NativeProgram) -> Option<[(usize, u32); 6]> {
    if native.stage != HwStage::Ps {
        return None;
    }
    let insns = gfx10::decode(&native.code).ok()?;
    let load16 = |i: &gfx10::Instruction, at: i32| {
        i.name() == Some("s_buffer_load_dwordx16")
            && matches!(
                i.fields(native.wave64),
                Fields::Smem { data: Some(Operand::Scalar { dwords: 16, .. }), offset, .. } if offset == at
            )
    };
    let start = insns.iter().position(|i| load16(i, 0x290))?;
    let horizontal = start + insns[start..].iter().position(|i| load16(i, 0x2d0))?;
    let end = horizontal
        + insns[horizontal..]
            .iter()
            .position(|i| i.name() == Some("s_cbranch_scc1"))?;
    let last_writer = |k: usize, r: u32| (start..k).rev().find(|&j| writes_vgpr(&insns[j], r));
    let lerp_on = |k: usize, r: u32, uv: u32| {
        last_writer(k, r)
            .is_some_and(|j| matches!(insns[j].words.as_slice(), &[w] if w >> 25 == 0x2b && (w >> 9) & 0xff == uv))
    };
    let mul = |i: &gfx10::Instruction| -> Option<(u32, u32, u32)> {
        let &[w] = i.words.as_slice() else {
            return None;
        };
        let src0 = w & 0x1ff;
        (i.name() == Some("v_mul_legacy_f32") && w >> 25 == 0x07 && src0 >= 256)
            .then(|| ((w >> 17) & 0xff, (w >> 9) & 0xff, src0 - 256))
    };
    let mut firsts: Vec<(usize, u32, u32)> = Vec::new();
    let mut seconds: Vec<(usize, u32, u32, usize)> = Vec::new();
    for k in horizontal..end {
        let Some((d, s1, s0)) = mul(&insns[k]) else {
            continue;
        };
        let pair = [(s0, s1), (s1, s0)];
        if let Some(&(_, c)) = pair
            .iter()
            .find(|&&(g, c)| lerp_on(k, g, 5) && !lerp_on(k, c, 5))
        {
            firsts.push((k, d, c));
        } else if let Some((a, j)) = pair.iter().find_map(|&(a, h)| {
            let j = last_writer(k, a)?;
            (lerp_on(k, h, 4) && firsts.iter().any(|f| f.0 == j)).then_some((a, j))
        }) {
            seconds.push((k, d, a, j));
        }
    }
    if firsts.len() != 3 || seconds.len() != 3 {
        return None;
    }
    let mut paired: Vec<usize> = seconds.iter().map(|s| s.3).collect();
    paired.sort_unstable();
    paired.dedup();
    if paired.len() != 3 {
        return None;
    }
    const ONE: u32 = 0xf2;
    let op = |vdst: u32, vsrc1: u32| 0x0e00_0000 | (vdst << 17) | (vsrc1 << 9) | ONE;
    let mut out = [(0, 0); 6];
    for (n, (k, d, src)) in firsts
        .iter()
        .copied()
        .chain(seconds.iter().map(|&(k, d, a, _)| (k, d, a)))
        .enumerate()
    {
        out[n] = (insns[k].offset, op(d, src));
    }
    Some(out)
}

/// The local-exposure grid's copy of the screen gradient (`CS_ComputeLuminanceBilateralGrid`).
fn find_grid_gradient_muls(native: &NativeProgram) -> Option<[(usize, u32); 6]> {
    if native.stage != HwStage::Cs {
        return None;
    }
    let insns = gfx10::decode(&native.code).ok()?;
    let last_writer = |k: usize, r: u32| (0..k).rev().find(|&j| writes_vgpr(&insns[j], r));
    let lerp_on = |k: usize, r: u32| {
        last_writer(k, r).and_then(|j| match insns[j].words.as_slice() {
            &[w] if w >> 25 == 0x2b => Some((w >> 9) & 0xff),
            _ => None,
        })
    };
    let sampled = |k: usize, r: u32| {
        last_writer(k, r).is_some_and(|j| insns[j].words.first().is_some_and(|w| w >> 26 == 0x3c))
    };
    let mul = |i: &gfx10::Instruction| -> Option<(u32, u32, u32)> {
        let &[w] = i.words.as_slice() else {
            return None;
        };
        let src0 = w & 0x1ff;
        (i.name() == Some("v_mul_legacy_f32") && w >> 25 == 0x07 && src0 >= 256)
            .then(|| ((w >> 17) & 0xff, (w >> 9) & 0xff, src0 - 256))
    };
    let mut firsts: Vec<(usize, u32, u32, u32)> = Vec::new();
    let mut seconds: Vec<(usize, u32, u32, usize, u32)> = Vec::new();
    for k in 0..insns.len() {
        let Some((d, s1, s0)) = mul(&insns[k]) else {
            continue;
        };
        let pair = [(s0, s1), (s1, s0)];
        if let Some((c, x)) = pair
            .iter()
            .find_map(|&(g, c)| Some((c, lerp_on(k, g).filter(|_| sampled(k, c))?)))
        {
            firsts.push((k, d, c, x));
        } else if let Some((a, j, y)) = pair.iter().find_map(|&(a, h)| {
            let j = last_writer(k, a)?;
            firsts.iter().any(|f| f.0 == j).then_some(())?;
            Some((a, j, lerp_on(k, h)?))
        }) {
            seconds.push((k, d, a, j, y));
        }
    }
    if firsts.len() != 3 || seconds.len() != 3 {
        return None;
    }
    let (x, y) = (firsts[0].3, seconds[0].4);
    if x == y || firsts.iter().any(|f| f.3 != x) || seconds.iter().any(|s| s.4 != y) {
        return None;
    }
    let mut paired: Vec<usize> = seconds.iter().map(|s| s.3).collect();
    paired.sort_unstable();
    paired.dedup();
    if paired.len() != 3 {
        return None;
    }
    const ONE: u32 = 0xf2;
    let op = |vdst: u32, vsrc1: u32| 0x0e00_0000 | (vdst << 17) | (vsrc1 << 9) | ONE;
    let mut out = [(0, 0); 6];
    for (n, (k, d, src)) in firsts
        .iter()
        .map(|&(k, d, c, _)| (k, d, c))
        .chain(seconds.iter().map(|&(k, d, a, _, _)| (k, d, a)))
        .enumerate()
    {
        out[n] = (insns[k].offset, op(d, src));
    }
    Some(out)
}

fn gradient_muls(native: &NativeProgram) -> Option<[(usize, u32); 6]> {
    find_postfx_gradient_muls(native).or_else(|| find_grid_gradient_muls(native))
}

/// Heat haze (`LARP_HEAT_HAZE=0`) in `PS_EarlyComposite_HeatHaze_*`.
fn early_composite_heat_haze_branch(native: &NativeProgram) -> Option<(usize, u32)> {
    if native.stage != HwStage::Ps {
        return None;
    }
    let insns = gfx10::decode(&native.code).ok()?;
    insns.windows(11).find_map(|w| {
        let [load, wait, or, cmp, csel, mov_f, vcmp, mov_y, mov_x, andn2, branch] = w else {
            return None;
        };
        if load.name() != Some("s_buffer_load_dwordx2")
            || wait.name() != Some("s_waitcnt")
            || or.name() != Some("s_or_b32")
            || cmp.name() != Some("s_cmp_lg_u32")
            || csel.name() != Some("s_cselect_b32")
            || mov_f.name() != Some("v_mov_b32")
            || vcmp.name() != Some("v_cmp_eq_u32")
            || mov_y.name() != Some("v_mov_b32")
            || mov_x.name() != Some("v_mov_b32")
            || andn2.name() != Some("s_andn2_b64")
            || branch.name() != Some("s_cbranch_vccnz")
        {
            return None;
        }
        let Fields::Smem {
            data: Some(Operand::Scalar { dwords: 2, .. }),
            offset: 0x118,
            ..
        } = load.fields(native.wave64)
        else {
            return None;
        };
        let &[word] = branch.words.as_slice() else {
            return None;
        };
        let rel = word & 0xffff;
        if word >> 16 != 0xbf87 || rel == 0 || rel >= 0x8000 {
            return None;
        }
        Some((branch.offset, 0xbf82_0000 | rel))
    })
}

/// Heat haze (`LARP_HEAT_HAZE=0`) in `CS_*ApplyDiffusionInScattering_HeatHaze`.
fn scattering_heat_haze_guard(native: &NativeProgram) -> Option<(usize, u32)> {
    const THRESHOLD: u32 = 0x3727_c5ac;
    const NOP: u32 = 0xbf80_0000;
    if native.stage != HwStage::Cs {
        return None;
    }
    let insns = gfx10::decode(&native.code).ok()?;
    let has_threshold = insns
        .iter()
        .any(|i| i.name() == Some("v_cmpx_lt_f32") && matches!(i.words.as_slice(), [_, THRESHOLD]));
    if !has_threshold {
        return None;
    }
    insns.windows(6).find_map(|w| {
        let [guard, skip_if, zero, wait, flip, skip_else] = w else {
            return None;
        };
        if skip_if.name() != Some("s_cbranch_execz")
            || skip_if.words.first().copied() != Some(0xbf88_0002)
            || zero.name() != Some("v_mov_b32")
            || !matches!(zero.words.as_slice(), &[z] if z & 0xfe01_ffff == 0x7e00_0280)
            || wait.name() != Some("s_waitcnt")
            || flip.name() != Some("s_andn2_b64")
            || skip_else.name() != Some("s_cbranch_execz")
        {
            return None;
        }
        let &[else_w] = skip_else.words.as_slice() else {
            return None;
        };
        let rel = else_w & 0xffff;
        if else_w >> 16 != 0xbf88 || rel < 0x100 || rel >= 0x8000 {
            return None;
        }
        let &[gw] = guard.words.as_slice() else {
            return None;
        };
        if guard.name() == Some("s_and_saveexec_b64") && gw & 0xff80_ffff == 0xbe80_246a {
            let sdst = (gw >> 16) & 0x7f;
            return Some((guard.offset, 0xbe80_047e | (sdst << 16)));
        }
        if guard.name() == Some("v_cmpx_eq_u32") && gw & 0xfffe_00ff == 0x7da4_0080 {
            return Some((guard.offset, NOP));
        }
        None
    })
}

fn heat_haze_patch(native: &NativeProgram) -> Option<(usize, u32)> {
    early_composite_heat_haze_branch(native).or_else(|| scattering_heat_haze_guard(native))
}

fn ruled(native: &NativeProgram) -> bool {
    let (len, fnv) = (native.code.len(), super::by_hash::code_key(&native.code));
    super::by_hash::CODE
        .iter()
        .filter(|r| r.every_host || super::host_uses_wave32())
        .any(|r| r.len == len && r.fnv == fnv)
}

fn patches(native: &NativeProgram, strips: Strips) -> Vec<(usize, u32)> {
    let mut out = Vec::new();
    if !strips.any() || ruled(native) {
        return out;
    }
    if strips.gradient {
        out.extend(gradient_muls(native).into_iter().flatten());
    }
    if strips.heat_haze {
        out.extend(heat_haze_patch(native));
    }
    out
}

/// Patches `native` with what [`with_postfx_strips`] asks.
pub(super) fn apply(native: &mut NativeProgram) {
    let found = patches(native, STRIPS.get());
    for &(at, word) in &found {
        native.code[at..at + 4].copy_from_slice(&word.to_le_bytes());
    }
}

/// Which of `asked` change something in the program of `container`.
pub fn postfx_strips_for(container: &[u8], asked: Strips) -> Strips {
    const GRID: &[u8] = b"ComputeLuminanceBilateralGrid";
    let none = Strips::default();
    let composite = container.len() <= 16_384 && container.windows(9).any(|w| w == b"Composite");
    let grid = asked.gradient
        && container.len() <= 65_536
        && container.windows(GRID.len()).any(|w| w == GRID);
    let heat_haze = asked.heat_haze
        && container.len() <= 16_384
        && container.windows(8).any(|w| w == b"HeatHaze");
    if !asked.any() || (!composite && !grid && !heat_haze) {
        return none;
    }
    let Ok(c) = Container::parse(container) else {
        return none;
    };
    let Some(dxil) = c.part(FourCC::DXIL) else {
        return none;
    };
    let Ok(programs) = crate::native_programs(dxil.data) else {
        return none;
    };
    let has =
        |find: &dyn Fn(&NativeProgram) -> bool| programs.iter().filter(|p| !ruled(p)).any(find);
    Strips {
        gradient: asked.gradient
            && has(&|p| {
                (composite && find_postfx_gradient_muls(p).is_some())
                    || (grid && find_grid_gradient_muls(p).is_some())
            }),
        heat_haze: heat_haze && has(&|p| heat_haze_patch(p).is_some()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::StageIo;

    const ENDPGM: u32 = 0xbf81_0000;
    const NOP: u32 = 0xbf80_0000;
    const WAIT: u32 = 0xbf8c_0000;
    const SCC1: u32 = 0xbf85_0000;
    const GRADIENT: Strips = Strips {
        gradient: true,
        heat_haze: false,
    };
    const HEAT_HAZE: Strips = Strips {
        gradient: false,
        heat_haze: true,
    };
    const ALL: Strips = Strips {
        gradient: true,
        heat_haze: true,
    };

    fn program(stage: HwStage, words: &[u32]) -> NativeProgram {
        let mut code: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        code.extend_from_slice(&ENDPGM.to_le_bytes());
        NativeProgram {
            stage,
            wave64: stage != HwStage::Ps,
            vgprs: 0,
            layout: Vec::new(),
            used: Vec::new(),
            io: StageIo::None,
            code,
        }
    }

    fn padded(stage: HwStage, head: &[u32], rel: usize) -> NativeProgram {
        let mut words = head.to_vec();
        words.resize(words.len() + rel + 1, NOP);
        program(stage, &words)
    }

    fn names(p: &NativeProgram, found: &[(usize, u32)]) -> Vec<String> {
        let insns = gfx10::decode(&p.code).unwrap();
        found
            .iter()
            .map(|&(at, _)| {
                insns
                    .iter()
                    .find(|i| i.offset == at)
                    .unwrap()
                    .name()
                    .unwrap()
                    .to_owned()
            })
            .collect()
    }

    #[test]
    fn dark_edges_gradient_is_stripped_only_when_asked() {
        let mut p = program(
            HwStage::Ps,
            &[
                0xf430_0400, 0xfa00_0290, // s_buffer_load_dwordx16 s[16:31], s[0:3], 0x290
                0xf430_0800, 0xfa00_02d0, // s_buffer_load_dwordx16 s[32:47], s[0:3], 0x2d0
                WAIT,
                0x5600_0a80, // v_fmac_f32 v0, 0, v5 (vertical lerp g_v in v0)
                0x5602_0880, // v_fmac_f32 v1, 0, v4 (horizontal lerp g_h in v1)
                0x0e04_0500, // v_mul_legacy_f32 v2, v0, v2
                0x0e06_0700, // v_mul_legacy_f32 v3, v0, v3
                0x0e0c_0d00, // v_mul_legacy_f32 v6, v0, v6
                0x0e04_0302, // v_mul_legacy_f32 v2, v2, v1
                0x0e06_0303, // v_mul_legacy_f32 v3, v3, v1
                0x0e0c_0306, // v_mul_legacy_f32 v6, v6, v1
                SCC1,
            ],
        );
        assert!(patches(&p, Strips::default()).is_empty());
        assert!(patches(&p, HEAT_HAZE).is_empty());
        let found = patches(&p, GRADIENT);
        assert_eq!(found.len(), 6);
        assert_eq!(found[0], (28, 0x0e04_04f2));
        with_postfx_strips(GRADIENT, || apply(&mut p));
        assert_eq!(names(&p, &found), ["v_mul_legacy_f32"; 6]);
    }

    #[test]
    fn heat_haze_guards_are_stripped_in_early_composite_and_scattering() {
        let mut ps = padded(
            HwStage::Ps,
            &[
                0xf424_0000, 0xfa00_0118, // s_buffer_load_dwordx2 s[0:1], s[0:3], 0x118
                WAIT,
                0x8800_0100, // s_or_b32 s0, s0, s1
                0xbf07_8000, // s_cmp_lg_u32 s0, 0
                0x8500_80c1, // s_cselect_b32 s0, -1, 0
                0x7e0a_0200, // v_mov_b32 v5, s0
                0x7d84_0ac1, // v_cmp_eq_u32 vcc, -1, v5
                0x7e0a_0302, // v_mov_b32 v5, v2
                0x7e0e_0300, // v_mov_b32 v7, v0
                0x8aea_6a7e, // s_andn2_b64 vcc, exec, vcc
                0xbf87_012a, // s_cbranch_vccnz +0x12a
            ],
            0x12a,
        );
        assert!(patches(&ps, Strips { heat_haze: false, ..ALL }).is_empty());
        let found = patches(&ps, HEAT_HAZE);
        assert_eq!(found, [(44, 0xbf82_012a)]);
        with_postfx_strips(HEAT_HAZE, || apply(&mut ps));
        assert_eq!(names(&ps, &found), ["s_branch"]);

        let mut cs_direct = padded(
            HwStage::Cs,
            &[
                0xbeca_246a, // s_and_saveexec_b64 s[74:75], vcc
                0xbf88_0002, // s_cbranch_execz +2
                0x7e12_0280, // v_mov_b32 v9, 0
                0xbf8c_3f70, // s_waitcnt vmcnt(0)
                0x8afe_7e4a, // s_andn2_b64 exec, s[74:75], exec
                0xbf88_015e, // s_cbranch_execz +0x15e
                0x7c22_24ff, 0x3727_c5ac, // v_cmpx_lt_f32 exec, 1e-5, v18
            ],
            0x15e,
        );
        assert!(patches(&cs_direct, Strips { heat_haze: false, ..ALL }).is_empty());
        let found = patches(&cs_direct, HEAT_HAZE);
        assert_eq!(found, [(0, 0xbeca_047e)]);
        with_postfx_strips(HEAT_HAZE, || apply(&mut cs_direct));
        assert_eq!(names(&cs_direct, &found), ["s_mov_b64"]);

        let mut cs_indirect = padded(
            HwStage::Cs,
            &[
                0x7da4_1080, // v_cmpx_eq_u32 exec, 0, v8
                0xbf88_0002, // s_cbranch_execz +2
                0x7e14_0280, // v_mov_b32 v10, 0
                0xbf8c_3f70, // s_waitcnt vmcnt(0)
                0x8afe_7e4a, // s_andn2_b64 exec, s[74:75], exec
                0xbf88_015d, // s_cbranch_execz +0x15d
                0x7c22_26ff, 0x3727_c5ac, // v_cmpx_lt_f32 exec, 1e-5, v19
            ],
            0x15d,
        );
        assert!(patches(&cs_indirect, Strips { heat_haze: false, ..ALL }).is_empty());
        let found = patches(&cs_indirect, HEAT_HAZE);
        assert_eq!(found, [(0, NOP)]);
        with_postfx_strips(HEAT_HAZE, || apply(&mut cs_indirect));
        assert_eq!(names(&cs_indirect, &found), ["s_nop"]);
    }

    #[test]
    fn with_postfx_strips_restores_on_unwind() {
        assert_eq!(STRIPS.get(), Strips::default());
        let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            with_postfx_strips(ALL, || {
                assert_eq!(STRIPS.get(), ALL);
                panic!("unwind");
            });
        }));
        assert!(res.is_err());
        assert_eq!(STRIPS.get(), Strips::default());
    }
}

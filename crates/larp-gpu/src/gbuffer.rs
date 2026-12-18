//! The title's G-buffer, watched while DLSS Ray Reconstruction is the
//! upscaler (`crate::dlss`): its guides (diffuse and specular albedo,
//! normals, roughness) come from the targets of the title's opaque deferred
//! pass. Ray reconstruction guide extraction.
//!
//! The set (`known-pipelines.bin`: 5,427 opaque deferred pipelines declare
//! it) is `[29, 28, 28, 28, 34, 28]` with depth: RGBA8 sRGB, RGBA8 x3,
//! RG16F, RGBA8. Read from its pixel shaders' translations:
//!
//! - 0 (sRGB): `base * (1 - metalness)`, the diffuse albedo.
//! - 1: red smoothness (`1 - roughness`); green, blue, alpha a 24-bit
//!   octahedral world normal, 12 bits a side, low byte in green.
//! - 2: `sqrt(1 - sqrt(1 - F0))` per channel: the specular albedo, encoded.
//! - 4 (RG16F): motion vectors; 3 and 5: no guide.
//!
//! Slots 0 to 2 go through [`crate::rrdecode`] before they are handed to
//! ray reconstruction.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed};

use crate::object::This;

// DXGI formats of the title's deferred pass.
const RGBA8_UNORM: u32 = 28;
const RGBA8_UNORM_SRGB: u32 = 29;
const RG16_FLOAT: u32 = 34;
/// The G-buffer's colour targets.
const COLOUR_TARGETS: usize = 6;
/// The slot of the motion vectors.
const MOTION_SLOT: usize = 4;
/// The slots the guides are read from: albedo, normals with smoothness,
/// specular.
const GUIDE_SLOTS: [usize; 3] = [0, 1, 2];

pub(crate) const MAX_FRESH_FRAMES: u64 = 4;

fn guide_age_limit(value: &str) -> u64 {
    value
        .trim()
        .parse::<u64>()
        .unwrap_or(MAX_FRESH_FRAMES)
        .clamp(1, MAX_FRESH_FRAMES)
}

/// Frames a G-buffer seen stays good for upscaling (`LARP_RR_FRESH_FRAMES`, clamped `1..=4`,
/// default `4`).
pub(crate) fn fresh_frames() -> u64 {
    static LIMIT: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *LIMIT.get_or_init(|| {
        guide_age_limit(&std::env::var("LARP_RR_FRESH_FRAMES").unwrap_or_default())
    })
}

/// Whether a render target set (eight colour formats, then depth's) is the
/// title's G-buffer: RGBA8 (sRGB or not) in slots 0 to 3 and 5, RG16F in
/// slot 4, nothing in 6 and 7, with depth. Its blended decal pipelines draw
/// into six RGBA8 targets instead.
pub(crate) fn is_gbuffer(formats: &[u32; 9]) -> bool {
    let rgba8 = |f: u32| f == RGBA8_UNORM || f == RGBA8_UNORM_SRGB;
    (0..COLOUR_TARGETS).all(|s| {
        if s == MOTION_SLOT {
            formats[s] == RG16_FLOAT
        } else {
            rgba8(formats[s])
        }
    }) && formats[COLOUR_TARGETS..8].iter().all(|&f| f == 0)
        && formats[8] != 0
}

/// Whether a G-buffer seen at frame `seen` of `size` can guide an upscaling
/// at frame `now` of a `render`-sized scene.
pub(crate) fn usable(
    seen: u64,
    now: u64,
    size: [u32; 2],
    render: [u32; 2],
) -> Result<(), &'static str> {
    usable_within(seen, now, size, render, fresh_frames())
}

fn usable_within(
    seen: u64,
    now: u64,
    size: [u32; 2],
    render: [u32; 2],
    limit: u64,
) -> Result<(), &'static str> {
    if now.saturating_sub(seen) > limit {
        return Err("no G-buffer bound in the last frames");
    }
    if size[0] < render[0] || size[1] < render[1] {
        return Err("the G-buffer is smaller than the scene");
    }
    Ok(())
}

/// Each guide is read over the active render rectangle.
pub(crate) fn guides_cover(sizes: [Option<[u64; 2]>; 3], render: [u32; 2]) -> bool {
    sizes.into_iter().all(|size| {
        size.is_some_and(|[width, height]| width >= u64::from(render[0]) && height >= u64::from(render[1]))
    })
}

/// Binds are watched (ray reconstruction was asked for and can run).
static WATCHING: AtomicBool = AtomicBool::new(false);

pub(crate) fn watch(on: bool) {
    WATCHING.store(on, Relaxed);
}

/// Whether render target binds are to be shown to [`targets_bound`].
pub(crate) fn watching() -> bool {
    WATCHING.load(Relaxed)
}

/// The last G-buffer bound: the title resources in the guide slots, whether
/// the albedo target was bound sRGB, its size and the frame.
struct Seen {
    slots: [usize; 3],
    albedo_srgb: bool,
    size: [u32; 2],
    frame: u64,
}

static SEEN: Mutex<Option<Seen>> = Mutex::new(None);

#[cfg(test)]
pub(crate) static WATCH_TEST_LOCK: Mutex<()> = Mutex::new(());

/// Render targets were bound (`crate::draw`): `formats` as [`is_gbuffer`]
/// takes them, `slots` the title's resources in the colour slots (0 where
/// none). Kept if they are the G-buffer.
pub(crate) fn targets_bound(formats: &[u32; 9], slots: &[usize; 8]) {
    if !watching() || !is_gbuffer(formats) {
        return;
    }
    let Some(first) = crate::resource::host_resource(slots[0] as This) else {
        return;
    };
    // SAFETY: a live texture.
    let desc = unsafe { first.GetDesc() };
    let seen = Seen {
        slots: GUIDE_SLOTS.map(|s| slots[s]),
        albedo_srgb: formats[0] == RGBA8_UNORM_SRGB,
        size: [desc.Width as u32, desc.Height],
        frame: crate::frame::current(),
    };
    let mut slot = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    if slot.is_none() {
        tracing::info!(size = ?seen.size, ?formats, "DLSS Ray Reconstruction: the title's G-buffer found (its guides come from it)");
    }
    // A smaller set of the same formats bound while the scene's own is
    // current (a pass of its own at a lower size) does not take its place:
    // taken, the next dispatch found "the G-buffer is smaller than the
    // scene" and ray reconstruction gave way to Super Resolution for a
    // frame, both features made anew and their history lost. One not bound
    // for [`REPLACED_AFTER`] frames gives way to any (a smaller scene after
    // a mode change).
    if let Some(kept) = slot.as_ref()
        && (seen.size[0] < kept.size[0] || seen.size[1] < kept.size[1])
        && seen.frame.saturating_sub(kept.frame) < REPLACED_AFTER
    {
        SMALLER_PASSED.fetch_add(1, Relaxed);
        return;
    }
    for (target, &resource) in GUIDE_TARGETS.iter().zip(&seen.slots) {
        target.store(resource, Relaxed);
    }
    *slot = Some(seen);
}

/// Forgets the G-buffer seen: at the title's frame reset and when its upscaler context goes, the
/// targets are made again (a stale one kept ray reconstruction off).
pub(crate) fn clear() {
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    for target in &GUIDE_TARGETS {
        target.store(0, Relaxed);
    }
    *seen = None;
}

static GUIDE_TARGETS: [AtomicUsize; 3] = [const { AtomicUsize::new(0) }; 3];

/// The guide slot title resource `resource` is bound to in the G-buffer kept, while binds are watched.
pub(crate) fn guide_slot(resource: usize) -> Option<usize> {
    if resource == 0 || !watching() {
        return None;
    }
    GUIDE_TARGETS.iter().position(|target| target.load(Relaxed) == resource)
}

/// Whether a title entry taking a guide target to the undefined layout keeps the host layout: no discard flag
/// and host memory of its own, so ray reconstruction still samples the guide written this frame.
pub(crate) fn keeps_guide_layout(layout: [u32; 2], flags: u32, guide: bool, pooled: bool, aliased: bool) -> bool {
    const UNDEFINED: u32 = u32::MAX;
    const DISCARD: u32 = 1;
    guide && !pooled && !aliased && flags & DISCARD == 0 && layout[0] != UNDEFINED && layout[1] == UNDEFINED
}

static GUIDES_PLANNED: AtomicU64 = AtomicU64::new(u64::MAX);

pub(crate) fn guides_planned() {
    GUIDES_PLANNED.store(crate::frame::current(), Relaxed);
}

static GUIDE_DISCARDS: AtomicU64 = AtomicU64::new(0);

/// Logs, rate limited, a title entry taking the target of guide `slot` to the undefined layout.
pub(crate) fn guide_discarded(slot: usize, layout: [u32; 2], kept: bool, list: u64) {
    let seen = GUIDE_DISCARDS.fetch_add(1, Relaxed);
    if seen < 8 || seen % 4096 == 0 {
        let frame = crate::frame::current();
        tracing::info!(
            slot,
            ?layout,
            kept,
            list,
            frame,
            planned_this_frame = GUIDES_PLANNED.load(Relaxed) == frame,
            seen = seen + 1,
            "DLSS Ray Reconstruction: the title took a guide target to the undefined layout"
        );
    }
}

/// Frames the largest G-buffer seen is kept over smaller ones ([`targets_bound`]).
const REPLACED_AFTER: u64 = 2;

/// Smaller G-buffer binds passed over for the scene's own ([`targets_bound`]).
static SMALLER_PASSED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// The G-buffer targets the guides come from.
pub(crate) struct Guides {
    /// Title resources: albedo, normals with smoothness, specular.
    pub targets: [This; 3],
    /// The albedo target was bound sRGB (read through an sRGB view).
    pub albedo_srgb: bool,
}

/// The guides for a `render`-sized scene; why not if there are none.
pub(crate) fn guides(render: [u32; 2]) -> Result<Guides, &'static str> {
    let seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    let seen = seen.as_ref().ok_or("no G-buffer bound yet")?;
    usable(seen.frame, crate::frame::current(), seen.size, render)?;
    let targets = seen.slots.map(|s| s as This);
    // The title may have let a target go since (a slot is a resource noted
    // up to [`FRESH_FRAMES`] ago).
    if targets.iter().any(|&t| !crate::resource::is_resource(t)) {
        return Err("a G-buffer target of a guide is gone");
    }
    Ok(Guides {
        targets,
        albedo_srgb: seen.albedo_srgb,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_guide_must_cover_both_render_dimensions() {
        let render = [2560, 1440];
        let full = Some([2560, 1440]);
        assert!(guides_cover([full; 3], render));
        assert!(!guides_cover([full, Some([2559, 1440]), full], render));
        assert!(!guides_cover([full, full, Some([2560, 1439])], render));
        assert!(!guides_cover([full, full, None], render));
    }

    #[test]
    fn the_gbuffer_is_recognised() {
        let mut f = [29, 28, 28, 28, 34, 28, 0, 0, 45];
        assert!(is_gbuffer(&f));
        f[0] = 28;
        assert!(is_gbuffer(&f));
        // Without depth, a seventh target, RG16F last, the decals' six
        // RGBA8, the lit scene's targets: not it.
        assert!(!is_gbuffer(&[29, 28, 28, 28, 34, 28, 0, 0, 0]));
        assert!(!is_gbuffer(&[29, 28, 28, 28, 34, 28, 28, 0, 45]));
        assert!(!is_gbuffer(&[28, 28, 28, 28, 28, 34, 0, 0, 45]));
        assert!(!is_gbuffer(&[29, 28, 28, 28, 28, 28, 0, 0, 45]));
        assert!(!is_gbuffer(&[10, 42, 0, 0, 0, 0, 0, 0, 45]));
    }

    #[test]
    fn only_a_guide_with_memory_of_its_own_keeps_its_layout_over_a_title_undefined_entry() {
        let undefined = u32::MAX;
        assert!(keeps_guide_layout([1, undefined], 0, true, false, false));
        assert!(keeps_guide_layout([2, undefined], 0, true, false, false));
        assert!(!keeps_guide_layout([1, undefined], 1, true, false, false));
        assert!(!keeps_guide_layout([1, undefined], 0, false, false, false));
        assert!(!keeps_guide_layout([1, undefined], 0, true, true, false));
        assert!(!keeps_guide_layout([1, undefined], 0, true, false, true));
        assert!(!keeps_guide_layout([undefined, undefined], 0, true, false, false));
        assert!(!keeps_guide_layout([undefined, 2], 0, true, false, false));
        assert!(!keeps_guide_layout([1, 2], 0, true, false, false));
    }

    #[test]
    fn a_gbuffer_guides_while_fresh_and_large_enough() {
        assert!(usable_within(100, 100, [1707, 960], [1707, 960], MAX_FRESH_FRAMES).is_ok());
        assert!(usable_within(100, 100 + MAX_FRESH_FRAMES, [2560, 1440], [1707, 960], MAX_FRESH_FRAMES).is_ok());
        assert!(usable_within(100, 101 + MAX_FRESH_FRAMES, [2560, 1440], [1707, 960], MAX_FRESH_FRAMES).is_err());
        assert!(usable_within(100, 100, [1280, 720], [1707, 960], MAX_FRESH_FRAMES).is_err());
        assert_eq!(guide_age_limit("0"), 1);
        assert_eq!(guide_age_limit("2"), 2);
        assert_eq!(guide_age_limit("99"), MAX_FRESH_FRAMES);
    }
}

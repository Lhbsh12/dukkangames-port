//! The textures the game draws into and computes, as ordinary textures of the card (`docs/PC_RENDER.md`, "Textures").
//!
//! A texture object of the title that is a target, a depth texture or one shaders write gets a texture of its own here, made from the
//! title's description when something is first done with it: it is bound as a target, copied into, or a barrier of the engine's says that
//! shaders write it next ([`Textures::of`]). The engine makes all it might ever need while it starts, 4 GB at 2560x1440, and works in half of
//! that; until then the views of it show nothing (`views.rs`). Between lists every one of them lies in the layout COMMON: shaders read it and copies take it
//! there without a barrier, on any queue (`barriers.rs` moves it out and home within a list).

use std::borrow::Cow;
use std::collections::hash_map::Entry;
use std::collections::{HashSet, VecDeque};
use std::sync::atomic::{
    AtomicBool, AtomicU8, AtomicU32, AtomicU64,
    Ordering::{AcqRel, Acquire, Relaxed, SeqCst},
};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::sync::mpsc::{RecvTimeoutError, SyncSender, TrySendError, sync_channel};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::{HSTRING, Interface};

use super::card;
use super::decode::{self, Part, family, members, pc_format, typeless};
use super::engine::at;
use super::fast::Map;
use super::limit::{self, Pressure};
use super::resources::{self, Name, Way, What};
use super::slow::{self, On};
use super::space::{Space, Wants};
use crate::d3d::err;
use crate::title::get;

pub(crate) const TARGET: u32 = 1;
pub(crate) const DEPTH: u32 = 2;
pub(crate) const UNORDERED: u32 = 4;
/// `D3D12_RESOURCE_FLAGS` the PC knows of the title's.
const PC_FLAGS: u32 = 0xf;
/// Making a texture that takes so long is told of: whoever records waits for it.
const LONG: Duration = Duration::from_millis(5);
/// Frames after which no list uses a texture that was let go.
const FRAMES: u64 = 6;
/// Of so many MiB made or given up in one frame the log hears.
const MANY: u64 = 64;
/// When so many bytes wait for their frames to pass, they go before the engine makes others ([`Textures::make_room`]).
fn waiting_bytes(trim: bool) -> u64 {
    if trim { 96 << 20 } else { 256 << 20 }
}
/// Only changes when we ask for the existing all-lists check. Never expire a live target, its twins or an in-place copy by age.
fn waiting_limit(ordinary: u64, pressure: Pressure, enabled: bool) -> u64 {
    if enabled && pressure == Pressure::Tight { ordinary.min(64 << 20) } else { ordinary }
}

/// Depth formats and the typeless ones shaders read them through.
const DEPTH_FORMATS: [(u32, u32); 4] = [(20, 19), (40, 39), (45, 44), (55, 53)];
/// Formats shaders cannot write, and the ones they write them through.
const SRGB: [(u32, u32); 3] = [(29, 28), (91, 87), (93, 88)];
/// Formats the title writes as whole numbers and reads as another family (written, read).
const CASTS: [(u32, u32); 1] = [(42, 67)];
/// Formats some cards do not both render to and let shaders write, and what stands in.
const STAND_INS: [(u32, u32); 3] = [(86, 28), (115, 28), (67, 10)];

/// The clear describes a concrete view of the allocation, including on a typeless retry.
fn clear_format(used: u32, flags: u32, casts: &[DXGI_FORMAT]) -> Option<DXGI_FORMAT> {
    let format = if flags & DEPTH != 0 {
        DEPTH_FORMATS.iter().find(|&&(typed, base)| used == typed || used == base)?.0
    } else if flags & TARGET != 0 {
        // No UNKNOWN, 96-bit RGB, depth/stencil planes, block compression or video formats.
        if matches!(used, 0 | 5..=8 | 19..=22 | 40 | 44..=47 | 55 | 70..=84 | 94..=114 | 116..) {
            return None;
        }
        if typeless(used) { members(used).next()? } else { used }
    } else {
        return None;
    };
    let format = DXGI_FORMAT(format as i32);
    (casts.is_empty() || casts.contains(&format)).then_some(format)
}

/// `Textures::of` is keyed by the API resource. The slot at +0x12 belongs to the engine
/// texture that owns it (+0x20), reached from a bound view just as in Recorder::clear.
///
/// # Safety
/// `ctx` is this thread's graphics context, or zero. `trackers` names the live table
/// global, with its u16 slot limit eight bytes before it (mips::Globals::tracked).
unsafe fn tracked_clear(ctx: usize, trackers: usize, api: usize, depth: bool) -> Option<D3D12_CLEAR_VALUE_0> {
    if ctx == 0 || trackers == 0 || api == 0 {
        return None;
    }
    // SAFETY: only follow views in the active graphics context, and only the matching
    // texture's live slot. Copy the value now, without retaining any engine pointers.
    unsafe {
        if get::<u8>(ctx + 0x1220c) != 1 {
            return None;
        }
        let (first, count) = if depth { (at::DEPTH, 1) } else { (at::TARGETS, get::<u32>(ctx + at::TARGET_COUNT).min(8) as usize) };
        let object = (0..count).find_map(|i| {
            let view = get::<usize>(ctx + first + 8 * i);
            if view == 0 {
                return None;
            }
            let texture = get::<usize>(view + 8);
            (texture != 0 && get::<usize>(texture + 0x20) == api).then_some(texture)
        })?;
        let slot = get::<u16>(object + 0x12);
        if slot == 0 || slot > get::<u16>(trackers - 8) {
            return None;
        }
        let table = get::<usize>(trackers);
        if table == 0 {
            return None;
        }
        let tracker = get::<usize>(table + 8 * usize::from(slot - 1));
        if tracker == 0 {
            return None;
        }
        let at = tracker + 0x84 + 0x60 * usize::from(get::<u16>(tracker + 0x80));
        if depth {
            let value = get::<f32>(at);
            if !value.is_finite() || !(0.0..=1.0).contains(&value) {
                return None;
            }
            Some(D3D12_CLEAR_VALUE_0 { DepthStencil: D3D12_DEPTH_STENCIL_VALUE { Depth: value, Stencil: get::<u8>(at + 4) } })
        } else {
            Some(D3D12_CLEAR_VALUE_0 { Color: get::<[f32; 4]>(at) })
        }
    }
}

/// The title's description of a texture, read out of `D3D12_RESOURCE_DESC`'s words.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Shape {
    pub(crate) dimension: u32,
    pub(crate) width: u64,
    pub(crate) height: u32,
    /// Slices, or a volume's depth.
    pub(crate) depth: u32,
    pub(crate) mips: u32,
    pub(crate) format: u32,
    pub(crate) samples: u32,
    pub(crate) flags: u32,
}

impl Shape {
    pub(crate) fn of(words: &[u32; 14]) -> Shape {
        Shape {
            dimension: words[0],
            width: u64::from(words[4]) | u64::from(words[5]) << 32,
            height: words[6],
            depth: words[7] & 0xffff,
            mips: words[7] >> 16,
            format: words[8],
            samples: words[9].max(1),
            flags: words[12] & PC_FLAGS,
        }
    }
    pub(crate) fn volume(&self) -> bool {
        self.dimension == D3D12_RESOURCE_DIMENSION_TEXTURE3D.0 as u32
    }
    /// Slices a barrier or a view counts (a volume is one).
    pub(crate) fn slices(&self) -> u32 {
        if self.volume() { 1 } else { self.depth.max(1) }
    }
    /// The game draws or computes into it.
    pub(crate) fn drawn(&self) -> bool {
        self.flags & (TARGET | DEPTH | UNORDERED) != 0
    }
}

/// Where the title's processor may read a texture that the card writes: in the title's memory, row by row, as in a buffer of the card's. (On the
/// console it is the texture itself that lies there. What a frame wrote goes there at its end, `Recorder::rows_in_place`: the title looks a frame
/// or more later.) It does read there only if it knows where that is, which its object can tell ([`InPlace::wanted`]).
pub(crate) struct InPlace {
    pub(crate) rows: Rows,
    /// The title's object.
    name: Name,
    /// So many copies were made, and so many were left out.
    copies: AtomicU32,
    left: AtomicU32,
    /// What was written last was left out ([`GRAPHICS`] or [`COMPUTE`]: by which queue; 0: it was not).
    owed: AtomicU8,
    /// [`InPlace::NOT_YET`], [`InPlace::SHOWN`] or [`InPlace::GIVEN_UP`].
    stage: AtomicU8,
    /// Frames' ends at which the card still had memory of its own there.
    waited: AtomicU8,
    /// The last frame it was brought in, and whether a list behind a word did ([`InPlace::again`]).
    last: AtomicU64,
    /// It was brought more than once in a frame, some time.
    often: AtomicBool,
}

/// Queues, for [`InPlace::owed`].
pub(super) const GRAPHICS: u8 = 1;
pub(super) const COMPUTE: u8 = 2;
/// So many copies of a texture are made before anybody asks where it lies. (Whoever has it made and drawn into, and looks after some frames, finds
/// what he would without all this.)
const UNASKED: u32 = 64;
/// Of so many textures the log hears how the title came by their address.
const TOLD: u32 = 300;

/// For people: `LARP_PC_RENDER_ROWS_SAID=1` says each copy of those that is made.
pub(super) fn rows_watched() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("LARP_PC_RENDER_ROWS_SAID").is_ok_and(|v| v.trim() == "1"))
}

/// Rows of a texture in the title's memory.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Rows {
    pub(crate) address: u64,
    pub(crate) bytes: u64,
    pub(crate) footprint: D3D12_SUBRESOURCE_FOOTPRINT,
}

impl InPlace {
    const NOT_YET: u8 = 0;
    const SHOWN: u8 = 1;
    const GIVEN_UP: u8 = 2;
    /// So many frames' ends it waits for memory of the card's to go. (What nobody holds any more goes after six frames, see `space.rs`.)
    const WAITS: u8 = 60;

    /// The card has memory of its own there: whether that may go soon, and the rows are to be brought there at a later frame's end.
    pub(crate) fn waits(&self) -> bool {
        self.waited.try_update(AcqRel, Acquire, |n| (n < Self::WAITS).then_some(n + 1)).is_ok()
    }

    /// The title's memory there is shown to the card from now on, for as long as the engine has the texture. `Ok(false)`: not now, because the card
    /// has memory of its own there yet.
    pub(crate) fn show(&self, space: &Space) -> Result<bool, String> {
        if self.stage.load(Acquire) == Self::SHOWN {
            return Ok(true);
        }
        let shown = space.show(self.rows.address, self.rows.bytes, Wants::Buffer)?;
        if shown && self.stage.compare_exchange(Self::NOT_YET, Self::SHOWN, AcqRel, Acquire).is_err() {
            // (Another list was first, or it was given up meanwhile.)
            space.no_longer(self.rows.address, self.rows.bytes);
        }
        Ok(shown)
    }

    /// It is brought in `frame` (counted from 1), behind a word if that may be (`goes_late`). Whether it goes with its list instead, because it is one that
    /// is written more than once in a frame; and whether something of this frame's may yet come behind this.
    pub(super) fn again(&self, frame: u64, goes_late: bool) -> [bool; 2] {
        let mut late = false;
        let first = self.last.try_update(AcqRel, Acquire, |was| {
            late = was == frame << 1 | 1;
            (was >> 1 != frame).then_some(frame << 1 | u64::from(goes_late && !self.often.load(Relaxed)))
        });
        if first.is_err() {
            self.often.store(true, Relaxed);
        }
        [self.often.load(Relaxed), first.is_err() && late]
    }

    pub(crate) fn given_up(&self) -> bool {
        self.stage.load(Acquire) == Self::GIVEN_UP
    }

    /// Somebody has the address, or could have it.
    pub(super) fn asked(&self) -> bool {
        self.name.asked().is_some_and(|(way, _)| way != Way::NotSoFar)
    }

    /// Whether what the card writes is to be there for the title's processor.
    pub(super) fn wanted(&self) -> bool {
        self.copies.load(Relaxed) < UNASKED || self.asked()
    }

    /// How the title came by the address, for the log.
    fn way(&self) -> String {
        let Some((way, by)) = self.name.asked() else { return "its object is gone".into() };
        let way = match way {
            Way::NotSoFar => return format!("nobody asked for its address so far, and unless somebody does only the first {UNASKED} copies are made"),
            Way::Made => return "whoever had it made may have its address".into(),
            Way::Address => "its address was asked for",
            Way::Lock => "it was locked",
        };
        let by: Vec<_> = by.iter().take_while(|&&at| at != 0).map(|at| format!("{at:#x}")).collect();
        if by.is_empty() { way.into() } else { format!("{way} at title+{}", by.join(" < ")) }
    }

    /// The engine gave the texture up. Whether the memory was shown for it.
    fn give_up(&self) -> bool {
        self.stage.swap(Self::GIVEN_UP, AcqRel) == Self::SHOWN
    }
}

/// A texture of ours.
pub(crate) struct Tex {
    pub(crate) resource: ID3D12Resource,
    /// Told apart for good (an object's address is used again).
    pub(crate) id: u32,
    /// The title's description it was made from.
    pub(crate) title: Shape,
    /// The card's format, and those it may be viewed in besides.
    pub(crate) format: u32,
    pub(crate) casts: Cow<'static, [u32]>,
    /// Its flags on the card.
    pub(crate) flags: u32,
    pub(crate) planes: u32,
    /// The card has no depth texture that shaders write. They write these of the same texels, one for each plane, which lie at home as well;
    /// the copies there and back are made where the engine says who comes next (`layouts.rs`).
    pub(crate) twins: [Option<ID3D12Resource>; 2],
    /// Memory of the card behind all of that.
    pub(crate) bytes: u64,
    pub(crate) in_place: Option<InPlace>,
    /// How the title lays it out in its memory (`D3D12_TEXTURE_LAYOUT`, its own numbers and all).
    pub(crate) laid: u32,
}

// SAFETY: D3D12 resources are free-threaded.
unsafe impl Send for Tex {}
// SAFETY: as above.
unsafe impl Sync for Tex {}

/// The plain numbers shaders write in place of plane `plane` of a depth texture made in the typeless `format`.
fn twin_format(format: u32, plane: u32) -> u32 {
    match (format, plane) {
        (53, _) => 56,
        (19, 1) => 62,
        _ => 41,
    }
}

impl Tex {
    pub(crate) fn depth(&self) -> bool {
        self.flags & DEPTH != 0
    }

    /// Shaders may write it.
    pub(crate) fn written(&self) -> bool {
        self.flags & UNORDERED != 0 || self.twins[0].is_some()
    }

    /// The texture a view for shaders is of, whose plane is `plane`.
    pub(crate) fn viewed(&self, unordered: bool, plane: u32) -> &ID3D12Resource {
        self.twins.get(plane as usize).and_then(Option::as_ref).filter(|_| unordered).unwrap_or(&self.resource)
    }

    /// Whether it is what the title's description asks for. (The number of levels may be given as "all".)
    pub(crate) fn fits(&self, shape: &Shape) -> bool {
        Shape { mips: shape.mips, ..self.title } == *shape
    }

    /// The format a view asks for, as the card can show it of this texture; `None`: it cannot.
    pub(super) fn view_format(&self, asked: u32, unordered: bool, plane: u32) -> Option<u32> {
        let mut f = pc_format(asked);
        if unordered && self.twins[0].is_some() {
            // (Its depth format, or none: the plain numbers. 16-bit depth beside a stencil is 32-bit here, the same number.)
            let plain = twin_format(self.format, plane);
            let own = f == 0 || f == self.format || matches!(f, 20..=22 | 40 | 55) || (self.format, plane, f) == (19, 0, 56);
            let f = if own { plain } else { f };
            return (family(f) == family(plain)).then_some(f);
        }
        if self.depth() {
            // Each plane is read in the one colour format it has.
            return Some(match (self.format, plane) {
                (19, 1) => 22,
                (44, 1) => 47,
                (19, _) if f == 22 => 22,
                (44, _) if f == 47 => 47,
                (19, _) => 21,
                (44, _) => 46,
                (39, _) => 41,
                (53, _) => 56,
                _ => return None,
            });
        }
        if f == 0 {
            // Nerr 7.1 (7c50a66, GPL-3.0-or-later). Storage may be linear even though the title expects sRGB.
            static SRGB_DEFAULT: OnceLock<bool> = OnceLock::new();
            let title_fmt = pc_format(self.title.format);
            f = if asked == 0 && self.flags & UNORDERED != 0
                && let Some(&(_, plain)) = SRGB.iter().find(|&&(srgb, _)| srgb == title_fmt)
                && *SRGB_DEFAULT.get_or_init(|| super::dlss_inputs::says("LARP_PC_SRGB_DEFAULT_VIEW"))
            {
                // The fallback allocation can be typeless. Both defaults must be typed.
                if unordered { plain } else { title_fmt }
            } else {
                self.format
            };
        }
        if unordered && let Some(&(_, plain)) = SRGB.iter().find(|&&(s, _)| s == f) {
            f = plain;
        }
        if f == self.format && !typeless(f) || self.casts.contains(&f) {
            return Some(f);
        }
        if STAND_INS.iter().any(|&(of, by)| of == f && by == self.format) {
            return Some(self.format);
        }
        // A typeless texture shows as any of its family.
        (typeless(self.format) && family(f) == self.format && f != self.format).then_some(f)
    }

    /// Whether a view of this dimension can be of it (`D3D12_SRV_DIMENSION`; those for shaders' writes and for targets have the same numbers). One
    /// that cannot takes the card down.
    fn shows_as(&self, dimension: u32) -> bool {
        let t = &self.title;
        let flat = |samples: bool| t.dimension == D3D12_RESOURCE_DIMENSION_TEXTURE2D.0 as u32 && (t.samples > 1) == samples;
        match dimension {
            2 | 3 => t.dimension == D3D12_RESOURCE_DIMENSION_TEXTURE1D.0 as u32,
            4 | 5 => flat(false),
            6 | 7 => flat(true),
            8 => t.volume(),
            9 | 10 => flat(false) && t.depth >= 6 && t.width == u64::from(t.height),
            _ => false,
        }
    }

    /// The whole texture as a shader view's words, for a view with none of its own.
    fn whole(&self, unordered: bool) -> [u32; 10] {
        let array = self.title.slices() > 1;
        let kind = match (self.title.dimension, array, self.title.samples > 1) {
            (2, false, _) => 2,
            (2, true, _) => 3,
            (4, _, _) => 8,
            (_, false, false) => 4,
            (_, true, false) => 5,
            (_, false, true) => 6,
            (_, true, true) => 7,
        };
        let mut w = [0u32; 10];
        w[1] = kind;
        if unordered {
            match kind {
                8 => w[4] = u32::MAX,
                3 | 5 => w[4] = self.title.slices(),
                7 => w[3] = self.title.slices(),
                _ => {}
            }
        } else {
            w[2] = D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING;
            match kind {
                7 => w[5] = self.title.slices(),
                6 => {}
                3 | 5 => (w[5], w[7]) = (u32::MAX, self.title.slices()),
                _ => w[5] = u32::MAX,
            }
        }
        w
    }

    /// A shader (`unordered`: unordered access) view's words as the card takes them, and the part of the texture they name.
    pub(crate) fn view(&self, words: Option<&[u32; 10]>, unordered: bool) -> Option<([u32; 10], Part)> {
        if unordered && !self.written() {
            return None;
        }
        let mut w = words.copied().unwrap_or_else(|| self.whole(unordered));
        if !self.shows_as(w[1]) {
            return None;
        }
        let depth = if self.title.volume() { self.title.depth } else { self.title.slices() };
        let mut part = decode::part(&w, unordered, self.title.mips, depth, self.title.volume())?;
        if part.plane >= self.planes {
            return None;
        }
        // Resolve a stencil format before choosing the writable twin. The title can leave
        // PlaneSlice at zero even for format 120 (PC 22). The twin itself has only plane zero.
        let format = pc_format(w[0]);
        let bytes = matches!(format, 60..=62);
        if self.planes == 2 && (bytes || matches!((self.format, format), (19, 22) | (44, 47))) {
            part.plane = 1;
        }
        w[0] = self.view_format(w[0], unordered, part.plane)?;
        if !self.depth() {
            return Some((w, part));
        }
        if unordered {
            // (What shaders write has one plane.)
            match w[1] {
                4 => w[3] = 0,
                5 => w[5] = 0,
                _ => {}
            }
        } else if matches!(w[0], 22 | 47) {
            part.plane = 1;
            match w[1] {
                4 => w[6] = 1,
                5 => w[8] = 1,
                _ => {}
            }
            if bytes {
                // The card shows a stencil in green, a view of plain bytes has it in red.
                let of = |n: u32| [1, 4, 4, 5, 4, 5, 6, 7][(w[2] >> (3 * n) & 7) as usize] << (3 * n);
                w[2] = w[2] & !0xfff | of(0) | of(1) | of(2) | of(3);
            }
        }
        Some((w, part))
    }

    /// The words of a target view (`depth`: a depth view) and the part they name.
    pub(crate) fn target_view(&self, words: Option<&[u32; 6]>, depth: bool) -> Option<([u32; 6], Part)> {
        if self.flags & if depth { DEPTH } else { TARGET } == 0 {
            return None;
        }
        let slices = self.title.slices();
        let multi = self.title.samples > 1;
        let mut w = words.copied().unwrap_or_else(|| {
            let mut w = [0u32; 6];
            if depth {
                w[1] = match (slices > 1, multi) {
                    (false, false) => 3,
                    (true, false) => 4,
                    (false, true) => 5,
                    (true, true) => 6,
                };
                match w[1] {
                    4 => w[5] = slices,
                    6 => w[4] = slices,
                    _ => {}
                }
            } else {
                w[1] = match (self.title.volume(), slices > 1, multi) {
                    (true, _, _) => 8,
                    (_, false, false) => 4,
                    (_, true, false) => 5,
                    (_, false, true) => 6,
                    (_, true, true) => 7,
                };
                match w[1] {
                    5 | 8 => w[4] = if w[1] == 8 { u32::MAX } else { slices },
                    7 => w[3] = slices,
                    _ => {}
                }
            }
            w
        });
        // (The dimensions of depth views are one behind.)
        if !self.shows_as(w[1] + u32::from(depth)) {
            return None;
        }
        let part = |mip: u32, first: u32, count: u32| -> Option<Part> {
            let count = if count == u32::MAX { slices.checked_sub(first)? } else { count };
            (mip < self.title.mips.max(1) && count > 0 && first < slices && count <= slices - first)
                .then_some(Part { first_mip: mip, mips: 1, first_slice: first, slices: count, plane: 0 })
        };
        let part = if depth {
            // (Word 2: the flags.)
            match w[1] {
                1 | 3 => part(w[3], 0, 1),
                2 | 4 => part(w[3], w[4], w[5]),
                5 => part(0, 0, 1),
                6 => part(0, w[3], w[4]),
                _ => None,
            }
        } else {
            match w[1] {
                2 | 4 | 8 => part(w[2], 0, 1),
                3 | 5 => part(w[2], w[3], w[4]),
                6 => part(0, 0, 1),
                7 => part(0, w[2], w[3]),
                _ => None,
            }
        }?;
        w[0] = if depth {
            DEPTH_FORMATS.iter().find(|&&(_, typeless)| typeless == self.format).map(|&(typed, _)| typed).unwrap_or(self.format)
        } else {
            self.view_format(w[0], false, 0)?
        };
        Some((w, part))
    }
}

/// What the card says of formats, asked once.
struct Cards {
    /// Of [`STAND_INS`]: whether the other one is needed.
    stand_in: [bool; 3],
    device: ID3D12Device10,
    share_casts: bool,
    sizes: AllocationSizes,
    copies: Option<Copies>,
}

/// A fresh committed resource, with exactly the same initial state and casts on either thread.
fn committed(
    device: &ID3D12Device10,
    desc: &D3D12_RESOURCE_DESC1,
    list: &[DXGI_FORMAT],
    clear: Option<&D3D12_CLEAR_VALUE>,
    ahead: bool,
) -> windows::core::Result<Option<ID3D12Resource>> {
    let began = Instant::now();
    let create = |value: Option<&D3D12_CLEAR_VALUE>| {
        let mut resource = None;
        // SAFETY: the description, optional clear and cast list live through creation.
        unsafe {
            device.CreateCommittedResource3(
                &D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() },
                D3D12_HEAP_FLAG_NONE,
                desc,
                D3D12_BARRIER_LAYOUT_COMMON,
                value.map(std::ptr::from_ref),
                None,
                (!list.is_empty()).then_some(list),
                &mut resource,
            )
        }.map(|()| resource)
    };
    let made = match create(clear) {
        Err(why) if clear.is_some() => {
            tracing::warn!(%why, format = desc.Format.0, "PC renderer: texture creation failed with an optimized clear, retrying without it");
            create(None)
        }
        made => made,
    };
    let took = began.elapsed();
    if took >= LONG {
        tracing::info!(ahead, "PC renderer: CreateCommittedResource3 took {:.1} ms for {}x{} format {}", took.as_secs_f64() * 1000.0, desc.Width, desc.Height, desc.Format.0);
    }
    made
}

/// The first copy into a file texture makes it the engine's own (transfer::side). These come
/// in bursts of like descriptions throughout play. Keep a few *unused* destinations ready:
/// a copy can cover just one region, so a retired resource's old pixels cannot be reused.
struct Spare {
    desc: D3D12_RESOURCE_DESC1,
    bytes: u64,
    resource: ID3D12Resource,
    since: Instant,
}

struct Copies {
    ready: Arc<Mutex<VecDeque<Spare>>>,
    requests: Option<SyncSender<(D3D12_RESOURCE_DESC1, u64)>>,
    worker: Option<std::thread::JoinHandle<()>>,
    hits: AtomicU64,
    made: Arc<AtomicU64>,
}

impl Copies {
    fn budget(pressure: Pressure, short: bool) -> u64 {
        if short { 0 } else if pressure == Pressure::Normal { 8 << 20 } else { 2 << 20 }
    }

    fn new(device: ID3D12Device10, share_casts: bool) -> Option<Self> {
        let ready = Arc::new(Mutex::new(VecDeque::<Spare>::new()));
        let made = Arc::<AtomicU64>::default();
        let (requests, receive) = sync_channel::<(D3D12_RESOURCE_DESC1, u64)>(16);
        let (pool, count) = (ready.clone(), made.clone());
        let work = move || {
            let budget = || Self::budget(limit::pressure(), card::short());
            let mut held = 0;
            loop {
                let request = if held == 0 {
                    receive.recv().map_err(|_| RecvTimeoutError::Disconnected)
                } else {
                    receive.recv_timeout(Duration::from_millis(250))
                };
                if matches!(request, Err(RecvTimeoutError::Disconnected)) {
                    break;
                }
                let limit = budget();
                let mut gone = Vec::new();
                {
                    let mut ready = pool.lock().unwrap_or_else(|e| e.into_inner());
                    held = ready.iter().map(|s| s.bytes).sum::<u64>();
                    while let Some(old) = ready.pop_front_if(|s| held > limit || s.since.elapsed() >= Duration::from_secs(10)) {
                        held -= old.bytes;
                        gone.push(old);
                    }
                }
                drop(gone);
                let Ok((desc, bytes)) = request else { continue };
                let (_, casts) = cast_formats(desc.Format.0 as u32, false, share_casts, false);
                // One producer. Other threads can only take from the reserve while the driver works.
                while held + bytes <= limit && held + bytes <= budget() {
                    if pool.lock().unwrap_or_else(|e| e.into_inner()).iter().filter(|s| s.desc == desc).count() >= 3 {
                        break;
                    }
                    let resource = match committed(&device, &desc, &casts, None, true) {
                        Ok(Some(resource)) => resource,
                        other => {
                            tracing::warn!("PC renderer: could not make a copy destination ahead: {other:?}");
                            break;
                        }
                    };
                    if held + bytes > budget() {
                        break;
                    }
                    held += bytes;
                    count.fetch_add(1, Relaxed);
                    pool.lock().unwrap_or_else(|e| e.into_inner()).push_back(Spare { desc, bytes, resource, since: Instant::now() });
                }
            }
        };
        match std::thread::Builder::new().name("pc-copy-textures".into()).spawn(work) {
            Ok(worker) => Some(Self { ready, requests: Some(requests), worker: Some(worker), hits: AtomicU64::default(), made }),
            Err(why) => {
                tracing::warn!("PC renderer: cannot prepare copy destinations ahead: {why}");
                None
            }
        }
    }

    fn take(&self, desc: &D3D12_RESOURCE_DESC1) -> Option<Spare> {
        let mut ready = self.ready.try_lock().ok()?;
        let i = ready.iter().position(|s| s.desc == *desc)?;
        self.hits.fetch_add(1, Relaxed);
        ready.remove(i)
    }

    fn request(&self, desc: D3D12_RESOURCE_DESC1, bytes: u64) {
        if (1..=1 << 20).contains(&bytes) && !card::short() && let Some(send) = &self.requests {
            // A full queue loses only a prediction. The recorder never waits for the worker.
            let _ = send.try_send((desc, bytes));
        }
    }

    fn release(&self) {
        let gone = std::mem::take(&mut *self.ready.lock().unwrap_or_else(|e| e.into_inner()));
        drop(gone);
    }
}

impl Drop for Copies {
    fn drop(&mut self) {
        drop(self.requests.take());
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

/// One cache per owning device. The entire D3D description participates in equality, including
/// the small-placement probe's alignment. Never hash struct padding or cache a rejected query.
#[derive(Clone, Copy, PartialEq)]
struct AllocationKey(D3D12_RESOURCE_DESC1);

impl Eq for AllocationKey {}

impl std::hash::Hash for AllocationKey {
    fn hash<H: std::hash::Hasher>(&self, h: &mut H) {
        let d = &self.0;
        (d.Dimension.0, d.Alignment, d.Width, d.Height, d.DepthOrArraySize, d.MipLevels, d.Format.0, d.SampleDesc.Count, d.Flags.0).hash(h);
    }
}

#[derive(Default)]
pub(super) struct AllocationSizes {
    known: std::sync::RwLock<Map<AllocationKey, D3D12_RESOURCE_ALLOCATION_INFO>>,
    pub(super) hits: AtomicU64,
}

impl AllocationSizes {
    pub(super) fn of(&self, device: &ID3D12Device10, desc: &D3D12_RESOURCE_DESC1) -> D3D12_RESOURCE_ALLOCATION_INFO {
        let key = AllocationKey(*desc);
        let enabled = super::files::stream_opt();
        if enabled && let Some(info) = self.known.read().unwrap_or_else(|e| e.into_inner()).get(&key).copied() {
            self.hits.fetch_add(1, Relaxed);
            return info;
        }
        // SAFETY: one live description. No cache or heap lock spans the call to the driver.
        let info = unsafe { device.GetResourceAllocationInfo2(0, 1, desc, None) };
        if enabled && info.SizeInBytes != u64::MAX && info.SizeInBytes != 0 {
            let mut known = self.known.write().unwrap_or_else(|e| e.into_inner());
            if known.len() < 4096 {
                known.insert(key, info);
            }
        }
        info
    }
}

/// Keep alternate views separate from the API list, which also names the base format
/// when a castable target can be given an optimized clear. Depth takes a separate path.
type Casts = (Vec<u32>, Vec<DXGI_FORMAT>);
fn cast_formats(format: u32, unordered: bool, shared: bool, clear: bool) -> (Cow<'static, [u32]>, Cow<'static, [DXGI_FORMAT]>) {
    static FORMATS: [[OnceLock<Casts>; 4]; 100] = [const { [const { OnceLock::new() }; 4] }; 100];
    let build = || {
        let mut casts: Vec<u32> = if typeless(format) { Vec::new() } else { members(format).filter(|&m| m != format).collect() };
        if unordered {
            casts.extend(CASTS.iter().filter(|c| c.0 == format).map(|c| c.1));
        }
        let base = (clear && !casts.is_empty()).then_some(format);
        let list = casts.iter().copied().chain(base).map(|f| DXGI_FORMAT(f as i32)).collect();
        (casts, list)
    };
    if shared && let Some(entry) = FORMATS.get(format as usize) {
        let (casts, list) = entry[usize::from(unordered) + 2 * usize::from(clear)].get_or_init(build);
        (Cow::Borrowed(casts), Cow::Borrowed(list))
    } else {
        let (casts, list) = build();
        (Cow::Owned(casts), Cow::Owned(list))
    }
}

#[derive(Default)]
struct Index {
    objects: Map<u32, usize>,
    bytes: u64,
}

/// One lock publishes both directions together. The secondary index never holds a texture alive.
struct Live {
    by_object: Map<usize, Arc<Tex>>,
    index: Option<Index>,
}

enum Published {
    Already(Arc<Tex>),
    New { replaced: Option<Arc<Tex>> },
}

impl Live {
    // A concurrent creation may have won while the driver was working. Reuse
    // the probe under the write lock for both that check and publication.
    fn publish(&mut self, object: usize, tex: &Arc<Tex>, opt2: bool) -> Published {
        let before = if opt2 {
            match self.by_object.entry(object) {
                Entry::Occupied(e) if e.get().fits(&tex.title) => return Published::Already(e.get().clone()),
                Entry::Occupied(mut e) => Some(e.insert(tex.clone())),
                Entry::Vacant(e) => {
                    e.insert(tex.clone());
                    None
                }
            }
        } else {
            if let Some(first) = self.by_object.get(&object).filter(|t| t.fits(&tex.title)) {
                return Published::Already(first.clone());
            }
            self.by_object.insert(object, tex.clone())
        };
        if let Some(index) = &mut self.index {
            if let Some(old) = &before {
                index.objects.remove(&old.id);
                index.bytes -= old.bytes;
            }
            index.objects.insert(tex.id, object);
            index.bytes += tex.bytes;
        }
        Published::New { replaced: before }
    }

    fn remove(&mut self, object: usize, id: u32, opt2: bool) -> Option<Arc<Tex>> {
        let tex = if opt2 {
            match self.by_object.entry(object) {
                Entry::Occupied(e) if e.get().id == id => e.remove(),
                _ => return None,
            }
        } else {
            if self.by_object.get(&object)?.id != id {
                return None;
            }
            self.by_object.remove(&object)?
        };
        if let Some(index) = &mut self.index {
            index.objects.remove(&id);
            index.bytes -= tex.bytes;
        }
        Some(tex)
    }
}

/// A texture that was given up: in which frame, and whether it was to go before that has passed, but somebody had it.
struct Gone {
    frame: u64,
    held: bool,
    tex: Arc<Tex>,
}

/// Only the final D3D releases can stall in VidMm. Keep neither a texture reference
/// nor any of the renderer's locks while the driver gives the memory back.
enum Release {
    Resources(Vec<(ID3D12Resource, [Option<ID3D12Resource>; 2])>),
    Drain(SyncSender<()>),
}

struct TextureDrops {
    send: SyncSender<Release>,
    worker: std::thread::JoinHandle<()>,
}

impl TextureDrops {
    fn new() -> Option<Self> {
        // At most two frames waiting behind the one being freed, even on a stalled driver.
        let (send, receive) = sync_channel(2);
        let work = move || {
            for batch in receive {
                match batch {
                    Release::Resources(resources) => drop(resources),
                    Release::Drain(done) => {
                        let _ = done.send(());
                    }
                }
            }
        };
        match std::thread::Builder::new().name("pc-texture-drop".into()).spawn(work) {
            Ok(worker) => Some(Self { send, worker }),
            Err(why) => {
                tracing::warn!("PC renderer: cannot release textures in the background: {why}");
                None
            }
        }
    }

    fn release(&self, done: Vec<Gone>) {
        // End weak lookups (overlap, RR) on the usual frame. If a view still owns
        // the texture, it keeps the resource and both twins just as before.
        let resources: Vec<_> = done.into_iter()
            .filter_map(|g| Arc::into_inner(g.tex).map(|t| (t.resource, t.twins)))
            .collect();
        if resources.is_empty() {
            return;
        }
        // Never wait for queue space or lose a batch. On overload, free it here.
        match self.send.try_send(Release::Resources(resources)) {
            Ok(()) => {}
            Err(TrySendError::Full(batch)) => drop(batch),
            Err(TrySendError::Disconnected(batch)) => {
                tracing::warn!("PC renderer: texture release worker stopped, freeing textures here");
                drop(batch);
            }
        }
    }

    /// Before retrying a refused allocation, reclaim even the batches already handed off.
    fn drain(&self) {
        let (done, wait) = sync_channel(0);
        if self.send.send(Release::Drain(done)).is_ok() {
            let _ = wait.recv();
        }
    }
}

/// Takes the textures with these numbers out of every view when no list is begun that the card is not through with. An error: it did not come to
/// that, and nothing was done; so many lists were not sent, and so many the card had.
type Room = dyn Fn(&HashSet<u32>) -> Result<(), [usize; 2]> + Send + Sync;

/// See the module.
pub(crate) struct Textures {
    cards: Cards,
    opt2: bool,
    /// None when disabled or when making test textures unrelated to the engine.
    trackers: Option<usize>,
    live: RwLock<Live>,
    /// Objects of textures the card writes, by the address of their memory: the last that was made there.
    targets: RwLock<Map<u64, usize>>,
    /// Objects of textures that are only copied into, by the address of their memory or their handle.
    copied: RwLock<Map<u64, usize>>,
    next: AtomicU32,
    /// Those with a place in the title's memory ([`Tex::in_place`]) that the frame's lists wrote so far.
    wrote: Mutex<Vec<Arc<Tex>>>,
    /// Those somebody asked for after a copy on the compute queue was left out: whether a frame ended since, and how many copies there were.
    late: Mutex<Vec<(Arc<Tex>, bool, u32)>>,
    /// Of how many the log heard ([`TOLD`]).
    told: AtomicU32,
    pub(crate) counts: Counts,
    /// The last few creations that failed, for the report.
    failed: Mutex<Vec<String>>,
    /// Released or made anew: lists in flight may still use them. The bytes of those that are not held, and with how many they do not wait for the
    /// frames.
    gone: Mutex<VecDeque<Gone>>,
    drops: Option<TextureDrops>,
    retired_bytes: Option<AtomicU64>,
    pub(super) waiting: AtomicU64,
    pub(super) enough: AtomicU64,
    room: OnceLock<Box<Room>>,
    /// The frame in which it did not come to that. (Held by whoever makes room.)
    in_vain: Mutex<Option<u64>>,
    frame: AtomicU64,
    /// Is told the objects of textures just made.
    born: OnceLock<Box<dyn Fn(usize) + Send + Sync>>,
    /// Is told the bytes of the title's memory that were shown for a texture ([`InPlace::show`]) when it is given up.
    left: OnceLock<Box<dyn Fn(u64, u64) + Send + Sync>>,
}

#[derive(Default)]
pub(crate) struct Counts {
    pub(crate) made: AtomicU64,
    pub(crate) again: AtomicU64,
    pub(crate) failed: AtomicU64,
    pub(crate) released: AtomicU64,
    pub(crate) twins: AtomicU64,
    /// Textures of the files' kind the game copied into.
    pub(crate) taken_over: AtomicU64,
    pub(crate) bytes: AtomicU64,
    /// Textures the title's processor reads in place; copies of rows for it, and their bytes.
    pub(crate) in_place: AtomicU64,
    pub(crate) rows: AtomicU64,
    pub(crate) row_bytes: AtomicU64,
    /// Copies put off to the next frame's end, because the card had memory of its own there.
    pub(crate) rows_later: AtomicU64,
    /// Copies left out, because nobody has the address, and their bytes.
    pub(crate) rows_left: AtomicU64,
    pub(crate) left_bytes: AtomicU64,
    /// The frame, and copies, bytes, copies left out and their bytes until then, when it was last told of them ([`Textures::line`]).
    said: Mutex<[u64; 5]>,
    /// Bytes given up so far.
    given_up: AtomicU64,
    /// Bytes made and given up until the frame before.
    before: [AtomicU64; 2],
}

impl Drop for Textures {
    fn drop(&mut self) {
        if let Some(drops) = self.drops.take() {
            // Close the only producer. The worker drains the bounded queue before the device goes.
            drop(drops.send);
            if drops.worker.join().is_err() {
                tracing::warn!("PC renderer: texture release worker panicked");
            }
        }
    }
}

impl Textures {
    /// # Safety
    /// The engine image and tracker globals stay mapped for the renderer's lifetime.
    /// Zero uses the fallback clear without accessing the engine.
    pub(super) unsafe fn with_trackers(device: &ID3D12Device, trackers: usize) -> Result<Textures, String> {
        let mut textures = Self::new(device)?;
        textures.trackers = super::dlss_inputs::says("LARP_PC_TEX_CLEAR_VALUE").then_some(trackers);
        Ok(textures)
    }

    pub(crate) fn new(device: &ID3D12Device) -> Result<Textures, String> {
        Self::with_async_drop(device, super::dlss_inputs::says("LARP_PC_TEX_ASYNC_DROP"))
    }

    fn with_async_drop(device: &ID3D12Device, async_drop: bool) -> Result<Textures, String> {
        let stand_in = STAND_INS.map(|(f, _)| {
            let mut s = D3D12_FEATURE_DATA_FORMAT_SUPPORT { Format: DXGI_FORMAT(f as i32), ..Default::default() };
            let both = D3D12_FORMAT_SUPPORT1_RENDER_TARGET.0 | D3D12_FORMAT_SUPPORT1_TYPED_UNORDERED_ACCESS_VIEW.0;
            // SAFETY: a plain query into our own structure.
            let r = unsafe { device.CheckFeatureSupport(D3D12_FEATURE_FORMAT_SUPPORT, (&raw mut s).cast(), size_of_val(&s) as u32) };
            r.is_err() || s.Support1.0 & both != both
        });
        let on = super::dlss_inputs::says;
        let device: ID3D12Device10 = device.cast().map_err(err("the device is no ID3D12Device10"))?;
        let share_casts = on("LARP_PC_TEXTURES_CASTS");
        let copies = if on("LARP_PC_TEX_HITCH_OPT") { Copies::new(device.clone(), share_casts) } else { None };
        Ok(Textures {
            cards: Cards { stand_in, device, share_casts, sizes: AllocationSizes::default(), copies },
            opt2: on("LARP_PC_TEXTURES_OPT2"),
            trackers: None,
            live: RwLock::new(Live { by_object: Map::default(), index: on("LARP_PC_TEXTURES_INDEX").then(Index::default) }),
            targets: RwLock::default(),
            copied: RwLock::default(),
            next: AtomicU32::new(1),
            wrote: Mutex::default(),
            late: Mutex::default(),
            told: AtomicU32::new(0),
            counts: Counts::default(),
            failed: Mutex::new(Vec::new()),
            gone: Mutex::new(VecDeque::new()),
            drops: if async_drop { TextureDrops::new() } else { None },
            retired_bytes: on("LARP_PC_TEXTURES_RETIRE").then(AtomicU64::default),
            waiting: AtomicU64::new(0),
            enough: AtomicU64::new(waiting_bytes(super::dlss_inputs::vram_trim())),
            room: OnceLock::new(),
            in_vain: Mutex::default(),
            frame: AtomicU64::new(0),
            born: OnceLock::new(),
            left: OnceLock::new(),
        })
    }

    /// Who is told the object of each texture that is made, on the thread that needed it. (Once.)
    pub(crate) fn on_birth(&self, tell: Box<dyn Fn(usize) + Send + Sync>) {
        let _ = self.born.set(tell);
    }

    /// Who is told of memory that was shown for a texture and needs to be no longer. (Once.)
    pub(crate) fn on_leaving(&self, tell: Box<dyn Fn(u64, u64) + Send + Sync>) {
        let _ = self.left.set(tell);
    }

    /// Who makes room before many are made ([`Self::make_room`]). (Once.)
    pub(crate) fn on_want_of_room(&self, make: Box<Room>) {
        let _ = self.room.set(make);
    }

    /// The card's effective format and flags.
    fn plan(&self, t: &Shape) -> (u32, u32) {
        let mut flags = t.flags;
        let mut format = pc_format(t.format);
        if flags & DEPTH != 0 {
            // A PC depth texture is never written by shaders.
            flags &= !UNORDERED;
            if let Some(&(_, typeless)) = DEPTH_FORMATS.iter().find(|&&(typed, _)| typed == format) {
                format = typeless;
            }
            return (format, flags);
        }
        if flags & (TARGET | UNORDERED) != 0
            && let Some(i) = STAND_INS.iter().position(|&(f, _)| f == format)
            && self.cards.stand_in[i]
        {
            format = STAND_INS[i].1;
        }
        // (An sRGB texture shaders write is made in its plain twin: the views say which is meant.)
        if flags & UNORDERED != 0 && let Some(&(_, plain)) = SRGB.iter().find(|&&(s, _)| s == format) {
            format = plain;
        }
        (format, flags)
    }

    fn initial_clear(&self, object: usize, flags: u32) -> Option<D3D12_CLEAR_VALUE_0> {
        let trackers = self.trackers?;
        if flags & (TARGET | DEPTH) == 0 {
            return None;
        }
        let value = if trackers != 0 && object != 0 && let tls @ 1.. = crate::engine::thread_block() {
            // SAFETY: with_trackers supplies this build's globals. The graphics context is
            // thread-local (present::FrameEnd::context). Copies may have no bound target.
            unsafe { tracked_clear(get::<usize>(tls + 0x12a8), trackers, object, flags & DEPTH != 0) }
        } else {
            None
        };
        // Zero colour, or reverse-Z depth zero and stencil zero.
        Some(value.unwrap_or_default())
    }

    #[cfg(test)]
    pub(crate) fn make(&self, title: Shape) -> Result<Tex, String> {
        self.make_with_clear(title, self.initial_clear(0, title.flags))
    }

    fn make_with_clear(&self, title: Shape, value: Option<D3D12_CLEAR_VALUE_0>) -> Result<Tex, String> {
        let (format, flags) = self.plan(&title);
        let (mut casts, list) = if flags & DEPTH == 0 {
            cast_formats(format, flags & UNORDERED != 0, self.cards.share_casts, value.is_some())
        } else {
            (Cow::default(), Cow::default())
        };
        let desc = |format: u32, flags: u32| D3D12_RESOURCE_DESC1 {
            Dimension: D3D12_RESOURCE_DIMENSION(title.dimension as i32),
            Width: title.width,
            Height: title.height,
            DepthOrArraySize: title.depth.max(1) as u16,
            MipLevels: title.mips as u16,
            Format: DXGI_FORMAT(format as i32),
            SampleDesc: DXGI_SAMPLE_DESC { Count: title.samples, Quality: 0 },
            Layout: D3D12_TEXTURE_LAYOUT_UNKNOWN,
            Flags: D3D12_RESOURCE_FLAGS(flags as i32),
            ..Default::default()
        };
        let create = |format, flags, list: &[DXGI_FORMAT]| {
            let cv = value.and_then(|v| clear_format(format, flags, list).map(|fmt| D3D12_CLEAR_VALUE { Format: fmt, Anonymous: v }));
            committed(&self.cards.device, &desc(format, flags), list, cv.as_ref(), false)
        };
        let copies = self.cards.copies.as_ref().filter(|_| flags == 0 && title.samples == 1);
        let original = desc(format, flags);
        let mut used = format;
        let mut prepared_bytes = None;
        let mut made = match copies.and_then(|copies| copies.take(&original)) {
            Some(ready) => {
                // The producer received the size of this exact description on
                // this device. Even a cache hit would take a read lock and hash it.
                prepared_bytes = self.opt2.then_some(ready.bytes);
                Ok(Some(ready.resource))
            }
            None => card::again(|| create(format, flags, &list), || {
                if let Some(copies) = &self.cards.copies {
                    copies.release();
                }
                if let Some(drops) = &self.drops {
                    drops.drain();
                }
                super::files_card::empties();
            }),
        };
        // Never predict a cast list that was refused. The ordinary fallback below stays synchronous.
        let refill = copies.filter(|_| matches!(made, Ok(Some(_))));
        if !matches!(made, Ok(Some(_))) && !casts.is_empty() {
            // Typeless shows as all of its family; only what other families read is lost.
            casts = Cow::Borrowed(&[]);
            used = family(format);
            made = create(used, flags, &[]);
        }
        let resource = match made {
            Ok(Some(r)) => r,
            Ok(None) => return Err(format!("{title:?}: nothing came back")),
            Err(e) => return Err(format!("{title:?} as format {used}: {e}")),
        };
        let bytes = |format: u32, flags: u32| {
            let began = Instant::now();
            let info = self.cards.sizes.of(&self.cards.device, &desc(format, flags));
            let took = began.elapsed();
            if took >= LONG {
                tracing::info!("PC renderer: allocation size lookup took {:.1} ms for {title:?}", took.as_secs_f64() * 1000.0);
            }
            info.SizeInBytes
        };
        let mut all = prepared_bytes.unwrap_or_else(|| bytes(used, flags));
        if let Some(copies) = refill {
            copies.request(original, all);
        }
        let planes = if matches!(used, 19 | 44) { 2 } else { 1 };
        // (24-bit depth is copied to and from nothing else; the console has none.)
        let mut twins = [None, None];
        if title.flags & (DEPTH | UNORDERED) == DEPTH | UNORDERED && matches!(used, 19 | 39 | 53) && title.samples == 1 {
            for (plane, twin) in twins.iter_mut().enumerate().take(planes as usize) {
                let format = family(twin_format(used, plane as u32));
                *twin = create(format, UNORDERED, &[]).map_err(|e| format!("{title:?}, the one shaders write: {e}"))?;
                all += bytes(format, UNORDERED);
            }
            self.counts.twins.fetch_add(1, Relaxed);
        }
        let mips = if super::files::stream_opt() && title.mips as u16 != 0 {
            u32::from(title.mips as u16)
        } else {
            // SAFETY: the live resource knows how many levels D3D chose when the title requested all of them.
            unsafe { resource.GetDesc() }.MipLevels.into()
        };
        self.counts.bytes.fetch_add(all, Relaxed);
        let id = self.next.fetch_add(1, Relaxed);
        super::listing::made(id, title.width, title.height, format);
        if super::crash::watched() {
            let name = HSTRING::from(format!("picture {id}, {}x{}x{} format {format}", title.width, title.height, title.depth));
            for r in [Some(&resource), twins[0].as_ref(), twins[1].as_ref()].into_iter().flatten() {
                // SAFETY: a texture just made; the name is copied.
                let _ = unsafe { r.SetName(&name) };
            }
        }
        Ok(Tex { resource, id, title: Shape { mips, ..title }, format: used, casts, flags, planes, twins, bytes: all, in_place: None, laid: 0 })
    }

    /// Whether the title's processor reads the texture in place, and where: the title lays those out in plain rows (which begin on 256 bytes, as a
    /// copy's into a buffer do), and nothing else that the card writes.
    fn in_place(&self, t: &Tex, object: usize, words: &[u32; 14]) -> Option<InPlace> {
        /// `D3D12_TEXTURE_LAYOUT_ROW_MAJOR`, and the console's own word for it.
        const PLAIN: [u32; 2] = [1, 0x100];
        if !PLAIN.contains(&words[11]) || t.title.mips != 1 || t.title.depth > 1 || t.title.samples != 1
            || t.depth() || family(t.format) != family(pc_format(t.title.format))
        {
            return None;
        }
        let Some(What::Texture { address, .. }) = resources::what(object) else { return None };
        if address == 0 || super::files::is_handle(address) || super::files::word(address).is_none() {
            return None;
        }
        let (mut at, mut rows) = (D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default(), 0);
        // SAFETY: plain questions about a live texture.
        unsafe { self.cards.device.GetCopyableFootprints(&t.resource.GetDesc(), 0, 1, 0, Some(&mut at), Some(&mut rows), None, None) };
        let bytes = u64::from(at.Footprint.RowPitch) * u64::from(rows);
        Some(InPlace {
            rows: Rows { address, bytes, footprint: at.Footprint },
            name: Name::of(object),
            copies: AtomicU32::new(0),
            left: AtomicU32::new(0),
            owed: AtomicU8::new(0),
            stage: AtomicU8::new(InPlace::NOT_YET),
            waited: AtomicU8::new(0),
            last: AtomicU64::new(0),
            often: AtomicBool::new(false),
        })
    }

    /// The texture of the title's object at `object`, if something was done with it already. (One of another object that had the address
    /// before goes.)
    pub(crate) fn fitting(&self, object: usize, words: &[u32; 14]) -> Option<Arc<Tex>> {
        self.check_fit(object, words, self.get(object)?)
    }

    /// A view that already looked up this object can check the very same Arc.
    pub(super) fn check_fit(&self, object: usize, words: &[u32; 14], t: Arc<Tex>) -> Option<Arc<Tex>> {
        if t.fits(&Shape::of(words)) {
            return Some(t);
        }
        self.counts.again.fetch_add(1, Relaxed);
        self.released(object, t.id);
        None
    }

    /// The same for whoever draws, computes or copies into it: made now if it is not there.
    ///
    /// It is made outside the lock: that takes 0.05 to 0.5 ms, and every draw of every other list looks textures up meanwhile. When two lists want
    /// the same one at the same time, the one that is there first stays.
    #[inline]
    pub(crate) fn of(&self, object: usize, words: &[u32; 14]) -> Option<Arc<Tex>> {
        let shape = Shape::of(words);
        {
            let live = self.live.read().unwrap_or_else(|e| e.into_inner());
            if let Some(t) = live.by_object.get(&object).filter(|t| t.fits(&shape)) {
                return Some(t.clone());
            }
        }
        self.create(object, words, shape)
    }

    #[cold]
    fn create(&self, object: usize, words: &[u32; 14], shape: Shape) -> Option<Arc<Tex>> {
        let began = Instant::now();
        let made = self.make_with_clear(shape, self.initial_clear(object, shape.flags));
        let took = began.elapsed();
        slow::spent(On::Targets, took);
        if took >= LONG {
            tracing::info!("PC renderer: {:.1} ms to make a texture of the engine's: {shape:?}", took.as_secs_f64() * 1000.0);
        }
        match made {
            Ok(mut t) => {
                (t.laid, t.in_place) = (words[11], self.in_place(&t, object, words));
                let t = Arc::new(t);
                #[cfg(test)]
                tests::MEANWHILE.take().into_iter().for_each(|f| f());
                let published = self.live.write().unwrap_or_else(|e| e.into_inner()).publish(object, &t, self.opt2);
                let before = match published {
                    Published::Already(first) => {
                        // (Nobody has seen this one.)
                        self.counts.given_up.fetch_add(t.bytes, Relaxed);
                        return Some(first);
                    }
                    Published::New { replaced } => replaced,
                };
                self.counts.made.fetch_add(1, Relaxed);
                self.counts.in_place.fetch_add(t.in_place.is_some().into(), Relaxed);
                if let Some(before) = before {
                    self.counts.again.fetch_add(1, Relaxed);
                    self.retire(before);
                }
                if let Some(tell) = self.born.get() {
                    tell(object);
                }
                Some(t)
            }
            Err(why) => {
                self.counts.failed.fetch_add(1, Relaxed);
                let mut f = self.failed.lock().unwrap_or_else(|e| e.into_inner());
                if f.len() < 16 && !f.contains(&why) {
                    tracing::warn!(why, "PC renderer: a texture could not be made");
                    f.push(why);
                }
                None
            }
        }
    }

    /// The engine made an object for a texture the card writes, whose memory begins at `address`.
    pub(crate) fn made_at(&self, address: u64, object: usize) {
        if address != 0 {
            self.targets.write().unwrap_or_else(|e| e.into_inner()).insert(address, object);
        }
    }
    /// The last one it made there, for a view that names it by the address.
    pub(crate) fn target_at(&self, address: u64) -> Option<usize> {
        if self.opt2 && address == 0 {
            return None;
        }
        self.targets.read().unwrap_or_else(|e| e.into_inner()).get(&address).copied()
    }

    /// The engine gave up an object, whose memory is at `address`: its texture goes when the last list and view that hold it are done, and no view
    /// finds it by the address.
    pub(crate) fn let_go(&self, object: usize, address: u64) {
        // Neither address book admits zero. Other objects may have reused a
        // nonzero address between the shared lookup and taking the write lock.
        if address != 0 || !self.opt2 {
            self.forget_address(object, address);
        }
        if let Some(id) = self.id_of(object) {
            self.released(object, id);
        }
    }

    fn forget_address(&self, object: usize, address: u64) {
        for book in [&self.targets, &self.copied] {
            // (Most stand in neither.)
            let its = |all: &Map<u64, usize>| all.get(&address) == Some(&object);
            if its(&book.read().unwrap_or_else(|e| e.into_inner())) {
                let mut all = book.write().unwrap_or_else(|e| e.into_inner());
                if self.opt2 {
                    if let Entry::Occupied(e) = all.entry(address) && *e.get() == object {
                        e.remove();
                    }
                } else if its(&all) {
                    all.remove(&address);
                }
            }
        }
    }

    /// Texture `id` is an object's no longer: it goes as said above. (The object may have another by now.)
    fn released(&self, object: usize, id: u32) {
        let removed = self.live.write().unwrap_or_else(|e| e.into_inner()).remove(object, id, self.opt2);
        if let Some(t) = removed {
            self.counts.released.fetch_add(1, Relaxed);
            self.retire(t);
        }
    }

    /// A list wrote these, which the title's processor reads in place.
    pub(crate) fn wrote(&self, these: Vec<Arc<Tex>>) {
        if !these.is_empty() {
            let mut all = self.wrote.lock().unwrap_or_else(|e| e.into_inner());
            self.merge_written(&mut all, these);
        }
    }

    fn merge_written(&self, all: &mut Vec<Arc<Tex>>, these: Vec<Arc<Tex>>) {
        // written() hands off the allocation every frame. The first list's
        // tracker normally supplies distinct IDs, so keep its allocation.
        if self.opt2 && all.is_empty() && !these.is_empty()
            && these.iter().enumerate().all(|(i, t)| !these[..i].iter().any(|o| o.id == t.id))
        {
            *all = these;
            return;
        }
        for t in these {
            // The last write goes last: two textures may lie in the same memory.
            if self.opt2 {
                if let Some(i) = all.iter().position(|o| o.id == t.id) {
                    all.remove(i);
                }
            } else {
                all.retain(|o| o.id != t.id);
            }
            all.push(t);
        }
    }

    pub(crate) fn has_written(&self) -> bool {
        !self.wrote.lock().unwrap_or_else(|e| e.into_inner()).is_empty()
    }

    /// All of those since the last time it was asked.
    pub(crate) fn written(&self) -> Vec<Arc<Tex>> {
        std::mem::take(&mut *self.wrote.lock().unwrap_or_else(|e| e.into_inner()))
    }

    /// The rows of one of them are on their way to the title's memory.
    pub(super) fn brought(&self, t: &Tex) {
        if let Some(p) = &t.in_place
            && p.copies.fetch_add(1, Relaxed) == 0
        {
            self.tell(t, "the first copy", p);
        }
    }

    /// One that `queue` wrote stays where it is, because nobody has the address of the title's memory for it.
    pub(super) fn left_out(&self, t: &Arc<Tex>, queue: u8) {
        let Some(p) = &t.in_place else { return };
        // (If somebody asks at this moment, either he finds this or it is found below that he did.)
        p.owed.store(queue, SeqCst);
        if p.asked() {
            return self.owed(t, p);
        }
        self.counts.rows_left.fetch_add(1, Relaxed);
        self.counts.left_bytes.fetch_add(p.rows.bytes, Relaxed);
        if p.left.fetch_add(1, Relaxed) == 0 {
            self.tell(t, "left out from now on", p);
        }
    }

    /// The title has the address of the texture at `object` from now on ([`Way`]). What was left out before goes there at the next frame's end.
    pub(crate) fn asked(&self, object: usize) {
        if let Some(t) = self.get(object)
            && let Some(p) = &t.in_place
        {
            if p.left.load(Relaxed) != 0 {
                self.tell(&t, "copied again", p);
            }
            self.owed(&t, p);
        }
    }

    /// What was brought of it last may be overtaken by what was brought before: unless it is written again, it goes there once more, when all of
    /// this frame is through.
    pub(super) fn once_more(&self, t: &Arc<Tex>) {
        if let Some(p) = &t.in_place {
            self.late.lock().unwrap_or_else(|e| e.into_inner()).push((t.clone(), false, p.copies.load(Relaxed)));
        }
    }

    fn owed(&self, t: &Arc<Tex>, p: &InPlace) {
        match p.owed.swap(0, SeqCst) {
            0 => {}
            // (A list of that queue may write it at the frame's end, and the copy is on the other one: see `Recorder::put_in_place`.)
            COMPUTE => self.late.lock().unwrap_or_else(|e| e.into_inner()).push((t.clone(), false, p.copies.load(Relaxed))),
            _ => self.wrote(vec![t.clone()]),
        }
    }

    /// The frame's end: which of those that were written since the last one are copied now. The others are left out.
    pub(crate) fn choose(&self) {
        let mut due = Vec::new();
        self.late.lock().unwrap_or_else(|e| e.into_inner()).retain_mut(|(t, ended, copies)| {
            // (One that was written again since, by a list that knew of it, is there; one that was given up is nobody's.)
            let still = t.in_place.as_ref().is_some_and(|p| !p.given_up() && p.copies.load(Relaxed) == *copies);
            if still && *ended {
                due.push(t.clone());
            }
            still && !std::mem::replace(ended, true)
        });
        let mut left = Vec::new();
        if self.opt2 {
            // Merge and partition under one lock. Move the old references out
            // before left_out, which can itself enqueue a new write.
            let mut all = self.wrote.lock().unwrap_or_else(|e| e.into_inner());
            self.merge_written(&mut all, due);
            left.extend(all.extract_if(.., |t| !t.in_place.as_ref().is_some_and(InPlace::wanted)));
        } else {
            self.wrote(due);
            self.wrote.lock().unwrap_or_else(|e| e.into_inner()).retain(|t| {
                let wanted = t.in_place.as_ref().is_some_and(InPlace::wanted);
                if !wanted {
                    left.push(t.clone());
                }
                wanted
            });
        }
        left.iter().for_each(|t| self.left_out(t, GRAPHICS));
    }

    fn tell(&self, t: &Tex, what: &str, p: &InPlace) {
        if self.told.fetch_add(1, Relaxed) < TOLD {
            tracing::info!(
                "PC renderer: rows for the title's processor: {what} of tex{} {}x{} format {}, {} KiB at {:#x} ({} copied, {} left out): {}",
                t.id, t.title.width, t.title.height, t.title.format, p.rows.bytes >> 10, p.rows.address, p.copies.load(Relaxed), p.left.load(Relaxed), p.way()
            );
        }
    }

    fn retire(&self, t: Arc<Tex>) {
        if let Some(p) = &t.in_place {
            // (Nobody reads it there any more, and by the frame's end the memory may be somebody else's.)
            self.wrote.lock().unwrap_or_else(|e| e.into_inner()).retain(|o| o.id != t.id);
            if p.give_up()
                && let Some(tell) = self.left.get()
            {
                tell(p.rows.address, p.rows.bytes);
            }
        }
        self.counts.given_up.fetch_add(t.bytes, Relaxed);
        let mut gone = self.gone.lock().unwrap_or_else(|e| e.into_inner());
        self.waiting.fetch_add(t.bytes, Relaxed);
        if let Some(retired) = &self.retired_bytes {
            retired.fetch_add(t.bytes, Relaxed);
        }
        gone.push_back(Gone { frame: self.frame.load(Relaxed), held: false, tex: t });
    }

    /// How many bytes were given up and are not gone yet.
    pub(crate) fn given_up(&self) -> u64 {
        if let Some(retired) = &self.retired_bytes {
            return retired.load(Relaxed);
        }
        self.gone.lock().unwrap_or_else(|e| e.into_inner()).iter().map(|g| g.tex.bytes).sum()
    }

    /// The engine is about to make a texture the card writes. If much was given up and waits for its frames to pass, that goes first: when a setting
    /// wants other pictures it gives up 2 GB and makes as much in one frame, more than a card has beside the rest; and whoever goes through such a
    /// setting's values in a menu would have one set more with each of them, until there is no memory at all.
    ///
    /// The engine puts the new ones into the memory of the old, so at this moment nobody uses them any more, neither the card nor who records for it.
    /// (Later, when lists are begun again, there is no such moment: they may look at places that still show an old one.)
    pub(crate) fn make_room(&self) {
        if self.waiting.load(Relaxed) == 0 {
            return;
        }
        let enough = waiting_limit(self.enough.load(Relaxed), limit::pressure(), limit::trims().targets);
        self.make_room_at(enough);
    }

    /// Renderer installs Submission::still here. It requires every begun list to be through and excludes new recordings
    /// while the views are detached. Submission::through on a retirement timestamp alone would not protect later view lookups.
    fn make_room_at(&self, enough: u64) {
        let much = || self.waiting.load(Relaxed) >= enough;
        if !much() {
            return;
        }
        let Some(room) = self.room.get() else { return };
        let mut in_vain = self.in_vain.lock().unwrap_or_else(|e| e.into_inner());
        let frame = Some(self.frame.load(Relaxed));
        // (Another thread may have made room meanwhile, or waited in vain.)
        if !much() || *in_vain == frame {
            return;
        }
        let these: HashSet<u32> = self.gone.lock().unwrap_or_else(|e| e.into_inner()).iter().map(|g| g.tex.id).collect();
        let began = Instant::now();
        let still = room(&these);
        let after = began.elapsed().as_secs_f32() * 1e3;
        if let Err([unsent, sent]) = still {
            *in_vain = frame;
            tracing::warn!(
                "PC renderer: pictures anew: {} given up wait for their frames: {unsent} lists were not sent, the card had {sent}, after {after:.1} ms",
                these.len()
            );
            return;
        }
        let (mut went, mut held, mut bytes) = (Vec::new(), 0, 0);
        {
            let mut gone = self.gone.lock().unwrap_or_else(|e| e.into_inner());
            let mut keep = |mut g: Gone| {
                // The callback ran without this lock. New arrivals were not covered by the all-lists check.
                if !these.contains(&g.tex.id) {
                    return Some(g);
                }
                // Who still has one may begin a list with it: that waits as before. (Nobody comes to have one any more.)
                if !g.held {
                    self.waiting.fetch_sub(g.tex.bytes, Relaxed);
                }
                if Arc::strong_count(&g.tex) == 1 {
                    bytes += g.tex.bytes;
                    went.push(g.tex);
                    None
                } else {
                    if !g.held {
                        held += g.tex.bytes;
                        g.held = true;
                    }
                    Some(g)
                }
            };
            if let Some(retired) = &self.retired_bytes {
                // Keep the deque allocation and FIFO order. Only the original prefix is examined.
                for _ in 0..gone.len() {
                    let Some(g) = gone.pop_front() else {
                        tracing::warn!("PC renderer: fewer textures given up than were counted");
                        break;
                    };
                    if let Some(g) = keep(g) {
                        gone.push_back(g);
                    }
                }
                retired.fetch_sub(bytes, Relaxed);
            } else {
                let previous = std::mem::take(&mut *gone);
                gone.extend(previous.into_iter().filter_map(keep));
            }
        }
        let count = went.len();
        // (Released outside the lock.)
        drop(went);
        tracing::info!(
            "PC renderer: pictures anew: {count} given up went before others are made, {} MiB (and {} are held), after {after:.1} + {:.1} ms",
            bytes >> 20,
            held >> 20,
            began.elapsed().as_secs_f32() * 1e3 - after
        );
    }

    /// The texture of an object, if it has one.
    #[inline]
    pub(crate) fn get(&self, object: usize) -> Option<Arc<Tex>> {
        self.live.read().unwrap_or_else(|e| e.into_inner()).by_object.get(&object).cloned()
    }

    /// Checking identity or existence does not need a temporary strong owner.
    #[inline]
    pub(super) fn id_of(&self, object: usize) -> Option<u32> {
        if self.opt2 {
            self.live.read().unwrap_or_else(|e| e.into_inner()).by_object.get(&object).map(|t| t.id)
        } else {
            self.get(object).map(|t| t.id)
        }
    }

    /// A texture in memory at `address` is ours because something is copied into it.
    pub(crate) fn copied(&self, address: u64, object: usize) {
        if address != 0 {
            self.copied.write().unwrap_or_else(|e| e.into_inner()).insert(address, object);
        }
    }
    /// Its object, for a view that names it by the address.
    pub(crate) fn copied_at(&self, address: u64) -> Option<usize> {
        if self.opt2 && address == 0 {
            return None;
        }
        let object = *self.copied.read().unwrap_or_else(|e| e.into_inner()).get(&address)?;
        self.id_of(object).map(|_| object)
    }

    /// A frame ended: what was released [`FRAMES`] ago is used by no list.
    pub(crate) fn frame(&self) {
        let now = self.frame.fetch_add(1, Relaxed) + 1;
        let mut done = Vec::new();
        let mut bytes = 0;
        {
            let mut gone = self.gone.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(retired) = &self.retired_bytes {
                if gone.front().is_some_and(|g| g.frame + FRAMES <= now) {
                    // retire samples the frame while holding gone. A room check preserves this order.
                    let n = gone.partition_point(|g| g.frame + FRAMES <= now);
                    let mut waiting = 0;
                    done.reserve(n);
                    for g in gone.drain(..n) {
                        bytes += g.tex.bytes;
                        if !g.held {
                            waiting += g.tex.bytes;
                        }
                        done.push(g);
                    }
                    self.waiting.fetch_sub(waiting, Relaxed);
                    retired.fetch_sub(bytes, Relaxed);
                }
            } else {
                while gone.front().is_some_and(|g| g.frame + FRAMES <= now) {
                    done.extend(gone.pop_front());
                }
                self.waiting.fetch_sub(done.iter().filter(|g| !g.held).map(|g| g.tex.bytes).sum(), Relaxed);
                bytes = done.iter().map(|g| g.tex.bytes).sum();
            }
        }
        self.tell_of_many(bytes);
        // Only ordinary frame retirement is deferred. make_room_at frees immediately.
        if !done.is_empty() && let Some(drops) = &self.drops {
            drops.release(done);
        }
    }

    /// The log hears of a frame in which the game made its pictures anew (after some of its settings changed): both the old and the new ones take
    /// memory of the card for a while.
    fn tell_of_many(&self, freed: u64) {
        let c = &self.counts;
        let [made, given_up] = [&c.bytes, &c.given_up].map(|n| n.load(Relaxed));
        let [made, given_up] = [made - c.before[0].swap(made, Relaxed), given_up - c.before[1].swap(given_up, Relaxed)].map(|n| n >> 20);
        let freed = freed >> 20;
        if made.max(given_up).max(freed) >= MANY {
            let memory = super::card::memory().map(super::card::memory_line).unwrap_or_default();
            tracing::info!("PC renderer: pictures anew in frame {}: {made} MiB made, {given_up} given up, {freed} freed; {memory}", self.frame.load(Relaxed));
        }
    }

    /// Every texture there is, for the debug view.
    pub(crate) fn all(&self) -> Vec<(usize, Arc<Tex>)> {
        self.live.read().unwrap_or_else(|e| e.into_inner()).by_object.iter().map(|(&o, t)| (o, t.clone())).collect()
    }

    /// The one with this number.
    pub(super) fn numbered(&self, id: u32) -> Option<Arc<Tex>> {
        let live = self.live.read().unwrap_or_else(|e| e.into_inner());
        match &live.index {
            Some(index) => live.by_object.get(index.objects.get(&id)?).cloned(),
            None => live.by_object.values().find(|t| t.id == id).cloned(),
        }
    }

    /// The bytes of those that are there.
    pub(super) fn bytes_there(&self) -> u64 {
        let live = self.live.read().unwrap_or_else(|e| e.into_inner());
        live.index.as_ref().map_or_else(|| live.by_object.values().map(|t| t.bytes).sum(), |index| index.bytes)
    }

    pub(crate) fn line(&self) -> String {
        let c = &self.counts;
        let now = [self.frame.load(Relaxed), c.rows.load(Relaxed), c.row_bytes.load(Relaxed), c.rows_left.load(Relaxed), c.left_bytes.load(Relaxed)];
        let before = std::mem::replace(&mut *c.said.lock().unwrap_or_else(|e| e.into_inner()), now);
        let since: [f64; 5] = std::array::from_fn(|i| now[i].saturating_sub(before[i]) as f64);
        let a_frame = |i: usize| since[i] / since[0].max(1.0);
        const MIB: f64 = (1 << 20) as f64;
        let (mut targets, mut depth, mut unordered, mut twins, mut in_place) = (0, 0, 0, 0, 0);
        let (there, bytes) = self.live.read().unwrap_or_else(|e| e.into_inner()).by_object.values().fold((0, 0), |(n, all), t| {
            targets += usize::from(t.title.flags & TARGET != 0);
            depth += usize::from(t.depth());
            unordered += usize::from(t.title.flags & UNORDERED != 0);
            twins += t.twins.iter().flatten().count();
            in_place += usize::from(t.in_place.is_some());
            (n + 1, all + t.bytes)
        });
        let ahead = self.cards.copies.as_ref().map_or_else(String::new, |copies| {
            format!("; {} copy destinations prepared, {} used", copies.made.load(Relaxed), copies.hits.load(Relaxed))
        });
        format!(
            "textures: {there} there with {} MiB; {} made ({} at a used address, {} released, {} failed, {} depth ones with another for shaders to write, {} in place of a file's), {} MiB asked for in all; {} the title's processor \
             may read, for which {} copies carried {} MiB ({} put off by a frame, {} with {} MiB left out as nobody has the address; in each of the last {} frames {:.1} with {:.2} MiB, and {:.1} \
             with {:.2} MiB left out); live flags (overlap): {targets} targets, {depth} depth, {unordered} UAV; {twins} extra planes, {in_place} in place; {} MiB retired, {} allocation queries reused{ahead}",
            bytes >> 20,
            c.made.load(Relaxed),
            c.again.load(Relaxed),
            c.released.load(Relaxed),
            c.failed.load(Relaxed),
            c.twins.load(Relaxed),
            c.taken_over.load(Relaxed),
            c.bytes.load(Relaxed) >> 20,
            c.in_place.load(Relaxed),
            c.rows.load(Relaxed),
            c.row_bytes.load(Relaxed) >> 20,
            c.rows_later.load(Relaxed),
            now[3],
            now[4] >> 20,
            since[0],
            a_frame(1),
            a_frame(2) / MIB,
            a_frame(3),
            a_frame(4) / MIB,
            self.given_up() >> 20,
            self.cards.sizes.hits.load(Relaxed)
        )
    }
}

/// A view description from its words.
pub(crate) fn as_desc<T, const N: usize>(words: &[u32; N]) -> T {
    assert!(size_of::<T>() <= size_of::<[u32; N]>());
    // SAFETY: the D3D12 view descriptions are plain words in this order (`decode`'s test holds the layout to it).
    unsafe { words.as_ptr().cast::<T>().read_unaligned() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::testgpu::Gpu;
    use std::sync::mpsc::{Sender, channel};
    use std::thread::{ThreadId, current};
    use windows::Win32::Graphics::Direct3D::ID3DDestructionNotifier;

    thread_local! {
        /// What another thread does while a texture is made and not known yet ([`Textures::of`]).
        pub(super) static MEANWHILE: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = const { std::cell::RefCell::new(None) };
    }

    fn words(dimension: u32, width: u32, height: u32, depth: u32, mips: u32, format: u32, samples: u32, flags: u32) -> [u32; 14] {
        [dimension, 0, 0, 0, width, 0, height, depth | mips << 16, format, samples, 0, 0, flags, 0]
    }

    #[test]
    fn clear_uses_the_bound_engine_texture_and_its_current_tracker_entry() {
        use crate::title::put;

        let mut context = vec![0u8; at::TARGET_COUNT + 4];
        let ctx = context.as_mut_ptr() as usize;
        let mut texture = [0usize; 5];
        let object = texture.as_mut_ptr() as usize;
        let view = [0usize, object];
        let mut globals = [2usize, 0];
        let trackers = globals.as_mut_ptr() as usize + 8;
        let mut table = [0usize; 2];
        let mut record = [0u8; 0x200];
        let tracker = record.as_mut_ptr() as usize;
        let api = 0x1234usize;
        // SAFETY: these arrays stand in for the context, view, texture, table and tracker.
        // The resource key is deliberately not a pointer to the engine texture.
        unsafe {
            put(ctx + 0x1220c, 1u8);
            put(ctx + at::TARGET_COUNT, 2u32);
            put(ctx + at::TARGETS + 8, view.as_ptr() as usize);
            put(ctx + at::DEPTH, view.as_ptr() as usize);
            put(object + 0x20, api);
            let read = |depth| tracked_clear(ctx, trackers, api, depth);
            assert!(read(false).is_none()); // slot zero
            put(object + 0x12, 2u16);
            assert!(read(false).is_none()); // no table
            put(trackers, table.as_mut_ptr() as usize);
            assert!(read(false).is_none()); // no tracker
            put(table.as_mut_ptr() as usize + 8, tracker);
            put(tracker + 0x80, 2u16);
            let value = tracker + 0x84 + 2 * 0x60;
            let colour = [-0.0f32, 0.25, -1.5, 17.0];
            put(value, colour);
            assert_eq!(read(false).unwrap().Color.map(f32::to_bits), colour.map(f32::to_bits));
            assert!(tracked_clear(ctx, trackers, api + 1, false).is_none());
            assert!(tracked_clear(ctx, 0, api, false).is_none());
            assert!(tracked_clear(0, trackers, api, true).is_none());
            assert!(tracked_clear(ctx, trackers, 0, true).is_none());
            put(value + 4, 37u8);
            for depth in [0.0f32, 0.5, 1.0] {
                put(value, depth);
                let ds = read(true).unwrap().DepthStencil;
                assert_eq!((ds.Depth, ds.Stencil), (depth, 37));
            }
            for depth in [-0.1, 1.1, f32::NAN, f32::INFINITY] {
                put(value, depth);
                assert_eq!(read(true).unwrap_or_default().DepthStencil, D3D12_DEPTH_STENCIL_VALUE::default());
            }
            put(object + 0x12, 3u16);
            assert!(read(false).is_none());
        }
    }

    #[test]
    fn optimized_clears_require_a_concrete_permitted_view() {
        for flags in [0, UNORDERED, 8] {
            assert_eq!(clear_format(28, flags, &[]), None);
        }
        for invalid in [0, 5, 19, 20, 21, 40, 44, 45, 47, 55, 70, 77, 82, 94, 99] {
            assert_eq!(clear_format(invalid, TARGET, &[]), None);
        }
        assert_eq!(clear_format(27, DEPTH, &[]), None);
        for (typed, base) in DEPTH_FORMATS {
            for used in [typed, base] {
                assert_eq!(clear_format(used, DEPTH, &[]), Some(DXGI_FORMAT(typed as i32)));
            }
        }
        for used in [27, 28] {
            assert_eq!(clear_format(used, TARGET, &[DXGI_FORMAT(29)]), None);
            assert_eq!(clear_format(used, TARGET, &[DXGI_FORMAT(29), DXGI_FORMAT(28)]), Some(DXGI_FORMAT(28)));
        }
        let (views, list) = cast_formats(28, true, true, true);
        let (ordinary, old_list) = cast_formats(28, true, true, false);
        assert_eq!(views, ordinary);
        assert!(!old_list.contains(&DXGI_FORMAT(28)));
        assert!(list.starts_with(&old_list));
        assert_eq!(clear_format(28, TARGET | UNORDERED, &list), Some(DXGI_FORMAT(28)));
    }

    #[test]
    fn committed_target_clear_formats_are_accepted_by_the_debug_layer() {
        let debug = std::env::var("TEQUILA_D3D_DEBUG").as_deref() == Ok("1");
        let Some(gpu) = Gpu::get() else {
            assert!(!debug, "debug verification requested but no D3D12 device");
            return;
        };
        if debug {
            gpu.device.cast::<ID3D12InfoQueue>().expect("D3D12 debug layer must be active");
        }
        // SAFETY: no engine pointers. Exercise the production constructor and zero fallback.
        let all = unsafe { Textures::with_trackers(&gpu.device, 0) }.unwrap();
        let enabled = super::super::dlss_inputs::says("LARP_PC_TEX_CLEAR_VALUE");
        for flags in [0, UNORDERED, TARGET, TARGET | UNORDERED, DEPTH, DEPTH | UNORDERED] {
            let value = all.initial_clear(1, flags);
            assert_eq!(value.is_some(), enabled && flags & (TARGET | DEPTH) != 0);
            if let Some(value) = value {
                // SAFETY: every byte of the zero fallback is initialized.
                assert_eq!(unsafe { value.Color }, [0.0; 4]);
            }
        }
        let check = |format, flags, expected| {
            let shape = Shape::of(&words(3, 32, 32, 1, 1, format, 1, flags));
            let t = all.make(shape).unwrap_or_else(|why| panic!("{why}: {:?}", gpu.complaints()));
            assert_eq!(clear_format(t.format, t.flags, &[]), Some(DXGI_FORMAT(expected as i32)), "{shape:?}");
            let complaints = gpu.complaints();
            assert!(complaints.is_empty(), "{shape:?}: {}", complaints.join(" | "));
        };
        for (typed, base) in DEPTH_FORMATS {
            check(typed, DEPTH, typed);
            check(base, DEPTH | UNORDERED, typed);
        }
        for (srgb, plain) in SRGB {
            check(srgb, TARGET, srgb);
            check(plain, TARGET, plain);
            // Some adapters render to BGRX but cannot make a BGRX UAV.
            let mut support = D3D12_FEATURE_DATA_FORMAT_SUPPORT { Format: DXGI_FORMAT(plain as i32), ..Default::default() };
            // SAFETY: a plain query into this test's structure.
            unsafe { gpu.device.CheckFeatureSupport(D3D12_FEATURE_FORMAT_SUPPORT, (&raw mut support).cast(), size_of_val(&support) as u32) }.unwrap();
            if support.Support1.contains(D3D12_FORMAT_SUPPORT1_TYPED_UNORDERED_ACCESS_VIEW) {
                check(srgb, TARGET | UNORDERED, plain);
            }
        }
        for (i, (original, substitute)) in STAND_INS.into_iter().enumerate() {
            check(original, TARGET, if all.cards.stand_in[i] { substitute } else { original });
        }
        check(42, TARGET | UNORDERED, 42);
        for (base, typed) in [(1, 2), (9, 10), (15, 16), (23, 24), (27, 28), (33, 34), (39, 41), (48, 49), (53, 54), (60, 61), (90, 87), (92, 88)] {
            check(base, TARGET, typed);
        }

        // Exercise the explicit nonzero values independently of the production switch.
        // A successful allocation alone wouldn't catch a mismatched clear at command time.
        use crate::render::layouts::{Bound, Layout, Range, Tracker};
        let colour = [0.25, 0.5, 0.75, 1.0];
        let depth = D3D12_DEPTH_STENCIL_VALUE { Depth: 0.5, Stencil: 7 };
        for (format, flags, value) in [
            (10, TARGET, D3D12_CLEAR_VALUE_0 { Color: colour }),
            (20, DEPTH, D3D12_CLEAR_VALUE_0 { DepthStencil: depth }),
        ] {
            let shape = Shape::of(&words(3, 32, 32, 1, 1, format, 1, flags));
            let tex = Arc::new(all.make_with_clear(shape, Some(value)).unwrap());
            let (view, _) = tex.target_view(None, tex.depth()).unwrap();
            let (kind, layout) = if tex.depth() { (D3D12_DESCRIPTOR_HEAP_TYPE_DSV, Layout::Depth) } else { (D3D12_DESCRIPTOR_HEAP_TYPE_RTV, Layout::Target) };
            gpu.run(|list| {
                let mut tracker = Tracker::recording(false);
                tracker.enter(true);
                tracker.bind(&[Bound { tex: tex.clone(), range: Range::whole(&tex), layout }]);
                tracker.emit_transfer(list);
                // SAFETY: the whole texture is writable and the descriptor lives through the clear.
                unsafe {
                    let heap: ID3D12DescriptorHeap =
                        gpu.device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC { Type: kind, NumDescriptors: 1, ..Default::default() }).unwrap();
                    let at = heap.GetCPUDescriptorHandleForHeapStart();
                    if tex.depth() {
                        gpu.device.CreateDepthStencilView(&tex.resource, Some(&as_desc::<D3D12_DEPTH_STENCIL_VIEW_DESC, 6>(&view)), at);
                        list.ClearDepthStencilView(at, D3D12_CLEAR_FLAG_DEPTH | D3D12_CLEAR_FLAG_STENCIL, depth.Depth, depth.Stencil, None);
                    } else {
                        gpu.device.CreateRenderTargetView(&tex.resource, Some(&as_desc::<D3D12_RENDER_TARGET_VIEW_DESC, 6>(&view)), at);
                        list.ClearRenderTargetView(at, &colour, None);
                    }
                }
                tracker.leave();
                tracker.emit_said(list);
            });
        }
        let complaints = gpu.complaints();
        assert!(complaints.is_empty(), "{}", complaints.join(" | "));
    }

    #[test]
    fn tight_pressure_further_lowers_both_room_thresholds() {
        for (trim, bytes) in [(true, 96 << 20), (false, 256 << 20)] {
            let ordinary = waiting_bytes(trim);
            assert_eq!(waiting_limit(ordinary, Pressure::Normal, true), bytes);
            assert_eq!(waiting_limit(ordinary, Pressure::Small, true), bytes);
            assert_eq!(waiting_limit(ordinary, Pressure::Tight, false), bytes);
            assert_eq!(waiting_limit(ordinary, Pressure::Tight, true), 64 << 20);
        }
        assert_eq!(waiting_limit(1, Pressure::Tight, true), 1);
    }

    #[test]
    fn copy_reserve_shrinks_on_small_cards_and_releases_on_refusal() {
        assert_eq!(Copies::budget(Pressure::Normal, false), 8 << 20);
        for pressure in [Pressure::Small, Pressure::Tight] {
            assert_eq!(Copies::budget(pressure, false), 2 << 20);
        }
        for pressure in [Pressure::Normal, Pressure::Small, Pressure::Tight] {
            assert_eq!(Copies::budget(pressure, true), 0);
        }
    }

    #[test]
    fn copies_use_fresh_exact_resources_without_waiting_or_reusing_live_pixels() {
        let Some(gpu) = Gpu::get() else { return };
        let mut all = Textures::new(&gpu.device).unwrap();
        assert_eq!(all.opt2, super::super::dlss_inputs::says("LARP_PC_TEXTURES_OPT2"));
        let shape = words(3, 256, 256, 1, 9, 78, 1, 0);
        let first = all.of(1, &shape).unwrap();
        assert_eq!(all.cards.copies.is_some(), super::super::dlss_inputs::says("LARP_PC_TEX_HITCH_OPT"));
        if let Some(copies) = &mut all.cards.copies {
            // Finish the queued work, then test the consumer without a race against refills.
            drop(copies.requests.take());
            copies.worker.take().unwrap().join().unwrap();
            let ready = copies.ready.lock().unwrap();
            assert_eq!(ready.len(), 3);
            assert!(ready.iter().all(|s| s.bytes == first.bytes && s.resource != first.resource));
            assert!(copies.take(&ready[0].desc).is_none(), "a busy reserve must fall through immediately");
            let mut other = ready[0].desc;
            drop(ready);
            other.MipLevels -= 1;
            assert!(copies.take(&other).is_none());
        }
        let other = all.of(2, &words(3, 256, 256, 1, 8, 78, 1, 0)).unwrap();
        assert_eq!(other.title.mips, 8);
        let before = all.cards.sizes.hits.load(Relaxed);
        let next = all.of(3, &shape).unwrap();
        assert_ne!(first.id, next.id);
        assert_ne!(first.resource, next.resource);
        assert_eq!((first.title, &first.casts, first.bytes), (next.title, &next.casts, next.bytes));
        assert_eq!(all.bytes_there(), first.bytes * 2 + other.bytes);
        if let Some(copies) = &all.cards.copies {
            let queried = !all.opt2 && super::super::files::stream_opt();
            assert_eq!(all.cards.sizes.hits.load(Relaxed) - before, u64::from(queried));
            assert_eq!(copies.hits.load(Relaxed), 1);
            assert_eq!(copies.ready.lock().unwrap().len(), 2);
            copies.release();
            assert!(copies.ready.lock().unwrap().is_empty());
        }
        assert_eq!(gpu.complaints(), Vec::<String>::new());
    }

    #[test]
    fn allocation_queries_reuse_exact_descriptions_and_preserve_full_mip_chains() {
        let Some(gpu) = Gpu::get() else { return };
        let all = Textures::new(&gpu.device).unwrap();
        let make = |mips, flags| all.make(Shape::of(&words(3, 64, 64, 1, mips, 28, 1, flags))).unwrap();
        let full = make(0, TARGET);
        assert_eq!(full.title.mips, 7);
        let single = make(1, TARGET);
        assert_eq!(single.title.mips, 1);
        let other = make(1, UNORDERED);
        assert_eq!(all.cards.sizes.hits.load(Relaxed), 0);
        assert_eq!(make(0, TARGET).bytes, full.bytes);
        assert_eq!(make(1, TARGET).bytes, single.bytes);
        assert_eq!(make(1, UNORDERED).bytes, other.bytes);
        assert_eq!(all.cards.sizes.hits.load(Relaxed), if super::super::files::stream_opt() { 3 } else { 0 });
        assert_eq!(gpu.complaints(), Vec::<String>::new());
    }

    #[test]
    fn cached_casts_preserve_the_entire_list_and_uav_exceptions() {
        for format in 0..=130 {
            for unordered in [false, true] {
                for clear in [false, true] {
                    assert_eq!(cast_formats(format, unordered, true, clear), cast_formats(format, unordered, false, clear));
                }
            }
        }
        assert!(!cast_formats(42, false, true, false).0.contains(&67));
        assert!(cast_formats(42, true, true, false).0.contains(&67));
    }

    #[test]
    fn retired_resources_and_twins_drop_on_the_configured_thread() {
        let Some(gpu) = Gpu::get() else { return };
        let all = Textures::new(&gpu.device).unwrap();
        let enabled = super::super::dlss_inputs::says("LARP_PC_TEX_ASYNC_DROP");
        assert_eq!(all.drops.is_some(), enabled);
        check_release(&gpu, all);
    }

    #[test]
    fn disabling_async_drop_releases_resources_in_frame() {
        let Some(gpu) = Gpu::get() else { return };
        let all = Textures::with_async_drop(&gpu.device, false).unwrap();
        assert!(all.drops.is_none());
        check_release(&gpu, all);
    }

    /// Observe the actual COM destruction, including the resources behind depth planes.
    fn watch_release(resource: &ID3D12Resource, send: &Sender<ThreadId>) {
        unsafe extern "system" fn released(data: *mut std::ffi::c_void) {
            // SAFETY: the one-shot callback owns the registered sender.
            let send = unsafe { Box::from_raw(data.cast::<Sender<ThreadId>>()) };
            let _ = send.send(current().id());
        }
        let notifier = resource.cast::<ID3DDestructionNotifier>().unwrap();
        let data = Box::into_raw(Box::new(send.clone()));
        // SAFETY: the resource is live. Only a successful registration transfers the box.
        if let Err(why) = unsafe { notifier.RegisterDestructionCallback(Some(released), data.cast()) } {
            // SAFETY: registration failed, so no callback owns the box.
            drop(unsafe { Box::from_raw(data) });
            panic!("cannot watch texture destruction: {why}");
        }
    }

    fn check_release(gpu: &Gpu, all: Textures) {
        if std::env::var("TEQUILA_D3D_DEBUG").as_deref() == Ok("1") {
            gpu.device.cast::<ID3D12InfoQueue>().expect("D3D12 debug layer");
        }
        let (send, seen) = channel();
        let shape = words(3, 64, 64, 1, 1, 40, 1, DEPTH | UNORDERED);
        for object in 1..=8 {
            let tex = all.of(object, &shape).unwrap();
            watch_release(&tex.resource, &send);
            watch_release(tex.twins[0].as_ref().unwrap(), &send);
            all.let_go(object, 0);
        }
        for _ in 1..FRAMES {
            all.frame();
        }
        assert!(seen.try_recv().is_err());
        assert!(all.given_up() > 0);
        all.frame();
        assert_eq!((all.given_up(), all.waiting.load(Relaxed)), (0, 0));
        let expected = if let Some(drops) = &all.drops {
            let worker = drops.worker.thread().id();
            assert_ne!(worker, current().id());
            drop(all); // Shutdown must finish the entire batch before returning.
            worker
        } else {
            current().id() // Rollback must have released everything before frame returned.
        };
        assert_eq!(seen.try_iter().collect::<Vec<_>>(), [expected; 16]);
        let complaints = gpu.complaints();
        assert!(complaints.is_empty(), "{complaints:?}");
    }

    #[test]
    fn a_full_release_queue_frees_locally_and_a_drain_finishes_queued_work() {
        let Some(gpu) = Gpu::get() else { return };
        let all = Textures::with_async_drop(&gpu.device, true).unwrap();
        let drops = all.drops.as_ref().unwrap();
        let worker = drops.worker.thread().id();
        // Park the worker on its reply. The third frame cannot fit behind the first two.
        let (pause, resume) = sync_channel(0);
        drops.send.send(Release::Drain(pause)).unwrap();
        let (send, seen) = channel();
        let shape = words(3, 64, 64, 1, 1, 28, 1, TARGET);
        for _ in 0..2 {
            let tex = all.make(Shape::of(&shape)).unwrap();
            watch_release(&tex.resource, &send);
            drops.send.send(Release::Resources(vec![(tex.resource, tex.twins)])).unwrap();
        }
        watch_release(&all.of(1, &shape).unwrap().resource, &send);
        all.let_go(1, 0);
        for _ in 0..FRAMES {
            all.frame();
        }
        assert_eq!(seen.try_iter().collect::<Vec<_>>(), [current().id()]);
        resume.recv_timeout(Duration::from_secs(5)).unwrap();
        drops.drain();
        assert_eq!(seen.try_iter().collect::<Vec<_>>(), [worker; 2]);
        drop(all);
        let complaints = gpu.complaints();
        assert!(complaints.is_empty(), "{complaints:?}");
    }

    #[test]
    fn a_release_during_the_room_check_needs_its_own_clearance() {
        let Some(gpu) = Gpu::get() else { return };
        let all = Arc::new(Textures::new(&gpu.device).unwrap());
        let shape = words(3, 64, 64, 1, 1, 28, 1, TARGET);
        let first = all.of(1, &shape).unwrap();
        let second = all.of(2, &shape).unwrap();
        let (before, after) = (Arc::downgrade(&first), Arc::downgrade(&second));
        let (bytes, id) = (second.bytes, first.id);
        drop((first, second));
        all.let_go(1, 0);
        let weak = Arc::downgrade(&all);
        all.on_want_of_room(Box::new(move |ids| {
            assert_eq!(ids, &HashSet::from([id]));
            weak.upgrade().unwrap().let_go(2, 0);
            Ok(())
        }));
        all.make_room_at(1);
        assert!(before.upgrade().is_none() && after.upgrade().is_some());
        assert_eq!((all.given_up(), all.waiting.load(Relaxed)), (bytes, bytes));
        for _ in 0..FRAMES - 1 {
            all.frame();
        }
        assert!(after.upgrade().is_some());
        all.frame();
        assert!(after.upgrade().is_none());
        assert_eq!((all.given_up(), all.waiting.load(Relaxed)), (0, 0));
        assert_eq!(gpu.complaints(), Vec::<String>::new());
    }

    #[test]
    fn retired_twins_require_completed_lists_and_the_last_reference() {
        let Some(gpu) = Gpu::get() else { return };
        let all = Textures::new(&gpu.device).expect("textures");
        let shape = words(3, 128, 128, 1, 1, 40, 1, DEPTH | UNORDERED);
        let live = all.of(1, &shape).expect("live depth");
        let retired = all.of(2, &shape).expect("retired depth");
        assert!(retired.twins[0].is_some());
        let held = all.of(3, &shape).expect("held depth");
        let gone = Arc::downgrade(&retired);
        let bytes = retired.bytes;
        all.let_go(2, 0);
        all.let_go(3, 0);
        drop(retired);
        let calls = Arc::new(AtomicU32::new(0));
        let count = calls.clone();
        let id = live.id;
        all.on_want_of_room(Box::new(move |ids| {
            assert!(!ids.contains(&id));
            match count.fetch_add(1, Relaxed) {
                0 => Err([1, 0]),
                1 => Err([0, 1]),
                _ => Ok(()),
            }
        }));
        for _ in 0..2 {
            all.make_room_at(bytes);
            all.make_room_at(bytes);
            assert_eq!(all.given_up(), bytes * 2);
            assert!(gone.upgrade().unwrap().twins[0].is_some());
            all.frame();
        }
        all.make_room_at(bytes);
        assert_eq!(calls.load(Relaxed), 3);
        assert!(gone.upgrade().is_none());
        assert_eq!((all.given_up(), all.waiting.load(Relaxed)), (held.bytes, 0));
        assert!(held.twins[0].is_some() && Arc::ptr_eq(&all.get(1).unwrap(), &live));
        assert_eq!(all.bytes_there(), live.bytes);
        assert!(all.numbered(held.id).is_none());
        assert!(Arc::ptr_eq(&all.numbered(live.id).unwrap(), &live));
        for _ in 2..FRAMES {
            all.frame();
        }
        assert_eq!((all.given_up(), all.waiting.load(Relaxed)), (0, 0));
        assert!(held.twins[0].is_some());
    }

    #[test]
    fn a_description_reads_as_the_api_lays_it_out() {
        let d = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE3D,
            Alignment: 65536,
            Width: 64,
            Height: 32,
            DepthOrArraySize: 16,
            MipLevels: 3,
            Format: DXGI_FORMAT_R16G16B16A16_FLOAT,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Layout: D3D12_TEXTURE_LAYOUT_UNKNOWN,
            Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
        };
        // SAFETY: 56 bytes of plain data.
        let w: [u32; 14] = unsafe { std::mem::transmute(d) };
        let s = Shape::of(&w);
        assert_eq!((s.dimension, s.width, s.height, s.depth, s.mips, s.format, s.samples, s.flags), (4, 64, 32, 16, 3, 10, 1, 4));
        assert!(s.volume() && s.slices() == 1 && s.drawn());
    }

    /// While one thread makes a texture others find theirs, and the same one if they want it: the first in stays.
    #[test]
    fn nobody_waits_while_a_texture_is_made() {
        let Some(gpu) = Gpu::get() else { return };
        let all = Arc::new(Textures::new(&gpu.device).expect("textures"));
        let born = Arc::new(Mutex::new(Vec::new()));
        let told = born.clone();
        all.on_birth(Box::new(move |object| told.lock().unwrap().push(object)));
        let shape = words(3, 64, 64, 1, 1, 10, 1, TARGET);
        let other = all.of(0x1000, &shape).unwrap();
        // (A lock held here would stop this thread for good.)
        let (find, seen) = (all.clone(), Arc::new(Mutex::new(None)));
        let first = seen.clone();
        MEANWHILE.set(Some(Box::new(move || {
            assert_eq!(find.get(0x1000).map(|t| t.id), Some(other.id));
            assert!(find.get(0x2000).is_none());
            *first.lock().unwrap() = find.of(0x2000, &shape);
        })));
        let mine = all.of(0x2000, &shape).unwrap();
        let first = seen.lock().unwrap().take().expect("made meanwhile");
        assert!(Arc::ptr_eq(&mine, &first) && Arc::ptr_eq(&mine, &all.get(0x2000).unwrap()));
        assert_eq!(*born.lock().unwrap(), [0x1000, 0x2000]);
        let c = &all.counts;
        assert_eq!([&c.made, &c.again, &c.released].map(|n| n.load(Relaxed)), [2, 0, 0]);
        // One of another shape is put in its place, and the one before goes with the frames.
        let next = all.of(0x2000, &words(3, 128, 64, 1, 1, 10, 1, TARGET)).unwrap();
        assert!(next.id != first.id && all.given_up() == first.bytes);
        assert!(all.numbered(first.id).is_none());
        all.released(0x2000, first.id);
        assert!(Arc::ptr_eq(&next, &all.numbered(next.id).unwrap()));
        assert_eq!(all.bytes_there(), next.bytes + all.get(0x1000).unwrap().bytes);
        all.let_go(0x2000, 0);
        assert_eq!(all.bytes_there(), all.get(0x1000).unwrap().bytes);
        assert_eq!(all.given_up(), first.bytes + next.bytes);
        assert!(all.numbered(next.id).is_none());
        assert_eq!([&c.made, &c.again].map(|n| n.load(Relaxed)), [3, 1]);
        let said = gpu.complaints();
        assert!(said.is_empty(), "{}", said.join(" | "));
    }

    #[test]
    fn opt2_matches_lookup_replacement_and_address_reuse_with_and_without_the_index() {
        let Some(gpu) = Gpu::get() else { return };
        let run = |opt2, indexed: bool| {
            let mut all = Textures::new(&gpu.device).unwrap();
            all.opt2 = opt2;
            all.live.get_mut().unwrap().index = indexed.then(Index::default);
            let address = 0x8000;
            let mut desc = words(3, 64, 32, 1, 0, 28, 1, TARGET);
            assert!(all.get(1).is_none() && all.fitting(1, &desc).is_none());
            let first = all.of(1, &desc).unwrap();
            desc[7] = 1 | first.title.mips << 16;
            assert!(Arc::ptr_eq(&first, &all.of(1, &desc).unwrap()));
            assert!(Arc::ptr_eq(&first, &all.fitting(1, &desc).unwrap()));
            all.made_at(address, 1);
            all.copied(address, 1);
            assert_eq!((all.target_at(address), all.copied_at(address)), (Some(1), Some(1)));
            assert_eq!((all.target_at(0), all.copied_at(0)), (None, None));
            desc[4] *= 2;
            let next = all.of(1, &desc).unwrap();
            all.released(1, first.id);
            assert_eq!(all.id_of(1), Some(next.id));
            assert!(all.numbered(first.id).is_none());
            assert!(Arc::ptr_eq(&next, &all.numbered(next.id).unwrap()));
            let other = all.of(2, &desc).unwrap();
            all.made_at(address, 2);
            all.copied(address, 2);
            all.let_go(1, address);
            assert_eq!((all.target_at(address), all.copied_at(address)), (Some(2), Some(2)));
            assert_eq!((all.bytes_there(), all.given_up()), (other.bytes, first.bytes + next.bytes));
            desc[6] *= 2;
            assert!(all.fitting(2, &desc).is_none());
            assert_eq!(all.copied_at(address), None);
            all.let_go(2, address);
            assert_eq!(all.target_at(address), None);
            assert_eq!(all.bytes_there(), 0);
            (0..FRAMES).for_each(|_| all.frame());
            assert_eq!((all.given_up(), all.waiting.load(Relaxed)), (0, 0));
            let c = &all.counts;
            [&c.made, &c.released, &c.again, &c.failed].map(|n| n.load(Relaxed))
        };
        for indexed in [false, true] {
            assert_eq!(run(false, indexed), [3, 2, 2, 0]);
            assert_eq!(run(true, indexed), [3, 2, 2, 0]);
        }
        assert_eq!(gpu.complaints(), Vec::<String>::new());
    }

    #[test]
    fn row_lists_keep_last_write_order_and_in_place_retry_limits_in_both_modes() {
        use crate::render::resources::tests::plain;
        let Some(gpu) = Gpu::get() else { return };
        let mut desc = words(3, 33, 8, 1, 1, 28, 1, TARGET);
        desc[11] = 0x100;
        let memory = [0u8; 2048];
        let address = memory.as_ptr() as u64;
        for opt2 in [false, true] {
            let mut all = Textures::new(&gpu.device).unwrap();
            all.opt2 = opt2;
            let objects = std::array::from_fn(|_| plain(desc, address));
            let [a, b, c] = objects.map(|o| all.of(o, &desc).unwrap());
            let p = a.in_place.as_ref().unwrap();
            assert_eq!((p.rows.address, p.rows.footprint.RowPitch, p.rows.bytes), (address, 256, 2048));
            for _ in 0..InPlace::WAITS {
                assert!(p.waits());
            }
            assert!(!p.waits() && !p.waits());
            assert_eq!(p.again(1, true), [false, false]);
            assert_eq!(p.again(1, false), [true, true]);
            assert_eq!(p.again(2, true), [true, false]);
            assert_eq!(p.again(2, false), [true, false]);

            let ids = || all.written().iter().map(|t| t.id).collect::<Vec<_>>();
            let first = vec![a.clone(), b.clone(), c.clone()];
            let storage = first.as_ptr();
            all.wrote(first);
            if opt2 {
                assert_eq!(all.wrote.lock().unwrap().as_ptr(), storage);
            }
            all.wrote(vec![b.clone(), a.clone(), b.clone()]);
            assert_eq!(ids(), [c.id, a.id, b.id]);
            all.wrote(vec![a.clone(), b.clone(), a.clone()]);
            assert_eq!(ids(), [b.id, a.id]);
            all.once_more(&a);
            all.choose();
            assert!(!all.has_written());
            all.wrote(vec![a.clone(), c.clone()]);
            all.choose();
            assert_eq!(ids(), [c.id, a.id]);
            resources::nobody_has(objects[0]);
            p.copies.store(UNASKED, Relaxed);
            all.wrote(vec![a.clone(), b.clone()]);
            all.choose();
            assert_eq!(ids(), [b.id]);
            assert_eq!(p.owed.load(Relaxed), GRAPHICS);
            for o in objects {
                all.let_go(o, address);
                assert_eq!(crate::render::objects::tests::call!(o, 0x10), 0);
            }
        }
        assert_eq!(gpu.complaints(), Vec::<String>::new());
    }

    #[test]
    fn writable_srgb_defaults_to_srgb_for_reading_and_rendering_and_plain_for_uavs() {
        let Some(gpu) = Gpu::get() else { return };
        let all = Textures::new(&gpu.device).unwrap();
        let enabled = super::super::dlss_inputs::says("LARP_PC_SRGB_DEFAULT_VIEW");
        for (srgb, plain) in [(29, 28), (91, 87)] {
            let mut t = all.make(Shape::of(&words(3, 32, 32, 1, 1, srgb, 1, TARGET | UNORDERED))).unwrap();
            let default = if enabled { srgb } else { plain };
            assert_eq!(t.view_format(0, false, 0), Some(default));
            assert_eq!(t.view_format(0, true, 0), Some(plain));
            assert_eq!(t.view(None, false).unwrap().0[0], default);
            assert_eq!(t.target_view(None, false).unwrap().0[0], default);
            assert_eq!(t.view_format(plain, false, 0), Some(plain));
            assert_eq!(t.view_format(srgb, true, 0), Some(plain));
            // Simulate the driver's allocation fallback for view-format resolution only.
            t.format = family(plain);
            t.casts = Cow::default();
            assert_eq!(t.view_format(0, false, 0), enabled.then_some(srgb));
            assert_eq!(t.view_format(0, true, 0), enabled.then_some(plain));
        }
        assert!(gpu.complaints().is_empty());
    }

    #[test]
    fn unordered_only_srgb_keeps_a_typed_read_view_without_render_target_flags() {
        let Some(gpu) = Gpu::get() else { return };
        let mut all = Textures::new(&gpu.device).unwrap();
        let enabled = super::super::dlss_inputs::says("LARP_PC_SRGB_DEFAULT_VIEW");
        // SAFETY: the heap owns the slot until both descriptor writes finish.
        let heap: ID3D12DescriptorHeap = unsafe {
            gpu.device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, NumDescriptors: 1, ..Default::default()
            }).unwrap()
        };
        for opt2 in [false, true] {
            all.opt2 = opt2;
            let mut t = all.make(Shape::of(&words(3, 32, 32, 1, 1, 29, 1, UNORDERED))).unwrap();
            assert_eq!((t.format, t.flags), (28, UNORDERED));
            assert!(t.target_view(None, false).is_none());
            let (read, _) = t.view(None, false).unwrap();
            let (write, _) = t.view(None, true).unwrap();
            assert_eq!((read[0], write[0]), (if enabled { 29 } else { 28 }, 28));
            assert_eq!(t.view_format(28, false, 0), Some(28));
            assert_eq!(t.view_format(29, true, 0), Some(28));
            // SAFETY: typed views of the live resource in our CPU-only heap.
            unsafe {
                let at = heap.GetCPUDescriptorHandleForHeapStart();
                gpu.device.CreateShaderResourceView(&t.resource, Some(&as_desc::<D3D12_SHADER_RESOURCE_VIEW_DESC, 10>(&read)), at);
                gpu.device.CreateUnorderedAccessView(&t.resource, None, Some(&as_desc::<D3D12_UNORDERED_ACCESS_VIEW_DESC, 10>(&write)), at);
            }
            // The typeless retry must select concrete views too.
            t.format = family(28);
            t.casts = Cow::default();
            assert_eq!(t.view_format(0, false, 0), enabled.then_some(29));
            assert_eq!(t.view_format(0, true, 0), enabled.then_some(28));
        }
        assert_eq!(gpu.complaints(), Vec::<String>::new());
    }

    /// Every kind of texture the game draws into, made on the card, with views of every kind made of it: the debug layer has no word
    /// against any (`TEQUILA_D3D_DEBUG=1`), and formats turn out as the views need them.
    #[test]
    fn textures_and_their_views_are_what_the_card_takes() {
        let Some(gpu) = Gpu::get() else { return };
        let all = Textures::new(&gpu.device).expect("textures");
        // SAFETY: heaps of our own; views of live textures.
        unsafe {
            let heap = |ty| -> D3D12_CPU_DESCRIPTOR_HANDLE {
                let h: ID3D12DescriptorHeap =
                    gpu.device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC { Type: ty, NumDescriptors: 1, ..Default::default() }).expect("heap");
                let at = h.GetCPUDescriptorHandleForHeapStart();
                std::mem::forget(h);
                at
            };
            let (views, targets, depths) = (heap(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV), heap(D3D12_DESCRIPTOR_HEAP_TYPE_RTV), heap(D3D12_DESCRIPTOR_HEAP_TYPE_DSV));
            let cases = [
                (words(3, 256, 256, 1, 1, 10, 1, TARGET | UNORDERED), "a half-float target shaders write"),
                (words(3, 256, 256, 1, 9, 29, 1, TARGET | UNORDERED), "an sRGB target shaders write"),
                (words(3, 256, 256, 1, 1, 91, 1, TARGET), "a BGRA sRGB target"),
                (words(3, 256, 256, 4, 1, 40, 1, DEPTH), "a depth array"),
                (words(3, 256, 256, 1, 1, 20, 1, DEPTH | UNORDERED), "depth with a stencil plane the title says shaders write"),
                (words(3, 256, 256, 1, 1, 55, 1, DEPTH), "16-bit depth"),
                (words(3, 128, 128, 6, 1, 53, 1, DEPTH | UNORDERED), "16-bit depth shaders write"),
                (words(3, 128, 128, 1, 1, 40, 1, DEPTH | UNORDERED), "32-bit depth shaders write"),
                (words(3, 256, 128, 1, 1, 118, 1, DEPTH | UNORDERED), "16-bit depth with stencil shaders write"),
                (words(3, 256, 256, 1, 1, 42, 1, UNORDERED), "whole numbers read as shared exponents"),
                (words(3, 256, 256, 1, 1, 67, 1, TARGET), "shared exponents rendered to"),
                (words(4, 64, 64, 64, 4, 10, 1, UNORDERED), "a volume"),
                (words(3, 256, 256, 6, 3, 26, 1, TARGET | UNORDERED), "a cube"),
                (words(3, 256, 256, 1, 1, 27, 1, TARGET | UNORDERED), "a typeless one"),
                (words(2, 256, 1, 1, 1, 41, 1, UNORDERED), "one dimension"),
                (words(3, 256, 256, 1, 1, 61, 1, TARGET | UNORDERED), "one channel of eight bits"),
                (words(3, 256, 256, 1, 1, 24, 1, TARGET | UNORDERED), "ten bits a channel"),
                (words(3, 256, 256, 1, 1, 10, 4, TARGET), "four samples"),
            ];
            for (n, (w, name)) in cases.iter().enumerate() {
                let t = all.of(0x1000 + n, w).unwrap_or_else(|| panic!("{name}: not made: {:?} {:?}", all.failed.lock().unwrap(), gpu.complaints()));
                assert!(Arc::ptr_eq(&t, &all.of(0x1000 + n, w).unwrap()), "{name}: made twice");
                // A view of everything needs a format where the texture has none itself.
                let typed = |w: &mut Option<[u32; 10]>, unordered: bool| {
                    if typeless(t.format) && !t.depth() {
                        let mut all = t.whole(unordered);
                        all[0] = 28;
                        *w = Some(all);
                    }
                };
                let mut asked = None;
                typed(&mut asked, false);
                let (d, _) = t.view(asked.as_ref(), false).unwrap_or_else(|| panic!("{name}: no shader view"));
                gpu.device.CreateShaderResourceView(&t.resource, Some(&as_desc::<D3D12_SHADER_RESOURCE_VIEW_DESC, 10>(&d)), views);
                for cast in t.casts.iter().copied() {
                    let mut asked = t.whole(false);
                    asked[0] = cast;
                    let (d, _) = t.view(Some(&asked), false).unwrap_or_else(|| panic!("{name}: no view as {cast}"));
                    gpu.device.CreateShaderResourceView(&t.resource, Some(&as_desc::<D3D12_SHADER_RESOURCE_VIEW_DESC, 10>(&d)), views);
                }
                if t.written() {
                    let mut asked = None;
                    typed(&mut asked, true);
                    let (d, _) = t.view(asked.as_ref(), true).unwrap_or_else(|| panic!("{name}: no unordered view"));
                    gpu.device.CreateUnorderedAccessView(t.viewed(true, 0), None, Some(&as_desc::<D3D12_UNORDERED_ACCESS_VIEW_DESC, 10>(&d)), views);
                } else {
                    assert!(t.view(None, true).is_none(), "{name}");
                }
                if t.flags & TARGET != 0 {
                    let mut asked = None;
                    if t.format == 27 {
                        asked = Some([28, 4, 0, 0, 0, 0]);
                    }
                    let (d, _) = t.target_view(asked.as_ref(), false).unwrap_or_else(|| panic!("{name}: no target view"));
                    gpu.device.CreateRenderTargetView(&t.resource, Some(&as_desc::<D3D12_RENDER_TARGET_VIEW_DESC, 6>(&d)), targets);
                }
                if t.flags & DEPTH != 0 {
                    let (d, _) = t.target_view(None, true).unwrap_or_else(|| panic!("{name}: no depth view"));
                    gpu.device.CreateDepthStencilView(&t.resource, Some(&as_desc::<D3D12_DEPTH_STENCIL_VIEW_DESC, 6>(&d)), depths);
                }
                let said = gpu.complaints();
                assert!(said.is_empty(), "{name}: {:?} casts {:?}: {}", t.format, t.casts, said.join(" | "));
            }
            // The stencil plane, named by its format alone.
            let t = all.of(0x1004, &cases[4].0).unwrap();
            let mut stencil = t.whole(false);
            stencil[0] = 22;
            let (d, part) = t.view(Some(&stencil), false).expect("the stencil plane");
            assert_eq!((d[0], d[6], part.plane, t.planes), (22, 1, 1, 2));
            gpu.device.CreateShaderResourceView(&t.resource, Some(&as_desc::<D3D12_SHADER_RESOURCE_VIEW_DESC, 10>(&d)), views);
            // The engine's 16-bit depth with stencil: compute programs write its halves as 16-bit numbers and as bytes, others read the
            // stencil as bytes, in red.
            let (n, _) = cases.iter().enumerate().find(|(_, c)| c.0[8] == 118).expect("a case");
            let t = all.of(0x1000 + n, &cases[n].0).unwrap();
            for (asked, plane, is, dimension) in [
                (56, 0, 41, 4), (62, 1, 62, 4), (62, 0, 62, 4), (62, 1, 62, 5),
                // Depth and stencil named by format alone, including the console's 16-bit pair.
                (119, 0, 41, 4), (120, 0, 62, 4), (22, 0, 62, 5), (120, 1, 62, 5),
            ] {
                let asked = if dimension == 4 { [asked, 4, 0, plane, 0, 0, 0, 0, 0, 0] } else { [asked, 5, 0, 0, 1, plane, 0, 0, 0, 0] };
                let (d, part) = t.view(Some(&asked), true).expect("a half shaders write");
                assert_eq!((d[0], part.plane, d[if dimension == 4 { 3 } else { 5 }]), (is, u32::from(is == 62), 0), "{asked:?}");
                let of = t.viewed(true, part.plane);
                assert_eq!(of, t.twins[usize::from(is == 62)].as_ref().unwrap());
                gpu.device.CreateUnorderedAccessView(of, None, Some(&as_desc::<D3D12_UNORDERED_ACCESS_VIEW_DESC, 10>(&d)), views);
            }
            let mut asked = t.whole(false);
            (asked[0], asked[6]) = (62, 1);
            let (d, part) = t.view(Some(&asked), false).expect("the stencil as bytes");
            assert_eq!((d[0], d[2] & 0xfff, d[6], part.plane), (22, 0o5441, 1, 1));
            gpu.device.CreateShaderResourceView(&t.resource, Some(&as_desc::<D3D12_SHADER_RESOURCE_VIEW_DESC, 10>(&d)), views);
            let said = gpu.complaints();
            assert!(said.is_empty(), "{}", said.join(" | "));
            gpu.device.GetDeviceRemovedReason().expect("every view was one the card takes");
        }
        // An address used again with another shape is another texture; a released one goes.
        let first = all.of(0x1000, &cases_first()).unwrap();
        let other = all.of(0x1000, &words(3, 128, 128, 1, 1, 10, 1, TARGET)).unwrap();
        assert_ne!(first.id, other.id);
        // (Word of the first one that comes late does not take the second away.)
        all.released(0x1000, first.id);
        assert_eq!(all.get(0x1000).map(|t| t.id), Some(other.id));
        all.released(0x1000, other.id);
        assert!(all.get(0x1000).is_none());
        assert_eq!((all.counts.again.load(Relaxed), all.counts.released.load(Relaxed), all.counts.failed.load(Relaxed)), (1, 1, 0));
        println!("{}", all.line());
    }

    fn cases_first() -> [u32; 14] {
        words(3, 256, 256, 1, 1, 10, 1, TARGET | UNORDERED)
    }
}

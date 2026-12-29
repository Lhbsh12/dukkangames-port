//! How far things are drawn.
//!
//! The engine has the distance of its objects' detail in its settings and a second time as a scale of the world's, which it sets to one when its
//! levels of detail start, whatever the settings say. So the setting alone moves the grass and nothing else: the scale is put back in every frame.
//!
//! From Tequila (`crates/larp-hle/src/settings.rs`, `hold_lod_scale`), as larp-more-better v0.8.1 holds it (GPL-3.0-or-later).
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering::*};

use larp_game::hooks::Hooks;

static AT: AtomicUsize = AtomicUsize::new(0);
/// The scale that is wanted (an `f32`'s bits; nought: the engine's own), the one we put there last, and the engine's own it stands for.
static WANTED: AtomicU32 = AtomicU32::new(0);
static PUT: AtomicU32 = AtomicU32::new(0);
static OWN: AtomicU32 = AtomicU32::new(0);

/// The player's distance of the objects' detail; none: the engine's own.
pub(crate) fn set(scale: Option<f64>) {
    WANTED.store(scale.filter(|v| *v > 0.0).map_or(0, |v| (v as f32).to_bits()), Relaxed);
}

/// With `now` there, ours `put` last, `own` the engine's: what to write, if anything, and the engine's own from here on.
fn step(want: u32, now: u32, put: u32, own: u32) -> (Option<u32>, u32) {
    let own = if now != 0 && now != put { now } else { own };
    if want != 0 {
        ((now != want).then_some(want), own)
    } else {
        ((put != 0 && now == put && own != 0 && own != now).then_some(own), own)
    }
}

pub(super) fn frame() {
    let (at, want, put) = (AT.load(Acquire), WANTED.load(Relaxed), PUT.load(Relaxed));
    if at == 0 || (want == 0 && put == 0) {
        return;
    }
    // SAFETY: the engine's own aligned number, which it reads and writes whole.
    let scale = unsafe { AtomicU32::from_ptr(at as *mut u32) };
    let now = scale.load(Relaxed);
    let (write, own) = step(want, now, put, OWN.load(Relaxed));
    OWN.store(own, Relaxed);
    if let Some(back) = write {
        scale.store(back, Relaxed);
        static SAID: AtomicU32 = AtomicU32::new(0);
        if SAID.fetch_add(1, Relaxed) < 8 {
            tracing::info!("the engine: the scale of its distances is {} where {} stood", f32::from_bits(back), f32::from_bits(now));
        }
    }
    PUT.store(want, Relaxed);
}

pub(super) fn install(base: usize, hooks: &Hooks) -> Result<(), String> {
    AT.store(base + super::known(hooks.lod_scale, "the scale of its distances")?, Release);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ours_stays_and_the_engines_comes_back() {
        let (one, two, half) = (1f32.to_bits(), 2f32.to_bits(), 0.5f32.to_bits());
        // The engine's stands there, ours goes over it, and again when it puts its own back.
        assert_eq!(step(two, one, 0, 0), (Some(two), one));
        assert_eq!(step(two, two, two, one), (None, one));
        assert_eq!(step(two, one, two, one), (Some(two), one));
        // Another one; then none: the engine's own.
        assert_eq!(step(half, two, two, one), (Some(half), one));
        assert_eq!(step(0, half, half, one), (Some(one), one));
        // Not made yet (nought): ours goes there, and nothing is taken for the engine's own.
        assert_eq!(step(two, 0, 0, 0), (Some(two), 0));
        assert_eq!(step(0, two, two, 0), (None, 0));
    }

    #[test]
    fn a_frame_puts_it_there() {
        let scale = Box::leak(Box::new(AtomicU32::new(1f32.to_bits())));
        AT.store(scale.as_ptr() as usize, Release);
        set(Some(1.5));
        frame();
        assert_eq!(f32::from_bits(scale.load(Relaxed)), 1.5);
        set(None);
        frame();
        assert_eq!(f32::from_bits(scale.load(Relaxed)), 1.0);
        AT.store(0, Release);
    }
}

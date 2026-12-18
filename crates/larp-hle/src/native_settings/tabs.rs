use std::cell::Cell;
use std::ffi::c_void;
use std::sync::atomic::{AtomicUsize, Ordering};

use larp_loader::LoadedImage;

use super::catalog::{DISPLAY_TAB, GRAPHICS_LABEL_KEY, GRAPHICS_TAB};
use super::{install_detour, joaat_lower, offsets};

const GRAPHICS_ID: u32 = joaat_lower("graphics");
const TAB_STYLE: u32 = 0xe4df_46d5;

type AddTab = unsafe extern "system" fn(*mut c_void, *const u32, u32, u32, u32);
static ORIGINAL: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    static INSERTING_GRAPHICS: Cell<bool> = const { Cell::new(false) };
}

fn add_graphics_after_display(tab: u32, mut append: impl FnMut(u32, u32, u32, u32)) {
    if tab != DISPLAY_TAB {
        return;
    }
    INSERTING_GRAPHICS.with(|inserting| {
        if inserting.replace(true) {
            return;
        }
        struct Reset<'a>(&'a Cell<bool>);
        impl Drop for Reset<'_> {
            fn drop(&mut self) {
                self.0.set(false);
            }
        }
        let _reset = Reset(inserting);
        append(GRAPHICS_TAB, GRAPHICS_ID, GRAPHICS_LABEL_KEY, TAB_STYLE);
    });
}

pub(super) unsafe fn install(image: &LoadedImage) {
    // SAFETY: known, idle image; the verified instructions end at the stack allocation.
    unsafe {
        install_detour(
            image,
            offsets::ADD_TAB,
            &offsets::ADD_TAB_PROLOGUE,
            add_tab as *const () as usize,
            &ORIGINAL,
        )
    };
}

unsafe extern "system" fn add_tab(provider: *mut c_void, tab: *const u32, a: u32, b: u32, c: u32) {
    // SAFETY: H1 publishes the original with this five-argument void ABI.
    let original =
        unsafe { std::mem::transmute::<usize, AddTab>(ORIGINAL.load(Ordering::Acquire)) };
    // SAFETY: this is the title's original call; the title supplies a live tab hash for its duration.
    unsafe { original(provider, tab, a, b, c) };
    if tab.is_null() {
        return;
    }
    // SAFETY: the tab builder holds the hash in the calling frame.
    add_graphics_after_display(unsafe { tab.read_unaligned() }, |id, a, b, c| {
        // SAFETY: the constructor copies the hash before returning; the provider is still live.
        unsafe { original(provider, &id, a, b, c) }
    });
}

#[cfg(test)]
mod tests {
    use super::super::catalog::{CONTROLS_TAB, UI_TAB};
    use super::*;

    #[test]
    fn graphics_is_inserted_only_after_display_with_the_native_arguments() {
        let mut tabs = Vec::new();
        for id in [CONTROLS_TAB, DISPLAY_TAB, UI_TAB] {
            tabs.push((id, 0, 0, 0));
            add_graphics_after_display(id, |id, a, b, c| tabs.push((id, a, b, c)));
        }
        assert_eq!(
            tabs,
            [
                (CONTROLS_TAB, 0, 0, 0),
                (DISPLAY_TAB, 0, 0, 0),
                (GRAPHICS_TAB, GRAPHICS_ID, GRAPHICS_LABEL_KEY, 0xe4df_46d5),
                (UI_TAB, 0, 0, 0),
            ]
        );
    }

    #[test]
    fn graphics_insertion_skips_nested_display_and_resets_afterward() {
        let mut count = 0;
        for _ in 0..2 {
            add_graphics_after_display(DISPLAY_TAB, |_, _, _, _| {
                count += 1;
                add_graphics_after_display(DISPLAY_TAB, |_, _, _, _| panic!("recursive insertion"));
            });
        }
        assert_eq!(count, 2);
    }
}

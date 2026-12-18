//! Session-only visibility override, Pause PostFX clearing, enter fade trim,
//! and Settings lifecycle hooks on the native Settings UI thread.

use std::cell::Cell;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicUsize, Ordering};

use larp_loader::{LoadedImage, detour};

use super::catalog::{self, PREVIEW_INDEX};
use super::dev_override;
use super::dump::{read_at, readable};
use super::{offsets::*, rows};

// The native caller at 0x239b81a passes the byte address in RCX, the BOOL in
// DL and a zero in R8D, which 0xb84c30 forwards in R9D. AL is unused here.
type Setter = unsafe extern "system" fn(*mut u8, u8, u32);
type Subscreen = unsafe extern "system" fn(*const u8, u16, *mut u32, u32);
pub(super) type PostFxStop = unsafe extern "system" fn(u32, u32);
pub(super) type PostFxStart = unsafe extern "system" fn(u32, u32, u32, f32, u8);
type Lifecycle = unsafe extern "system" fn(*mut u8);
type SettingsOpen = unsafe extern "system" fn(*mut u8, *const u32, u32) -> u32;
type UiFadeSet = unsafe extern "system" fn(usize, u32, f32);
type HdrPredicate = unsafe extern "system" fn() -> u8;

mod backdrop;
use backdrop::Backdrop;

#[derive(Clone, Copy)]
pub(super) struct PostFxHooks {
    pub stop: PostFxStop,
    pub start: PostFxStart,
}

static PREVIEW: OnceLock<Preview> = OnceLock::new();
static ORIGINAL_OPEN: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_FADE: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_UPDATE: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_CLOSE: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_HDR: AtomicUsize = AtomicUsize::new(0);
static SETTINGS_OPEN_ACTIVE: AtomicBool = AtomicBool::new(false);

thread_local! {
    static IN_SETTINGS_OPEN: Cell<bool> = const { Cell::new(false) };
}

pub(super) struct Preview {
    base: usize,
    provider_slot: usize,
    manager_slot: usize,
    setter: Setter,
    subscreen: Subscreen,
    postfx: Option<PostFxHooks>,
    pause_menu_live: fn() -> bool,
    heal_focus: fn(),
    seed_preview_cell: unsafe fn(usize, u8) -> Option<()>,
    backdrop: Option<Backdrop>,
    prior_visibility: AtomicU8,
    active: AtomicBool,
    postfx_stopped: AtomicBool,
    owner: AtomicUsize,
    entry_subscreen: AtomicU32,
}

pub(super) fn installed() -> Option<&'static Preview> {
    PREVIEW.get()
}

pub(super) fn is_active() -> bool {
    PREVIEW.get().is_some_and(Preview::active)
}

pub(super) fn settings_open() -> bool {
    SETTINGS_OPEN_ACTIVE.load(Ordering::Acquire)
        || PREVIEW
            .get()
            .is_some_and(|p| p.provider().is_some_and(|prov| p.settings_active(prov)))
}

pub(super) fn active_for(provider: usize) -> bool {
    PREVIEW.get().is_some_and(|preview| preview.owns(provider))
}

/// Replaces Rockstar's hardcoded `0.25s` Settings enter fade (`channel == 0xc`) with
/// the configured target duration while inside `SETTINGS_OPEN`.
pub(super) fn adjust_enter_fade(in_settings_open: bool, channel: u32, duration: f32, target_s: f32) -> f32 {
    if in_settings_open && channel == UI_FADE_SETTINGS_CHANNEL && (duration - 0.25).abs() < 1e-5 {
        target_s.clamp(0.0, 0.25)
    } else {
        duration
    }
}

impl Preview {
    pub(super) fn new(
        base: usize,
        provider_slot: usize,
        manager_slot: usize,
        setter: Setter,
        subscreen: Subscreen,
    ) -> Self {
        Self {
            base,
            provider_slot,
            manager_slot,
            setter,
            subscreen,
            postfx: None,
            pause_menu_live: || {
                matches!(
                    crate::mousehook::pause_state(),
                    larp_ingame_ui::GamePauseState::NativePauseMenu
                )
            },
            heal_focus: larp_gpu::frame::heal_window_focus,
            seed_preview_cell: catalog::seed,
            backdrop: None,
            prior_visibility: AtomicU8::new(3),
            active: AtomicBool::new(false),
            postfx_stopped: AtomicBool::new(false),
            owner: AtomicUsize::new(0),
            entry_subscreen: AtomicU32::new(0),
        }
    }

    #[cfg(test)]
    pub(super) fn with_postfx(mut self, postfx: PostFxHooks) -> Self {
        self.postfx = Some(postfx);
        self
    }

    #[cfg(test)]
    pub(super) fn with_pause_menu_live(mut self, pause_menu_live: fn() -> bool) -> Self {
        self.pause_menu_live = pause_menu_live;
        self
    }

    #[cfg(test)]
    pub(super) fn with_focus_healer(mut self, heal_focus: fn()) -> Self {
        self.heal_focus = heal_focus;
        self
    }

    #[cfg(test)]
    fn with_cell_seeder(
        mut self,
        seed_preview_cell: unsafe fn(usize, u8) -> Option<()>,
    ) -> Self {
        self.seed_preview_cell = seed_preview_cell;
        self
    }

    #[cfg(test)]
    fn with_backdrop(mut self, backdrop: Backdrop) -> Self {
        self.backdrop = Some(backdrop);
        self
    }

    pub(super) fn has_hidden_backdrop(&self) -> bool {
        self.backdrop.as_ref().is_some_and(Backdrop::has_hidden)
    }

    pub(super) fn active(&self) -> bool {
        self.active.load(Ordering::Acquire)
    }

    pub(super) fn clear_viewport(&self) -> bool {
        self.active() && self.provider().is_some_and(|p| self.owns(p) && self.settings_active(p))
    }

    fn owns(&self, provider: usize) -> bool {
        self.active() && self.owner.load(Ordering::Relaxed) == provider
    }

    pub(super) fn provider(&self) -> Option<usize> {
        let provider = usize::from_le_bytes(read_at(self.provider_slot, 0)?);
        if !readable(provider, PROVIDER_LEN) {
            return None;
        }
        let [vt0, vt8] = [0, 8].map(|offset| read_at(provider, offset).map(usize::from_le_bytes));
        (vt0 == Some(self.base + PROVIDER_VT0) && vt8 == Some(self.base + PROVIDER_VT8))
            .then_some(provider)
    }

    fn settings_active(&self, provider: usize) -> bool {
        let Some(component) = provider.checked_sub(COMPONENT_PROVIDER) else {
            return false;
        };
        read_at(component, 0).map(usize::from_le_bytes) == Some(self.base + COMPONENT_VT)
            && read_at(component, COMPONENT_STATE) == Some([COMPONENT_ACTIVE])
    }

    // Called on the title UI thread, where the component table and its entries
    // stay live across the stock lookup. Match the dispatch in 0x6aff40.
    unsafe fn current_subscreen(&self, provider: usize) -> Option<u32> {
        if !self.settings_active(provider) {
            return None;
        }
        let manager = usize::from_le_bytes(read_at(self.manager_slot, 0)?);
        let list = read_at::<10>(manager, 0x20)?;
        let entries = usize::from_le_bytes(list[..8].try_into().ok()?);
        let count = u16::from_le_bytes(list[8..].try_into().ok()?);
        if count == 0 || !readable(entries, usize::from(count) * 16) {
            return None;
        }
        let mut screen = 0;
        unsafe { (self.subscreen)(entries as *const u8, count, &mut screen, SETTINGS_SCREEN) };
        Some(screen)
    }

    unsafe fn visibility(&self, provider: usize, bits: u8) {
        for (i, offset) in [BACKGROUND_VISIBLE, INFO_PANEL_VISIBLE].into_iter().enumerate() {
            let value = (bits >> i) & 1;
            // A notification can run title code. Recheck the published provider
            // before the next setter call, and never write through a retired P.
            if self.provider() != Some(provider) {
                break;
            }
            if read_at::<1>(provider, offset).is_some_and(|[byte]| byte != value) {
                let field = (provider as *mut u8).wrapping_add(offset);
                unsafe { (self.setter)(field, value, 0) };
            }
        }
    }

    unsafe fn sync_backdrop(&self) {
        let override_ids = dev_override::backdrop_hide_ids();
        unsafe { self.sync_backdrop_with(&override_ids) };
    }

    unsafe fn sync_backdrop_with(&self, override_ids: &[u32]) {
        if let Some(backdrop) = &self.backdrop {
            let ids = backdrop::effective_hide_ids(override_ids);
            unsafe { backdrop.sync(&ids) };
        }
    }

    pub(super) unsafe fn set(&self, provider: usize, on: bool) -> bool {
        if !on {
            unsafe { self.reset() };
            return true;
        }
        // Recover focus before enabling Live Preview so missed startup WM_ACTIVATE
        // never causes `after_update` to snap the switch straight back OFF on frame 1.
        (self.heal_focus)();
        if self.provider() != Some(provider) || (self.active() && !self.owns(provider)) {
            unsafe { self.reset() };
            return false;
        }
        let Some(screen) =
            (unsafe { self.current_subscreen(provider) }).filter(|&id| !is_calibration(id))
        else {
            unsafe { self.reset() };
            return false;
        };
        if self.active() && screen != self.entry_subscreen.load(Ordering::Relaxed) {
            unsafe { self.reset() };
            return false;
        }
        let was_active = self.active();
        let before = read_at::<2>(provider, BACKGROUND_VISIBLE).unwrap_or([1, 1]);
        if !was_active {
            self.prior_visibility.store(before[0] | (before[1] << 1), Ordering::Relaxed);
            if let Some(backdrop) = &self.backdrop {
                unsafe { backdrop.observe(true) };
            }
        }
        self.owner.store(provider, Ordering::Relaxed);
        self.entry_subscreen.store(screen, Ordering::Relaxed);
        self.active.store(true, Ordering::Release);
        super::sync_menu_fg_pause();
        if !was_active {
            // Stop Rockstar's Pause blur + magenta/green RGB-fringing PostFX (0xf4089660)
            // only while the Native Pause Menu owns that effect (never on Frontend/landing).
            if (self.pause_menu_live)() {
                if let Some(postfx) = self.postfx {
                    if !self.postfx_stopped.swap(true, Ordering::AcqRel) {
                        unsafe { (postfx.stop)(PAUSE_POSTFX_HASH, 0) };
                    }
                }
            }
            unsafe { self.sync_backdrop() };
            unsafe { self.visibility(provider, 0) };
        }
        if self.provider() != Some(provider) {
            unsafe { self.reset() };
            return false;
        }
        let after = read_at::<2>(provider, BACKGROUND_VISIBLE).unwrap_or_default();
        tracing::info!(
            provider,
            subscreen = screen,
            bg_before = before[0],
            bg_after = after[0],
            info_before = before[1],
            info_after = after[1],
            postfx_stopped = self.postfx_stopped.load(Ordering::Relaxed),
            "Live Preview enabled"
        );
        true
    }

    /// Clears the row cell and restores the still-published provider, PostFX, and backdrop nodes.
    pub(super) unsafe fn reset(&self) -> Option<usize> {
        let was_active = self.active.swap(false, Ordering::AcqRel);
        let _ = unsafe { (self.seed_preview_cell)(PREVIEW_INDEX, 0) };
        super::sync_menu_fg_pause();
        let provider = self.owner.load(Ordering::Relaxed);
        if self.postfx_stopped.swap(false, Ordering::AcqRel) && (self.pause_menu_live)() {
            if let Some(postfx) = self.postfx {
                unsafe { (postfx.start)(PAUSE_POSTFX_HASH, 0, 0, 1.0, 0) };
            }
        }
        if let Some(backdrop) = &self.backdrop {
            unsafe { backdrop.restore() };
            if was_active {
                unsafe { backdrop.observe(false) };
            }
        }
        if was_active && self.provider() == Some(provider) {
            let before = read_at::<2>(provider, BACKGROUND_VISIBLE).unwrap_or_default();
            unsafe { self.visibility(provider, self.prior_visibility.load(Ordering::Relaxed)) };
            let after = read_at::<2>(provider, BACKGROUND_VISIBLE).unwrap_or_default();
            tracing::info!(
                provider,
                subscreen = self.entry_subscreen.load(Ordering::Relaxed),
                bg_before = before[0],
                bg_after = after[0],
                info_before = before[1],
                info_after = after[1],
                "Live Preview restored"
            );
            return Some(provider);
        }
        None
    }

    // Returns a provider whose row needs refreshing after an automatic reset.
    // Does NOT call `self.visibility()` on steady-state frames (state transitions only)
    // to eliminate the 19-24 ms per-frame visibility setter stall.
    pub(super) unsafe fn after_update(&self, provider: usize, focused: bool) -> Option<usize> {
        if !self.active() {
            return None;
        }
        if !focused || self.provider() != Some(self.owner.load(Ordering::Relaxed)) {
            return unsafe { self.reset() };
        }
        if self.owns(provider) {
            let screen = unsafe { self.current_subscreen(provider) };
            if screen != Some(self.entry_subscreen.load(Ordering::Relaxed)) {
                return unsafe { self.reset() };
            }
        }
        None
    }
}

fn is_calibration(subscreen: u32) -> bool {
    matches!(subscreen, 0xae02_b021 | 0xe656_83e1 | 0xbfb8_e9e9)
}

unsafe extern "system" fn settings_open_hook(this: *mut u8, arg2: *const u32, arg3: u32) -> u32 {
    SETTINGS_OPEN_ACTIVE.store(true, Ordering::Release);
    super::sync_menu_fg_pause();
    struct ResetOpen(bool);
    impl Drop for ResetOpen {
        fn drop(&mut self) {
            IN_SETTINGS_OPEN.set(self.0);
        }
    }
    let _guard = ResetOpen(IN_SETTINGS_OPEN.replace(true));
    let original =
        unsafe { std::mem::transmute::<usize, SettingsOpen>(ORIGINAL_OPEN.load(Ordering::Acquire)) };
    unsafe { original(this, arg2, arg3) }
}

unsafe extern "system" fn ui_fade_set(obj: usize, channel: u32, duration: f32) {
    let adjusted = adjust_enter_fade(
        IN_SETTINGS_OPEN.get(),
        channel,
        duration,
        dev_override::enter_fade_s(),
    );
    let original =
        unsafe { std::mem::transmute::<usize, UiFadeSet>(ORIGINAL_FADE.load(Ordering::Acquire)) };
    unsafe { original(obj, channel, adjusted) };
}

unsafe extern "system" fn update(component: *mut u8) {
    let original =
        unsafe { std::mem::transmute::<usize, Lifecycle>(ORIGINAL_UPDATE.load(Ordering::Acquire)) };
    unsafe { original(component) };
    if !SETTINGS_OPEN_ACTIVE.swap(true, Ordering::AcqRel) {
        super::sync_menu_fg_pause();
    }
    let provider = component.wrapping_add(COMPONENT_PROVIDER) as usize;
    if !larp_gpu::frame::window_focused() {
        larp_gpu::frame::heal_window_focus();
    }
    let focused = larp_gpu::frame::window_focused();
    if let Some(preview) = installed() {
        let restored = unsafe { preview.after_update(provider, focused) };
        if let Some(restored) = restored.filter(|&p| preview.provider() == Some(p)) {
            unsafe { rows::refresh_preview(restored) };
        }
    }
    unsafe { rows::poll_staged_reset(provider as *mut u8) };
    if dev_override::poll_live(focused) {
        if let Some(preview) = installed().filter(|p| p.active()) {
            unsafe { preview.sync_backdrop() };
        }
        unsafe { rows::rebuild_current_tab(provider as *mut u8) };
    }
}

unsafe extern "system" fn close(provider: *mut u8) {
    unsafe { rows::flush_staged_reset(provider) };
    if let Some(preview) =
        installed().filter(|preview| preview.active() || preview.has_hidden_backdrop())
    {
        unsafe { preview.reset() };
    }
    rows::on_settings_close();
    SETTINGS_OPEN_ACTIVE.store(false, Ordering::Release);
    super::sync_menu_fg_pause();
    if let Err(error) = crate::settings::lmb_config::flush_lmb_writes_sync() {
        tracing::warn!(%error, "native settings: lmb.toml flush on close failed");
    }
    let original =
        unsafe { std::mem::transmute::<usize, Lifecycle>(ORIGINAL_CLOSE.load(Ordering::Acquire)) };
    unsafe { original(provider) };
}

unsafe extern "system" fn hdr_predicate() -> u8 {
    if installed().is_some_and(Preview::clear_viewport) {
        return 1;
    }
    let original =
        unsafe { std::mem::transmute::<usize, HdrPredicate>(ORIGINAL_HDR.load(Ordering::Acquire)) };
    unsafe { original() }
}

fn verified(image: &LoadedImage, rva: u32, bytes: &[u8]) -> Result<usize, String> {
    let address = image.code_address(rva).map_err(|error| error.to_string())?;
    // The stopped, identified title image is mapped at this code address.
    let found = unsafe { std::slice::from_raw_parts(address as *const u8, bytes.len()) };
    if found != bytes {
        return Err(format!("unexpected code at RVA {rva:#x}"));
    }
    Ok(address)
}

unsafe fn install_enter_fade_trim(image: &LoadedImage) -> Result<(), String> {
    let open_site = verified(image, SETTINGS_OPEN, &SETTINGS_OPEN_PROLOGUE)?;
    verified(image, SETTINGS_OPEN_FADE_SITE, &SETTINGS_OPEN_FADE_BYTES)?;
    let float_addr = image.base() + SETTINGS_OPEN_FADE_FLOAT_RVA;
    let fade_bits = read_at::<4>(float_addr, 0).map(u32::from_le_bytes);
    if fade_bits != Some(0.25f32.to_bits()) {
        return Err("unexpected Settings enter fade float constant".to_owned());
    }
    let fade_site = verified(image, UI_FADE_SET, &UI_FADE_SET_PROLOGUE)?;
    unsafe {
        detour(
            open_site,
            &SETTINGS_OPEN_PROLOGUE,
            &[],
            settings_open_hook as *const () as usize,
            &ORIGINAL_OPEN,
        )
        .map_err(|error| error.to_string())?;
        detour(
            fade_site,
            &UI_FADE_SET_PROLOGUE,
            &[],
            ui_fade_set as *const () as usize,
            &ORIGINAL_FADE,
        )
        .map_err(|error| error.to_string())?;
    }
    tracing::info!(
        enter_fade_s = dev_override::enter_fade_s(),
        "native settings: trimmed 0.25s Settings enter fade"
    );
    Ok(())
}

unsafe fn install_required(image: &LoadedImage) -> Result<Preview, String> {
    let setter = verified(image, VISIBILITY_SETTER, &VISIBILITY_SETTER_ENTRY)?;
    verified(image, VISIBILITY_SETTER_BODY, &VISIBILITY_SETTER_PROLOGUE)?;
    let subscreen = verified(image, CURRENT_SUBSCREEN, &CURRENT_SUBSCREEN_PROLOGUE)?;
    let update_site = verified(image, SETTINGS_UPDATE, &SETTINGS_UPDATE_PROLOGUE)?;
    let close_site = verified(image, SETTINGS_CLOSE, &SETTINGS_CLOSE_PROLOGUE)?;
    // Verify everything before patching. If either patch fails, any installed
    // hook still calls the original and PREVIEW stays unpublished.
    unsafe {
        detour(
            update_site,
            &SETTINGS_UPDATE_PROLOGUE,
            &[],
            update as *const () as usize,
            &ORIGINAL_UPDATE,
        )
        .map_err(|error| error.to_string())?;
        detour(
            close_site,
            &SETTINGS_CLOSE_PROLOGUE,
            &[SETTINGS_CLOSE_RIP_DISP],
            close as *const () as usize,
            &ORIGINAL_CLOSE,
        )
        .map_err(|error| error.to_string())?;
    }
    let base = image.base();
    let mut preview = Preview::new(
        base,
        base + SETTINGS_PROVIDER,
        base + UI_MANAGER,
        unsafe { std::mem::transmute::<usize, Setter>(setter) },
        unsafe { std::mem::transmute::<usize, Subscreen>(subscreen) },
    );
    match (
        verified(image, POSTFX_STOP, &POSTFX_STOP_PROLOGUE),
        verified(image, POSTFX_START, &POSTFX_START_PROLOGUE),
    ) {
        (Ok(stop), Ok(start)) => {
            preview.postfx = Some(PostFxHooks {
                stop: unsafe { std::mem::transmute::<usize, PostFxStop>(stop) },
                start: unsafe { std::mem::transmute::<usize, PostFxStart>(start) },
            });
            tracing::info!("native settings: Pause PostFX 0xf4089660 Live Preview hooks resolved");
        }
        (Err(why), _) | (_, Err(why)) => {
            tracing::warn!(%why, "native settings: Pause PostFX Live Preview hooks unavailable");
        }
    }
    preview.backdrop = match Backdrop::resolve(image) {
        Ok(nodes) => {
            tracing::info!(
                can_toggle = nodes.can_toggle(),
                dev_override = dev_override::active(),
                "native settings: Live Preview backdrop scrim hooks resolved"
            );
            Some(nodes)
        }
        Err(why) => {
            tracing::warn!(%why, "native settings: Live Preview backdrop hooks unavailable");
            None
        }
    };
    if let Err(why) = unsafe { install_enter_fade_trim(image) } {
        tracing::warn!(%why, "native settings: enter fade trim skipped");
    }
    Ok(preview)
}

/// Called only from the known-build and native-row gates in the installer.
pub(super) unsafe fn install(image: &LoadedImage) {
    match unsafe { install_required(image) } {
        Ok(preview) => {
            let _ = PREVIEW.set(preview);
        }
        Err(why) => {
            tracing::warn!(%why, "native settings: Live Preview omitted");
            return;
        }
    }
    if !std::env::var("LARP_PREVIEW_HDR_PRED").is_ok_and(|s| s.trim() == "0") {
        let result = verified(image, HDR_PREDICATE, &HDR_PREDICATE_PROLOGUE).and_then(|site| {
            unsafe {
                detour(
                    site,
                    &HDR_PREDICATE_PROLOGUE,
                    &[],
                    hdr_predicate as *const () as usize,
                    &ORIGINAL_HDR,
                )
            }
            .map_err(|error| error.to_string())
        });
        if let Err(why) = result {
            tracing::warn!(%why, "native settings: Live Preview HDR diagnostic unavailable");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use backdrop::{
        DEFAULT_BACKDROP_HIDE_IDS, IMG_BACKGROUND_ART_ID, INSTANCE, RECT_BACKGROUND_GRADIENT_ID,
        Visitor,
    };
    use dev_override::{PROTECTED_CONTENT_AREA_ID, PROTECTED_SETTINGS_CONTAINER_ID};

    #[test]
    fn enter_fade_trims_only_settings_open_channel_c_025s() {
        assert!((adjust_enter_fade(true, UI_FADE_SETTINGS_CHANNEL, 0.25, 0.05) - 0.05).abs() < 1e-6);
        assert!((adjust_enter_fade(true, UI_FADE_SETTINGS_CHANNEL, 0.25, 0.0) - 0.0).abs() < 1e-6);
        assert!((adjust_enter_fade(false, UI_FADE_SETTINGS_CHANNEL, 0.25, 0.05) - 0.25).abs() < 1e-6);
        assert!((adjust_enter_fade(true, 0x4, 0.25, 0.05) - 0.25).abs() < 1e-6);
        assert!((adjust_enter_fade(true, UI_FADE_SETTINGS_CHANNEL, 0.50, 0.05) - 0.50).abs() < 1e-6);
    }

    #[test]
    fn live_preview_toggles_verified_scrim_and_restores_on_off_reset_and_override() {
        const EXTRA_CANDIDATE: u32 = 0xaaaa_1111;

        #[repr(C, align(16))]
        struct MockScene {
            header: [u8; 0x14c],
            id: u32,
            page_host: [u32; 86],
            alert_exit: [u32; 86],
            content_area: [u32; 86],
            gradient: [u32; 86],
            art: [u32; 86],
            extra: [u32; 86],
        }

        thread_local! {
            static MOCK_SCENE_PTR: Cell<usize> = const { Cell::new(0) };
            static SEEDED_CELLS: Cell<u32> = const { Cell::new(0) };
        }

        unsafe extern "system" fn mock_registry() -> usize {
            MOCK_SCENE_PTR.with(Cell::get)
        }
        unsafe extern "system" fn mock_visit(registry: usize, visitor: *mut Visitor) {
            unsafe { ((*visitor).call)(&*visitor, registry) };
        }
        unsafe extern "system" fn mock_element(instance: usize, key: *const [u32; 2]) -> usize {
            let s = unsafe { &mut *(instance as *mut MockScene) };
            match unsafe { *key } {
                [INSTANCE, 0x14f5fcdc] => s.page_host.as_mut_ptr() as usize,
                [INSTANCE, 0x013c74ac] => s.alert_exit.as_mut_ptr() as usize,
                [INSTANCE, 0x04260720] => s.content_area.as_mut_ptr() as usize,
                [INSTANCE, RECT_BACKGROUND_GRADIENT_ID] => s.gradient.as_mut_ptr() as usize,
                [INSTANCE, IMG_BACKGROUND_ART_ID] => s.art.as_mut_ptr() as usize,
                [INSTANCE, EXTRA_CANDIDATE] => s.extra.as_mut_ptr() as usize,
                _ => 0,
            }
        }
        unsafe extern "system" fn mock_set_visible(node: usize, visible: u8) {
            unsafe { *((node + 0x154) as *mut u8) = visible };
        }
        unsafe extern "system" fn mock_provider_setter(field: *mut u8, value: u8, _flags: u32) {
            unsafe { field.write(value) };
        }
        unsafe extern "system" fn mock_subscreen(_: *const u8, _: u16, out: *mut u32, _: u32) {
            unsafe { out.write(SETTINGS_SCREEN) };
        }
        unsafe fn mock_seed_cell(index: usize, value: u8) -> Option<()> {
            assert_eq!(index, PREVIEW_INDEX);
            assert_eq!(value, 0);
            SEEDED_CELLS.with(|c| c.set(c.get() + 1));
            Some(())
        }
        fn noop_heal_focus() {}

        let _dev_lock = dev_override::test_lock();
        dev_override::apply_parsed(dev_override::ParsedOverride::default());

        // Assert protected UI roots are NEVER in the default backdrop hide list.
        assert!(!DEFAULT_BACKDROP_HIDE_IDS.contains(&PROTECTED_SETTINGS_CONTAINER_ID));
        assert!(!DEFAULT_BACKDROP_HIDE_IDS.contains(&PROTECTED_CONTENT_AREA_ID));
        assert_eq!(
            DEFAULT_BACKDROP_HIDE_IDS,
            [RECT_BACKGROUND_GRADIENT_ID, IMG_BACKGROUND_ART_ID]
        );

        let mut scene = Box::new(MockScene {
            header: [0; 0x14c],
            id: INSTANCE,
            page_host: [0; 86],
            alert_exit: [0; 86],
            content_area: [0; 86],
            gradient: [0; 86],
            art: [0; 86],
            extra: [0; 86],
        });
        scene.page_host[85] = 1;
        scene.alert_exit[85] = 0;
        scene.content_area[85] = 1;
        scene.gradient[85] = 1;
        scene.art[85] = 1;
        scene.extra[85] = 1;
        MOCK_SCENE_PTR.with(|p| p.set(std::ptr::from_mut(&mut *scene) as usize));
        SEEDED_CELLS.with(|c| c.set(0));

        let base = 0x14000_0000usize;
        let mut component = Box::new([0u8; COMPONENT_PROVIDER + PROVIDER_LEN]);
        let p = unsafe { component.as_mut_ptr().add(COMPONENT_PROVIDER) };
        unsafe {
            (component.as_mut_ptr() as *mut usize).write(base + COMPONENT_VT);
            component.as_mut_ptr().add(COMPONENT_STATE).write(COMPONENT_ACTIVE);
            (p as *mut usize).write(base + PROVIDER_VT0);
            (p.add(8) as *mut usize).write(base + PROVIDER_VT8);
            p.add(BACKGROUND_VISIBLE).write(1);
            p.add(INFO_PANEL_VISIBLE).write(1);
        }
        let published = Box::new(p as usize);
        let entries = Box::new([0u64; 2]);
        let manager = Box::new([0usize, 0, 0, 0, entries.as_ptr() as usize, 1]);
        let manager_slot = Box::new(manager.as_ptr() as usize);

        let backdrop = Backdrop::from_hooks(
            mock_registry,
            mock_visit,
            mock_element,
            Some(mock_set_visible),
            false,
        );
        let preview = Preview::new(
            base,
            (&*published as *const usize) as usize,
            (&*manager_slot as *const usize) as usize,
            mock_provider_setter,
            mock_subscreen,
        )
        .with_focus_healer(noop_heal_focus)
        .with_cell_seeder(mock_seed_cell)
        .with_backdrop(backdrop);

        // 1. Live Preview ON hides strictly RECT_Background_Gradient + IMG_Background_Art.
        assert!(unsafe { preview.set(p as usize, true) });
        assert!(preview.active());
        assert!(preview.has_hidden_backdrop());
        assert_eq!(scene.gradient[85], 0, "0x914c47bc must hide on Preview ON");
        assert_eq!(scene.art[85], 0, "0xd81638a1 must hide on Preview ON");
        assert_eq!(scene.page_host[85], 1, "PAN_Settings_Page_Host (0x14f5fcdc) must stay visible");
        assert_eq!(scene.content_area[85], 1, "SFZ_ContentArea (0x04260720) must stay visible");
        assert_eq!(scene.extra[85], 1, "unrequested node must stay visible");

        // 2. Runtime LARP_DEV_UI_OVERRIDE override/extend swaps active backdrop targets live
        //    while still refusing protected IDs.
        dev_override::apply_parsed(dev_override::parse_override_toml(
            r#"[preview]
backdrop_hide_ids = ["0x14f5fcdc", "0x04260720", "0x914c47bc", "0xaaaa1111"]"#,
        ));
        unsafe { preview.sync_backdrop() };
        assert_eq!(scene.gradient[85], 0, "0x914c47bc stays hidden");
        assert_eq!(scene.art[85], 1, "0xd81638a1 restores when dropped by runtime override");
        assert_eq!(scene.extra[85], 0, "runtime override candidate hides");
        assert_eq!(scene.page_host[85], 1);
        assert_eq!(scene.content_area[85], 1);

        // 3. Live Preview OFF restores all hidden nodes to captured original visibility.
        assert!(unsafe { preview.set(p as usize, false) });
        assert!(!preview.active());
        assert!(!preview.has_hidden_backdrop());
        assert_eq!(scene.gradient[85], 1);
        assert_eq!(scene.art[85], 1);
        assert_eq!(scene.extra[85], 1);
        assert_eq!(scene.page_host[85], 1);
        assert_eq!(scene.content_area[85], 1);

        // 4. Reset defaults, set asymmetric initial visibility (1, 0), toggle ON then reset()
        //    (matching SETTINGS_CLOSE / focus loss), and assert exact original visibility restores.
        dev_override::apply_parsed(dev_override::ParsedOverride::default());
        scene.gradient[85] = 1;
        scene.art[85] = 0;
        assert!(unsafe { preview.set(p as usize, true) });
        assert_eq!([scene.gradient[85], scene.art[85]], [0, 0]);
        assert_eq!(unsafe { preview.reset() }, Some(p as usize));
        assert!(!preview.active());
        assert!(!preview.has_hidden_backdrop());
        assert_eq!([scene.gradient[85], scene.art[85]], [1, 0]);
        assert_eq!(scene.page_host[85], 1);
        assert_eq!(scene.content_area[85], 1);
        assert!(SEEDED_CELLS.with(Cell::get) >= 2);

        MOCK_SCENE_PTR.with(|p| p.set(0));
    }

    #[test]
    fn live_preview_gates_pause_postfx_stop_and_start_on_pause_menu_live() {
        thread_local! {
            static STOPS: Cell<u32> = const { Cell::new(0) };
            static STARTS: Cell<u32> = const { Cell::new(0) };
            static PAUSE_LIVE: Cell<bool> = const { Cell::new(false) };
        }
        unsafe extern "system" fn mock_stop(_hash: u32, _p2: u32) {
            STOPS.with(|c| c.set(c.get() + 1));
        }
        unsafe extern "system" fn mock_start(_hash: u32, _p2: u32, _p3: u32, _s: f32, _p5: u8) {
            STARTS.with(|c| c.set(c.get() + 1));
        }
        unsafe extern "system" fn mock_provider_setter(field: *mut u8, value: u8, _flags: u32) {
            unsafe { field.write(value) };
        }
        unsafe extern "system" fn mock_subscreen(_: *const u8, _: u16, out: *mut u32, _: u32) {
            unsafe { out.write(SETTINGS_SCREEN) };
        }
        unsafe fn mock_seed_cell(_index: usize, _value: u8) -> Option<()> {
            Some(())
        }
        fn noop_heal_focus() {}
        fn dynamic_pause_live() -> bool {
            PAUSE_LIVE.with(Cell::get)
        }

        let base = 0x14000_0000usize;
        let mut component = Box::new([0u8; COMPONENT_PROVIDER + PROVIDER_LEN]);
        let p = unsafe { component.as_mut_ptr().add(COMPONENT_PROVIDER) };
        unsafe {
            (component.as_mut_ptr() as *mut usize).write(base + COMPONENT_VT);
            component.as_mut_ptr().add(COMPONENT_STATE).write(COMPONENT_ACTIVE);
            (p as *mut usize).write(base + PROVIDER_VT0);
            (p.add(8) as *mut usize).write(base + PROVIDER_VT8);
            p.add(BACKGROUND_VISIBLE).write(1);
            p.add(INFO_PANEL_VISIBLE).write(1);
        }
        let published = Box::new(p as usize);
        let entries = Box::new([0u64; 2]);
        let manager = Box::new([0usize, 0, 0, 0, entries.as_ptr() as usize, 1]);
        let manager_slot = Box::new(manager.as_ptr() as usize);

        // Case 1: Frontend / non-pause (`pause_menu_live = || false`) -> 0 stop, 0 start.
        STOPS.with(|c| c.set(0));
        STARTS.with(|c| c.set(0));
        let preview_off = Preview::new(
            base,
            (&*published as *const usize) as usize,
            (&*manager_slot as *const usize) as usize,
            mock_provider_setter,
            mock_subscreen,
        )
        .with_postfx(PostFxHooks { stop: mock_stop, start: mock_start })
        .with_pause_menu_live(|| false)
        .with_focus_healer(noop_heal_focus)
        .with_cell_seeder(mock_seed_cell);

        assert!(unsafe { preview_off.set(p as usize, true) });
        assert!(preview_off.active());
        assert!(!preview_off.postfx_stopped.load(Ordering::Relaxed));
        assert_eq!(STOPS.with(Cell::get), 0);
        assert_eq!(STARTS.with(Cell::get), 0);

        assert!(unsafe { preview_off.set(p as usize, false) });
        assert!(!preview_off.active());
        assert_eq!(STOPS.with(Cell::get), 0);
        assert_eq!(STARTS.with(Cell::get), 0);

        assert!(unsafe { preview_off.set(p as usize, true) });
        assert_eq!(unsafe { preview_off.reset() }, Some(p as usize));
        assert_eq!(STOPS.with(Cell::get), 0);
        assert_eq!(STARTS.with(Cell::get), 0);

        // Case 2: Pause menu live on set(), then unpaused (direct resume) before reset() ->
        // 1 stop, 0 start, and postfx_stopped still resets to false.
        STOPS.with(|c| c.set(0));
        STARTS.with(|c| c.set(0));
        PAUSE_LIVE.with(|b| b.set(true));
        let preview_dyn = Preview::new(
            base,
            (&*published as *const usize) as usize,
            (&*manager_slot as *const usize) as usize,
            mock_provider_setter,
            mock_subscreen,
        )
        .with_postfx(PostFxHooks { stop: mock_stop, start: mock_start })
        .with_pause_menu_live(dynamic_pause_live)
        .with_focus_healer(noop_heal_focus)
        .with_cell_seeder(mock_seed_cell);

        assert!(unsafe { preview_dyn.set(p as usize, true) });
        assert!(preview_dyn.postfx_stopped.load(Ordering::Relaxed));
        assert_eq!(STOPS.with(Cell::get), 1);
        assert_eq!(STARTS.with(Cell::get), 0);

        PAUSE_LIVE.with(|b| b.set(false));
        assert_eq!(unsafe { preview_dyn.reset() }, Some(p as usize));
        assert!(!preview_dyn.postfx_stopped.load(Ordering::Relaxed));
        assert_eq!(STOPS.with(Cell::get), 1);
        assert_eq!(STARTS.with(Cell::get), 0);
    }
}

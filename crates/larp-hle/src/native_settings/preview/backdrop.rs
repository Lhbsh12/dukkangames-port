//! Stock calibration uses a synchronous visitor while the UI registry holds a reference to the instance.
use std::sync::Mutex;

use super::super::dev_override::{PROTECTED_CONTENT_AREA_ID, PROTECTED_SETTINGS_CONTAINER_ID};
use super::super::dump::{read_at, readable};
use super::{LoadedImage, verified};

pub(super) const INSTANCE: u32 = 0x2e95ba1e;
const ELEMENTS: [u32; 2] = [0x14f5fcdc, 0x013c74ac];
const MODE_OBSERVE: u8 = 0;
const MODE_SYNC_BACKDROP: u8 = 1;
const MODE_RESTORE_BACKDROP: u8 = 2;

/// Verified `FUN_1405934a0` path hash for `RECT_Background_Gradient` under `0x2e95ba1e`
/// (`MV_Settings_Host.PAN_Settings_Page_Host.SCRN_SettingsMenu.RECT_Background_Gradient`).
pub(super) const RECT_BACKGROUND_GRADIENT_ID: u32 = 0x914c_47bc;
/// Verified `FUN_1405934a0` path hash for `IMG_Background_Art` under `0x2e95ba1e`
/// (`MV_Settings_Host.PAN_Settings_Page_Host.SCRN_SettingsMenu.IMG_Background_Art`).
pub(super) const IMG_BACKGROUND_ART_ID: u32 = 0xd816_38a1;

/// Flattened fallback path hashes if `StateUIObjectStreamedSceneHost` omits `SCRN_SettingsMenu`.
const RECT_BACKGROUND_GRADIENT_FLAT_ID: u32 = 0x90f5_aa76;
const IMG_BACKGROUND_ART_FLAT_ID: u32 = 0x778e_70d2;

/// Case-sensitive `joaat_cs` leaf name hashes stored at `node + 0x134`.
pub(super) const RECT_BACKGROUND_GRADIENT_LEAF: u32 = 0x04a6_d7a6;
pub(super) const IMG_BACKGROUND_ART_LEAF: u32 = 0x9c08_f73e;

/// Flattened `SFZ_ContentArea` path hash (`MV_Settings_Host.PAN_Settings_Page_Host.SFZ_ContentArea`).
const PROTECTED_CONTENT_AREA_FLAT_ID: u32 = 0xc692_859f;
/// Protected leaf name hashes (`PAN_Settings_Page_Host`, `SFZ_ContentArea`) at `node + 0x134`.
const PROTECTED_SETTINGS_CONTAINER_LEAF: u32 = 0x2c20_291d;
const PROTECTED_CONTENT_AREA_LEAF: u32 = 0x8a59_6bb3;

/// Strictly verified default backdrop scrim/art paths hidden during Live Preview.
/// Never includes `PAN_Settings_Page_Host` (`0x14f5fcdc`) or `SFZ_ContentArea` (`0x04260720`).
pub(super) const DEFAULT_BACKDROP_HIDE_IDS: [u32; 2] = [
    RECT_BACKGROUND_GRADIENT_ID,
    IMG_BACKGROUND_ART_ID,
];

const MAX_MOVIE_VIEW_NODES: i32 = 65_536;

pub(super) const fn is_protected_backdrop_id(id: u32) -> bool {
    matches!(
        id,
        PROTECTED_SETTINGS_CONTAINER_ID
            | PROTECTED_CONTENT_AREA_ID
            | PROTECTED_CONTENT_AREA_FLAT_ID
    )
}

const fn is_protected_leaf_hash(leaf: u32) -> bool {
    matches!(
        leaf,
        PROTECTED_SETTINGS_CONTAINER_LEAF | PROTECTED_CONTENT_AREA_LEAF
    )
}

const _: () = {
    assert!(!is_protected_backdrop_id(RECT_BACKGROUND_GRADIENT_ID));
    assert!(!is_protected_backdrop_id(IMG_BACKGROUND_ART_ID));
    assert!(is_protected_backdrop_id(PROTECTED_SETTINGS_CONTAINER_ID));
    assert!(is_protected_backdrop_id(PROTECTED_CONTENT_AREA_ID));
};

const fn verified_scrim_fallback(id: u32) -> Option<(u32, u32)> {
    match id {
        RECT_BACKGROUND_GRADIENT_ID => {
            Some((RECT_BACKGROUND_GRADIENT_FLAT_ID, RECT_BACKGROUND_GRADIENT_LEAF))
        }
        IMG_BACKGROUND_ART_ID => Some((IMG_BACKGROUND_ART_FLAT_ID, IMG_BACKGROUND_ART_LEAF)),
        _ => None,
    }
}

/// Resolves the effective backdrop hide list from optional `LARP_DEV_UI_OVERRIDE` IDs.
///
/// When no non-protected runtime override IDs are configured, strictly targets
/// `DEFAULT_BACKDROP_HIDE_IDS` (`RECT_Background_Gradient`, `IMG_Background_Art`).
/// Protected UI roots (`PAN_Settings_Page_Host`, `SFZ_ContentArea`) are always stripped.
pub(super) fn effective_hide_ids(override_ids: &[u32]) -> Vec<u32> {
    let mut out = Vec::new();
    for &id in override_ids {
        if is_protected_backdrop_id(id) || out.contains(&id) {
            continue;
        }
        out.push(id);
    }
    if out.is_empty() {
        out.extend_from_slice(&DEFAULT_BACKDROP_HIDE_IDS);
    }
    out
}

pub(super) type Registry = unsafe extern "system" fn() -> usize;
pub(super) type Visit = unsafe extern "system" fn(usize, *mut Visitor);
pub(super) type Element = unsafe extern "system" fn(usize, *const [u32; 2]) -> usize;
pub(super) type SetVisible = unsafe extern "system" fn(usize, u8);

#[derive(Clone, Copy, Debug)]
struct HiddenNode {
    requested_id: u32,
    resolved_id: u32,
    leaf_hash: Option<u32>,
    node: usize,
    prior_visible: u8,
}

pub(super) struct Backdrop {
    registry: Registry,
    visit: Visit,
    element: Element,
    set_visible: Option<SetVisible>,
    allow_leaf_scan: bool,
    /// Saved node handles and captured original visibility while Live Preview is active.
    hidden_nodes: Mutex<Vec<HiddenNode>>,
}

#[repr(C, align(16))]
pub(super) struct Visitor {
    backdrop: *const Backdrop,
    hide_ids: *const u32,
    hide_len: usize,
    entering: bool,
    mode: u8,
    padding: [u8; 54],
    pub(super) call: unsafe extern "system" fn(&Visitor, usize) -> u8,
}
const _: () = assert!(std::mem::offset_of!(Visitor, call) == 0x50);

/// Fallback scan of `movie_view` node table (`+0x12e4` count, `+0x12e8` nodes, `+0x12f8` flags)
/// matching `FUN_1405934a0`'s linear scan, filtered by channel `INSTANCE` (`+0x80`) and
/// case-sensitive leaf hash (`+0x134`), while explicitly excluding protected UI roots.
unsafe fn scan_node_by_leaf(
    instance: usize,
    target_leaf: u32,
    expected_node: Option<usize>,
) -> Option<(u32, usize)> {
    if is_protected_leaf_hash(target_leaf) {
        return None;
    }
    let count = i32::from_le_bytes(read_at::<4>(instance, 0x12e4)?);
    if count <= 0 || count > MAX_MOVIE_VIEW_NODES {
        return None;
    }
    let count = count as usize;
    let nodes_ptr = usize::from_le_bytes(read_at::<8>(instance, 0x12e8)?);
    let flags_ptr = usize::from_le_bytes(read_at::<8>(instance, 0x12f8)?);
    let nodes_bytes = count.checked_mul(std::mem::size_of::<usize>())?;
    if nodes_ptr == 0
        || flags_ptr == 0
        || !readable(nodes_ptr, nodes_bytes)
        || !readable(flags_ptr, count)
    {
        return None;
    }
    for i in 0..count {
        let flag = unsafe { *((flags_ptr + i) as *const u8) };
        if flag & 4 != 0 {
            continue;
        }
        let node = unsafe { *((nodes_ptr + i * std::mem::size_of::<usize>()) as *const usize) };
        if node == 0 || expected_node.is_some_and(|want| node != want) {
            continue;
        }
        let Some(channel) = read_at::<4>(node, 0x80).map(u32::from_le_bytes) else {
            continue;
        };
        if channel != INSTANCE {
            continue;
        }
        let Some(leaf) = read_at::<4>(node, 0x134).map(u32::from_le_bytes) else {
            continue;
        };
        if leaf != target_leaf || is_protected_leaf_hash(leaf) {
            continue;
        }
        let Some(path_hash) = read_at::<4>(node, 0x84).map(u32::from_le_bytes) else {
            continue;
        };
        if is_protected_backdrop_id(path_hash) || !readable(node + 0x154, 1) {
            continue;
        }
        return Some((path_hash, node));
    }
    None
}

unsafe fn resolve_backdrop_node(
    b: &Backdrop,
    instance: usize,
    id: u32,
) -> Option<(u32, usize, Option<u32>)> {
    if is_protected_backdrop_id(id) {
        return None;
    }
    let node = unsafe { (b.element)(instance, &[INSTANCE, id]) };
    if node != 0 {
        let leaf = unsafe { *((node + 0x134) as *const u32) };
        if is_protected_leaf_hash(leaf) {
            tracing::warn!(
                element = format_args!("{id:#010x}"),
                leaf = format_args!("{leaf:#010x}"),
                node,
                "Live Preview backdrop: refusing to hide protected UI node"
            );
            return None;
        }
        return Some((id, node, verified_scrim_fallback(id).map(|(_, l)| l)));
    }
    let (flat_id, expected_leaf) = verified_scrim_fallback(id)?;
    let flat_node = unsafe { (b.element)(instance, &[INSTANCE, flat_id]) };
    if flat_node != 0 {
        let leaf = unsafe { *((flat_node + 0x134) as *const u32) };
        if !is_protected_leaf_hash(leaf) {
            tracing::info!(
                requested = format_args!("{id:#010x}"),
                resolved = format_args!("{flat_id:#010x}"),
                node = flat_node,
                "Live Preview backdrop matched flattened scrim path"
            );
            return Some((flat_id, flat_node, Some(expected_leaf)));
        }
    }
    if b.allow_leaf_scan {
        if let Some((path_hash, scanned_node)) =
            unsafe { scan_node_by_leaf(instance, expected_leaf, None) }
        {
            tracing::info!(
                requested = format_args!("{id:#010x}"),
                resolved = format_args!("{path_hash:#010x}"),
                leaf = format_args!("{expected_leaf:#010x}"),
                node = scanned_node,
                "Live Preview backdrop matched via movie_view leaf scan"
            );
            return Some((path_hash, scanned_node, Some(expected_leaf)));
        }
    }
    None
}

unsafe fn relocate_hidden_node(b: &Backdrop, instance: usize, entry: &HiddenNode) -> usize {
    let node = unsafe { (b.element)(instance, &[INSTANCE, entry.resolved_id]) };
    if node == entry.node && node != 0 {
        return node;
    }
    if b.allow_leaf_scan {
        if let Some(leaf) = entry.leaf_hash {
            if let Some((_, scanned)) =
                unsafe { scan_node_by_leaf(instance, leaf, Some(entry.node)) }
            {
                return scanned;
            }
        }
    }
    0
}

unsafe extern "system" fn visit_instance(v: &Visitor, instance: usize) -> u8 {
    if unsafe { *((instance + 0x14c) as *const u32) } != INSTANCE {
        return 0;
    }
    let b = unsafe { &*v.backdrop };
    match v.mode {
        MODE_OBSERVE => {
            for id in ELEMENTS {
                let node = unsafe { (b.element)(instance, &[INSTANCE, id]) };
                if node == 0 {
                    continue;
                }
                let visible = unsafe { *((node + 0x154) as *const u8) };
                tracing::info!(
                    instance,
                    element = id,
                    node,
                    visible,
                    entering = v.entering,
                    "Live Preview calibration node"
                );
            }
        }
        MODE_SYNC_BACKDROP => {
            let Some(set_visible) = b.set_visible else {
                return 1;
            };
            let wanted = if v.hide_ids.is_null() || v.hide_len == 0 {
                &[][..]
            } else {
                unsafe { std::slice::from_raw_parts(v.hide_ids, v.hide_len) }
            };
            let mut hidden = b.hidden_nodes.lock().unwrap_or_else(|e| e.into_inner());
            // Restore any node no longer listed in `wanted`.
            hidden.retain(|entry| {
                if wanted.contains(&entry.requested_id) || wanted.contains(&entry.resolved_id) {
                    return true;
                }
                let node = unsafe { relocate_hidden_node(b, instance, entry) };
                if node != 0 {
                    unsafe { set_visible(node, entry.prior_visible) };
                    tracing::info!(
                        requested = format_args!("{:#010x}", entry.requested_id),
                        resolved = format_args!("{:#010x}", entry.resolved_id),
                        node,
                        restored = entry.prior_visible,
                        "Live Preview backdrop restored"
                    );
                }
                false
            });
            // Hide newly requested scrim/art nodes (never `PAN_Settings_Page_Host` or `SFZ_ContentArea`).
            for &id in wanted {
                if is_protected_backdrop_id(id)
                    || hidden
                        .iter()
                        .any(|h| h.requested_id == id || h.resolved_id == id)
                {
                    continue;
                }
                let Some((resolved_id, node, leaf_hash)) =
                    (unsafe { resolve_backdrop_node(b, instance, id) })
                else {
                    tracing::debug!(
                        element = format_args!("{id:#010x}"),
                        "Live Preview backdrop node not found"
                    );
                    continue;
                };
                if hidden.iter().any(|h| h.node == node) {
                    continue;
                }
                let prior_visible = unsafe { *((node + 0x154) as *const u8) };
                hidden.push(HiddenNode {
                    requested_id: id,
                    resolved_id,
                    leaf_hash,
                    node,
                    prior_visible,
                });
                unsafe { set_visible(node, 0) };
                tracing::info!(
                    requested = format_args!("{id:#010x}"),
                    resolved = format_args!("{resolved_id:#010x}"),
                    node,
                    prior = prior_visible,
                    "Live Preview backdrop hidden"
                );
            }
        }
        MODE_RESTORE_BACKDROP => {
            let Some(set_visible) = b.set_visible else {
                return 1;
            };
            let mut hidden = b.hidden_nodes.lock().unwrap_or_else(|e| e.into_inner());
            for entry in hidden.drain(..) {
                let node = unsafe { relocate_hidden_node(b, instance, &entry) };
                if node != 0 {
                    unsafe { set_visible(node, entry.prior_visible) };
                    tracing::info!(
                        requested = format_args!("{:#010x}", entry.requested_id),
                        resolved = format_args!("{:#010x}", entry.resolved_id),
                        node,
                        restored = entry.prior_visible,
                        "Live Preview backdrop restored"
                    );
                }
            }
        }
        _ => {}
    }
    1
}

impl Backdrop {
    pub(super) fn resolve(image: &LoadedImage) -> Result<Self, String> {
        // Identify the two calibration nodes while the registry holds the instance alive.
        for wrapper in [0x2350cf0, 0x23511e0] {
            verified(
                image,
                wrapper,
                &[
                    0x56, 0x57, 0x53, 0x48, 0x81, 0xec, 0x90, 0, 0, 0, 0x89, 0xcb,
                ],
            )?;
        }
        for (rva, id) in [(0x2350d60, ELEMENTS[0]), (0x2351250, ELEMENTS[1])] {
            verified(
                image,
                rva,
                &[
                    0x56, 0x57, 0x48, 0x83, 0xec, 0x28, 0x8b, 0xba, 0x4c, 1, 0, 0,
                ],
            )?;
            verified(
                image,
                rva + 25,
                &[INSTANCE.to_le_bytes(), id.to_le_bytes()].concat(),
            )?;
        }
        let registry = verified(
            image,
            0x11407a0,
            &[0x48, 0x8b, 5, 0x51, 0x83, 0x3b, 6, 0xc3],
        )?;
        let visit = verified(
            image,
            0x2a812b0,
            &[
                0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53,
            ],
        )?;
        let element = verified(
            image,
            0x5934a0,
            &[
                0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x53,
            ],
        )?;
        let set_visible = match verified(
            image,
            0xb844a0,
            &[0x56, 0x48, 0x83, 0xec, 0x20, 0x38, 0x91, 0x54, 1, 0, 0],
        ) {
            Ok(addr) => Some(unsafe { std::mem::transmute::<usize, SetVisible>(addr) }),
            Err(why) => {
                tracing::warn!(%why, "Live Preview backdrop set_visible unavailable");
                None
            }
        };
        Ok(unsafe {
            Self {
                registry: std::mem::transmute::<usize, Registry>(registry),
                visit: std::mem::transmute::<usize, Visit>(visit),
                element: std::mem::transmute::<usize, Element>(element),
                set_visible,
                allow_leaf_scan: true,
                hidden_nodes: Mutex::new(Vec::new()),
            }
        })
    }

    #[cfg(test)]
    pub(super) fn from_hooks(
        registry: Registry,
        visit: Visit,
        element: Element,
        set_visible: Option<SetVisible>,
        allow_leaf_scan: bool,
    ) -> Self {
        Self {
            registry,
            visit,
            element,
            set_visible,
            allow_leaf_scan,
            hidden_nodes: Mutex::new(Vec::new()),
        }
    }

    pub(super) fn can_toggle(&self) -> bool {
        self.set_visible.is_some()
    }

    pub(super) fn has_hidden(&self) -> bool {
        !self
            .hidden_nodes
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_empty()
    }

    unsafe fn run_visitor(&self, mode: u8, entering: bool, hide_ids: &[u32]) {
        let registry = unsafe { (self.registry)() };
        if registry != 0 {
            let mut visitor = Visitor {
                backdrop: self,
                hide_ids: hide_ids.as_ptr(),
                hide_len: hide_ids.len(),
                entering,
                mode,
                padding: [0; 54],
                call: visit_instance,
            };
            unsafe { (self.visit)(registry, &mut visitor) };
        }
    }

    pub(super) unsafe fn observe(&self, entering: bool) {
        unsafe { self.run_visitor(MODE_OBSERVE, entering, &[]) };
    }

    pub(super) unsafe fn sync(&self, hide_ids: &[u32]) {
        if hide_ids.is_empty() && !self.has_hidden() {
            return;
        }
        unsafe { self.run_visitor(MODE_SYNC_BACKDROP, true, hide_ids) };
    }

    pub(super) unsafe fn restore(&self) {
        if !self.has_hidden() {
            return;
        }
        unsafe { self.run_visitor(MODE_RESTORE_BACKDROP, false, &[]) };
        // Clear any leftover entries if the Settings movie view was already torn down
        // before `restore()` ran, so stale node pointers never poison the next session.
        self.hidden_nodes
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CANDIDATE_A: u32 = 0xaaaa_1111;
    const CANDIDATE_B: u32 = 0xbbbb_2222;

    #[repr(C, align(16))]
    struct Scene {
        header: [u8; 0x14c],
        id: u32,
        first: [u32; 86],
        second: [u32; 86],
        content_area: [u32; 86],
        gradient: [u32; 86],
        art: [u32; 86],
        cand_a: [u32; 86],
        cand_b: [u32; 86],
    }

    impl Scene {
        fn new() -> Self {
            let mut s = Self {
                header: [0; 0x14c],
                id: INSTANCE,
                first: [0; 86],
                second: [0; 86],
                content_area: [0; 86],
                gradient: [0; 86],
                art: [0; 86],
                cand_a: [0; 86],
                cand_b: [0; 86],
            };
            s.first[32] = INSTANCE;
            s.first[33] = PROTECTED_SETTINGS_CONTAINER_ID;
            s.first[77] = PROTECTED_SETTINGS_CONTAINER_LEAF;
            s.content_area[32] = INSTANCE;
            s.content_area[33] = PROTECTED_CONTENT_AREA_ID;
            s.content_area[77] = PROTECTED_CONTENT_AREA_LEAF;
            s.gradient[32] = INSTANCE;
            s.gradient[33] = RECT_BACKGROUND_GRADIENT_ID;
            s.gradient[77] = RECT_BACKGROUND_GRADIENT_LEAF;
            s.art[32] = INSTANCE;
            s.art[33] = IMG_BACKGROUND_ART_ID;
            s.art[77] = IMG_BACKGROUND_ART_LEAF;
            s
        }
    }

    unsafe extern "system" fn registry() -> usize {
        0
    }
    unsafe extern "system" fn visit(_: usize, _: *mut Visitor) {}
    unsafe extern "system" fn element(instance: usize, key: *const [u32; 2]) -> usize {
        let s = unsafe { &mut *(instance as *mut Scene) };
        match unsafe { *key } {
            [INSTANCE, 0x14f5fcdc] => s.first.as_mut_ptr() as usize,
            [INSTANCE, 0x013c74ac] => s.second.as_mut_ptr() as usize,
            [INSTANCE, 0x04260720] => s.content_area.as_mut_ptr() as usize,
            [INSTANCE, RECT_BACKGROUND_GRADIENT_ID] => s.gradient.as_mut_ptr() as usize,
            [INSTANCE, IMG_BACKGROUND_ART_ID] => s.art.as_mut_ptr() as usize,
            [INSTANCE, CANDIDATE_A] => s.cand_a.as_mut_ptr() as usize,
            [INSTANCE, CANDIDATE_B] => s.cand_b.as_mut_ptr() as usize,
            _ => 0,
        }
    }
    unsafe extern "system" fn element_flattened(instance: usize, key: *const [u32; 2]) -> usize {
        let s = unsafe { &mut *(instance as *mut Scene) };
        match unsafe { *key } {
            [INSTANCE, RECT_BACKGROUND_GRADIENT_FLAT_ID] => s.gradient.as_mut_ptr() as usize,
            [INSTANCE, IMG_BACKGROUND_ART_FLAT_ID] => s.art.as_mut_ptr() as usize,
            _ => 0,
        }
    }
    unsafe extern "system" fn element_none(_: usize, _: *const [u32; 2]) -> usize {
        0
    }
    unsafe extern "system" fn setter(node: usize, visible: u8) {
        unsafe { *((node + 0x154) as *mut u8) = visible };
    }

    #[test]
    fn default_backdrop_hide_list_targets_verified_scrim_and_never_protected_nodes() {
        assert_eq!(
            DEFAULT_BACKDROP_HIDE_IDS,
            [RECT_BACKGROUND_GRADIENT_ID, IMG_BACKGROUND_ART_ID]
        );
        assert!(!DEFAULT_BACKDROP_HIDE_IDS.contains(&0x14f5_fcdc));
        assert!(!DEFAULT_BACKDROP_HIDE_IDS.contains(&0x0426_0720));
        assert!(is_protected_backdrop_id(0x14f5_fcdc));
        assert!(is_protected_backdrop_id(0x0426_0720));
        assert_eq!(
            effective_hide_ids(&[]),
            vec![RECT_BACKGROUND_GRADIENT_ID, IMG_BACKGROUND_ART_ID]
        );
        assert_eq!(
            effective_hide_ids(&[0x14f5_fcdc, 0x0426_0720]),
            vec![RECT_BACKGROUND_GRADIENT_ID, IMG_BACKGROUND_ART_ID]
        );
        assert_eq!(
            effective_hide_ids(&[0x14f5_fcdc, RECT_BACKGROUND_GRADIENT_ID, 0x0426_0720, CANDIDATE_A]),
            vec![RECT_BACKGROUND_GRADIENT_ID, CANDIDATE_A]
        );
    }

    #[test]
    fn preview_observations_preserve_both_calibration_nodes() {
        let b = Backdrop::from_hooks(registry, visit, element, Some(setter), false);
        let mut s = Scene::new();
        for before in [[1, 0], [0, 1], [1, 1], [0, 0]] {
            s.first[85] = before[0];
            s.second[85] = before[1];
            let mut v = Visitor {
                backdrop: &b,
                hide_ids: std::ptr::null(),
                hide_len: 0,
                entering: true,
                mode: MODE_OBSERVE,
                padding: [0; 54],
                call: visit_instance,
            };
            let instance = std::ptr::from_mut(&mut s) as usize;
            assert_eq!(unsafe { visit_instance(&v, instance) }, 1);
            assert_eq!([s.first[85], s.second[85]], before);
            v.entering = false;
            assert_eq!(unsafe { visit_instance(&v, instance) }, 1);
            assert_eq!([s.first[85], s.second[85]], before);
        }
    }

    #[test]
    fn verified_scrim_nodes_toggle_and_restore_original_visibility_while_preserving_protected() {
        let b = Backdrop::from_hooks(registry, visit, element, Some(setter), false);
        let mut s = Scene::new();
        let instance = std::ptr::from_mut(&mut s) as usize;

        for before in [[1, 1], [1, 0], [0, 1], [0, 0]] {
            s.first[85] = 1;
            s.content_area[85] = 1;
            s.gradient[85] = before[0];
            s.art[85] = before[1];

            // Even if protected IDs are injected alongside the verified scrim IDs, only scrim toggles.
            let ids = [
                PROTECTED_SETTINGS_CONTAINER_ID,
                PROTECTED_CONTENT_AREA_ID,
                RECT_BACKGROUND_GRADIENT_ID,
                IMG_BACKGROUND_ART_ID,
            ];
            let v_on = Visitor {
                backdrop: &b,
                hide_ids: ids.as_ptr(),
                hide_len: ids.len(),
                entering: true,
                mode: MODE_SYNC_BACKDROP,
                padding: [0; 54],
                call: visit_instance,
            };
            assert_eq!(unsafe { visit_instance(&v_on, instance) }, 1);
            assert_eq!(s.first[85], 1, "PAN_Settings_Page_Host must never hide");
            assert_eq!(s.content_area[85], 1, "SFZ_ContentArea must never hide");
            assert_eq!([s.gradient[85], s.art[85]], [0, 0]);

            // Second sync while active must be idempotent and preserve captured original visibility.
            assert_eq!(unsafe { visit_instance(&v_on, instance) }, 1);
            assert_eq!([s.gradient[85], s.art[85]], [0, 0]);

            let v_off = Visitor {
                backdrop: &b,
                hide_ids: std::ptr::null(),
                hide_len: 0,
                entering: false,
                mode: MODE_RESTORE_BACKDROP,
                padding: [0; 54],
                call: visit_instance,
            };
            assert_eq!(unsafe { visit_instance(&v_off, instance) }, 1);
            assert_eq!(s.first[85], 1);
            assert_eq!(s.content_area[85], 1);
            assert_eq!([s.gradient[85], s.art[85]], before);
            assert!(!b.has_hidden());
        }
    }

    #[test]
    fn candidate_backdrop_hides_swaps_restores_and_protects_settings_container() {
        let b = Backdrop::from_hooks(registry, visit, element, Some(setter), false);
        let mut s = Scene::new();
        s.first[85] = 1;
        s.content_area[85] = 1;
        s.cand_a[85] = 1;
        s.cand_b[85] = 1;
        let instance = std::ptr::from_mut(&mut s) as usize;

        // Request hiding protected nodes + candidate A: only candidate A hides.
        let ids1 = [PROTECTED_SETTINGS_CONTAINER_ID, PROTECTED_CONTENT_AREA_ID, CANDIDATE_A];
        let v1 = Visitor {
            backdrop: &b,
            hide_ids: ids1.as_ptr(),
            hide_len: ids1.len(),
            entering: true,
            mode: MODE_SYNC_BACKDROP,
            padding: [0; 54],
            call: visit_instance,
        };
        assert_eq!(unsafe { visit_instance(&v1, instance) }, 1);
        assert_eq!(s.first[85], 1, "protected Settings container must stay visible");
        assert_eq!(s.content_area[85], 1, "protected SFZ_ContentArea must stay visible");
        assert_eq!(s.cand_a[85], 0);
        assert_eq!(s.cand_b[85], 1);

        // Swap candidate A -> candidate B: A restores, B hides.
        let ids2 = [CANDIDATE_B];
        let v2 = Visitor {
            backdrop: &b,
            hide_ids: ids2.as_ptr(),
            hide_len: ids2.len(),
            entering: true,
            mode: MODE_SYNC_BACKDROP,
            padding: [0; 54],
            call: visit_instance,
        };
        assert_eq!(unsafe { visit_instance(&v2, instance) }, 1);
        assert_eq!(s.cand_a[85], 1);
        assert_eq!(s.cand_b[85], 0);

        // Restore all candidates on Live Preview OFF.
        let v3 = Visitor {
            backdrop: &b,
            hide_ids: std::ptr::null(),
            hide_len: 0,
            entering: false,
            mode: MODE_RESTORE_BACKDROP,
            padding: [0; 54],
            call: visit_instance,
        };
        assert_eq!(unsafe { visit_instance(&v3, instance) }, 1);
        assert_eq!(s.cand_a[85], 1);
        assert_eq!(s.cand_b[85], 1);
    }

    #[test]
    fn flattened_hash_and_leaf_scan_fallbacks_hide_and_restore_scrim_without_touching_protected() {
        // 1. Flattened path hashes via FUN_1405934a0 when SCRN_SettingsMenu is omitted.
        let b_flat = Backdrop::from_hooks(registry, visit, element_flattened, Some(setter), false);
        let mut s = Scene::new();
        s.gradient[85] = 1;
        s.art[85] = 1;
        let instance = std::ptr::from_mut(&mut s) as usize;
        let v_on = Visitor {
            backdrop: &b_flat,
            hide_ids: DEFAULT_BACKDROP_HIDE_IDS.as_ptr(),
            hide_len: DEFAULT_BACKDROP_HIDE_IDS.len(),
            entering: true,
            mode: MODE_SYNC_BACKDROP,
            padding: [0; 54],
            call: visit_instance,
        };
        assert_eq!(unsafe { visit_instance(&v_on, instance) }, 1);
        assert_eq!([s.gradient[85], s.art[85]], [0, 0]);
        let v_off = Visitor {
            backdrop: &b_flat,
            hide_ids: std::ptr::null(),
            hide_len: 0,
            entering: false,
            mode: MODE_RESTORE_BACKDROP,
            padding: [0; 54],
            call: visit_instance,
        };
        assert_eq!(unsafe { visit_instance(&v_off, instance) }, 1);
        assert_eq!([s.gradient[85], s.art[85]], [1, 1]);

        // 2. MovieView +0x12e8 leaf scan fallback when both primary & flattened hashes miss.
        let mut mv = vec![0u8; 0x1310];
        mv[0x14c..0x150].copy_from_slice(&INSTANCE.to_le_bytes());

        let mut protected_node = [0u32; 86];
        protected_node[32] = INSTANCE;
        protected_node[33] = PROTECTED_CONTENT_AREA_ID;
        protected_node[77] = PROTECTED_CONTENT_AREA_LEAF;
        protected_node[85] = 1;

        let mut dead_grad = [0u32; 86];
        dead_grad[32] = INSTANCE;
        dead_grad[33] = 0xdead_0001;
        dead_grad[77] = RECT_BACKGROUND_GRADIENT_LEAF;
        dead_grad[85] = 1;

        let mut live_grad = [0u32; 86];
        live_grad[32] = INSTANCE;
        live_grad[33] = 0x5555_0001;
        live_grad[77] = RECT_BACKGROUND_GRADIENT_LEAF;
        live_grad[85] = 1;

        let mut live_art = [0u32; 86];
        live_art[32] = INSTANCE;
        live_art[33] = 0x5555_0002;
        live_art[77] = IMG_BACKGROUND_ART_LEAF;
        live_art[85] = 1;

        let nodes = [
            protected_node.as_mut_ptr() as usize,
            dead_grad.as_mut_ptr() as usize,
            live_grad.as_mut_ptr() as usize,
            live_art.as_mut_ptr() as usize,
        ];
        let flags: [u8; 4] = [0, 4, 0, 0];
        mv[0x12e4..0x12e8].copy_from_slice(&(nodes.len() as i32).to_le_bytes());
        mv[0x12e8..0x12f0].copy_from_slice(&(nodes.as_ptr() as usize).to_le_bytes());
        mv[0x12f8..0x1300].copy_from_slice(&(flags.as_ptr() as usize).to_le_bytes());

        let b_scan = Backdrop::from_hooks(registry, visit, element_none, Some(setter), true);
        let mv_ptr = mv.as_mut_ptr() as usize;
        let v_scan_on = Visitor {
            backdrop: &b_scan,
            hide_ids: DEFAULT_BACKDROP_HIDE_IDS.as_ptr(),
            hide_len: DEFAULT_BACKDROP_HIDE_IDS.len(),
            entering: true,
            mode: MODE_SYNC_BACKDROP,
            padding: [0; 54],
            call: visit_instance,
        };
        assert_eq!(unsafe { visit_instance(&v_scan_on, mv_ptr) }, 1);
        assert_eq!(protected_node[85], 1, "protected SFZ_ContentArea must stay visible");
        assert_eq!(dead_grad[85], 1, "flagged-dead node (flag & 4 != 0) must be skipped");
        assert_eq!(live_grad[85], 0);
        assert_eq!(live_art[85], 0);

        let v_scan_off = Visitor {
            backdrop: &b_scan,
            hide_ids: std::ptr::null(),
            hide_len: 0,
            entering: false,
            mode: MODE_RESTORE_BACKDROP,
            padding: [0; 54],
            call: visit_instance,
        };
        assert_eq!(unsafe { visit_instance(&v_scan_off, mv_ptr) }, 1);
        assert_eq!(protected_node[85], 1);
        assert_eq!(dead_grad[85], 1);
        assert_eq!(live_grad[85], 1);
        assert_eq!(live_art[85], 1);
    }

    #[test]
    fn restore_clears_stale_entries_if_movie_view_already_closed() {
        let b = Backdrop::from_hooks(registry, visit, element, Some(setter), false);
        let mut s = Scene::new();
        s.gradient[85] = 1;
        s.art[85] = 1;
        let instance = std::ptr::from_mut(&mut s) as usize;
        let v_on = Visitor {
            backdrop: &b,
            hide_ids: DEFAULT_BACKDROP_HIDE_IDS.as_ptr(),
            hide_len: DEFAULT_BACKDROP_HIDE_IDS.len(),
            entering: true,
            mode: MODE_SYNC_BACKDROP,
            padding: [0; 54],
            call: visit_instance,
        };
        assert_eq!(unsafe { visit_instance(&v_on, instance) }, 1);
        assert!(b.has_hidden());

        // `registry()` returns 0 (movie view already destroyed): restore still drains stale state.
        unsafe { b.restore() };
        assert!(!b.has_hidden());
    }
}

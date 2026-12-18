
use std::cell::RefCell;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use larp_ingame_ui::settings::{Control, row_disabled_reason};
use larp_ingame_ui::{HostError, OverlayHost, SettingId, Settings, When};
use larp_loader::LoadedImage;

use super::catalog::{self, DISPLAY_TAB, GRAPHICS_TAB, Group, NativeRowId, NativeValue, ROWS};
use super::{dev_override, dump, install_detour, offsets, preview};
use crate::settings;

const GROUP_LIST: usize = 0x218;
const SETTING_COUNT_FIELD: usize = 0x228;
const BUILT_TAB: usize = 0x22c;
const GROUP_BYTES: usize = 0x20;
const GROUP_SUB_BASE: u32 = 0xf000_0000;
const INFO_REFRESH: usize = 0x1b8c;
const POOL_EXHAUSTED: u32 = 0x1fffe;
const MIN_ROW_BYTES: u32 = 0x80;

const ORDER: usize = 0x18;
const NAME: usize = 0x1c;
const DESC: usize = 0x20;
const TEMPLATE: usize = 0x34;
const STATE: usize = 0x38;
const ENABLED: usize = 0x39;
const LOCKED_BADGE: usize = 0x3a;
const MEMBER: usize = 0x40;
const DATA: usize = 0x50;
const EXTRA: usize = 0x58;
const COMMIT: usize = 0x60;
const FIELDS: usize = 0x68;
const FIELDS_END: usize = 0x80;

const STOCK_HDR_FIELDS: [usize; 4] = [0x470, 0x474, 0x484, 0x488];

const LEAF_LOCKED: u32 = 0x654f_7df1;
const LEAF_ENABLED: u32 = 0x769b_5cd3;
const LEAF_VALUE: u32 = 0xf4e5_3011;
const LEAF_INDEX: u32 = 0x3dbc_f2f4;
const LEAF_RANGE: u32 = 0x3790_f4f2;
const LEAF_NAME: u32 = 0xacec_22be;
const NAME_INTERFACE: usize = 8;
const NAME_VTABLE: usize = 0x061c_5df0;
const LEAF_DISPLAY: u32 = 0x8add_e3cc;

const ENABLED_STATE: u8 = 0;
const DISABLED_STATE: u8 = 1;
const HIDDEN_STATE: u8 = 2;
const UNSET: u8 = u8::MAX;
const VISIT_LIMIT: i32 = 256;
const DEDUPE_BUILD_WINDOW: Duration = Duration::from_millis(900);

static NATIVES: OnceLock<Natives> = OnceLock::new();
static VTABLES: OnceLock<Vtables> = OnceLock::new();
static ORIGINAL_DESCRIPTION: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_BUILD: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_APPLY: AtomicUsize = AtomicUsize::new(0);
static BOOT: [AtomicU8; ROWS.len()] = [const { AtomicU8::new(UNSET) }; ROWS.len()];
static RR_BODY: [AtomicBool; ROWS.len()] = [const { AtomicBool::new(false) }; ROWS.len()];
static RESTART: [AtomicBool; ROWS.len()] = [const { AtomicBool::new(false) }; ROWS.len()];
static CACHED_DONORS: Mutex<Vec<(usize, Donor)>> = Mutex::new(Vec::new());
static BUILD_DEDUPE: Mutex<BuildDedupe> = Mutex::new(BuildDedupe::new());
static STAGED_RESET: Mutex<Option<StagedReset>> = Mutex::new(None);

thread_local! {
    static REPUBLISHING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static PASS_SNAPSHOT: RefCell<Option<Option<Settings>>> = const { RefCell::new(None) };
}

struct SnapshotGuard(Option<Option<Settings>>);

impl Drop for SnapshotGuard {
    fn drop(&mut self) {
        PASS_SNAPSHOT.with(|slot| *slot.borrow_mut() = self.0.take());
    }
}

fn enter_pass_snapshot(snapshot: Option<Settings>) -> SnapshotGuard {
    let prev = PASS_SNAPSHOT.with(|slot| slot.borrow_mut().replace(snapshot));
    SnapshotGuard(prev)
}

fn live_snapshot() -> Option<Settings> {
    PASS_SNAPSHOT.with(|slot| {
        if let Some(cached) = slot.borrow().as_ref() {
            cached.clone()
        } else {
            Live.snapshot()
        }
    })
}

fn cached_donor(rows: usize) -> Option<Donor> {
    CACHED_DONORS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .rev()
        .find_map(|&(addr, donor)| (addr == rows).then_some(donor))
}

fn remember_donor(rows: usize, donor: Donor) {
    let mut donors = CACHED_DONORS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(slot) = donors.iter_mut().find(|(addr, _)| *addr == rows) {
        slot.1 = donor;
    } else {
        if donors.len() >= 16 {
            donors.remove(0);
        }
        donors.push((rows, donor));
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct BuildDedupe {
    last_rows: usize,
    last_tab: u32,
    last_at: Option<Instant>,
    dirty: bool,
}

impl BuildDedupe {
    pub(super) const fn new() -> Self {
        Self {
            last_rows: 0,
            last_tab: 0,
            last_at: None,
            dirty: true,
        }
    }

    pub(super) fn mark_dirty(&mut self) {
        self.dirty = true;
    }

    pub(super) fn should_skip(
        &mut self,
        rows: usize,
        tab_id: u32,
        built_tab: u32,
        group_count: u32,
        now: Instant,
        enabled: bool,
    ) -> bool {
        if enabled
            && !self.dirty
            && tab_id != 0
            && self.last_rows == rows
            && self.last_tab == tab_id
            && built_tab == tab_id
            && group_count > 0
            && self
                .last_at
                .is_some_and(|at| now.saturating_duration_since(at) < DEDUPE_BUILD_WINDOW)
        {
            return true;
        }
        if tab_id == 0 {
            self.dirty = true;
        } else {
            self.last_rows = rows;
            self.last_tab = tab_id;
            self.last_at = Some(now);
            self.dirty = false;
        }
        false
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct StagedReset {
    pub provider: usize,
    pub index: usize,
    pub focused_item: i32,
    pub built_tab: u32,
    pub deadline: Instant,
}

pub(super) fn is_reset_debounced(index: usize, backend: &impl Backend) -> bool {
    match ROWS[index].id {
        NativeRowId::GraphicsPreset => true,
        NativeRowId::Setting(id) => {
            matches!(
                id,
                SettingId::RrMode
                    | SettingId::Upscaler
                    | SettingId::UpscaleQuality
                    | SettingId::DlssPreset
                    | SettingId::RayReconstruction
            ) || backend.timing(id) == When::Reset
        }
        NativeRowId::LivePreview => false,
    }
}

unsafe fn read_focused_item(provider: *const u8) -> i32 {
    unsafe { read::<i32>(provider, offsets::FOCUSED_ITEM_INDEX) }
}

unsafe fn read_built_tab(provider: *const u8) -> u32 {
    unsafe { read::<u32>(provider.add(dump::ROWS_PROVIDER), BUILT_TAB) }
}

pub(super) fn mark_build_dirty() {
    BUILD_DEDUPE.lock().unwrap_or_else(|e| e.into_inner()).mark_dirty();
}

pub(super) fn on_settings_close() {
    CACHED_DONORS.lock().unwrap_or_else(|e| e.into_inner()).clear();
    mark_build_dirty();
}

#[cfg(test)]
pub(super) fn clear_cached_state_for(rows: usize) {
    CACHED_DONORS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .retain(|&(addr, _)| addr != rows);
    let mut dedupe = BUILD_DEDUPE.lock().unwrap_or_else(|e| e.into_inner());
    if dedupe.last_rows == rows {
        dedupe.mark_dirty();
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Class {
    Bool,
    Float,
    Choice,
}

impl Class {
    const ALL: [Self; 3] = [Self::Bool, Self::Float, Self::Choice];

    const fn of(control: Control) -> Self {
        match control {
            Control::Toggle => Self::Bool,
            Control::Slider => Self::Float,
            Control::Choice => Self::Choice,
        }
    }

    const fn native(self) -> NativeClass {
        match self {
            Self::Bool => NativeClass {
                primary: 0x061c_ae80,
                commit: 0x061c_aed0,
                commit_slots: 2,
                commit_entry: 0x023a_3910,
                template: 0x21fd_55a2,
                extra: 0x471b_54f1,
            },
            Self::Float => NativeClass {
                primary: 0x061c_ae20,
                commit: 0x061c_ae70,
                commit_slots: 2,
                commit_entry: 0x023a_3c40,
                template: 0x80f3_187a,
                extra: 0,
            },
            Self::Choice => NativeClass {
                primary: 0x061c_60a0,
                commit: 0x061c_60f0,
                commit_slots: 5,
                commit_entry: 0x023a_50a0,
                template: 0xcfc5_4ad4,
                extra: 0,
            },
        }
    }

    const fn index(self) -> usize {
        self as usize
    }
}

struct NativeClass {
    primary: usize,
    commit: usize,
    commit_slots: usize,
    commit_entry: usize,
    template: u32,
    extra: u32,
}

const PRIMARY_SLOTS: usize = 10;
const COMMIT_SLOTS: usize = 5;
const ROW_DESTRUCTOR: usize = 0x0239_f170;
const SIMPLE_DONORS: [usize; 4] = [0x061c_ae80, 0x061c_ad60, 0x061c_ae20, 0x061c_60a0];

pub(super) struct Vtables {
    primary: [[usize; PRIMARY_SLOTS]; 3],
    commit: [[usize; COMMIT_SLOTS]; 3],
    sources: [(usize, usize); 3],
    choice_name: [usize; 5],
}

impl Vtables {
    fn primary(&self, class: Class) -> usize {
        self.primary[class.index()].as_ptr() as usize
    }

    fn commit(&self, class: Class) -> usize {
        self.commit[class.index()].as_ptr() as usize
    }

    fn source(&self, address: usize) -> Option<usize> {
        if address == self.choice_name.as_ptr() as usize {
            return Some(NAME_VTABLE);
        }
        Class::ALL.into_iter().find_map(|class| {
            let (primary, commit) = self.sources[class.index()];
            if address == self.primary(class) {
                Some(primary)
            } else if address == self.commit(class) {
                Some(commit)
            } else {
                None
            }
        })
    }
}

#[derive(Clone, Copy)]
pub(super) struct Natives {
    factory: unsafe extern "system" fn(*const Donor) -> *mut u8,
    group_for: unsafe extern "system" fn(*mut u8, *const [u32; 2]) -> *mut u8,
    grow_items: unsafe extern "system" fn(*mut u8, u32),
    group_visible: unsafe extern "system" fn(*mut u8) -> i32,
    publish_total: unsafe extern "system" fn(*mut u8, u32),
    publish_setting_count: unsafe extern "system" fn(*mut u8, u32, u32),
    publish_u8: unsafe extern "system" fn(*mut u8, u8, *mut c_void, u32),
    publish_u32: unsafe extern "system" fn(*mut u8, u32, *mut c_void, u32),
    publish_f32: unsafe extern "system" fn(*mut u8, f32, *mut c_void, u32),
    post_change: unsafe extern "system" fn(*const c_void),
    refresh: unsafe extern "system" fn(*mut u8),
    visit: unsafe extern "system" fn(*mut u8, i32, *const Visitor),
    pool: *const *const u64,
    donors: [usize; SIMPLE_DONORS.len()],
    vtables: &'static Vtables,
}

unsafe impl Send for Natives {}
unsafe impl Sync for Natives {}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Donor {
    member: usize,
    sub: usize,
    data: usize,
}

#[repr(C)]
pub(super) struct Visitor {
    context: *mut c_void,
    call: unsafe extern "system" fn(*mut c_void, *mut u8, *mut c_void),
    copy: unsafe extern "system" fn(),
    drop: unsafe extern "system" fn(),
}

unsafe extern "system" fn visitor_idle() {}

struct Visit<'a> {
    reached: bool,
    row: &'a mut dyn FnMut(*mut u8, *mut c_void),
}

unsafe extern "system" fn visit_row(context: *mut c_void, row: *mut u8, path: *mut c_void) {
    let visit = unsafe { &mut *context.cast::<Visit>() };
    visit.reached = true;
    (visit.row)(row, path);
}

pub(crate) trait Backend {
    fn commit(&mut self, id: SettingId, choice: u8) -> Result<When, HostError>;
    fn current(&self, id: SettingId) -> Option<u8>;
    fn fixed(&self, id: SettingId) -> bool;
    fn snapshot(&self) -> Option<Settings>;
    fn timing(&self, id: SettingId) -> When;
    fn preset(&self) -> Option<u8>;
    fn commit_preset(&mut self, choice: u8) -> Result<When, HostError>;
}

struct Live;

impl Backend for Live {
    fn commit(&mut self, id: SettingId, choice: u8) -> Result<When, HostError> {
        settings::commit_native_setting(id, choice)
    }

    fn current(&self, id: SettingId) -> Option<u8> {
        settings::OverlaySettings.current(id)
    }

    fn fixed(&self, id: SettingId) -> bool {
        settings::OverlaySettings.fixed(id)
    }

    fn snapshot(&self) -> Option<Settings> {
        settings::OverlaySettings.snapshot()
    }

    fn timing(&self, id: SettingId) -> When {
        settings::OverlaySettings.timing(id)
    }

    fn preset(&self) -> Option<u8> {
        settings::native_preset()
    }

    fn commit_preset(&mut self, choice: u8) -> Result<When, HostError> {
        settings::commit_native_preset(choice)
    }
}

unsafe fn read<T: Copy>(base: *const u8, offset: usize) -> T {
    unsafe { base.add(offset).cast::<T>().read_unaligned() }
}

unsafe fn write<T>(base: *mut u8, offset: usize, value: T) {
    unsafe { base.add(offset).cast::<T>().write_unaligned(value) }
}

pub(super) unsafe fn pool_ready(pool: *const *const u64) -> bool {
    let pool = unsafe { pool.read() };
    if pool.is_null() {
        return false;
    }
    unsafe {
        let base = pool.read();
        let stride = pool.add(1).read() as u32;
        let head = pool.add(4).read() as u32;
        base != 0 && stride >= MIN_ROW_BYTES && head != POOL_EXHAUSTED
    }
}

unsafe fn groups(rows: *mut u8) -> impl Iterator<Item = *mut u8> {
    let (count, items): (u32, usize) = unsafe { (read(rows, GROUP_LIST + 4), read(rows, GROUP_LIST + 8)) };
    let count = if items == 0 { 0 } else { count as usize };
    (0..count).map(move |index| (items + index * GROUP_BYTES) as *mut u8)
}

unsafe fn group_rows(group: *mut u8) -> impl Iterator<Item = *mut u8> {
    let (count, items): (u32, usize) = unsafe { (read(group, 4), read(group, 8)) };
    let count = if items == 0 { 0 } else { count as usize };
    (0..count).map(move |index| unsafe { read::<*mut u8>(items as *const u8, index * 8) })
}

pub(super) unsafe fn harvest(rows: *mut u8, donors: &[usize]) -> Option<Donor> {
    unsafe {
        groups(rows)
            .flat_map(|group| group_rows(group))
            .filter(|row| !row.is_null())
            .find_map(|row| {
                let vtable: usize = read(row, 0);
                let donor = Donor {
                    member: read(row, MEMBER),
                    sub: read(row, MEMBER + 8),
                    data: read(row, DATA),
                };
                (donors.contains(&vtable) && donor.data != 0 && (donor.member != 0 || donor.sub != 0))
                    .then_some(donor)
            })
    }
}

pub(super) unsafe fn totals(rows: *mut u8) -> (u32, u32) {
    let mut items = 0;
    let mut settings = 0;
    for group in unsafe { groups(rows) } {
        let shown = unsafe { group_rows(group) }
            .filter(|row| !row.is_null() && unsafe { read::<u8>(*row, STATE) } != HIDDEN_STATE)
            .count() as u32;
        if shown != 0 {
            items += 2 + shown;
            settings += shown;
        }
    }
    (items, settings)
}

fn published_total(items: u32) -> u32 {
    items.wrapping_sub(1).wrapping_add(u32::from(items < 2))
}

fn row_of(row: *const u8) -> Option<usize> {
    catalog::cell_index(unsafe { read::<*const c_void>(row, DATA) })
}

fn row_state(index: usize, backend: &impl Backend, snapshot: Option<&Settings>) -> u8 {
    let id = match ROWS[index].id {
        NativeRowId::LivePreview => return ENABLED_STATE,
        NativeRowId::GraphicsPreset if backend.preset().is_some() => return ENABLED_STATE,
        NativeRowId::GraphicsPreset => return DISABLED_STATE,
        NativeRowId::Setting(id) => id,
    };
    let fixed = backend.fixed(id);
    let rr_locked = !fixed && ROWS[index].rr_body().is_some()
        && snapshot.is_some_and(|s| larp_ingame_ui::settings::rr_controls(s, id));
    RR_BODY[index].store(rr_locked, Ordering::Relaxed);
    let reason = snapshot.and_then(|settings| row_disabled_reason(settings, id));
    if fixed || reason.is_some() {
        DISABLED_STATE
    } else {
        ENABLED_STATE
    }
}

fn description(index: usize) -> u32 {
    let row = &ROWS[index];
    if RR_BODY[index].load(Ordering::Relaxed) && let Some((key, _)) = row.rr_body()
    {
        return key;
    }
    if row.id != NativeRowId::LivePreview && RESTART[index].load(Ordering::Relaxed) {
        row.restart_key()
    } else {
        row.description_key()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Published {
    U8(u8),
    U32(u32),
    F32(f32),
}

unsafe fn published_fields(index: usize, state: u8) -> [Option<(usize, u32, Published)>; 5] {
    let entry = &ROWS[index];
    let mut fields = [None; 5];
    fields[0] = Some((LOCKED_BADGE, LEAF_LOCKED, Published::U8(u8::from(state == DISABLED_STATE))));
    fields[1] = Some((ENABLED, LEAF_ENABLED, Published::U8(u8::from(state != DISABLED_STATE))));
    match unsafe { catalog::native_value(index) } {
        NativeValue::Bool(value) => {
            fields[2] = Some((FIELDS, LEAF_VALUE, Published::U8(value)));
            fields[3] = Some((FIELDS + 4, LEAF_INDEX, Published::U8(u8::from(value != 0))));
            fields[4] = Some((FIELDS + 5, LEAF_RANGE, Published::U8(1)));
        }
        NativeValue::Float(value) => {
            let (min, max, _) = entry.float_range().unwrap_or((value, value, 1.0));
            fields[2] = Some((FIELDS, LEAF_VALUE, Published::F32(value)));
            fields[3] = Some((FIELDS + 0x10, LEAF_INDEX, Published::F32(value - min)));
            fields[4] = Some((FIELDS + 0x14, LEAF_RANGE, Published::F32(max.max(value) - min)));
        }
        NativeValue::Index(value) => {
            fields[2] = Some((FIELDS, LEAF_DISPLAY, Published::U32(entry.option_key(value))));
            fields[3] = Some((FIELDS + 4, LEAF_VALUE, Published::U32(value)));
            fields[4] = Some((NAME, LEAF_NAME, Published::U32(entry.choice_name_key(value))));
        }
    }
    fields
}

unsafe fn write_layout(row: *mut u8, index: usize, state: u8) {
    let entry = &ROWS[index];
    unsafe {
        write(row, DESC, description(index));
        write(row, STATE, state);
        match catalog::native_value(index) {
            NativeValue::Bool(_) => {
                write(row, FIELDS + 1, 0u8);
                write(row, FIELDS + 2, 1u8);
                write(row, FIELDS + 3, 1u8);
            }
            NativeValue::Float(value) => {
                let (min, max, step) = entry.float_range().unwrap_or((value, value, 1.0));
                write(row, FIELDS + 4, min);
                write(row, FIELDS + 8, max);
                write(row, FIELDS + 0xc, step);
            }
            NativeValue::Index(_) => {
                write(row, FIELDS + 8, 0u32);
                write(row, FIELDS + 0xc, entry.option_count().saturating_sub(1));
                write(row, FIELDS + 0x10, 1u32);
            }
        }
    }
}

unsafe fn sync(row: *mut u8, index: usize, state: u8) {
    unsafe {
        write_layout(row, index, state);
        for (offset, _, value) in published_fields(index, state).into_iter().flatten() {
            match value {
                Published::U8(value) => write(row, offset, value),
                Published::U32(value) => write(row, offset, value),
                Published::F32(value) => write(row, offset, value),
            }
        }
    }
}

unsafe fn publish(natives: &Natives, row: *mut u8, index: usize, state: u8, context: *mut c_void) {
    unsafe {
        write_layout(row, index, state);
        for (offset, leaf, value) in published_fields(index, state).into_iter().flatten() {
            let field = row.add(offset);
            match value {
                Published::U8(value) => (natives.publish_u8)(field, value, context, leaf),
                Published::U32(value) => (natives.publish_u32)(field, value, context, leaf),
                Published::F32(value) => (natives.publish_f32)(field, value, context, leaf),
            }
        }
    }
}

unsafe fn take_edit(row: *const u8, index: usize) -> Option<()> {
    unsafe {
        let edited = match catalog::native_value(index) {
            NativeValue::Bool(_) => NativeValue::Bool(read(row, FIELDS)),
            NativeValue::Float(_) => NativeValue::Float(read(row, FIELDS)),
            NativeValue::Index(_) => NativeValue::Index(read(row, FIELDS + 4)),
        };
        catalog::store_native(index, edited)
    }
}

unsafe extern "system" fn row_init(row: *mut u8) {
    if let Some(index) = row_of(row) {
        let state = unsafe { read::<u8>(row, STATE) };
        unsafe { sync(row, index, state) };
    }
}

// The focused panel asks IID 58e5e37f for the plain name. List bindings read row+1c.
unsafe extern "system" fn choice_panel_name(interface: *const u8, out: *mut u32) -> *mut u32 {
    let row = unsafe { interface.sub(NAME_INTERFACE) };
    let key = row_of(row).map_or_else(|| unsafe { read(row, NAME) }, |index| ROWS[index].label_key());
    unsafe { out.write(key) };
    out
}

unsafe extern "system" fn row_condition(row: *mut u8) -> u8 {
    let Some(index) = row_of(row) else {
        return 0;
    };
    if REPUBLISHING.get() {
        return u8::from(unsafe { read::<u8>(row, STATE) } != HIDDEN_STATE);
    }
    let snap = live_snapshot();
    let state = row_state(index, &Live, snap.as_ref());
    unsafe { write(row, STATE, state) };
    u8::from(state != HIDDEN_STATE)
}

unsafe extern "system" fn row_publish(row: *mut u8, context: *mut c_void) {
    let (Some(natives), Some(index)) = (NATIVES.get(), row_of(row)) else {
        return;
    };
    let snap = live_snapshot();
    let state = row_state(index, &Live, snap.as_ref());
    unsafe { publish(natives, row, index, state, context) };
}

unsafe extern "system" fn row_commit(commit: *mut u8) {
    let row = unsafe { commit.sub(COMMIT) };
    let (Some(natives), Some(index)) = (NATIVES.get(), row_of(row)) else {
        return;
    };
    unsafe { post_edit(row, index, natives.post_change) };
}

unsafe fn post_edit(row: *mut u8, index: usize, post: unsafe extern "system" fn(*const c_void)) {
    if unsafe { take_edit(row, index) }.is_none() {
        tracing::warn!(id = ?ROWS[index].id, "native settings: edited value refused");
        return;
    }
    unsafe { post(catalog::cell_address(index)) };
}

fn record_boot(index: usize, choice: u8) {
    let _ = BOOT[index].compare_exchange(UNSET, choice, Ordering::Relaxed, Ordering::Relaxed);
}

fn mark_restart(index: usize, when: When, choice: Option<u8>) {
    let boot = BOOT[index].load(Ordering::Relaxed);
    let pending = when == When::Start && choice.is_some_and(|choice| boot != UNSET && choice != boot);
    RESTART[index].store(pending, Ordering::Relaxed);
}

unsafe fn build_row(natives: &Natives, donor: &Donor, index: usize, order: u32) -> Option<*mut u8> {
    if !unsafe { pool_ready(natives.pool) } {
        tracing::warn!("native settings: row pool exhausted, remaining rows skipped");
        return None;
    }
    let row = unsafe { (natives.factory)(donor) };
    if row.is_null() {
        return None;
    }
    let entry = &ROWS[index];
    let class = Class::of(entry.control());
    let native = class.native();
    unsafe {
        write(row, 0, natives.vtables.primary(class));
        if class == Class::Choice {
            write(row, NAME_INTERFACE, natives.vtables.choice_name.as_ptr());
        }
        write(row, COMMIT, natives.vtables.commit(class));
        write(row, ORDER, order);
        write(row, NAME, entry.label_key());
        write(row, DESC, entry.description_key());
        for offset in (0x24..TEMPLATE).step_by(4) {
            write(row, offset, 0u32);
        }
        write(row, TEMPLATE, native.template);
        write(row, STATE, ENABLED_STATE);
        write(row, ENABLED, 1u8);
        write(row, LOCKED_BADGE, 0u8);
        write(row, DATA, catalog::cell_address(index));
        write(row, EXTRA, native.extra);
        write(row, EXTRA + 4, 0u32);
        for offset in (FIELDS..FIELDS_END).step_by(4) {
            write(row, offset, 0u32);
        }
        let vtable = natives.vtables.primary[class.index()];
        std::mem::transmute::<usize, unsafe extern "system" fn(*mut u8)>(vtable[7])(row);
        std::mem::transmute::<usize, unsafe extern "system" fn(*mut u8) -> u8>(vtable[8])(row);
    }
    Some(row)
}

unsafe fn free_row(row: *mut u8) {
    unsafe {
        let vtable: *const usize = read(row, 0);
        std::mem::transmute::<usize, unsafe extern "system" fn(*mut u8, u32)>(vtable.read())(row, 1);
    }
}

pub(super) unsafe fn push(natives: &Natives, group: *mut u8, row: *mut u8) -> bool {
    unsafe {
        let count: u32 = read(group, 4);
        if count == read::<u32>(group, 0) {
            (natives.grow_items)(group, count + if count > 1 { count >> 1 } else { 1 });
        }
        let items: *mut *mut u8 = read(group, 8);
        if items.is_null() || read::<u32>(group, 0) <= count {
            free_row(row);
            return false;
        }
        items.add(count as usize).write(row);
        write(group, 4, count + 1);
    }
    true
}

fn stock_hdr_fields(rows: *mut u8) -> Option<[usize; 4]> {
    let block = (rows as usize).checked_sub(dump::ROWS_PROVIDER)?.checked_add(dump::SETTINGS_BLOCK)?;
    let mut fields = [0; 4];
    for (field, offset) in fields.iter_mut().zip(STOCK_HDR_FIELDS) {
        *field = block.checked_add(offset)?;
    }
    Some(fields)
}

pub(super) unsafe fn strip_stock_hdr(natives: &Natives, rows: *mut u8) -> u32 {
    let Some(fields) = stock_hdr_fields(rows) else {
        return 0;
    };
    let mut removed = 0;
    for group in unsafe { groups(rows) } {
        let (count, items): (u32, *mut *mut u8) = unsafe { (read(group, 4), read(group, 8)) };
        if items.is_null() {
            continue;
        }
        let mut kept = 0;
        for index in 0..count as usize {
            let row = unsafe { items.add(index).read() };
            if !row.is_null() && fields.contains(&unsafe { read::<usize>(row, DATA) }) {
                unsafe { free_row(row) };
                removed += 1;
            } else {
                unsafe { items.add(kept).write(row) };
                kept += 1;
            }
        }
        if kept == count as usize {
            continue;
        }
        unsafe {
            for index in kept..count as usize {
                items.add(index).write(std::ptr::null_mut());
            }
            write(group, 4, kept as u32);
            (natives.group_visible)(group);
        }
    }
    removed
}

pub(super) unsafe fn append(natives: &Natives, rows: *mut u8, tab: u32, donor: &Donor, backend: &impl Backend, preview: Option<&preview::Preview>) -> u32 {
    let mut added = 0;
    for (number, group) in Group::ALL.into_iter().enumerate() {
        if group.tab() != tab {
            continue;
        }
        let key = [group.text_key(), GROUP_SUB_BASE + number as u32];
        let slot = unsafe { (natives.group_for)(rows, &key) };
        if slot.is_null() {
            continue;
        }
        let entries = ROWS.iter().enumerate().filter(|(_, row)| row.in_group(group, preview.is_some()));
        for (order, (index, entry)) in entries.enumerate() {
            let choice = match entry.id {
                NativeRowId::LivePreview => preview.map(|preview| u8::from(preview.active())),
                NativeRowId::GraphicsPreset => Some(backend.preset().unwrap_or(0)),
                NativeRowId::Setting(id) => backend.current(id),
            };
            let Some(choice) = choice else {
                tracing::debug!(id = ?entry.id, "native settings: unset row left out");
                continue;
            };
            if unsafe { catalog::seed(index, choice) }.is_none() {
                continue;
            }
            if matches!(entry.id, NativeRowId::Setting(_)) {
                record_boot(index, choice);
            }
            let Some(row) = (unsafe { build_row(natives, donor, index, order as u32) }) else {
                break;
            };
            added += u32::from(unsafe { push(natives, slot, row) });
        }
        unsafe { (natives.group_visible)(slot) };
    }
    let (items, settings) = unsafe { totals(rows) };
    unsafe {
        (natives.publish_total)(rows, published_total(items));
        (natives.publish_setting_count)(rows.add(SETTING_COUNT_FIELD), settings, 0);
    }
    added
}

pub(super) unsafe fn build(
    natives: &Natives,
    rows: *mut u8,
    tab: *mut i32,
    backend: &impl Backend,
    preview: Option<&preview::Preview>,
    original: impl Fn(*mut u8, *mut i32),
) {
    if tab.is_null() {
        original(rows, tab);
        return;
    }
    let id = unsafe { tab.read() } as u32;
    // When a donor was already harvested for this `rows` provider, skip the throwaway
    // stock Graphics build-then-clear pass and clear previous rows directly.
    if id == GRAPHICS_TAB {
        if let Some(donor) = cached_donor(rows as usize) {
            if unsafe { pool_ready(natives.pool) } {
                let mut cleared = 0;
                original(rows, &mut cleared);
                unsafe { write(rows, BUILT_TAB, GRAPHICS_TAB) };
                let added = unsafe { append(natives, rows, id, &donor, backend, preview) };
                tracing::info!(tab = id, added, cached_donor = true, "native settings: rows added");
                return;
            }
        }
    }
    original(rows, tab);
    if !Group::ALL.iter().any(|group| group.tab() == id) {
        return;
    }
    let Some(donor) = (unsafe { harvest(rows, &natives.donors) }) else {
        tracing::warn!(tab = id, "native settings: no plain stock row to build from, tab left stock");
        return;
    };
    remember_donor(rows as usize, donor);
    if !unsafe { pool_ready(natives.pool) } {
        tracing::warn!(tab = id, "native settings: row pool exhausted, tab left stock");
        return;
    }
    if id == GRAPHICS_TAB {
        let mut cleared = 0;
        original(rows, &mut cleared);
        unsafe { write(rows, BUILT_TAB, GRAPHICS_TAB) };
    }
    if id == DISPLAY_TAB {
        let removed = unsafe { strip_stock_hdr(natives, rows) };
        tracing::debug!(removed, "native settings: stock HDR rows replaced");
    }
    let added = unsafe { append(natives, rows, id, &donor, backend, preview) };
    tracing::info!(tab = id, added, cached_donor = false, "native settings: rows added");
}

unsafe fn reseed(index: usize, backend: &impl Backend) {
    let current = match ROWS[index].id {
        NativeRowId::LivePreview => return,
        NativeRowId::GraphicsPreset => Some(backend.preset().unwrap_or(0)),
        NativeRowId::Setting(id) => {
            let current = backend.current(id);
            mark_restart(index, backend.timing(id), current);
            current
        }
    };
    if let Some(current) = current {
        let _ = unsafe { catalog::seed(index, current) };
    }
}

unsafe fn republish(natives: &Natives, provider: *mut u8, backend: &impl Backend, edited: Option<usize>) {
    let snapshot = backend.snapshot();
    let mut row = |row: *mut u8, path: *mut c_void| {
        let Some(index) = row_of(row) else {
            return;
        };
        unsafe {
            if edited != Some(index) {
                reseed(index, backend);
            }
            publish(natives, row, index, row_state(index, backend, snapshot.as_ref()), path);
        }
    };
    let mut visit = Visit { reached: false, row: &mut row };
    let context = &raw mut visit;
    let visitor = Visitor { context: context.cast(), call: visit_row, copy: visitor_idle, drop: visitor_idle };
    REPUBLISHING.set(true);
    for position in 0..VISIT_LIMIT {
        unsafe {
            (&raw mut (*context).reached).write(false);
            (natives.visit)(provider.add(dump::ROWS_PROVIDER), position, &visitor);
            if !(&raw const (*context).reached).read() {
                break;
            }
        }
    }
    REPUBLISHING.set(false);
}

pub(super) unsafe fn apply(natives: &Natives, provider: *mut u8, index: usize, backend: &mut impl Backend, preview: Option<&preview::Preview>) -> Result<When, HostError> {
    mark_build_dirty();
    let choice = unsafe { catalog::cell_choice(index) };
    let preset = backend.preset();
    let result = match ROWS[index].id {
        NativeRowId::LivePreview => return unsafe { apply_preview(natives, provider, choice, preview) },
        NativeRowId::GraphicsPreset => {
            let result = choice.ok_or(HostError::Rejected).and_then(|choice| backend.commit_preset(choice));
            tracing::info!(?choice, ?result, "native settings: graphics preset commit");
            match result {
                Ok(when) => RESTART[index].store(when == When::Start, Ordering::Relaxed),
                Err(error) => tracing::warn!(?error, "native settings: graphics preset refused, row restored"),
            }
            unsafe { republish(natives, provider, backend, None) };
            result
        }
        NativeRowId::Setting(id) => {
            let result = choice.ok_or(HostError::Rejected).and_then(|choice| backend.commit(id, choice));
            tracing::info!(?id, ?choice, ?result, when = ?result.as_ref().ok(), "native settings: commit");
            match result {
                Ok(when) => mark_restart(index, when, choice),
                Err(error) => {
                    tracing::warn!(?id, ?error, "native settings: change refused, row restored");
                    if let Some(current) = backend.current(id) {
                        let _ = unsafe { catalog::seed(index, current) };
                    }
                }
            }
            if backend.preset() != preset {
                unsafe { republish(natives, provider, backend, Some(index)) };
            }
            result
        }
    };
    unsafe {
        (natives.refresh)(provider);
        write(provider, INFO_REFRESH, 1u8);
    }
    result
}

unsafe fn apply_preview(
    natives: &Natives,
    provider: *mut u8,
    choice: Option<u8>,
    preview: Option<&preview::Preview>,
) -> Result<When, HostError> {
    let preview = preview.ok_or(HostError::Rejected)?;
    let on = choice.ok_or(HostError::Rejected)? != 0;
    let accepted = unsafe { preview.set(provider as usize, on) };
    if preview.provider() == Some(provider as usize) {
        unsafe { (natives.refresh)(provider) };
    }
    accepted.then_some(When::Now).ok_or(HostError::Rejected)
}

/// Publishes a single native row by catalog index regardless of which row currently has focus.
pub(super) unsafe fn republish_row(
    natives: &Natives,
    provider: *mut u8,
    target_index: usize,
    backend: &impl Backend,
) -> bool {
    let snapshot = backend.snapshot();
    let found = std::cell::Cell::new(false);
    let mut row = |row: *mut u8, path: *mut c_void| {
        if row_of(row) == Some(target_index) {
            let state = row_state(target_index, backend, snapshot.as_ref());
            unsafe { publish(natives, row, target_index, state, path) };
            found.set(true);
        }
    };
    let mut visit = Visit { reached: false, row: &mut row };
    let context = &raw mut visit;
    let visitor = Visitor {
        context: context.cast(),
        call: visit_row,
        copy: visitor_idle,
        drop: visitor_idle,
    };
    REPUBLISHING.set(true);
    for position in 0..VISIT_LIMIT {
        unsafe {
            (&raw mut (*context).reached).write(false);
            (natives.visit)(provider.add(dump::ROWS_PROVIDER), position, &visitor);
            if found.get() || !(&raw const (*context).reached).read() {
                break;
            }
        }
    }
    REPUBLISHING.set(false);
    unsafe {
        (natives.refresh)(provider);
        write(provider, INFO_REFRESH, 1u8);
    }
    found.get()
}

pub(super) unsafe fn refresh_preview(provider: usize) {
    if let Some(natives) = NATIVES.get() {
        unsafe { republish_row(natives, provider as *mut u8, catalog::PREVIEW_INDEX, &Live) };
    }
}

/// Stages `Reset`-class edits with a settle deadline so rapid stepping updates the
/// displayed value in <1 ms and executes only ONE renderer reset for the final choice.
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub(super) unsafe fn apply_debounced(
    natives: &Natives,
    provider: *mut u8,
    index: usize,
    backend: &mut impl Backend,
    preview: Option<&preview::Preview>,
    stager: &mut Option<StagedReset>,
    now: Instant,
    debounce: Duration,
) -> Result<When, HostError> {
    if is_reset_debounced(index, backend) && !debounce.is_zero() {
        if let Some(prev) = stager.take() {
            if prev.provider != provider as usize || prev.index != index {
                let _ = unsafe {
                    apply(natives, prev.provider as *mut u8, prev.index, backend, preview)
                };
            }
        }
        *stager = Some(StagedReset {
            provider: provider as usize,
            index,
            focused_item: unsafe { read_focused_item(provider) },
            built_tab: unsafe { read_built_tab(provider) },
            deadline: now + debounce,
        });
        unsafe {
            (natives.refresh)(provider);
            write(provider, INFO_REFRESH, 1u8);
        }
        return Ok(When::Reset);
    }
    if let Some(prev) = stager.take() {
        let _ = unsafe { apply(natives, prev.provider as *mut u8, prev.index, backend, preview) };
    }
    unsafe { apply(natives, provider, index, backend, preview) }
}

/// Checks if a staged `Reset`-class edit should flush due to deadline expiry, row focus
/// change, provider change, or tab switch.
#[cfg(test)]
pub(super) unsafe fn poll_staged_reset_with(
    natives: &Natives,
    provider: *mut u8,
    backend: &mut impl Backend,
    preview: Option<&preview::Preview>,
    stager: &mut Option<StagedReset>,
    now: Instant,
) -> Option<Result<When, HostError>> {
    let staged = (*stager)?;
    let due = now >= staged.deadline
        || staged.provider != provider as usize
        || unsafe { read_focused_item(provider) } != staged.focused_item
        || unsafe { read_built_tab(provider) } != staged.built_tab;
    if !due {
        return None;
    }
    let staged = stager.take()?;
    Some(unsafe { apply(natives, provider, staged.index, backend, preview) })
}

#[cfg(test)]
pub(super) unsafe fn flush_staged_reset_with(
    natives: &Natives,
    provider: *mut u8,
    backend: &mut impl Backend,
    preview: Option<&preview::Preview>,
    stager: &mut Option<StagedReset>,
) -> Option<Result<When, HostError>> {
    let staged = stager.take()?;
    Some(unsafe { apply(natives, provider, staged.index, backend, preview) })
}

pub(super) unsafe fn poll_staged_reset(provider: *mut u8) {
    let Some(natives) = NATIVES.get() else {
        return;
    };
    let now = Instant::now();
    let due = {
        let mut guard = STAGED_RESET.lock().unwrap_or_else(|e| e.into_inner());
        let Some(staged) = *guard else {
            return;
        };
        let ready = now >= staged.deadline
            || staged.provider != provider as usize
            || unsafe { read_focused_item(provider) } != staged.focused_item
            || unsafe { read_built_tab(provider) } != staged.built_tab;
        if ready { guard.take() } else { None }
    };
    if let Some(staged) = due {
        tracing::info!(
            id = ?ROWS[staged.index].id,
            "native settings: flushing debounced reset commit"
        );
        let _ = unsafe { apply(natives, provider, staged.index, &mut Live, preview::installed()) };
    }
}

pub(super) unsafe fn flush_staged_reset(provider: *mut u8) {
    let Some(natives) = NATIVES.get() else {
        return;
    };
    let pending = STAGED_RESET.lock().unwrap_or_else(|e| e.into_inner()).take();
    if let Some(staged) = pending {
        mark_build_dirty();
        tracing::info!(
            id = ?ROWS[staged.index].id,
            "native settings: flushing pending reset commit on leave/close"
        );
        let _ = unsafe { apply(natives, provider, staged.index, &mut Live, preview::installed()) };
    }
}

fn flush_staged_reset_backend_only(
    index: usize,
    backend: &mut impl Backend,
) -> Option<Result<When, HostError>> {
    // SAFETY: `index` originates from `catalog::cell_index` (valid into `ROWS` and `CELLS`).
    let choice = unsafe { catalog::cell_choice(index) };
    let result = match ROWS[index].id {
        NativeRowId::LivePreview => return None,
        NativeRowId::GraphicsPreset => {
            choice.ok_or(HostError::Rejected).and_then(|c| backend.commit_preset(c))
        }
        NativeRowId::Setting(id) => {
            choice.ok_or(HostError::Rejected).and_then(|c| backend.commit(id, c))
        }
    };
    mark_build_dirty();
    tracing::info!(
        id = ?ROWS[index].id,
        ?choice,
        ?result,
        "native settings: flushed pending reset commit on shutdown"
    );
    Some(result)
}

pub(super) fn flush_staged_reset_on_shutdown() {
    let pending = STAGED_RESET.lock().unwrap_or_else(|e| e.into_inner()).take();
    if let Some(staged) = pending {
        let _ = flush_staged_reset_backend_only(staged.index, &mut Live);
    }
}

/// Rebuilds the currently displayed Settings tab in-place (used by `F5` live hot-reload).
pub(super) unsafe fn rebuild_current_tab(provider: *mut u8) {
    let Some(natives) = NATIVES.get() else {
        return;
    };
    if ORIGINAL_BUILD.load(Ordering::Acquire) == 0 {
        return;
    }
    let rows_ptr = unsafe { provider.add(dump::ROWS_PROVIDER) };
    let mut tab = unsafe { read::<i32>(rows_ptr, BUILT_TAB) };
    if tab == 0 {
        return;
    }
    mark_build_dirty();
    unsafe {
        build_rows(rows_ptr, &mut tab);
        (natives.refresh)(provider);
        write(provider, INFO_REFRESH, 1u8);
    }
}

unsafe extern "system" fn build_rows(rows: *mut u8, tab: *mut i32) {
    let original = unsafe {
        std::mem::transmute::<usize, unsafe extern "system" fn(*mut u8, *mut i32)>(
            ORIGINAL_BUILD.load(Ordering::Acquire),
        )
    };
    let Some(natives) = NATIVES.get() else {
        return unsafe { original(rows, tab) };
    };
    if !tab.is_null() {
        let tab_id = unsafe { tab.read() } as u32;
        if let Some(provider_addr) = (rows as usize).checked_sub(dump::ROWS_PROVIDER) {
            let flush_for_tab_switch = STAGED_RESET
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .is_some_and(|staged| staged.provider == provider_addr && staged.built_tab != tab_id);
            if flush_for_tab_switch {
                unsafe { flush_staged_reset(provider_addr as *mut u8) };
            }
        }
        let built_tab = unsafe { read::<u32>(rows, BUILT_TAB) };
        let group_count = unsafe { read::<u32>(rows, GROUP_LIST + 4) };
        let skip = BUILD_DEDUPE
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .should_skip(
                rows as usize,
                tab_id,
                built_tab,
                group_count,
                Instant::now(),
                dev_override::dedupe_build_rows(),
            );
        if skip {
            tracing::debug!(tab = tab_id, "native settings: skipped duplicate BUILD_ROWS within 900ms");
            return;
        }
    }
    let _snap_guard = enter_pass_snapshot(Live.snapshot());
    unsafe { build(natives, rows, tab, &Live, preview::installed(), |rows, tab| original(rows, tab)) };
}

unsafe extern "system" fn apply_change(provider: *mut u8, data: *const c_void) {
    dump::observe_apply(data as usize);
    mark_build_dirty();
    if let (Some(natives), Some(index)) = (NATIVES.get(), catalog::cell_index(data)) {
        let debounce = Duration::from_millis(dev_override::reset_debounce_ms());
        let now = Instant::now();
        if is_reset_debounced(index, &Live) && !debounce.is_zero() {
            let flush_prev = {
                let mut guard = STAGED_RESET.lock().unwrap_or_else(|e| e.into_inner());
                let prev = guard.take();
                let to_flush = prev.filter(|p| p.provider != provider as usize || p.index != index);
                *guard = Some(StagedReset {
                    provider: provider as usize,
                    index,
                    focused_item: unsafe { read_focused_item(provider) },
                    built_tab: unsafe { read_built_tab(provider) },
                    deadline: now + debounce,
                });
                to_flush
            };
            if let Some(prev) = flush_prev {
                let _ = unsafe {
                    apply(natives, prev.provider as *mut u8, prev.index, &mut Live, preview::installed())
                };
            }
            unsafe {
                (natives.refresh)(provider);
                write(provider, INFO_REFRESH, 1u8);
            }
            return;
        }
        unsafe { flush_staged_reset(provider) };
        let _ = unsafe { apply(natives, provider, index, &mut Live, preview::installed()) };
        return;
    }
    let original = unsafe {
        std::mem::transmute::<usize, unsafe extern "system" fn(*mut u8, *const c_void)>(
            ORIGINAL_APPLY.load(Ordering::Acquire),
        )
    };
    unsafe { original(provider, data) };
}

// The final focused-row pass looks up a body by settings-block address. Our backing cells
// are outside that block. Supply the current description key to the native InfoPanel writer.
unsafe extern "system" fn focused_description(out: *mut u32, block: usize, data: *const c_void) {
    if let Some(index) = catalog::cell_index(data) {
        unsafe { out.write(description(index)) };
        return;
    }
    let original = unsafe { std::mem::transmute::<usize, unsafe extern "system" fn(*mut u32, usize, *const c_void)>(
        ORIGINAL_DESCRIPTION.load(Ordering::Acquire)
    ) };
    unsafe { original(out, block, data) }
}

pub(super) fn cloned_source(address: usize) -> Option<usize> {
    VTABLES.get()?.source(address)
}

fn clone_vtables(base: usize) -> Result<Vtables, &'static str> {
    let mut vtables = Vtables {
        primary: [[0; PRIMARY_SLOTS]; 3],
        commit: [[0; COMMIT_SLOTS]; 3],
        sources: [(0, 0); 3],
        choice_name: unsafe { *((base + NAME_VTABLE) as *const [usize; 5]) },
    };
    if vtables.choice_name[1] != base + 0x0239_eca0 {
        return Err("native row name interface differs from the verified build");
    }
    vtables.choice_name[1] = choice_panel_name as *const () as usize;
    for class in Class::ALL {
        let native = class.native();
        let primary = (base + native.primary) as *const usize;
        let commit = (base + native.commit) as *const usize;
        let slots = &mut vtables.primary[class.index()];
        for (slot, value) in slots.iter_mut().enumerate() {
            *value = unsafe { primary.add(slot).read() };
        }
        let commit_entry = unsafe { commit.add(1).read() };
        if slots[0] != base + ROW_DESTRUCTOR || commit_entry != base + native.commit_entry {
            return Err("native row vtables differ from the verified build");
        }
        slots[7] = row_init as *const () as usize;
        slots[8] = row_condition as *const () as usize;
        slots[9] = row_publish as *const () as usize;
        let cloned = &mut vtables.commit[class.index()];
        for slot in 0..native.commit_slots {
            cloned[slot] = unsafe { commit.add(slot).read() };
        }
        cloned[1] = row_commit as *const () as usize;
        vtables.sources[class.index()] = (native.primary, native.commit);
    }
    Ok(vtables)
}

fn resolve(image: &LoadedImage) -> Result<Natives, &'static str> {
    let base = image.base();
    let code = |rva: u32| image.code_address(rva).map_err(|_| "invalid native settings routine");
    let vtables = clone_vtables(base)?;
    let vtables = VTABLES.get_or_init(|| vtables);
    unsafe {
        Ok(Natives {
            factory: std::mem::transmute::<usize, _>(code(offsets::ROW_FACTORY)?),
            group_for: std::mem::transmute::<usize, _>(code(offsets::GROUP_FOR)?),
            grow_items: std::mem::transmute::<usize, _>(code(offsets::GROW_ITEMS)?),
            group_visible: std::mem::transmute::<usize, _>(code(offsets::GROUP_VISIBLE)?),
            publish_total: std::mem::transmute::<usize, _>(code(offsets::PUBLISH_TOTAL)?),
            publish_setting_count: std::mem::transmute::<usize, _>(code(offsets::PUBLISH_SETTING_COUNT)?),
            publish_u8: std::mem::transmute::<usize, _>(code(offsets::PUBLISH_U8)?),
            publish_u32: std::mem::transmute::<usize, _>(code(offsets::PUBLISH_U32)?),
            publish_f32: std::mem::transmute::<usize, _>(code(offsets::PUBLISH_F32)?),
            post_change: std::mem::transmute::<usize, _>(code(offsets::POST_CHANGE)?),
            refresh: std::mem::transmute::<usize, _>(code(offsets::REFRESH_ROWS)?),
            visit: std::mem::transmute::<usize, _>(code(offsets::VISIT_ROW)?),
            pool: (base + offsets::ROW_POOL) as *const *const u64,
            donors: SIMPLE_DONORS.map(|rva| base + rva),
            vtables,
        })
    }
}

pub(super) unsafe fn install(image: &LoadedImage) -> bool {
    let natives = match resolve(image) {
        Ok(natives) => natives,
        Err(why) => {
            tracing::warn!(why, "native settings: LMB rows skipped");
            return false;
        }
    };
    let _ = NATIVES.set(natives);
    unsafe {
        install_detour(image, 0x0224_70e0, &[0x48, 0x8d, 0x82, 0x48, 0x02, 0, 0],
            focused_description as *const () as usize, &ORIGINAL_DESCRIPTION);
        let built = install_detour(
            image,
            offsets::BUILD_ROWS,
            &offsets::BUILD_ROWS_PROLOGUE,
            build_rows as *const () as usize,
            &ORIGINAL_BUILD,
        );
        built && install_detour(
            image,
            offsets::APPLY_CHANGE,
            &offsets::APPLY_CHANGE_PROLOGUE,
            apply_change as *const () as usize,
            &ORIGINAL_APPLY,
        )
    }
}

#[cfg(test)]
pub(crate) mod tests;

use std::cell::RefCell;
use std::sync::LazyLock;

use larp_ingame_ui::settings::value;

use super::*;
use crate::native_settings::catalog::{CONTROLS_TAB, DISPLAY_TAB, UI_TAB, row_index};

const ROW_WORDS: usize = 0x98 / 8;
const PROVIDER_WORDS: usize = (dump::ROWS_PROVIDER + 0x1c00) / 8;
const VISIT_PATH: usize = 0x7a11;
const GROUP_CAPACITY: usize = 64;

type RowBox = [u64; ROW_WORDS];

#[derive(Default)]
struct Log {
    built: usize,
    freed: usize,
    published: Vec<(usize, u32, f64)>,
    totals: Vec<(u32, u32)>,
    posts: Vec<usize>,
    refreshed: usize,
}

thread_local! {
    static LOG: RefCell<Log> = RefCell::new(Log::default());
}

fn log<R>(f: impl FnOnce(&mut Log) -> R) -> R {
    LOG.with(|log| f(&mut log.borrow_mut()))
}

unsafe extern "system" fn fake_destructor(row: *mut u8, flags: u32) {
    if flags & 1 != 0 {
        drop(unsafe { Box::from_raw(row.cast::<RowBox>()) });
        log(|log| log.freed += 1);
    }
}

unsafe extern "system" fn stock_slot(_: *mut u8) -> u8 {
    1
}

fn stock_vtable() -> [usize; PRIMARY_SLOTS] {
    let mut slots = [0; PRIMARY_SLOTS];
    slots[0] = fake_destructor as *const () as usize;
    slots[7] = stock_slot as *const () as usize;
    slots[8] = stock_slot as *const () as usize;
    slots
}

static STOCK_DONOR: LazyLock<[usize; PRIMARY_SLOTS]> = LazyLock::new(stock_vtable);
static STOCK_OTHER: LazyLock<[usize; PRIMARY_SLOTS]> = LazyLock::new(stock_vtable);

static VTABLES: LazyLock<Vtables> = LazyLock::new(test_vtables);

fn vtables() -> &'static Vtables {
    &VTABLES
}

fn test_vtables() -> Vtables {
    let mut primary = [[0; PRIMARY_SLOTS]; 3];
    let mut commit = [[0; COMMIT_SLOTS]; 3];
    for class in Class::ALL {
        let slots = &mut primary[class.index()];
        slots[0] = fake_destructor as *const () as usize;
        slots[7] = row_init as *const () as usize;
        slots[8] = row_condition as *const () as usize;
        slots[9] = row_publish as *const () as usize;
        commit[class.index()][1] = row_commit as *const () as usize;
    }
    Vtables {
        primary,
        commit,
        choice_name: [0, choice_panel_name as *const () as usize, 0, 0, 0],
        sources: Class::ALL.map(|class| (class.native().primary, class.native().commit)),
    }
}

fn new_row(vtable: usize, donor: Donor) -> *mut u8 {
    let row = Box::into_raw(Box::new([0u64; ROW_WORDS])).cast::<u8>();
    unsafe {
        write(row, 0, vtable);
        write(row, MEMBER, donor.member);
        write(row, MEMBER + 8, donor.sub);
        write(row, DATA, donor.data);
    }
    log(|log| log.built += 1);
    row
}

unsafe extern "system" fn factory(donor: *const Donor) -> *mut u8 {
    new_row(STOCK_DONOR.as_ptr() as usize, unsafe { donor.read() })
}

unsafe extern "system" fn group_for(rows: *mut u8, key: *const [u32; 2]) -> *mut u8 {
    unsafe {
        let [name, sub] = key.read();
        if let Some(group) = groups(rows).find(|&group| read::<u32>(group, 0x10) == name) {
            return group;
        }
        let count: u32 = read(rows, GROUP_LIST + 4);
        let group = read::<*mut u8>(rows, GROUP_LIST + 8).add(count as usize * GROUP_BYTES);
        group.write_bytes(0, GROUP_BYTES);
        write(group, 0x10, name);
        write(group, 0x14, sub);
        write(rows, GROUP_LIST + 4, count + 1);
        group
    }
}

unsafe extern "system" fn grow_items(group: *mut u8, capacity: u32) {
    unsafe {
        let count: u32 = read(group, 4);
        let old: *mut *mut u8 = read(group, 8);
        let mut items = vec![std::ptr::null_mut::<u8>(); capacity as usize].into_boxed_slice();
        if !old.is_null() {
            items[..count as usize].copy_from_slice(std::slice::from_raw_parts(old, count as usize));
        }
        write(group, 0, capacity);
        write(group, 8, Box::leak(items).as_mut_ptr());
    }
}

unsafe extern "system" fn group_visible(group: *mut u8) -> i32 {
    let shown: i32 = unsafe { group_rows(group) }
        .map(|row| unsafe {
            let vtable: *const usize = read(row, 0);
            i32::from(std::mem::transmute::<usize, unsafe extern "system" fn(*mut u8) -> u8>(vtable.add(8).read())(row))
        })
        .sum();
    unsafe { write(group, 0x18, u8::from(shown != 0)) };
    shown
}

unsafe extern "system" fn publish_total(_: *mut u8, total: u32) {
    log(|log| log.totals.push((total, u32::MAX)));
}

unsafe extern "system" fn publish_setting_count(_: *mut u8, count: u32, _: u32) {
    log(|log| log.totals.last_mut().unwrap().1 = count);
}

unsafe fn set_if_changed<T: Copy + PartialEq + Into<f64>>(field: *mut u8, value: T, leaf: u32) {
    unsafe {
        if read::<T>(field, 0) != value {
            write(field, 0, value);
            log(|log| log.published.push((field as usize, leaf, value.into())));
        }
    }
}

unsafe extern "system" fn publish_u8(field: *mut u8, value: u8, _: *mut c_void, leaf: u32) {
    unsafe { set_if_changed(field, value, leaf) };
}

unsafe extern "system" fn publish_u32(field: *mut u8, value: u32, _: *mut c_void, leaf: u32) {
    unsafe { set_if_changed(field, value, leaf) };
}

unsafe extern "system" fn publish_f32(field: *mut u8, value: f32, _: *mut c_void, leaf: u32) {
    unsafe { set_if_changed(field, value, leaf) };
}

unsafe extern "system" fn post_change(data: *const c_void) {
    log(|log| log.posts.push(data as usize));
}

unsafe extern "system" fn refresh(_: *mut u8) {
    log(|log| log.refreshed += 1);
}

unsafe extern "system" fn visit(rows: *mut u8, position: i32, visitor: *const Visitor) {
    let visitor = unsafe { &*visitor };
    assert!(!visitor.context.is_null(), "a null context selects the title's two-argument call");
    let mut shown = 0;
    unsafe {
        (visitor.copy)();
        for group in groups(rows).filter(|&group| read::<u8>(group, 0x18) == 1) {
            for row in group_rows(group) {
                let vtable: *const usize = read(row, 0);
                std::mem::transmute::<usize, unsafe extern "system" fn(*mut u8) -> u8>(vtable.add(8).read())(row);
                if read::<u8>(row, STATE) == HIDDEN_STATE {
                    continue;
                }
                if shown == position {
                    (visitor.call)(visitor.context, row, VISIT_PATH as *mut c_void);
                }
                shown += 1;
                if shown > position {
                    (visitor.drop)();
                    return;
                }
            }
        }
        (visitor.drop)();
    }
}

struct Title {
    rows: Box<[u64; PROVIDER_WORDS]>,
    _groups: Box<[[u8; GROUP_BYTES]; GROUP_CAPACITY]>,
    pool: Box<[u64; 6]>,
    pool_global: Box<*const u64>,
}

impl Title {
    fn new() -> Self {
        let mut title = Self {
            rows: Box::new([0; PROVIDER_WORDS]),
            _groups: Box::new([[0; GROUP_BYTES]; GROUP_CAPACITY]),
            pool: Box::new([1, 0x98, 0, 0, 0, 0]),
            pool_global: Box::new(std::ptr::null()),
        };
        *title.pool_global = title.pool.as_ptr();
        let groups = title._groups.as_mut_ptr().cast::<u8>();
        let rows = title.rows();
        unsafe {
            write(rows, GROUP_LIST, GROUP_CAPACITY as u32);
            write(rows, GROUP_LIST + 8, groups);
        }
        title
    }

    fn provider(&mut self) -> *mut u8 {
        self.rows.as_mut_ptr().cast()
    }

    fn rows(&mut self) -> *mut u8 {
        unsafe { self.provider().add(dump::ROWS_PROVIDER) }
    }

    fn natives(&self) -> Natives {
        Natives {
            factory,
            group_for,
            grow_items,
            group_visible,
            publish_total,
            publish_setting_count,
            publish_u8,
            publish_u32,
            publish_f32,
            post_change,
            refresh,
            visit,
            pool: &*self.pool_global,
            donors: [STOCK_DONOR.as_ptr() as usize; SIMPLE_DONORS.len()],
            vtables: vtables(),
        }
    }

    fn walk(&mut self, tab: i32, stock: usize) {
        let rows = self.rows();
        unsafe {
            for group in groups(rows) {
                for row in group_rows(group) {
                    let vtable: *const usize = read(row, 0);
                    std::mem::transmute::<usize, unsafe extern "system" fn(*mut u8, u32)>(vtable.read())(row, 1);
                }
            }
            write(rows, GROUP_LIST + 4, 0u32);
            write(rows, BUILT_TAB, tab);
            if tab == 0 {
                return;
            }
            let group = group_for(rows, &[0x28a4_3c76, 0]);
            for index in 0..stock {
                let vtable = if index < 3 { STOCK_OTHER.as_ptr() } else { STOCK_DONOR.as_ptr() } as usize;
                let data = if index == 3 { 0 } else { 0x1000 + index };
                let row = new_row(vtable, Donor { member: 0xbeef, sub: 0, data });
                write(row, STATE, u8::from(index == 4) * HIDDEN_STATE);
                push(&self.natives(), group, row);
            }
        }
    }

    fn our_rows(&mut self) -> Vec<(*mut u8, usize)> {
        let rows = self.rows();
        unsafe { groups(rows).flat_map(|group| group_rows(group)).filter_map(|row| Some((row, row_of(row)?))).collect() }
    }
}

impl Drop for Title {
    fn drop(&mut self) {
        clear_cached_state_for(self.rows() as usize);
        self.walk(0, 0);
    }
}

struct Fake {
    unset: Option<SettingId>,
    fixed: Option<SettingId>,
    commit: Result<When, HostError>,
    committed: Vec<(SettingId, u8)>,
    current: Option<u8>,
    preset: Option<u8>,
    preset_commit: Result<When, HostError>,
    preset_commits: Vec<u8>,
    presets: &'static [(u8, &'static [(SettingId, u8)])],
    leaves: &'static [SettingId],
    set: Vec<(SettingId, u8)>,
}

impl Fake {
    fn new() -> Self {
        Self {
            unset: None,
            fixed: None,
            commit: Ok(When::Now),
            committed: Vec::new(),
            current: None,
            preset: None,
            preset_commit: Ok(When::Now),
            preset_commits: Vec::new(),
            presets: &[],
            leaves: &[],
            set: Vec::new(),
        }
    }

    fn put(&mut self, id: SettingId, choice: u8) {
        self.set.retain(|&(set, _)| set != id);
        self.set.push((id, choice));
    }
}

impl Backend for Fake {
    fn commit(&mut self, id: SettingId, choice: u8) -> Result<When, HostError> {
        self.committed.push((id, choice));
        let when = self.commit?;
        self.put(id, choice);
        if self.leaves.contains(&id) && self.preset.is_some_and(|preset| preset != 0) {
            self.preset = Some(0);
        }
        Ok(when)
    }

    fn current(&self, id: SettingId) -> Option<u8> {
        let set = self.set.iter().find(|&&(set, _)| set == id).map(|&(_, choice)| choice);
        (self.unset != Some(id)).then(|| set.or(self.current).unwrap_or(id.spec().default))
    }

    fn fixed(&self, id: SettingId) -> bool {
        self.fixed == Some(id)
    }

    fn snapshot(&self) -> Option<Settings> {
        Some(self.set.iter().fold(Settings::defaults(), |settings, &(id, choice)| settings.with(id, choice)))
    }

    fn timing(&self, id: SettingId) -> When {
        id.spec().when
    }

    fn preset(&self) -> Option<u8> {
        self.preset
    }

    fn commit_preset(&mut self, choice: u8) -> Result<When, HostError> {
        self.preset_commits.push(choice);
        let when = self.preset_commit?;
        self.preset = Some(choice);
        let presets = self.presets;
        for &(id, value) in presets.iter().filter(|&&(preset, _)| preset == choice).flat_map(|&(_, values)| values) {
            self.put(id, value);
        }
        Ok(when)
    }
}

fn run_build(title: &mut Title, tab: u32, backend: &impl Backend, stock: usize) {
    run_build_with_preview(title, tab, backend, stock, None);
}

fn run_build_with_preview(title: &mut Title, tab: u32, backend: &impl Backend, stock: usize, preview: Option<&preview::Preview>) {
    let _alone = alone();
    build_tab(title, tab, backend, stock, preview);
}

fn build_tab(title: &mut Title, tab: u32, backend: &impl Backend, stock: usize, preview: Option<&preview::Preview>) {
    let natives = title.natives();
    let rows = title.rows();
    let mut id = tab as i32;
    let title_ptr: *mut Title = title;
    unsafe {
        build(&natives, rows, &mut id, backend, preview, |_, tab| (*title_ptr).walk(tab.read(), stock));
    }
}

static CELLS_IN_USE: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn alone() -> std::sync::MutexGuard<'static, ()> {
    CELLS_IN_USE.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub(crate) struct Screen {
    title: Title,
    _alone: std::sync::MutexGuard<'static, ()>,
}

impl Screen {
    pub(crate) fn graphics(backend: &impl Backend) -> Self {
        let alone = alone();
        let mut title = Title::new();
        build_tab(&mut title, GRAPHICS_TAB, backend, 6, None);
        let snapshot = backend.snapshot();
        for (row, index) in title.our_rows() {
            unsafe { sync(row, index, row_state(index, backend, snapshot.as_ref())) };
        }
        Self { title, _alone: alone }
    }

    fn row(&mut self, id: NativeRowId) -> (*mut u8, usize) {
        self.title.our_rows().into_iter().find(|&(_, index)| ROWS[index].id == id).expect("the row is on screen")
    }

    pub(crate) fn settings(&mut self) -> Vec<SettingId> {
        let ids = self.title.our_rows().into_iter().filter_map(|(_, index)| match ROWS[index].id {
            NativeRowId::Setting(id) => Some(id),
            _ => None,
        });
        ids.collect()
    }

    pub(crate) fn edit(&mut self, id: NativeRowId, edited: NativeValue, backend: &mut impl Backend) -> (Result<When, HostError>, Vec<(NativeRowId, u32)>) {
        let natives = self.title.natives();
        let (row, index) = self.row(id);
        assert_eq!(std::mem::discriminant(&edited), std::mem::discriminant(&unsafe { catalog::native_value(index) }));
        let result = unsafe {
            match edited {
                NativeValue::Bool(value) => write(row, FIELDS, value),
                NativeValue::Float(value) => write(row, FIELDS, value),
                NativeValue::Index(value) => write(row, FIELDS + 4, value),
            }
            take_edit(row, index).expect("the edit fits its row");
            log(|log| log.published.clear());
            apply(&natives, self.title.provider(), index, backend, None)
        };
        assert_eq!(unsafe { read::<u8>(self.title.provider(), INFO_REFRESH) }, 1);
        let rows = self.title.our_rows();
        let notified = log(|log| std::mem::take(&mut log.published)).into_iter().map(|(field, leaf, _)| {
            let owner = rows.iter().find(|&&(row, _)| (row as usize..row as usize + ROW_WORDS * 8).contains(&field));
            (ROWS[owner.expect("a notified field belongs to a row on screen").1].id, leaf)
        });
        (result, notified.collect())
    }

    pub(crate) fn preset(&mut self) -> u32 {
        let (row, index) = self.row(NativeRowId::GraphicsPreset);
        unsafe {
            let shown: [u32; 2] = read(row, FIELDS);
            assert_eq!(shown[0], ROWS[index].option_key(shown[1]));
            shown[1]
        }
    }

    pub(crate) fn shows(&mut self, id: SettingId) -> Option<u8> {
        let (row, index) = self.row(NativeRowId::Setting(id));
        let entry = &ROWS[index];
        let choice = unsafe {
            match Class::of(entry.control()) {
                Class::Bool => Some(usize::from(read::<u8>(row, FIELDS))),
                Class::Choice => {
                    let shown: [u32; 2] = read(row, FIELDS);
                    assert_eq!(shown[0], entry.option_key(shown[1]), "{id:?}");
                    let label = entry.option_label(shown[1])?;
                    id.spec().options.iter().position(|option| *option == label)
                }
                Class::Float => {
                    let value: f32 = read(row, FIELDS);
                    (0..entry.option_count()).position(|stop| entry.float_stop(stop) == Some(value))
                }
            }
        };
        choice.map(|choice| choice as u8)
    }

    pub(crate) fn enabled(&mut self, id: NativeRowId) -> bool {
        let (row, _) = self.row(id);
        unsafe { read::<u8>(row, ENABLED) != 0 }
    }

    pub(crate) fn asks_for_restart(&mut self, id: NativeRowId) -> bool {
        let (row, index) = self.row(id);
        let shown = unsafe { read::<u32>(row, DESC) };
        assert!([ROWS[index].description_key(), ROWS[index].restart_key()].contains(&shown));
        shown == ROWS[index].restart_key()
    }
}

pub(crate) const VALUE_LEAF: u32 = LEAF_VALUE;
pub(crate) const NAME_LEAF: u32 = LEAF_NAME;
pub(crate) const DISPLAY_LEAF: u32 = LEAF_DISPLAY;

#[test]
fn graphics_returns_every_stock_row_to_the_pool_and_shows_only_the_catalog() {
    let mut title = Title::new();
    run_build(&mut title, GRAPHICS_TAB, &Fake::new(), 77);
    assert_eq!(log(|log| log.freed), 77);
    let rows = title.rows();
    assert_eq!(unsafe { read::<u32>(rows, BUILT_TAB) }, GRAPHICS_TAB);
    let names: Vec<u32> = unsafe { groups(rows).map(|group| read(group, 0x10)).collect() };
    assert_eq!(
        names,
        [Group::Presets, Group::Upscaling, Group::Quality, Group::PostProcessing, Group::Advanced].map(Group::text_key)
    );
    let ours = title.our_rows();
    assert_eq!(ours.len(), 19);
    assert!(ours.iter().all(|&(_, index)| ROWS[index].id != NativeRowId::Setting(SettingId::DlssNr)));
    assert_eq!(ours[0].1, catalog::PRESET_INDEX);
    for (row, index) in ours {
        let entry = &ROWS[index];
        let class = Class::of(entry.control());
        unsafe {
            assert_eq!(read::<usize>(row, 0), title.natives().vtables.primary(class));
            assert_eq!(read::<usize>(row, COMMIT), title.natives().vtables.commit(class));
            let name = if class == Class::Choice {
                entry.choice_name_key(read(row, FIELDS + 4))
            } else {
                entry.label_key()
            };
            assert_eq!(read::<u32>(row, NAME), name);
            assert_eq!(read::<u32>(row, TEMPLATE), class.native().template);
            assert_eq!(read::<u8>(row, LOCKED_BADGE), 0);
            let without_lmb_toml = if index == catalog::PRESET_INDEX { DISABLED_STATE } else { ENABLED_STATE };
            assert_eq!(read::<u8>(row, STATE), without_lmb_toml);
            assert_eq!(read::<usize>(row, MEMBER), 0xbeef);
            assert_eq!(read::<*mut c_void>(row, DATA), catalog::cell_address(index));
        }
    }
    assert_eq!(log(|log| log.totals.clone()), [(published_total(5 * 2 + 19), 19)]);
    drop(title);
    log(|log| assert_eq!(log.built, log.freed, "no row leaks back out of the pool"));
}

#[test]
fn other_tabs_keep_their_stock_rows_and_append_the_pc_group_with_its_counts() {
    let mut title = Title::new();
    let backend = Fake { unset: Some(SettingId::Resolution), ..Fake::new() };
    run_build(&mut title, DISPLAY_TAB, &backend, 8);
    assert_eq!(log(|log| log.freed), 0);
    let ours = title.our_rows();
    assert_eq!(
        ours.iter().map(|&(_, index)| ROWS[index].id).collect::<Vec<_>>(),
        [
            SettingId::WindowMode,
            SettingId::Refresh,
            SettingId::Vsync,
            SettingId::Hdr,
            SettingId::HdrPeak,
            SettingId::HdrPaperWhite,
            SettingId::HdrBrightness,
        ]
        .map(NativeRowId::Setting)
    );
    let stock_shown = 7;
    assert_eq!(log(|log| log.totals.clone()), [(published_total(2 + stock_shown + 2 + 7), stock_shown + 7)]);
    let (peak, index) = ours[4];
    let default = ROWS[index].float_stop(u32::from(SettingId::HdrPeak.spec().default)).unwrap();
    unsafe {
        assert_eq!(read::<f32>(peak, FIELDS), default);
        assert_eq!(read::<[f32; 5]>(peak, FIELDS + 4), [400.0, 10000.0, 100.0, default - 400.0, 9600.0]);
    }
}

fn stock_display_with_hdr_rows(title: &mut Title, tab: u32) -> (usize, usize, Vec<Vec<usize>>) {
    let natives = title.natives();
    let rows = title.rows();
    let block = rows as usize - dump::ROWS_PROVIDER + dump::SETTINGS_BLOCK;
    let stock: [(u32, &[(usize, u8)]); 2] = [
        (
            0xc399_a717,
            &[
                (0x470, HIDDEN_STATE),
                (0x474, HIDDEN_STATE),
                (0x490, ENABLED_STATE),
                (0x2cc, ENABLED_STATE),
                (0x484, HIDDEN_STATE),
                (0x488, HIDDEN_STATE),
            ],
        ),
        (0x9685_1f91, &[(0x2d0, ENABLED_STATE), (0x488 + 8, ENABLED_STATE)]),
    ];
    let freed = log(|log| log.freed);
    let mut id = tab as i32;
    unsafe {
        build(&natives, rows, &mut id, &Fake::new(), None, |rows, tab| {
            write(rows, BUILT_TAB, tab.read());
            for (name, entries) in stock {
                let group = group_for(rows, &[name, 0]);
                for &(offset, state) in entries {
                    let row = new_row(STOCK_DONOR.as_ptr() as usize, Donor { member: 0xbeef, sub: 0, data: block + offset });
                    write(row, STATE, state);
                    push(&natives, group, row);
                }
            }
        });
    }
    let kept = unsafe {
        groups(rows)
            .take(2)
            .map(|group| group_rows(group).map(|row| read::<usize>(row, DATA) - block).collect())
            .collect()
    };
    (log(|log| log.freed) - freed, block, kept)
}

#[test]
fn display_frees_the_four_stock_hdr_rows_and_keeps_gamma_safezone_and_the_rest() {
    let mut title = Title::new();
    let (freed, _, kept) = stock_display_with_hdr_rows(&mut title, DISPLAY_TAB);
    assert_eq!(freed, 4);
    assert_eq!(kept, [vec![0x490, 0x2cc], vec![0x2d0, 0x490]]);
    let rows = title.rows();
    let stock = unsafe { groups(rows).next().unwrap() };
    unsafe {
        assert_eq!(read::<u32>(stock, 4), 2);
        assert_eq!(read::<u8>(stock, 0x18), 1);
    }
    let ours = title.our_rows();
    assert_eq!(ours.len(), 8);
    assert_eq!(ROWS[ours[0].1].id, NativeRowId::Setting(SettingId::WindowMode));
    assert_eq!(log(|log| log.totals.clone()), [(published_total(2 + 2 + 2 + 2 + 2 + 8), 2 + 2 + 8)]);
    drop(title);
    log(|log| assert_eq!(log.built, log.freed, "no row leaks back out of the pool"));
}

#[test]
fn other_tabs_never_free_rows_that_point_at_the_hdr_settings() {
    let mut title = Title::new();
    let (freed, _, kept) = stock_display_with_hdr_rows(&mut title, CONTROLS_TAB);
    assert_eq!(freed, 0);
    assert_eq!(kept[0], [0x470, 0x474, 0x490, 0x2cc, 0x484, 0x488]);
}

#[test]
fn an_exhausted_pool_or_a_tab_without_plain_rows_leaves_the_stock_build_alone() {
    let mut title = Title::new();
    title.pool[4] = u64::from(POOL_EXHAUSTED);
    run_build(&mut title, GRAPHICS_TAB, &Fake::new(), 77);
    assert_eq!(log(|log| (log.freed, log.totals.len())), (0, 0));
    assert!(title.our_rows().is_empty());
    title.pool[4] = 0;
    run_build(&mut title, UI_TAB, &Fake::new(), 3);
    assert_eq!(log(|log| (log.freed, log.totals.len())), (77, 0));
    run_build(&mut title, 0x8555_6c49, &Fake::new(), 9);
    assert!(title.our_rows().is_empty());
    for (head, stride, ready) in [(0, 0x98, true), (POOL_EXHAUSTED, 0x98, false), (0, 0x40, false)] {
        title.pool[4] = u64::from(head);
        title.pool[1] = stride;
        assert_eq!(unsafe { pool_ready(&*title.pool_global) }, ready);
    }
    assert!(!unsafe { pool_ready(&std::ptr::null()) });
}

#[test]
fn harvest_takes_the_first_plain_row_with_live_data() {
    let mut title = Title::new();
    title.walk(CONTROLS_TAB as i32, 6);
    let donors = [STOCK_DONOR.as_ptr() as usize];
    assert_eq!(
        unsafe { harvest(title.rows(), &donors) },
        Some(Donor { member: 0xbeef, sub: 0, data: 0x1004 })
    );
    assert_eq!(unsafe { harvest(title.rows(), &[0]) }, None);
}

#[test]
fn walker_totals_match_the_stored_counts_from_every_m0_tab() {
    for (items, stored) in [(13, 12), (21, 20), (31, 30), (18, 17), (82, 81), (88, 87), (0, 0), (1, 1), (2, 1)] {
        assert_eq!(published_total(items), stored);
    }
}

#[test]
fn choice_names_follow_the_reflected_property_and_the_panel_uses_its_own_name_interface() {
    let _alone = alone();
    catalog::register_text().unwrap();
    let title = Title::new();
    let natives = title.natives();
    let donor = Donor { member: 1, sub: 0, data: 0x10 };
    let mut retained = Vec::new();
    for (index, entry) in ROWS.iter().enumerate().filter(|(_, entry)| entry.control() == Control::Choice) {
        unsafe {
            catalog::store_native(index, NativeValue::Index(0)).unwrap();
            let row = build_row(&natives, &donor, index, 0).unwrap();
            for value in 0..entry.option_count() {
                write(row, FIELDS + 4, value);
                take_edit(row, index).unwrap();
                log(|log| log.published.clear());
                publish(&natives, row, index, ENABLED_STATE, std::ptr::null_mut());
                let key: u32 = read(row, 0x1c);
                if value != 0 {
                    assert!(log(|log| log.published.contains(&(row as usize + 0x1c, 0xacec_22be, f64::from(key)))));
                }
                assert_eq!(read::<[u32; 4]>(row, FIELDS + 4), [value, 0, entry.option_count()-1, 1]);
                let (pointer, text) = crate::ui_text::registered_entry(key).unwrap();
                let (label, option) = text.to_str().unwrap().split_once(": ").unwrap();
                assert_eq!(label, entry.label);
                let expected = entry.option_label(value).unwrap();
                assert_eq!(option, expected);
                assert!(text.to_bytes().len() <= 40, "{text:?}");
                let interface = row.add(8);
                let vt: *const usize = read(interface, 0);
                let getter: unsafe extern "system" fn(*const u8, *mut u32) -> *mut u32 =
                    std::mem::transmute(vt.add(1).read());
                let mut plain = 0;
                assert_eq!(getter(interface, &mut plain), &raw mut plain);
                assert_eq!(crate::ui_text::registered_entry(plain).unwrap().1.to_str().unwrap(), entry.label);
                assert_ne!(plain, key);
                retained.push((key, pointer, text));
            }
            free_row(row);
        }
    }
    let mut pointers = std::collections::HashSet::new();
    for (key, pointer, text) in retained {
        assert_eq!(crate::ui_text::registered_entry(key), Some((pointer, text)));
        assert!(pointers.insert(pointer));
    }
}

#[test]
fn a_display_value_row_wraps_and_republishes_the_option_text() {
    let _alone = alone();
    let mut title = Title::new();
    let index = row_index(SettingId::Prompts);
    let entry = &ROWS[index];
    unsafe { catalog::seed(index, value::PROMPTS_KEYBOARD).unwrap() };
    let natives = title.natives();
    let row = unsafe { build_row(&natives, &Donor { member: 1, sub: 0, data: 0x10 }, index, 0) }.unwrap();
    let at = |offset| row as usize + offset;
    unsafe {
        assert_eq!(read::<[u32; 5]>(row, FIELDS), [entry.option_key(4), 4, 0, 4, 1]);
        publish(&natives, row, index, ENABLED_STATE, std::ptr::null_mut());
        assert_eq!(log(|log| std::mem::take(&mut log.published)), []);

        write(row, FIELDS + 4, 5u32);
        take_edit(row, index).unwrap();
        publish(&natives, row, index, ENABLED_STATE, std::ptr::null_mut());
        assert_eq!(read::<[u32; 2]>(row, FIELDS), [entry.option_key(0), 0]);
        assert_eq!(
            log(|log| std::mem::take(&mut log.published)),
            [(at(FIELDS), LEAF_DISPLAY, f64::from(entry.option_key(0))), (at(FIELDS + 4), LEAF_VALUE, 0.0),
             (at(NAME), LEAF_NAME, f64::from(entry.choice_name_key(0)))]
        );

        write(row, FIELDS + 4, u32::MAX);
        take_edit(row, index).unwrap();
        publish(&natives, row, index, DISABLED_STATE, std::ptr::null_mut());
    }
    assert_eq!(
        log(|log| log.published.clone()),
        [
            (at(LOCKED_BADGE), LEAF_LOCKED, 1.0),
            (at(ENABLED), LEAF_ENABLED, 0.0),
            (at(FIELDS), LEAF_DISPLAY, f64::from(entry.option_key(4))),
            (at(FIELDS + 4), LEAF_VALUE, 4.0),
            (at(NAME), LEAF_NAME, f64::from(entry.choice_name_key(4))),
        ]
    );
    assert_eq!(unsafe { catalog::cell_choice(index) }, Some(value::PROMPTS_KEYBOARD));
    title.walk(0, 0);
    unsafe { free_row(row) };
}

#[test]
fn bool_and_slider_edits_reach_the_title_through_its_changed_only_setters() {
    let title = Title::new();
    let natives = title.natives();
    for (id, edited) in [(SettingId::KeyboardDriving, NativeValue::Bool(1)), (SettingId::HdrBrightness, NativeValue::Float(1.5))] {
        let index = row_index(id);
        unsafe { catalog::seed(index, id.spec().default).unwrap() };
        let row = unsafe { build_row(&natives, &Donor { member: 1, sub: 0, data: 0x10 }, index, 0) }.unwrap();
        log(|log| log.published.clear());
        unsafe {
            catalog::store_native(index, edited).unwrap();
            publish(&natives, row, index, ENABLED_STATE, std::ptr::null_mut());
        }
        let published = log(|log| std::mem::take(&mut log.published));
        let value = published.iter().find(|(field, leaf, _)| *field == row as usize + FIELDS && *leaf == LEAF_VALUE);
        let expected = match unsafe { catalog::native_value(index) } {
            NativeValue::Bool(value) => f64::from(value),
            NativeValue::Float(value) => f64::from(value),
            NativeValue::Index(value) => f64::from(value),
        };
        assert_eq!(value.map(|(_, _, v)| *v), Some(expected), "{id:?} {published:?}");
        unsafe { publish(&natives, row, index, ENABLED_STATE, std::ptr::null_mut()) };
        assert_eq!(log(|log| std::mem::take(&mut log.published)), [], "{id:?}");
        unsafe { free_row(row) };
    }
}

#[test]
fn only_the_rows_own_rules_disable_it() {
    let backend = Fake { fixed: Some(SettingId::KeyboardDriving), ..Fake::new() };
    let defaults = Settings::defaults();
    assert_eq!(row_state(row_index(SettingId::KeyboardDriving), &backend, Some(&defaults)), DISABLED_STATE);
    assert_eq!(row_state(row_index(SettingId::KeyboardDriving), &Fake::new(), None), ENABLED_STATE);
    let rr = defaults.with(SettingId::Upscaler, value::UPSCALER_DLSS_RR);
    for id in SettingId::ALL.into_iter().filter(|id| !catalog::OVERLAY_ONLY.contains(id)) {
        let expected = if row_disabled_reason(&rr, id).is_some() { DISABLED_STATE } else { ENABLED_STATE };
        assert_eq!(row_state(row_index(id), &Fake::new(), Some(&rr)), expected, "{id:?}");
    }
}

#[test]
fn rr_supplies_independent_bodies_only_for_rows_it_locks() {
    let _alone = alone();
    catalog::register_text().unwrap();
    let rr = Settings::defaults().with(SettingId::Upscaler, value::UPSCALER_DLSS_RR)
        .with(SettingId::RrMode, 2);
    let sr = rr.with(SettingId::Upscaler, value::UPSCALER_DLSS).with(SettingId::RayReconstruction, value::OFF);
    for id in [SettingId::UpscaleQuality, SettingId::DlssPreset] {
        let index = row_index(id);
        let row = &ROWS[index];
        let (key, body) = row.rr_body().unwrap();
        assert_eq!(row_state(index, &Fake::new(), Some(&rr)), DISABLED_STATE);
        let mut actual = 0;
        unsafe { focused_description(&mut actual, 0, catalog::cell_address(index)) };
        assert_eq!(actual, key);
        let held = crate::ui_text::registered_entry(key).unwrap();
        assert_eq!(held.1.to_str().unwrap(), body);
        assert_ne!(held.0, crate::ui_text::registered_entry(row.label_key()).unwrap().0);
        assert_eq!(row_state(index, &Fake::new(), Some(&sr)), ENABLED_STATE);
        assert_ne!(description(index), key);
        assert_eq!(held.1.to_str().unwrap(), body);
    }
}

pub(crate) fn commit_through_h3(id: SettingId, edited: NativeValue, backend: &mut impl Backend) -> (Result<When, HostError>, Option<u8>, u8, u32) {
    let _alone = alone();
    let title = Title::new();
    let natives = title.natives();
    let index = row_index(id);
    let mut provider = vec![0u8; INFO_REFRESH + 1];
    let result = unsafe {
        catalog::store_native(index, edited).unwrap();
        apply(&natives, provider.as_mut_ptr(), index, backend, None)
    };
    assert_eq!(log(|log| std::mem::take(&mut log.refreshed)), 1);
    let mut body = 0;
    unsafe { focused_description(&mut body, 0, catalog::cell_address(index)) };
    (result, unsafe { catalog::cell_choice(index) }, provider[INFO_REFRESH], body)
}

#[test]
fn each_native_control_posts_its_own_cell_and_commits_the_edited_choice() {
    let title = Title::new();
    let natives = title.natives();
    let mut provider = vec![0; INFO_REFRESH + 1];
    let mut backend = Fake::new();
    for (id, value, expected) in [
        (SettingId::Hdr, NativeValue::Bool(1), 1),
        (SettingId::Prompts, NativeValue::Index(4), value::PROMPTS_KEYBOARD),
        (SettingId::HdrBrightness, NativeValue::Float(1.50), 20),
    ] {
        let i = row_index(id);
        let row = unsafe {
            catalog::seed(i, 0).unwrap();
            build_row(&natives, &Donor { member: 1, sub: 0, data: 1 }, i, 0).unwrap()
        };
        unsafe {
            match value {
                NativeValue::Bool(v) => write(row, FIELDS, v),
                NativeValue::Index(v) => write(row, FIELDS + 4, v),
                NativeValue::Float(v) => write(row, FIELDS, v),
            }
            post_edit(row, i, natives.post_change);
            let posted = log(|log| log.posts.pop().unwrap()) as *const c_void;
            let index = catalog::cell_index(posted).unwrap();
            assert_eq!(index, i);
            apply(&natives, provider.as_mut_ptr(), index, &mut backend, None).unwrap();
            free_row(row);
        }
        assert_eq!(backend.committed.last(), Some(&(id, expected)));
    }
}

#[test]
fn h3_flags_a_restart_only_while_a_start_setting_differs_from_boot() {
    let id = SettingId::ControlPreset;
    let index = row_index(id);
    let entry = &ROWS[index];
    record_boot(index, 0);
    let mut backend = Fake { commit: Ok(When::Start), ..Fake::new() };
    let (result, choice, info, desc) = commit_through_h3(id, NativeValue::Index(1), &mut backend);
    assert_eq!((result, choice, info, desc), (Ok(When::Start), Some(1), 1, entry.restart_key()));
    let (_, _, _, desc) = commit_through_h3(id, NativeValue::Index(0), &mut backend);
    assert_eq!(desc, entry.description_key());
    assert_eq!(backend.committed, [(id, 1), (id, 0)]);
}

#[test]
fn h3_restores_the_backend_value_when_a_change_is_refused() {
    let id = SettingId::KeyboardDriving;
    let mut backend = Fake { commit: Err(HostError::Rejected), current: Some(0), ..Fake::new() };
    let (result, choice, info, desc) = commit_through_h3(id, NativeValue::Bool(1), &mut backend);
    assert_eq!((result, choice, info), (Err(HostError::Rejected), Some(0), 1));
    assert_eq!(desc, ROWS[row_index(id)].description_key());
    assert_eq!(backend.committed, [(id, 1)]);
}

#[test]
fn cloned_vtables_name_their_native_source_for_the_dump() {
    let tables = vtables();
    for class in Class::ALL {
        let native = class.native();
        assert_eq!(tables.source(tables.primary(class)), Some(native.primary));
        assert_eq!(tables.source(tables.commit(class)), Some(native.commit));
    }
    assert_eq!(tables.source(0), None);
}

thread_local! {
    static VISIBILITY_NOTIFICATIONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static SUBSCREEN: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

unsafe extern "system" fn visibility_setter(field: *mut u8, value: u8, flags: u32) {
    assert_eq!(flags, 0);
    assert_ne!(unsafe { field.read() }, value);
    unsafe { field.write(value) };
    VISIBILITY_NOTIFICATIONS.with(|count| count.set(count.get() + 1));
}

unsafe extern "system" fn current_subscreen(_: *const u8, count: u16, out: *mut u32, hash: u32) {
    assert_eq!(count, 1);
    assert_eq!(hash, offsets::SETTINGS_SCREEN);
    unsafe { out.write(SUBSCREEN.with(|screen| screen.get())) };
}

fn preview_provider(base: usize) -> Box<[u8; offsets::COMPONENT_PROVIDER + offsets::PROVIDER_LEN]> {
    let mut component = Box::new([0; offsets::COMPONENT_PROVIDER + offsets::PROVIDER_LEN]);
    let p = unsafe { component.as_mut_ptr().add(offsets::COMPONENT_PROVIDER) };
    unsafe {
        write(component.as_mut_ptr(), 0, base + offsets::COMPONENT_VT);
        write(component.as_mut_ptr(), offsets::COMPONENT_STATE, offsets::COMPONENT_ACTIVE);
        write(p, 0, base + offsets::PROVIDER_VT0);
        write(p, 8, base + offsets::PROVIDER_VT8);
        write(p, offsets::BACKGROUND_VISIBLE, 1u8);
        write(p, offsets::INFO_PANEL_VISIBLE, 1u8);
    }
    component
}

#[test]
fn live_preview_rows_share_the_session_and_bypass_the_persistent_apply_path() {
    let base = 0x140000000;
    let mut component = preview_provider(base);
    let mut replacement = preview_provider(base);
    let p = unsafe { component.as_mut_ptr().add(offsets::COMPONENT_PROVIDER) };
    let replacement = unsafe { replacement.as_mut_ptr().add(offsets::COMPONENT_PROVIDER) };
    let mut published = Box::new(p as usize);
    let entries = Box::new([0u64; 2]);
    let manager = Box::new([0, 0, 0, 0, entries.as_ptr() as usize, 1]);
    let manager_slot = Box::new(manager.as_ptr() as usize);
    let preview = preview::Preview::new(base, (&mut *published as *mut usize) as usize,
        (&*manager_slot as *const usize) as usize, visibility_setter, current_subscreen);
    let mut title = Title::new();
    let natives = title.natives();
    let mut backend = Fake { commit: Ok(When::Start), ..Fake::new() };
    let index = catalog::PREVIEW_INDEX;
    let visible = || unsafe { read::<[u8; 2]>(p, offsets::BACKGROUND_VISIBLE) };
    let notifications = || VISIBILITY_NOTIFICATIONS.with(|count| count.get());
    let cell = || unsafe { catalog::cell_choice(index) };
    let edit = |on: u8, backend: &mut Fake| unsafe {
        catalog::store_native(index, NativeValue::Bool(on)).unwrap();
        apply(&natives, p, index, backend, Some(&preview))
    };

    run_build_with_preview(&mut title, DISPLAY_TAB, &backend, 8, Some(&preview));
    let display = title.our_rows();
    assert_eq!(display.len(), 9);
    assert_eq!(display[0].1, index);
    assert_eq!(unsafe { read::<u32>(display[0].0, ORDER) }, 0);
    assert_eq!(log(|log| log.totals.last().copied()), Some((19, 16)));
    assert_eq!(cell(), Some(0));
    assert_eq!(edit(1, &mut backend), Ok(When::Now));
    assert!(preview.active());
    assert!(preview.clear_viewport());
    assert_eq!(visible(), [0, 0]);
    assert_eq!(notifications(), 2);
    assert_eq!(cell(), Some(1));
    assert_eq!(description(index), ROWS[index].description_key());
    assert!(!RESTART[index].load(Ordering::Relaxed));
    assert!(backend.committed.is_empty());

    let first_freed = log(|log| log.freed);
    run_build_with_preview(&mut title, GRAPHICS_TAB, &backend, 77, Some(&preview));
    let graphics = title.our_rows();
    assert_eq!(graphics.len(), 20);
    assert_eq!(graphics[0].1, index);
    assert_eq!(graphics[1].1, catalog::PRESET_INDEX);
    assert_eq!(unsafe { read::<u32>(graphics[1].0, ORDER) }, 1);
    assert_eq!(unsafe { read::<u32>(graphics[0].0, ORDER) }, 0);
    assert_eq!(unsafe { read::<u8>(graphics[0].0, FIELDS) }, 1);
    // Donor cached during Display tab skips the throwaway 77-row stock Graphics build.
    assert_eq!(log(|log| log.freed) - first_freed, 17);
    assert_eq!(log(|log| log.totals.last().copied()), Some((29, 20)));

    // Steady-state after_update frames do not spam visibility setters (transitions only).
    unsafe { preview.after_update(p as usize, true) };
    assert_eq!(notifications(), 2);
    unsafe { preview.after_update(p as usize, true) };
    assert_eq!(notifications(), 2);

    // The same provider enters another flow, then stock HDR calibration.
    SUBSCREEN.with(|screen| screen.set(7));
    assert_eq!(unsafe { preview.after_update(p as usize, true) }, Some(p as usize));
    assert!(!preview.active());
    assert_eq!(visible(), [1, 1]);
    assert_eq!(cell(), Some(0));
    assert_eq!(edit(1, &mut backend), Ok(When::Now));
    SUBSCREEN.with(|screen| screen.set(0xe656_83e1));
    assert_eq!(unsafe { preview.after_update(p as usize, true) }, Some(p as usize));
    assert!(!preview.active());
    assert_eq!(edit(1, &mut backend), Err(HostError::Rejected));
    assert_eq!(visible(), [1, 1]);
    SUBSCREEN.with(|screen| screen.set(0));

    assert_eq!(edit(1, &mut backend), Ok(When::Now));
    assert_eq!(edit(0, &mut backend), Ok(When::Now));
    assert_eq!(visible(), [1, 1]);
    assert_eq!(edit(1, &mut backend), Ok(When::Now));
    assert_eq!(unsafe { preview.reset() }, Some(p as usize)); // Close hook restores before stock close.
    assert_eq!(visible(), [1, 1]);
    assert_eq!(cell(), Some(0));

    unsafe { write(p, offsets::INFO_PANEL_VISIBLE, 0u8) };
    assert_eq!(edit(1, &mut backend), Ok(When::Now));
    assert!(preview.clear_viewport());
    assert_eq!(unsafe { preview.after_update(p as usize, false) }, Some(p as usize));
    assert!(!preview.clear_viewport());
    assert_eq!(visible(), [1, 0]);
    unsafe { write(p, offsets::INFO_PANEL_VISIBLE, 1u8) };

    // A replacement or invalid provider is never a target for the old session.
    for invalid in [replacement as usize, 0, 1] {
        unsafe { std::ptr::write_volatile(&mut *published, p as usize) };
        assert_eq!(edit(1, &mut backend), Ok(When::Now));
        let before = notifications();
        unsafe { std::ptr::write_volatile(&mut *published, invalid) };
        assert_eq!(unsafe { preview.after_update(p as usize, true) }, None);
        assert!(!preview.active());
        assert_eq!(cell(), Some(0));
        assert_eq!(notifications(), before);
        assert_eq!(unsafe { read::<[u8; 2]>(replacement, offsets::BACKGROUND_VISIBLE) }, [1, 1]);
        unsafe { write(p, offsets::BACKGROUND_VISIBLE, [1u8, 1]) };
    }
    unsafe { std::ptr::write_volatile(&mut *published, p as usize) };
    assert_eq!(edit(1, &mut backend), Ok(When::Now));
    let before = notifications();
    unsafe { write(p, 8, 0usize) };
    assert_eq!(unsafe { preview.after_update(p as usize, true) }, None);
    assert_eq!(notifications(), before);
    assert!(!preview.active());
    assert_eq!(cell(), Some(0));
    assert!(backend.committed.is_empty());
    drop(title);
    log(|log| assert_eq!(log.built, log.freed));
}

const HIGH_END: u8 = 5;
const FAKE_PRESETS: &[(u8, &[(SettingId, u8)])] = &[(
    HIGH_END,
    &[
        (SettingId::Upscaler, value::UPSCALER_DLSS_RR),
        (SettingId::UpscaleQuality, 1),
        (SettingId::FrameGen, value::FG_2X),
        (SettingId::Reflex, 2),
        (SettingId::RayReconstruction, value::ON),
        (SettingId::RtQuality, value::RT_STOCK),
    ],
)];

fn custom_settings() -> Vec<(SettingId, u8)> {
    vec![
        (SettingId::Upscaler, value::UPSCALER_DLSS),
        (SettingId::UpscaleQuality, 2),
        (SettingId::FrameGen, value::FG_OFF),
        (SettingId::Reflex, 1),
        (SettingId::RayReconstruction, value::OFF),
        (SettingId::RtQuality, value::RT_MAX),
        (SettingId::RrMode, 3),
    ]
}

#[test]
fn choosing_a_preset_republishes_every_changed_sibling_through_the_changed_only_setters() {
    let mut backend = Fake { preset: Some(0), presets: FAKE_PRESETS, set: custom_settings(), ..Fake::new() };
    let mut screen = Screen::graphics(&backend);
    let ids = screen.settings();
    let before = backend.snapshot().unwrap();
    let state = |settings: &Settings, id| row_disabled_reason(settings, id).is_some();
    for &id in &ids {
        assert_eq!(screen.shows(id), backend.current(id), "{id:?}");
    }

    let (result, notified) = screen.edit(NativeRowId::GraphicsPreset, NativeValue::Index(u32::from(HIGH_END)), &mut backend);
    assert_eq!((result, backend.preset_commits.as_slice()), (Ok(When::Now), [HIGH_END].as_slice()));
    assert!(backend.committed.is_empty());
    assert_eq!(screen.preset(), u32::from(HIGH_END));
    let after = backend.snapshot().unwrap();
    for &id in &ids {
        let row = NativeRowId::Setting(id);
        let changed = before.get(id) != after.get(id);
        let toggled = state(&before, id) != state(&after, id);
        assert_eq!(screen.shows(id), Some(after.get(id)), "{id:?}");
        assert_eq!(screen.enabled(row), !state(&after, id), "{id:?}");
        assert_eq!(notified.contains(&(row, LEAF_VALUE)), changed, "{id:?} {notified:?}");
        assert_eq!(notified.contains(&(row, LEAF_ENABLED)), toggled, "{id:?} {notified:?}");
        assert_eq!(notified.iter().any(|&(notified, _)| notified == row), changed || toggled, "{id:?} {notified:?}");
    }
    for id in [SettingId::Upscaler, SettingId::UpscaleQuality, SettingId::FrameGen, SettingId::Reflex, SettingId::RayReconstruction] {
        assert!(notified.contains(&(NativeRowId::Setting(id), LEAF_VALUE)), "{id:?} {notified:?}");
    }
    assert!(!screen.enabled(NativeRowId::Setting(SettingId::UpscaleQuality)), "ray reconstruction quality takes over");
    assert_eq!(notified.iter().filter(|&&(row, _)| row == NativeRowId::GraphicsPreset).collect::<Vec<_>>(), [&(NativeRowId::GraphicsPreset, LEAF_DISPLAY), &(NativeRowId::GraphicsPreset, LEAF_NAME)]);
    assert_eq!(log(|log| std::mem::take(&mut log.refreshed)), 1);
}

#[test]
fn choosing_custom_or_a_refused_preset_leaves_every_sibling_row_alone() {
    let named = || Fake { preset: Some(HIGH_END), presets: FAKE_PRESETS, set: custom_settings(), ..Fake::new() };
    let mut backend = named();
    let mut screen = Screen::graphics(&backend);
    assert_eq!(screen.preset(), u32::from(HIGH_END));
    let (result, notified) = screen.edit(NativeRowId::GraphicsPreset, NativeValue::Index(0), &mut backend);
    assert_eq!((result, backend.preset, backend.set.clone()), (Ok(When::Now), Some(0), custom_settings()));
    assert_eq!(notified, [(NativeRowId::GraphicsPreset, LEAF_DISPLAY), (NativeRowId::GraphicsPreset, LEAF_NAME)]);
    assert_eq!(screen.preset(), 0);
    drop(screen);

    let mut backend = Fake { preset_commit: Err(HostError::Io), ..named() };
    let mut screen = Screen::graphics(&backend);
    let (result, notified) = screen.edit(NativeRowId::GraphicsPreset, NativeValue::Index(2), &mut backend);
    assert_eq!((result, backend.preset, backend.preset_commits.as_slice()), (Err(HostError::Io), Some(HIGH_END), [2].as_slice()));
    assert_eq!(notified, [(NativeRowId::GraphicsPreset, LEAF_VALUE)], "only the stepper goes back");
    assert_eq!(screen.preset(), u32::from(HIGH_END));
}

#[test]
fn a_hand_edit_of_a_preset_setting_turns_the_preset_row_to_custom_and_other_edits_keep_it() {
    let named = || Fake { preset: Some(HIGH_END), leaves: &[SettingId::UpscaleQuality], set: custom_settings(), ..Fake::new() };
    let mut backend = named();
    let mut screen = Screen::graphics(&backend);
    let quality = NativeRowId::Setting(SettingId::UpscaleQuality);
    let (result, notified) = screen.edit(quality, NativeValue::Index(3), &mut backend);
    assert_eq!((result, backend.preset, screen.preset()), (Ok(When::Now), Some(0), 0));
    assert_eq!(
        notified,
        [(NativeRowId::GraphicsPreset, LEAF_DISPLAY), (NativeRowId::GraphicsPreset, LEAF_VALUE),
         (NativeRowId::GraphicsPreset, LEAF_NAME), (quality, LEAF_DISPLAY), (quality, LEAF_NAME)]
    );
    assert_eq!(screen.shows(SettingId::UpscaleQuality), Some(3));
    assert_eq!(backend.committed, [(SettingId::UpscaleQuality, 3)]);
    drop(screen);

    let mut backend = named();
    let mut screen = Screen::graphics(&backend);
    let vignette = NativeRowId::Setting(SettingId::Vignette);
    let on = backend.current(SettingId::Vignette).unwrap();
    let (result, notified) = screen.edit(vignette, NativeValue::Bool(on ^ 1), &mut backend);
    assert_eq!((result, backend.preset, screen.preset()), (Ok(When::Now), Some(HIGH_END), u32::from(HIGH_END)));
    assert_eq!(notified, []);
    assert_eq!(backend.committed, [(SettingId::Vignette, on ^ 1)]);
}

#[test]
fn the_preset_row_asks_for_a_restart_only_while_its_backend_says_one_is_pending() {
    let mut backend = Fake { preset: Some(0), ..Fake::new() };
    let mut screen = Screen::graphics(&backend);
    let row = NativeRowId::GraphicsPreset;
    assert!(screen.enabled(row));
    for (choice, takes) in [(3, When::Now), (1, When::Start), (2, When::Now), (5, When::Start)] {
        backend.preset_commit = Ok(takes);
        assert_eq!(screen.edit(row, NativeValue::Index(choice), &mut backend).0, Ok(takes));
        assert_eq!(screen.asks_for_restart(row), takes == When::Start, "preset {choice}");
    }
    backend.preset_commit = Err(HostError::Io);
    assert_eq!(screen.edit(row, NativeValue::Index(4), &mut backend).0, Err(HostError::Io));
    assert!(screen.asks_for_restart(row), "a refused preset leaves the pending restart standing");
    assert_eq!(backend.preset_commits, [3, 1, 2, 5, 4]);
    backend.preset_commit = Ok(When::Now);
    assert_eq!(screen.edit(row, NativeValue::Index(0), &mut backend).0, Ok(When::Now));
    assert!(!screen.asks_for_restart(row));
}

#[test]
fn without_an_lmb_toml_the_preset_row_shows_custom_and_cannot_be_changed() {
    let backend = Fake::new();
    assert_eq!(row_state(catalog::PRESET_INDEX, &backend, None), DISABLED_STATE);
    assert_eq!(row_state(catalog::PRESET_INDEX, &Fake { preset: Some(3), ..Fake::new() }, None), ENABLED_STATE);
    let mut screen = Screen::graphics(&backend);
    assert_eq!(screen.preset(), 0);
}

#[test]
fn the_preset_row_shows_a_lock_badge_only_without_an_lmb_toml_and_its_republish_keeps_editable_siblings_unbadged() {
    let preset = NativeRowId::GraphicsPreset;
    let badge = |screen: &mut Screen, id: NativeRowId| unsafe { read::<u8>(screen.row(id).0, LOCKED_BADGE) };
    let mut screen = Screen::graphics(&Fake::new());
    assert_eq!((badge(&mut screen, preset), screen.enabled(preset)), (1, false));
    drop(screen);

    let mut backend = Fake { preset: Some(0), presets: FAKE_PRESETS, set: custom_settings(), fixed: Some(SettingId::Reflex), ..Fake::new() };
    let mut screen = Screen::graphics(&backend);
    assert_eq!((badge(&mut screen, preset), screen.enabled(preset)), (0, true));
    let (result, _) = screen.edit(preset, NativeValue::Index(u32::from(HIGH_END)), &mut backend);
    assert_eq!((result, backend.preset), (Ok(When::Now), Some(HIGH_END)));
    let snapshot = backend.snapshot();
    let mut editable = 0;
    for (row, index) in screen.title.our_rows() {
        let disabled = row_state(index, &backend, snapshot.as_ref()) == DISABLED_STATE;
        editable += usize::from(!disabled);
        assert_eq!(unsafe { read::<u8>(row, LOCKED_BADGE) }, u8::from(disabled), "{:?}", ROWS[index].id);
    }
    assert!(editable > 10, "{editable}");
    assert_eq!(badge(&mut screen, preset), 0);
    assert_eq!(badge(&mut screen, NativeRowId::Setting(SettingId::Reflex)), 1);
}

#[test]
fn the_preset_rows_info_panel_title_and_body_are_separate_entries_and_the_body_follows_its_restart_note() {
    catalog::register_text().unwrap();
    let index = catalog::PRESET_INDEX;
    let row = &ROWS[index];
    let body_key = || {
        let mut key = 0;
        unsafe { focused_description(&mut key, 0, catalog::cell_address(index)) };
        key
    };
    let entry = |key: u32| crate::ui_text::registered_entry(key).expect("the key is registered");
    let text = |text: &std::ffi::CStr| text.to_str().unwrap().to_owned();
    let restart_text = format!("{} {}", crate::ui_text::GRAPHICS_PRESET_DESCRIPTION, crate::ui_text::GRAPHICS_PRESET_RESTART);
    let mut backend = Fake { preset: Some(0), ..Fake::new() };
    let mut screen = Screen::graphics(&backend);

    let title = entry(row.label_key());
    let body = entry(body_key());
    assert_eq!(body_key(), row.description_key());
    assert_ne!(title.0, body.0);
    assert_eq!((text(title.1), text(body.1)), (crate::ui_text::GRAPHICS_PRESET_LABEL.to_owned(), crate::ui_text::GRAPHICS_PRESET_DESCRIPTION.to_owned()));

    backend.preset_commit = Ok(When::Start);
    assert_eq!(screen.edit(NativeRowId::GraphicsPreset, NativeValue::Index(1), &mut backend).0, Ok(When::Start));
    assert!(screen.asks_for_restart(NativeRowId::GraphicsPreset));
    assert_eq!(body_key(), row.restart_key());
    let restart = entry(body_key());
    assert_ne!(restart.0, body.0);
    assert_eq!(text(restart.1), restart_text);
    assert_eq!(entry(row.label_key()), title);
    assert_eq!(text(body.1), crate::ui_text::GRAPHICS_PRESET_DESCRIPTION);

    backend.preset_commit = Ok(When::Now);
    assert_eq!(screen.edit(NativeRowId::GraphicsPreset, NativeValue::Index(0), &mut backend).0, Ok(When::Now));
    assert!(!screen.asks_for_restart(NativeRowId::GraphicsPreset));
    assert_eq!(body_key(), row.description_key());
    assert_eq!(entry(body_key()), body);
    assert_eq!(text(restart.1), restart_text);
}

#[test]
fn the_row_visitor_walks_every_shown_row_and_republishing_leaves_the_titles_own_rows_alone() {
    let mut title = Title::new();
    let backend = Fake::new();
    run_build(&mut title, DISPLAY_TAB, &backend, 8);
    let _alone = alone();
    let natives = title.natives();
    let rows = title.rows();
    let ours: Vec<usize> = title.our_rows().into_iter().map(|(row, _)| row as usize).collect();
    let (shown, stock): (Vec<usize>, Vec<usize>) = unsafe {
        let all: Vec<*mut u8> = groups(rows).flat_map(|group| group_rows(group)).collect();
        let stock: Vec<*mut u8> = all.iter().copied().filter(|&row| row_of(row).is_none()).collect();
        assert!(stock.len() >= 2, "{}", stock.len());
        write(stock[0], STATE, HIDDEN_STATE);
        stock[1..].iter().for_each(|&row| write(row, STATE, ENABLED_STATE));
        groups(rows).for_each(|group| write(group, 0x18, 1u8));
        let shown = all.iter().filter(|&&row| read::<u8>(row, STATE) != HIDDEN_STATE).map(|&row| row as usize);
        (shown.collect(), stock.into_iter().map(|row| row as usize).collect())
    };
    assert_eq!(shown.len(), ours.len() + stock.len() - 1);

    let mut seen = Vec::new();
    let mut each = |row: *mut u8, path: *mut c_void| {
        assert_eq!(path as usize, VISIT_PATH);
        seen.push(row as usize);
    };
    let mut visit = Visit { reached: false, row: &mut each };
    let context = &raw mut visit;
    let visitor = Visitor { context: context.cast(), call: visit_row, copy: visitor_idle, drop: visitor_idle };
    let mut reached = Vec::new();
    for position in 0..shown.len() as i32 + 4 {
        unsafe {
            (&raw mut (*context).reached).write(false);
            (natives.visit)(rows, position, &visitor);
            reached.push((&raw const (*context).reached).read());
        }
    }
    assert_eq!(reached, (0..shown.len() + 4).map(|position| position < shown.len()).collect::<Vec<_>>());
    assert_eq!(seen, shown);

    let bytes = |row: usize| unsafe { read::<[u64; ROW_WORDS]>(row as *const u8, 0) };
    let before: Vec<_> = stock.iter().map(|&row| bytes(row)).collect();
    let mut changed = Fake::new();
    for (_, index) in title.our_rows() {
        if let NativeRowId::Setting(id) = ROWS[index].id {
            changed.put(id, if id.spec().default == 0 { 1 } else { 0 });
        }
    }
    log(|log| log.published.clear());
    unsafe { republish(&natives, title.provider(), &changed, None) };
    let published = log(|log| std::mem::take(&mut log.published));
    let owner = |field: usize| ours.iter().position(|&row| (row..row + ROW_WORDS * 8).contains(&field));
    assert!(published.iter().all(|&(field, _, _)| owner(field).is_some()), "{published:?}");
    for (position, &(_, index)) in title.our_rows().iter().enumerate() {
        if matches!(ROWS[index].id, NativeRowId::Setting(_)) {
            assert!(published.iter().any(|&(field, _, _)| owner(field) == Some(position)), "{:?}", ROWS[index].id);
        }
    }
    assert_eq!(stock.iter().map(|&row| bytes(row)).collect::<Vec<_>>(), before);
}

#[test]
fn reset_debounce_stages_rapid_steps_and_flushes_once_on_deadline_blur_or_close() {
    let _serial = alone();
    let mut title = Title::new();
    let mut backend = Fake::new();
    build_tab(&mut title, GRAPHICS_TAB, &backend, 12, None);
    let natives = title.natives();
    let provider = title.provider();
    let upscaler_idx = row_index(SettingId::Upscaler);
    let preset_idx = catalog::PRESET_INDEX;
    let vignette_idx = row_index(SettingId::Vignette);
    let debounce = Duration::from_millis(450);

    let mut stager: Option<StagedReset> = None;
    let t0 = Instant::now();

    // Rapid Left/Right stepping on Reset-class Upscaler stages 0 commits until deadline.
    unsafe {
        write(provider, offsets::FOCUSED_ITEM_INDEX, 5i32);
        for (step, choice) in [1u32, 2, 3, 1].into_iter().enumerate() {
            catalog::store_native(upscaler_idx, NativeValue::Index(choice)).unwrap();
            let at = t0 + Duration::from_millis(step as u64 * 100);
            let res = apply_debounced(
                &natives,
                provider,
                upscaler_idx,
                &mut backend,
                None,
                &mut stager,
                at,
                debounce,
            );
            assert_eq!(res, Ok(When::Reset));
            assert!(backend.committed.is_empty(), "step {step} must not fire a reset");
        }
        // 449 ms after the last step (at 300ms): still staged, 0 commits.
        assert!(
            poll_staged_reset_with(
                &natives,
                provider,
                &mut backend,
                None,
                &mut stager,
                t0 + Duration::from_millis(749),
            )
            .is_none()
        );
        assert!(backend.committed.is_empty());

        // At 450 ms settle deadline (750ms): flushes ONCE with the final choice (1).
        assert!(
            poll_staged_reset_with(
                &natives,
                provider,
                &mut backend,
                None,
                &mut stager,
                t0 + Duration::from_millis(750),
            )
            .is_some()
        );
        assert_eq!(backend.committed, vec![(SettingId::Upscaler, 1)]);
        assert!(stager.is_none());

        // Focusing a different row flushes a staged GraphicsPreset immediately.
        backend.preset = Some(1);
        catalog::store_native(preset_idx, NativeValue::Index(3)).unwrap();
        let _ = apply_debounced(&natives, provider, preset_idx, &mut backend, None, &mut stager, t0, debounce);
        assert!(backend.preset_commits.is_empty());
        write(provider, offsets::FOCUSED_ITEM_INDEX, 6i32);
        assert!(
            poll_staged_reset_with(
                &natives,
                provider,
                &mut backend,
                None,
                &mut stager,
                t0 + Duration::from_millis(50),
            )
            .is_some()
        );
        assert_eq!(backend.preset_commits, vec![3]);

        // Closing Settings flushes a staged RrMode immediately.
        let rr_idx = row_index(SettingId::RrMode);
        catalog::store_native(rr_idx, NativeValue::Index(2)).unwrap();
        let _ = apply_debounced(&natives, provider, rr_idx, &mut backend, None, &mut stager, t0, debounce);
        assert_eq!(backend.committed.len(), 1);
        assert!(flush_staged_reset_with(&natives, provider, &mut backend, None, &mut stager).is_some());
        assert_eq!(backend.committed.last(), Some(&(SettingId::RrMode, 2)));

        // Non-Reset rows commit immediately without staging.
        catalog::store_native(vignette_idx, NativeValue::Bool(1)).unwrap();
        let _ = apply_debounced(&natives, provider, vignette_idx, &mut backend, None, &mut stager, t0, debounce);
        assert!(stager.is_none());
        assert_eq!(backend.committed.last(), Some(&(SettingId::Vignette, 1)));
    }
}

#[test]
fn build_dedupe_skips_identical_tab_within_900ms_and_rebuilds_when_dirty_or_expired() {
    let mut dedupe = BuildDedupe::new();
    let t0 = Instant::now();
    let rows_a = 0x1000usize;
    let rows_b = 0x2000usize;

    // First build always runs.
    assert!(!dedupe.should_skip(rows_a, CONTROLS_TAB, CONTROLS_TAB, 3, t0, true));
    // Identical (rows, tab) 733 ms later (the Rockstar double BUILD_ROWS pattern) is skipped.
    assert!(dedupe.should_skip(rows_a, CONTROLS_TAB, CONTROLS_TAB, 3, t0 + Duration::from_millis(733), true));
    // Opt-out disables deduplication immediately.
    assert!(!dedupe.should_skip(rows_a, CONTROLS_TAB, CONTROLS_TAB, 3, t0 + Duration::from_millis(750), false));
    // After 900 ms window, rebuilds normally.
    assert!(!dedupe.should_skip(rows_a, CONTROLS_TAB, CONTROLS_TAB, 3, t0 + Duration::from_millis(1700), true));
    // Empty groups or cleared BUILT_TAB never skip.
    assert!(!dedupe.should_skip(rows_a, CONTROLS_TAB, CONTROLS_TAB, 0, t0 + Duration::from_millis(1750), true));
    // Dirty flag (e.g. F5 hot-reload or Settings close) forces rebuild.
    dedupe.mark_dirty();
    assert!(!dedupe.should_skip(rows_a, CONTROLS_TAB, CONTROLS_TAB, 3, t0 + Duration::from_millis(1760), true));
    // Different tab or different rows pointer always rebuilds.
    assert!(!dedupe.should_skip(rows_a, DISPLAY_TAB, DISPLAY_TAB, 3, t0 + Duration::from_millis(1770), true));
    assert!(!dedupe.should_skip(rows_b, DISPLAY_TAB, DISPLAY_TAB, 3, t0 + Duration::from_millis(1780), true));
    // Clear call (tab == 0) never skips.
    assert!(!dedupe.should_skip(rows_b, 0, 0, 0, t0 + Duration::from_millis(1790), true));
}

#[test]
fn live_preview_heals_focus_stops_restores_postfx_and_syncs_unfocused_switch_ui() {
    use std::sync::Mutex;

    static POSTFX_LOG: Mutex<Vec<(&'static str, u32, u32)>> = Mutex::new(Vec::new());
    static FOCUS_HEALED: AtomicBool = AtomicBool::new(false);

    unsafe extern "system" fn mock_stop(hash: u32, p2: u32) {
        POSTFX_LOG.lock().unwrap().push(("stop", hash, p2));
    }
    unsafe extern "system" fn mock_start(hash: u32, p2: u32, _p3: u32, strength: f32, _p5: u8) {
        assert!((strength - 1.0).abs() < 1e-6);
        POSTFX_LOG.lock().unwrap().push(("start", hash, p2));
    }
    fn mock_heal_focus() {
        FOCUS_HEALED.store(true, Ordering::Release);
    }

    let _serial = alone();
    POSTFX_LOG.lock().unwrap().clear();
    FOCUS_HEALED.store(false, Ordering::Release);

    let base = 0x140000000usize;
    let mut component = preview_provider(base);
    let p = unsafe { component.as_mut_ptr().add(offsets::COMPONENT_PROVIDER) };
    let published = Box::new(p as usize);
    let entries = Box::new([0u64; 2]);
    let manager = Box::new([0, 0, 0, 0, entries.as_ptr() as usize, 1]);
    let manager_slot = Box::new(manager.as_ptr() as usize);
    let preview = preview::Preview::new(
        base,
        (&*published as *const usize) as usize,
        (&*manager_slot as *const usize) as usize,
        visibility_setter,
        current_subscreen,
    )
    .with_postfx(preview::PostFxHooks { stop: mock_stop, start: mock_start })
    .with_pause_menu_live(|| true)
    .with_focus_healer(mock_heal_focus);

    // Enable Live Preview: heals focus and stops Pause PostFX 0xf4089660 once.
    assert!(unsafe { preview.set(p as usize, true) });
    assert!(FOCUS_HEALED.load(Ordering::Acquire), "preview.set must heal focus");
    assert_eq!(
        *POSTFX_LOG.lock().unwrap(),
        vec![("stop", offsets::PAUSE_POSTFX_HASH, 0)]
    );

    // Calling set(true) again while active is idempotent (no duplicate PostFX stop).
    assert!(unsafe { preview.set(p as usize, true) });
    assert_eq!(POSTFX_LOG.lock().unwrap().len(), 1);

    // Build Display tab with Live Preview active, focus another row, then auto-reset.
    let mut title = Title::new();
    let backend = Fake::new();
    build_tab(&mut title, DISPLAY_TAB, &backend, 8, Some(&preview));
    let preview_row = title
        .our_rows()
        .into_iter()
        .find(|&(_, idx)| idx == catalog::PREVIEW_INDEX)
        .map(|(row, _)| row)
        .expect("Live Preview row exists");
    assert_eq!(unsafe { read::<u8>(preview_row, FIELDS) }, 1);

    // Auto-reset (e.g. subscreen/focus loss) restores PostFX 0xf4089660 and clears cell.
    assert_eq!(unsafe { preview.after_update(p as usize, false) }, Some(p as usize));
    assert!(!preview.active());
    assert_eq!(
        *POSTFX_LOG.lock().unwrap(),
        vec![
            ("stop", offsets::PAUSE_POSTFX_HASH, 0),
            ("start", offsets::PAUSE_POSTFX_HASH, 0),
        ]
    );

    // Targeted republish_row syncs the unfocused Live Preview row UI straight back to Off (0).
    let natives = title.natives();
    assert!(unsafe { republish_row(&natives, title.provider(), catalog::PREVIEW_INDEX, &backend) });
    assert_eq!(unsafe { read::<u8>(preview_row, FIELDS) }, 0);
    assert_eq!(unsafe { read::<u8>(preview_row, FIELDS + 4) }, 0);
}

#[test]
fn apply_and_shutdown_staged_reset_flush_mark_build_dirty_and_commit_without_ui_provider() {
    let _serial = alone();
    let mut title = Title::new();
    let mut backend = Fake::new();
    build_tab(&mut title, GRAPHICS_TAB, &backend, 8, None);
    let natives = title.natives();
    let provider = title.provider();
    let rr_idx = ROWS
        .iter()
        .position(|r| r.id == NativeRowId::Setting(SettingId::RrMode))
        .expect("RrMode row");

    // Prime BUILD_DEDUPE so a duplicate build within 900ms would normally be skipped.
    let rows_addr = 0x3000usize;
    let t0 = Instant::now();
    {
        let mut dedupe = BUILD_DEDUPE.lock().unwrap_or_else(|e| e.into_inner());
        assert!(!dedupe.should_skip(rows_addr, GRAPHICS_TAB, GRAPHICS_TAB, 3, t0, true));
        assert!(dedupe.should_skip(
            rows_addr,
            GRAPHICS_TAB,
            GRAPHICS_TAB,
            3,
            t0 + Duration::from_millis(100),
            true,
        ));
    }

    // Flushing a staged reset via apply() must invalidate BUILD_DEDUPE immediately.
    let mut stager = None;
    unsafe {
        catalog::store_native(rr_idx, NativeValue::Index(1)).unwrap();
        let _ = apply_debounced(
            &natives,
            provider,
            rr_idx,
            &mut backend,
            None,
            &mut stager,
            t0,
            Duration::from_millis(450),
        );
        assert!(flush_staged_reset_with(&natives, provider, &mut backend, None, &mut stager).is_some());
    }
    assert_eq!(backend.committed.last(), Some(&(SettingId::RrMode, 1)));
    {
        let mut dedupe = BUILD_DEDUPE.lock().unwrap_or_else(|e| e.into_inner());
        assert!(
            !dedupe.should_skip(
                rows_addr,
                GRAPHICS_TAB,
                GRAPHICS_TAB,
                3,
                t0 + Duration::from_millis(200),
                true,
            ),
            "staged reset flush must mark BUILD_DEDUPE dirty"
        );
    }

    // Shutdown flush commits staged Reset edit directly to backend (no provider deref)
    // and marks BUILD_DEDUPE dirty.
    unsafe {
        catalog::store_native(rr_idx, NativeValue::Index(2)).unwrap();
    }
    let res = flush_staged_reset_backend_only(rr_idx, &mut backend);
    assert!(res.is_some());
    assert_eq!(backend.committed.last(), Some(&(SettingId::RrMode, 2)));
    {
        let mut dedupe = BUILD_DEDUPE.lock().unwrap_or_else(|e| e.into_inner());
        assert!(!dedupe.should_skip(
            rows_addr,
            GRAPHICS_TAB,
            GRAPHICS_TAB,
            3,
            t0 + Duration::from_millis(250),
            true,
        ));
    }
}

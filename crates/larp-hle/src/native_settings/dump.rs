//! Passive, bounded snapshots of the native Settings provider and its commit traffic.

use std::ffi::c_void;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use larp_loader::LoadedImage;
use windows_sys::Win32::System::Diagnostics::Debug::ReadProcessMemory;
use windows_sys::Win32::System::Memory::{
    MEM_COMMIT, MEMORY_BASIC_INFORMATION, PAGE_EXECUTE_READ, PAGE_EXECUTE_READWRITE,
    PAGE_EXECUTE_WRITECOPY, PAGE_GUARD, PAGE_READONLY, PAGE_READWRITE, PAGE_WRITECOPY,
    VirtualQuery,
};
use windows_sys::Win32::System::Threading::GetCurrentProcess;

use super::offsets::PROVIDER_LEN;
use super::{install_detour, offsets};
use crate::{settings::lmb_config::write_atomic_bytes, ui_text};

const SHA_PREFIX: &str = "e95020b2";
const MAX_DUMPS: usize = 10;
const MAX_GROUPS: usize = 64;
const MAX_ITEMS: usize = 256;
const MAX_CATEGORIES: usize = 64;
const STABLE_FRAMES: u8 = 30;
const PHASE2_DURATION: Duration = Duration::from_secs(10);
const CATEGORY_LIST: usize = 0xef0;
pub(super) const ROWS_PROVIDER: usize = 0x1008;
const CATEGORY_INDEX: usize = 0x1b6c;
const FOCUSED_ITEM: usize = 0x1b70;
pub(super) const SETTINGS_BLOCK: usize = 0x10;
const SETTINGS_BLOCK_LEN: usize = 0x6f8;
const ROW_BYTES: usize = 0x98;
const SCREEN_ENTRY_BYTES: usize = 0x10;

static ENABLED: AtomicBool = AtomicBool::new(false);
static DUMP: Mutex<Option<Dump>> = Mutex::new(None);
static ORIGINAL_POST: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_APPLY: AtomicUsize = AtomicUsize::new(0);
static LARP_ROWS: AtomicBool = AtomicBool::new(false);

mod phase2;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Snapshot,
    Trace,
}

fn mode(value: Option<&str>) -> Option<Mode> {
    match value.map(str::trim) {
        Some("1") => Some(Mode::Snapshot),
        Some("2") => Some(Mode::Trace),
        _ => None,
    }
}

fn log_dir() -> std::io::Result<PathBuf> {
    let exe = std::env::current_exe()?;
    let dir = exe.parent().unwrap_or(Path::new("."));
    let bin = dir
        .file_name()
        .is_some_and(|name| name.eq_ignore_ascii_case("bin"));
    Ok(if bin {
        dir.parent().unwrap_or(dir)
    } else {
        dir
    }
    .join("logs"))
}

pub(super) unsafe fn install(image: &LoadedImage, text_installed: bool, apply_owned: bool) {
    LARP_ROWS.store(apply_owned, Ordering::Release);
    let Some(mode) = mode(std::env::var("LARP_UI_DUMP").ok().as_deref()) else {
        return;
    };
    let dir = match log_dir() {
        Ok(dir) => dir,
        Err(error) => {
            tracing::warn!(%error, "UI dump could not locate the logs directory");
            return;
        }
    };
    if mode == Mode::Trace {
        if text_installed && let Err(why) = ui_text::register_observer(phase2::text) {
            tracing::warn!(why, "UI dump text observation skipped");
        }
        // SAFETY: the mapped, known title is idle and both callbacks match the original ABI.
        unsafe {
            install_detour(
                image,
                offsets::POST_CHANGE,
                &offsets::POST_CHANGE_PROLOGUE,
                post_change as *const () as usize,
                &ORIGINAL_POST,
            );
            if !apply_owned {
                install_detour(
                    image,
                    offsets::APPLY_CHANGE,
                    &offsets::APPLY_CHANGE_PROLOGUE,
                    apply_change as *const () as usize,
                    &ORIGINAL_APPLY,
                );
            }
        }
    }
    let image_size = image.info().size_of_image as usize;
    let dump = Dump {
        base: image.base(),
        image_size,
        dir,
        mode,
        stable: Stability::default(),
        seen: Vec::new(),
    };
    tracing::info!(path = %dump.dir.display(), "UI dump armed");
    *DUMP.lock().unwrap_or_else(|e| e.into_inner()) = Some(dump);
    ENABLED.store(true, Ordering::Release);
}

unsafe extern "system" fn post_change(data_ptr: *const c_void) {
    phase2::post(data_ptr as usize);
    // SAFETY: the detour published the verified one-argument void trampoline.
    let original = unsafe {
        std::mem::transmute::<usize, unsafe extern "system" fn(*const c_void)>(
            ORIGINAL_POST.load(Ordering::Acquire),
        )
    };
    // SAFETY: forwarded unchanged from the title.
    unsafe { original(data_ptr) };
}

pub(super) fn observe_apply(data_ptr: usize) {
    phase2::apply(data_ptr);
}

unsafe extern "system" fn apply_change(provider: *mut c_void, data_ptr: *const c_void) {
    phase2::apply(data_ptr as usize);
    // SAFETY: the detour published the verified two-argument void trampoline.
    let original = unsafe {
        std::mem::transmute::<usize, unsafe extern "system" fn(*mut c_void, *const c_void)>(
            ORIGINAL_APPLY.load(Ordering::Acquire),
        )
    };
    // SAFETY: forwarded unchanged from the title, including any future unbound addresses.
    unsafe { original(provider, data_ptr) };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Category {
    provider: usize,
    index: i32,
    live_preview: bool,
}

#[derive(Default)]
struct Stability {
    last: Option<Category>,
    frames: u8,
}

impl Stability {
    fn observe(&mut self, sample: Option<Category>) -> Option<Category> {
        if sample != self.last {
            self.last = sample;
            self.frames = 0;
        }
        let category = sample.filter(|category| category.index >= 0)?;
        self.frames = self.frames.saturating_add(1);
        (self.frames >= STABLE_FRAMES).then_some(category)
    }
}

struct Dump {
    base: usize,
    image_size: usize,
    dir: PathBuf,
    mode: Mode,
    stable: Stability,
    seen: Vec<(i32, bool)>,
}

pub fn poll_frame() {
    if !ENABLED.load(Ordering::Relaxed) {
        return;
    }
    let mut state = DUMP.lock().unwrap_or_else(|e| e.into_inner());
    let Some(dump) = state.as_mut() else {
        return;
    };
    phase2::finish_if_due(&dump.dir, Instant::now());
    if dump.seen.len() < MAX_DUMPS {
        dump.poll();
    }
    if dump.seen.len() == MAX_DUMPS && !phase2::active() {
        ENABLED.store(false, Ordering::Relaxed);
    }
}

impl Dump {
    fn active_category(&self) -> Option<Category> {
        let provider =
            read_at::<8>(self.base, offsets::SETTINGS_PROVIDER).map(usize::from_le_bytes)?;
        if provider == 0 || !screen_on_stack(self.base)? {
            return None;
        }
        let index = read_at::<4>(provider, CATEGORY_INDEX).map(i32::from_le_bytes)?;
        Some(Category { provider, index, live_preview: super::preview::active_for(provider) })
    }

    fn poll(&mut self) {
        let sample = self.active_category();
        let Some(category) = self.stable.observe(sample) else {
            return;
        };
        let key = (category.index, category.live_preview);
        if self.seen.contains(&key) {
            return;
        }
        let Some(json) = self.snapshot(category) else {
            return;
        };
        // The present callback and the title UI can be on different threads.
        // Discard a snapshot collected across a category or screen change.
        if self.active_category() != Some(category) {
            self.stable.observe(None);
            return;
        }
        let stamp = unix_time();
        let suffix = if category.live_preview { "_preview" } else { "" };
        let path = self.dir.join(format!("ui_dump_{stamp}_{}{suffix}.json", category.index));
        if write_dump(&path, &json) && self.mode == Mode::Trace {
            phase2::start(self.base, stamp, Instant::now());
        }
        // One write attempt per category, even on disk failure.
        self.seen.push(key);
    }

    fn snapshot(&self, category: Category) -> Option<String> {
        let p = category.provider;
        let provider = read_at::<PROVIDER_LEN>(p, 0)?;
        let comp_vt = read_at::<8>(p.checked_sub(0x80)?, 0).map(usize::from_le_bytes)?;
        let [p_vt0, p_vt8, comp_vt] = [word(&provider, 0), word(&provider, 8), comp_vt]
            .map(|vtable| vtable.checked_sub(self.base));
        if [p_vt0, p_vt8, comp_vt]
            != [
                Some(offsets::PROVIDER_VT0),
                Some(offsets::PROVIDER_VT8),
                Some(offsets::COMPONENT_VT),
            ]
            || i32::from_le_bytes(field(&provider, CATEGORY_INDEX)) != category.index
        {
            return None;
        }
        let bg_visible = provider[offsets::BACKGROUND_VISIBLE];
        let info_panel_visible = provider[offsets::INFO_PANEL_VISIBLE];
        // An active sample can land between a stock InfoPanel write and the
        // update hook. Keep waiting for a snapshot of both hidden bindings.
        if category.live_preview && (bg_visible != 0 || info_panel_visible != 0) {
            return None;
        }
        let cats = List::at(&provider, CATEGORY_LIST);
        let groups = List::at(&provider, ROWS_PROVIDER + 0x218);
        let mut out = String::new();
        writeln!(out, "{{\"build_sha256_prefix\":\"{SHA_PREFIX}\",\"P\":{},\"P_vt0\":{},\"P_vt8\":{},\"comp_vt\":{},",
            hex(Some(p)), hex(p_vt0), hex(p_vt8), hex(comp_vt)).unwrap();
        writeln!(
            out,
            "\"current_category_index\":{},\"focused_item_index\":{},",
            category.index,
            i32::from_le_bytes(field(&provider, FOCUSED_ITEM))
        )
        .unwrap();
        writeln!(out, "\"rows_provider\":{{\"tab\":{},\"groups_count\":{},\"total_item_count\":{},\"setting_count\":{}}},",
            hex(Some(dword(&provider, ROWS_PROVIDER + 0x22c) as usize)), groups.count,
            dword(&provider, 0x1130), dword(&provider, 0x1230)).unwrap();
        writeln!(out, "\"live_preview\":{},\"bg_visible\":{bg_visible},\"info_panel_visible\":{info_panel_visible},", category.live_preview).unwrap();
        out.push_str("\"categories\":[");
        for i in 0..cats.limit(MAX_CATEGORIES) {
            comma(&mut out, i);
            let item = read_at::<8>(cats.items, i * 8).map(usize::from_le_bytes);
            let bytes = item.and_then(|item| read_at::<0x48>(item, 0));
            let vt = bytes.as_ref().and_then(|bytes| self.rva(word(bytes, 0)));
            let raw = bytes.as_ref().map(|bytes| &bytes[0x30..0x48]);
            write!(
                out,
                "{{\"item\":{},\"vt\":{},\"raw_0x30_0x48\":{}}}",
                hex(item),
                hex(vt),
                bytes_hex(raw)
            )
            .unwrap();
        }
        out.push_str("],\n\"groups\":[");
        for i in 0..groups.limit(MAX_GROUPS) {
            comma(&mut out, i);
            let Some(group) = read_at::<0x20>(groups.items, i * 0x20) else {
                out.push_str("null");
                continue;
            };
            write!(
                out,
                "{{\"name\":{},\"items\":[",
                hex(Some(dword(&group, 0x10) as usize))
            )
            .unwrap();
            let items = List::at(&group, 0);
            for j in 0..items.limit(MAX_ITEMS) {
                comma(&mut out, j);
                let row = read_at::<8>(items.items, j * 8).map(usize::from_le_bytes);
                let bytes = row.and_then(|row| read_at::<ROW_BYTES>(row, 0));
                self.write_row(&mut out, p, row, bytes.as_ref());
            }
            out.push_str("]}");
        }
        out.push_str("]}\n");
        Some(out)
    }

    fn rva(&self, address: usize) -> Option<usize> {
        address
            .checked_sub(self.base)
            .filter(|&offset| offset < self.image_size)
    }

    fn write_row(
        &self,
        out: &mut String,
        provider: usize,
        row: Option<usize>,
        bytes: Option<&[u8; ROW_BYTES]>,
    ) {
        let read = |offset| bytes.map(|bytes| word(bytes, offset));
        let vt = [0, 8, 0x10, 0x60].map(|offset| {
            hex(read(offset).and_then(|ptr| self.rva(ptr).or_else(|| larp_vtable(ptr))))
        });
        let larp_row = read(0x50)
            .and_then(|ptr| super::catalog::is_larp_cell(ptr as *const c_void))
            .map_or_else(|| "null".to_owned(), |id| format!("\"{id:?}\""));
        let name = bytes.map(|bytes| dword(bytes, 0x1c) as usize);
        let desc = bytes.map(|bytes| dword(bytes, 0x20) as usize);
        let data_ptr = read(0x50);
        let block_off = data_ptr
            .and_then(|ptr| ptr.checked_sub(provider + SETTINGS_BLOCK))
            .filter(|&offset| offset < SETTINGS_BLOCK_LEN);
        write!(out,
            concat!(
                "{{\"row\":{},\"larp_row\":{},\"vt\":[{},{},{},{}],\"name\":{},\"desc\":{},\"state38\":{},\"enabled\":{},\"b3a\":{},",
                "\"member_handle\":[{},{}],\"data_ptr\":{},\"data_block_off\":{},\"raw_0x00_0x98\":{}}}"
            ),
            hex(row), larp_row, vt[0], vt[1], vt[2], vt[3], hex(name), hex(desc),
            number(bytes.map(|bytes| bytes[0x38])), number(bytes.map(|bytes| bytes[0x39])),
            number(bytes.map(|bytes| bytes[0x3a])), hex(read(0x40)), hex(read(0x48)),
            hex(data_ptr), hex(block_off), bytes_hex(bytes.map(|bytes| bytes.as_slice())),
        ).unwrap();
    }
}

fn larp_vtable(address: usize) -> Option<usize> {
    if LARP_ROWS.load(Ordering::Acquire) {
        super::rows::cloned_source(address)
    } else {
        None
    }
}

fn screen_on_stack(base: usize) -> Option<bool> {
    let manager = usize::from_le_bytes(read_at::<8>(base, offsets::UI_MANAGER)?);
    let screen_list = read_at::<10>(manager, 0x20)?;
    let stack = word(&screen_list, 0);
    let mut lo = 0;
    let mut hi = usize::from(u16::from_le_bytes(field(&screen_list, 8)));
    // FUN_14006e5d0 binary-searches 16-byte entries by hash and requires a live +8 pointer.
    // The diagnostic only reads those entries and never invokes the screen's virtual methods.
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        let entry = read_at::<SCREEN_ENTRY_BYTES>(stack, mid * SCREEN_ENTRY_BYTES)?;
        match dword(&entry, 0).cmp(&offsets::SETTINGS_SCREEN) {
            std::cmp::Ordering::Less => lo = mid + 1,
            std::cmp::Ordering::Greater => hi = mid,
            std::cmp::Ordering::Equal => return Some(word(&entry, 8) != 0),
        }
    }
    Some(false)
}

struct List {
    capacity: u32,
    count: u32,
    items: usize,
}

impl List {
    fn at(bytes: &[u8], offset: usize) -> Self {
        Self {
            capacity: dword(bytes, offset),
            count: dword(bytes, offset + 4),
            items: word(bytes, offset + 8),
        }
    }

    fn limit(&self, maximum: usize) -> usize {
        if self.items == 0 {
            0
        } else {
            (self.count.min(self.capacity) as usize).min(maximum)
        }
    }
}

fn field<const N: usize>(bytes: &[u8], offset: usize) -> [u8; N] {
    bytes[offset..offset + N]
        .try_into()
        .expect("field within a verified layout")
}

fn word(bytes: &[u8], offset: usize) -> usize {
    usize::from_le_bytes(field(bytes, offset))
}

fn dword(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(field(bytes, offset))
}

pub(super) fn readable(address: usize, len: usize) -> bool {
    let Some(end) = address.checked_add(len).filter(|_| address != 0) else {
        return false;
    };
    let mut cursor = address;
    while cursor < end {
        let mut info = MEMORY_BASIC_INFORMATION::default();
        // SAFETY: VirtualQuery only writes to the supplied local structure.
        let len = unsafe {
            VirtualQuery(
                cursor as *const c_void,
                &mut info,
                size_of::<MEMORY_BASIC_INFORMATION>(),
            )
        };
        if len == 0 || info.State != MEM_COMMIT || info.Protect & PAGE_GUARD != 0 {
            return false;
        }
        if !matches!(
            info.Protect & 0xff,
            PAGE_READONLY
                | PAGE_READWRITE
                | PAGE_WRITECOPY
                | PAGE_EXECUTE_READ
                | PAGE_EXECUTE_READWRITE
                | PAGE_EXECUTE_WRITECOPY
        ) {
            return false;
        }
        let Some(region_end) = (info.BaseAddress as usize).checked_add(info.RegionSize) else {
            return false;
        };
        if region_end <= cursor {
            return false;
        }
        cursor = region_end;
    }
    true
}

pub(super) fn read_at<const N: usize>(base: usize, offset: usize) -> Option<[u8; N]> {
    let address = base.checked_add(offset)?;
    if base == 0 || !readable(address, N) {
        return None;
    }
    let mut bytes = [0u8; N];
    let mut copied = 0;
    // SAFETY: the output has N bytes. ReadProcessMemory handles a title page disappearing
    // between VirtualQuery and the copy, without directly dereferencing a title pointer.
    let ok = unsafe {
        ReadProcessMemory(
            GetCurrentProcess(),
            address as *const c_void,
            bytes.as_mut_ptr().cast(),
            N,
            &mut copied,
        )
    };
    (ok != 0 && copied == N).then_some(bytes)
}

fn comma(out: &mut String, index: usize) {
    if index != 0 {
        out.push(',');
    }
}

fn hex(value: Option<usize>) -> String {
    value.map_or_else(|| "null".to_owned(), |value| format!("\"{value:#x}\""))
}

fn number(value: Option<u8>) -> String {
    value.map_or_else(|| "null".to_owned(), |value| value.to_string())
}

fn bytes_hex(bytes: Option<&[u8]>) -> String {
    let Some(bytes) = bytes else {
        return "null".to_owned();
    };
    let mut out = String::with_capacity(bytes.len() * 2 + 2);
    out.push('"');
    for byte in bytes {
        write!(out, "{byte:02x}").unwrap();
    }
    out.push('"');
    out
}

fn unix_time() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn write_dump(path: &Path, json: &str) -> bool {
    match write_atomic_bytes(path, json.as_bytes()) {
        Ok(()) => {
            tracing::info!(path = %path.display(), "UI dump written");
            true
        }
        Err(error) => {
            tracing::warn!(path = %path.display(), %error, "UI dump could not be written");
            false
        }
    }
}

#[cfg(test)]
mod tests;

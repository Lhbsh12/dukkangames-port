//! Shared title UI text resolver. Registered strings remain valid for the process lifetime.

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::ffi::{CStr, CString, c_char};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{LazyLock, OnceLock, RwLock};

use larp_loader::{LoadedImage, detour};

pub(crate) const LIVE_PREVIEW_LABEL: &str = "Live Preview";
pub(crate) const LIVE_PREVIEW_DESCRIPTION: &str =
    "Hides the dark menu backdrop and info panel so you can see changes on the scene behind Settings. Automatically resets when you close Settings.";
pub(crate) const GRAPHICS_PRESET_LABEL: &str = "Graphics Preset";
pub(crate) const GRAPHICS_PRESET_DESCRIPTION: &str =
    "Applies a balanced graphics preset (Low-End PC, Series S, Series X, PS5 Pro, or High-End PC) matching the launcher. Keeps your resolution, HDR, controls, and visual toggles.";
pub(crate) const GRAPHICS_PRESET_RESTART: &str = "Restart the game to apply console tier and quality changes.";
pub(crate) const GRAPHICS_PRESET_OPTIONS: [&str; 6] =
    ["Custom", "Low-End PC", "Series S", "Series X", "PS5 Pro", "High-End PC"];

pub const TEXT_LOOKUP: u32 = 0x0375_d280;
pub const TEXT_LOOKUP_PROLOGUE: [u8; 7] = [0x56, 0x57, 0x53, 0x48, 0x83, 0xec, 0x40];
pub const TEXT_ENTRY: u32 = 0x0375_80d0;
pub const TEXT_ENTRY_PROLOGUE: [u8; 16] = [
    0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53, 0x48, 0x83, 0xec, 0x78,
];
pub const TEXT_HANDLE_RELEASE: u32 = 0x009b_31b0;

type LookupText = unsafe extern "system" fn(*mut u8, u32, u32) -> *const c_char;
type FindEntry = unsafe extern "system" fn(*mut u64, u32, u8, *mut u64) -> *mut TextEntry;
type ReleaseHandle = unsafe extern "system" fn(*mut u64);
type Resolver = fn(&Lookup<'_>) -> Option<&'static CStr>;
static ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_ENTRY: AtomicUsize = AtomicUsize::new(0);
static RELEASE: AtomicUsize = AtomicUsize::new(0);
static ENTRY_HOOKED: AtomicBool = AtomicBool::new(false);
static INSTALL: OnceLock<Result<(), &'static str>> = OnceLock::new();
static OBSERVER: OnceLock<fn(TextEvent)> = OnceLock::new();

/// Which title caller asked for a key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum TextPath {
    Lookup,
    Entry,
}

/// Who answered a key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Served {
    Larp,
    Stock,
    Missing,
}

/// One observed text request.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct TextEvent {
    pub key: u32,
    pub policy: u32,
    pub path: TextPath,
    pub served: Served,
}

fn observe(key: u32, policy: u32, path: TextPath, served: Served) {
    if let Some(observer) = OBSERVER.get() {
        observer(TextEvent {
            key,
            policy,
            path,
            served,
        });
    }
}

#[repr(C)]
struct EntryVtable {
    release: unsafe extern "system" fn(*mut TextEntry, u32) -> *mut TextEntry,
    text: unsafe extern "system" fn(*const TextEntry, u8, *mut u8) -> u8,
    flags: [unsafe extern "system" fn(*const TextEntry) -> u32; 4],
}

/// The title's string-table entry interface, answering with one larp string.
#[repr(C)]
pub struct TextEntry {
    vtable: &'static EntryVtable,
    text: &'static CStr,
}

unsafe extern "system" fn entry_release(this: *mut TextEntry, _: u32) -> *mut TextEntry {
    this
}

unsafe extern "system" fn entry_text(this: *const TextEntry, _: u8, out: *mut u8) -> u8 {
    unsafe {
        out.add(0x18)
            .cast::<*const c_char>()
            .write_unaligned((*this).text.as_ptr())
    };
    1
}

unsafe extern "system" fn entry_none(_: *const TextEntry) -> u32 {
    0
}

static ENTRY_VTABLE: EntryVtable = EntryVtable {
    release: entry_release,
    text: entry_text,
    flags: [entry_none; 4],
};

// The panel can hold title and body entries at once. Each interned string has an immutable
// entry that remains valid on any rendering thread for the lifetime of the title.
static ENTRIES: LazyLock<RwLock<HashMap<usize, &'static TextEntry>>> = LazyLock::new(Default::default);
fn entry_for(text: &'static CStr) -> *mut TextEntry {
    let key = text.as_ptr() as usize;
    if let Some(entry) = ENTRIES.read().unwrap_or_else(|e| e.into_inner()).get(&key) {
        return std::ptr::from_ref(*entry).cast_mut();
    }
    let mut entries = ENTRIES.write().unwrap_or_else(|e| e.into_inner());
    let entry = entries.entry(key).or_insert_with(|| Box::leak(Box::new(TextEntry { vtable: &ENTRY_VTABLE, text })));
    std::ptr::from_ref(*entry).cast_mut()
}
static TEXT: LazyLock<RwLock<HashMap<u32, Text>>> = LazyLock::new(|| RwLock::new(HashMap::new()));
static DEV_OVERRIDES_ACTIVE: AtomicBool = AtomicBool::new(false);
static DEV_OVERRIDES: LazyLock<RwLock<HashMap<u32, &'static CStr>>> =
    LazyLock::new(|| RwLock::new(HashMap::new()));

/// Replaces active dev-only UI text overrides (`LARP_DEV_UI_OVERRIDE`).
/// Strings are retained for the process lifetime so title pointers stay valid.
pub fn set_dev_overrides(overrides: HashMap<u32, String>) -> Result<usize, &'static str> {
    let mut next = HashMap::with_capacity(overrides.len());
    for (key, text) in overrides {
        let cstr = CString::new(text).map_err(|_| "UI text override contains NUL")?;
        let leaked: &'static CStr = Box::leak(cstr.into_boxed_c_str());
        next.insert(key, leaked);
    }
    let count = next.len();
    let mut guard = DEV_OVERRIDES.write().unwrap_or_else(|e| e.into_inner());
    *guard = next;
    DEV_OVERRIDES_ACTIVE.store(count > 0, Ordering::Release);
    Ok(count)
}

#[cfg(test)]
pub(crate) fn registered_entry(key: u32) -> Option<(usize, &'static CStr)> {
    let text = match TEXT.read().unwrap_or_else(|e| e.into_inner()).get(&key)? {
        Text::Static(text) => text.as_ptr(),
        Text::Dynamic(_) => return None,
    };
    let entry = entry_for(unsafe { CStr::from_ptr(text) });
    Some((entry as usize, unsafe { (*entry).text }))
}

enum Text {
    Static(CString),
    Dynamic(Resolver),
}

pub struct Lookup<'a> {
    original: LookupText,
    cache: *mut u8,
    policy: u32,
    lifetime: std::marker::PhantomData<&'a ()>,
}

impl Lookup<'_> {
    /// Asks the title directly for another text key, with the current lookup policy.
    pub fn stock(&self, key: u32) -> Option<&CStr> {
        // SAFETY: the context is live for the resolver callback and the original returns a title C string.
        unsafe {
            let text = (self.original)(self.cache, key, self.policy);
            (!text.is_null())
                .then(|| CStr::from_ptr(text))
                .filter(|text| !text.is_empty())
        }
    }
}

fn register(hash: u32, text: Text) -> Result<(), &'static str> {
    let mut registry = TEXT.write().unwrap_or_else(|e| e.into_inner());
    match registry.entry(hash) {
        Entry::Vacant(entry) => {
            entry.insert(text);
            Ok(())
        }
        Entry::Occupied(entry) if matches!((entry.get(), &text), (Text::Static(a), Text::Static(b)) if a == b) => {
            Ok(())
        }
        Entry::Occupied(_) => Err("UI text key already registered"),
    }
}

pub fn register_static(hash: u32, text: &str) -> Result<(), &'static str> {
    register(
        hash,
        Text::Static(CString::new(text).map_err(|_| "UI text contains NUL")?),
    )
}

pub fn register_resolver(hash: u32, resolver: Resolver) -> Result<(), &'static str> {
    register(hash, Text::Dynamic(resolver))
}

pub fn register_observer(observer: fn(TextEvent)) -> Result<(), &'static str> {
    OBSERVER
        .set(observer)
        .map_err(|_| "UI text observer already registered")
}

/// Whether text objects (menu rows, tab labels) also resolve registered keys.
pub fn text_objects_resolved() -> bool {
    ENTRY_HOOKED.load(Ordering::Acquire)
}

/// # Safety
/// The known build is mapped and the title is stopped during installation.
pub unsafe fn install(image: &LoadedImage) -> Result<(), &'static str> {
    *INSTALL.get_or_init(|| {
        let target = image
            .code_address(TEXT_LOOKUP)
            .map_err(|_| "invalid UI text resolver address")?;
        // SAFETY: build-gated entry; detour checks the complete displaced instructions before writing.
        unsafe {
            detour(
                target,
                &TEXT_LOOKUP_PROLOGUE,
                &[],
                lookup_text as *const () as usize,
                &ORIGINAL,
            )
        }
        .map_err(|e| {
            tracing::warn!(%e, "UI text resolver left untouched");
            "failed to hook UI text resolver"
        })?;
        if let Err(why) = unsafe { install_entry(image) } {
            tracing::warn!(why, "UI text objects keep stock text only");
        }
        Ok(())
    })
}

unsafe fn install_entry(image: &LoadedImage) -> Result<(), &'static str> {
    let release = image
        .code_address(TEXT_HANDLE_RELEASE)
        .map_err(|_| "invalid text handle release address")?;
    let target = image
        .code_address(TEXT_ENTRY)
        .map_err(|_| "invalid text entry finder address")?;
    RELEASE.store(release, Ordering::Release);
    unsafe {
        detour(
            target,
            &TEXT_ENTRY_PROLOGUE,
            &[],
            find_entry as *const () as usize,
            &ORIGINAL_ENTRY,
        )
    }
    .map_err(|e| {
        tracing::warn!(%e, "UI text entry finder left untouched");
        "failed to hook UI text entry finder"
    })?;
    ENTRY_HOOKED.store(true, Ordering::Release);
    Ok(())
}

fn resolved(key: u32, context: &Lookup<'_>) -> Option<*const c_char> {
    if DEV_OVERRIDES_ACTIVE.load(Ordering::Acquire) {
        if let Some(&text) = DEV_OVERRIDES.read().unwrap_or_else(|e| e.into_inner()).get(&key) {
            return Some(text.as_ptr());
        }
    }
    let resolver = {
        let registry = TEXT.read().unwrap_or_else(|e| e.into_inner());
        match registry.get(&key)? {
            // The CString owns a separate allocation. Registry entries are never removed or replaced.
            Text::Static(text) => return Some(text.as_ptr()),
            Text::Dynamic(resolver) => *resolver,
        }
    };
    resolver(context).map(CStr::as_ptr)
}

unsafe extern "system" fn lookup_text(cache: *mut u8, key: u32, policy: u32) -> *const c_char {
    // SAFETY: the detour publishes a trampoline with the title's ABI before patching the entry.
    let original =
        unsafe { std::mem::transmute::<usize, LookupText>(ORIGINAL.load(Ordering::Acquire)) };
    let context = Lookup {
        original,
        cache,
        policy,
        lifetime: std::marker::PhantomData,
    };
    if let Some(text) = resolved(key, &context) {
        observe(key, policy, TextPath::Lookup, Served::Larp);
        return text;
    }
    let text = unsafe { original(cache, key, policy) };
    let served = if text.is_null() { Served::Missing } else { Served::Stock };
    observe(key, policy, TextPath::Lookup, served);
    text
}

unsafe extern "system" fn find_entry(
    handle: *mut u64,
    key: u32,
    raw: u8,
    holder: *mut u64,
) -> *mut TextEntry {
    let policy = u32::from(raw);
    let lookup = ORIGINAL.load(Ordering::Acquire);
    if lookup != 0 {
        let context = Lookup {
            original: unsafe { std::mem::transmute::<usize, LookupText>(lookup) },
            cache: handle.cast(),
            policy,
            lifetime: std::marker::PhantomData,
        };
        if let Some(text) = resolved(key, &context) {
            if !holder.is_null() {
                unsafe {
                    std::mem::transmute::<usize, ReleaseHandle>(RELEASE.load(Ordering::Acquire))(
                        holder,
                    )
                };
            }
            observe(key, policy, TextPath::Entry, Served::Larp);
            // Registered strings are immutable and retained for the process lifetime.
            return entry_for(unsafe { CStr::from_ptr(text) });
        }
    }
    let entry = unsafe {
        std::mem::transmute::<usize, FindEntry>(ORIGINAL_ENTRY.load(Ordering::Acquire))(
            handle, key, raw, holder,
        )
    };
    let served = if entry.is_null() { Served::Missing } else { Served::Stock };
    observe(key, policy, TextPath::Entry, served);
    entry
}

#[cfg(test)]
mod tests {
    use super::*;

    unsafe extern "system" fn original(_: *mut u8, key: u32, policy: u32) -> *const c_char {
        if (key, policy) == (4, 8) {
            c"stock".as_ptr()
        } else {
            std::ptr::null()
        }
    }

    #[test]
    fn registrations_are_stable_and_unknown_keys_use_original_arguments() {
        let key = 0xc947_0092;
        let dynamic = key + 1;
        assert_eq!(register_static(key, "test"), Ok(()));
        assert_eq!(register_static(key, "test"), Ok(()));
        assert!(register_static(key, "other").is_err());
        register_resolver(dynamic, |lookup| lookup.stock(4).map(|_| c"dynamic")).unwrap();
        let context = Lookup {
            original,
            cache: std::ptr::null_mut(),
            policy: 8,
            lifetime: std::marker::PhantomData,
        };
        assert_eq!(resolved(key, &context), resolved(key, &context));
        assert_eq!(
            unsafe { CStr::from_ptr(resolved(key, &context).unwrap()) },
            c"test"
        );
        assert_eq!(resolved(dynamic, &context).map(|text| unsafe { CStr::from_ptr(text) }), Some(c"dynamic"));
        assert_eq!(resolved(4, &context), None);
        ORIGINAL.store(original as *const () as usize, Ordering::Release);
        assert_eq!(
            unsafe { lookup_text(context.cache, 4, 8) },
            c"stock".as_ptr()
        );
        assert!(unsafe { lookup_text(context.cache, 4, 9) }.is_null());
    }

    #[test]
    fn a_text_object_entry_hands_back_the_registered_string_in_the_title_record() {
        let text = c"Graphics".as_ptr();
        let entry = entry_for(c"Graphics");
        let body = entry_for(c"Description");
        assert_ne!(entry, body);
        assert_eq!(unsafe { (*body).text }, c"Description");
        let mut record = [0u8; 0x20];
        unsafe {
            let vtable = (*entry).vtable;
            assert_eq!(std::mem::size_of::<EntryVtable>(), 6 * 8);
            assert_eq!((vtable.release)(entry, 1), entry);
            assert_eq!((vtable.text)(entry, 0, record.as_mut_ptr()), 1);
            for flag in vtable.flags {
                assert_eq!(flag(entry), 0);
            }
        }
        assert_eq!(
            usize::from_le_bytes(record[0x18..].try_into().unwrap()),
            text as usize
        );
        assert!(record[..0x18].iter().all(|&byte| byte == 0));
    }

    #[test]
    fn the_entry_finder_prologue_ends_before_its_first_rip_relative_or_vector_instruction() {
        assert_eq!(TEXT_ENTRY_PROLOGUE[..12], [0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53]);
        assert_eq!(TEXT_ENTRY_PROLOGUE[12..], [0x48, 0x83, 0xec, 0x78]);
    }
}

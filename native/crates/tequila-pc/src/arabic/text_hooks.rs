use std::ffi::CStr;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use windows_sys::Win32::Foundation::GetLastError;
use windows_sys::Win32::System::Diagnostics::Debug::FlushInstructionCache;
use windows_sys::Win32::System::Memory::{
    MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READ, PAGE_EXECUTE_READWRITE, VirtualAlloc, VirtualProtect,
};
use windows_sys::Win32::System::Threading::GetCurrentProcess;

use super::packs::LarPack;

/// Verified RVAs and signatures for GTA VI Xbox Series 1.0.2.1 (`game_scarlett_master.exe`),
/// adapted from `Tetn5/GTA6-Arabic` (`tools/vodka_mod/src/text_hooks.rs`).
pub const SITE_A_RVA: usize = 0x375D280;
pub const SITE_A_STOLEN_LEN: usize = 7;
pub const SITE_A_SIG: [u8; 12] = [
    0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x40, 0x45, 0x31, 0xC9, 0x31, 0xF6,
];
/// Trailing signature bytes of `GetTextString` (`xor r9d, r9d; xor esi, esi`) preserved
/// after a 5-byte `E9 rel32` or 6-byte `FF 25 disp32` JMP.
const SITE_A_TAIL: [u8; 5] = [0x45, 0x31, 0xC9, 0x31, 0xF6];
const SITE_A_TAIL_OFFSET: usize = 7;

pub const SITE_B_RVA: usize = 0x0C3F49E;
pub const SITE_B_SIG_OFFSET: usize = 7;
pub const SITE_B_SIG: [u8; 15] = [
    0xFF, 0x50, 0x08, 0x84, 0xC0, 0x74, 0x05, 0x48, 0x8B, 0x7C, 0x24, 0x40, 0x8A, 0x4E, 0x2F,
];

pub const SITE_C_RVA: usize = 0x27F7A70;
pub const SITE_C_STOLEN_LEN: usize = 5;
pub const SITE_C_SIG: [u8; 12] = [
    0x56, 0x48, 0x83, 0xEC, 0x30, 0x48, 0x8D, 0x44, 0x24, 0x50, 0xBA, 0x00,
];
pub const SITE_C_POST_RVA: usize = 0x54F9210;

pub const CODE_PAGE_LEN: usize = 4096;

static STRING_PACK: OnceLock<LarPack> = OnceLock::new();
static ORIG_GET_TEXT: AtomicUsize = AtomicUsize::new(0);
static ORIG_SUBTITLE_FORMAT: AtomicUsize = AtomicUsize::new(0);
static SUBTITLE_POST_FN: AtomicUsize = AtomicUsize::new(0);

pub static HOOK_HITS_GET: AtomicU64 = AtomicU64::new(0);
pub static HOOK_HITS_WIDGET: AtomicU64 = AtomicU64::new(0);
pub static HOOK_HITS_SUBTITLE: AtomicU64 = AtomicU64::new(0);
pub static HOOK_MISSES: AtomicU64 = AtomicU64::new(0);

pub fn rel32_jump(from: usize, to: usize) -> Result<[u8; 5], String> {
    let disp = to as i64 - (from as i64 + 5);
    let rel = i32::try_from(disp)
        .map_err(|_| format!("rel32 jump out of range: {from:#x} -> {to:#x}"))?;
    let [a, b, c, d] = rel.to_le_bytes();
    Ok([0xE9, a, b, c, d])
}

unsafe fn write_protected_bytes(addr: usize, bytes: &[u8]) -> Result<(), String> {
    let mut old = 0u32;
    // SAFETY: caller ensures `addr..addr+bytes.len()` is inside the mapped title image.
    unsafe {
        if VirtualProtect(addr.cast_void(), bytes.len(), PAGE_EXECUTE_READWRITE, &mut old) == 0 {
            return Err(format!("VirtualProtect RWX failed at {addr:#x}: {}", GetLastError()));
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), addr as *mut u8, bytes.len());
        let _ = VirtualProtect(addr.cast_void(), bytes.len(), old, &mut old);
        FlushInstructionCache(GetCurrentProcess(), addr.cast_void(), bytes.len());
    }
    Ok(())
}

trait CastVoid {
    fn cast_void(self) -> *const core::ffi::c_void;
}
impl CastVoid for usize {
    fn cast_void(self) -> *const core::ffi::c_void {
        self as *const core::ffi::c_void
    }
}

/// Allocates a 4 KiB RWX page within `rel32` jump reach of all `anchors`.
pub unsafe fn alloc_near_code_page(base: usize, anchors: &[usize]) -> Result<usize, String> {
    let aligned = base & !0xFFFF;
    let in_range = |cand: usize| -> bool {
        anchors.iter().all(|&a| {
            rel32_jump(a, cand).is_ok() && rel32_jump(cand + 512, a + 16).is_ok()
        })
    };
    let found = (0x10_0000..0x7000_0000usize)
        .step_by(0x10_0000)
        .flat_map(|d| [aligned.checked_sub(d), aligned.checked_add(d)])
        .flatten()
        .filter(|&cand| in_range(cand))
        .find_map(|place| {
            // SAFETY: probe-reserving a 4 KiB page near `base`.
            let got = unsafe {
                VirtualAlloc(
                    place.cast_void(),
                    CODE_PAGE_LEN,
                    MEM_COMMIT | MEM_RESERVE,
                    PAGE_EXECUTE_READWRITE,
                )
            } as usize;
            (got != 0 && in_range(got)).then_some(got)
        });
    found.ok_or_else(|| format!("failed allocating near RWX code page for base {base:#x}"))
}

pub unsafe fn install_prologue_hook(
    target_addr: usize,
    expected_sig: &[u8],
    stolen_len: usize,
    stub_cursor: &mut usize,
    detour_fn: usize,
    orig_slot: &AtomicUsize,
) -> Result<(), String> {
    if stolen_len < 5 || expected_sig.len() < stolen_len {
        return Err("invalid stolen_len".to_owned());
    }
    // SAFETY: caller guarantees `target_addr..+expected_sig.len()` is mapped readable code.
    let actual = unsafe { std::slice::from_raw_parts(target_addr as *const u8, expected_sig.len()) };
    if actual != expected_sig {
        return Err(format!(
            "prologue mismatch at {target_addr:#x}: expected {:02x?}, found {:02x?}",
            expected_sig, actual
        ));
    }

    let tramp = *stub_cursor;
    let jmp_back = rel32_jump(tramp + stolen_len, target_addr + stolen_len)?;
    // SAFETY: `*stub_cursor` is inside the freshly allocated RWX stub page.
    unsafe {
        std::ptr::copy_nonoverlapping(expected_sig.as_ptr(), tramp as *mut u8, stolen_len);
        std::ptr::copy_nonoverlapping(
            jmp_back.as_ptr(),
            (tramp + stolen_len) as *mut u8,
            jmp_back.len(),
        );
    }
    orig_slot.store(tramp, Ordering::Release);
    *stub_cursor = (tramp + stolen_len + jmp_back.len()).next_multiple_of(16);

    let relay = *stub_cursor;
    let mut relay_bytes = [0u8; 12];
    relay_bytes[0] = 0x48;
    relay_bytes[1] = 0xB8;
    relay_bytes[2..10].copy_from_slice(&(detour_fn as u64).to_le_bytes());
    relay_bytes[10] = 0xFF;
    relay_bytes[11] = 0xE0;
    // SAFETY: `relay` is inside the RWX stub page.
    unsafe {
        std::ptr::copy_nonoverlapping(relay_bytes.as_ptr(), relay as *mut u8, relay_bytes.len());
    }
    *stub_cursor = (relay + relay_bytes.len()).next_multiple_of(16);

    let jmp_to_relay = rel32_jump(target_addr, relay)?;
    let mut patch = vec![0x90u8; stolen_len];
    patch[..5].copy_from_slice(&jmp_to_relay);
    // SAFETY: `target_addr..+stolen_len` is mapped title code.
    unsafe { write_protected_bytes(target_addr, &patch)? };
    Ok(())
}

pub unsafe fn install_site_b_hook(
    patch_addr: usize,
    sig_addr: usize,
    expected_sig: &[u8],
    stub_cursor: &mut usize,
    detour_fn: usize,
) -> Result<(), String> {
    if patch_addr < sig_addr || patch_addr + 5 > sig_addr + expected_sig.len() {
        return Err("invalid Site B signature span".to_owned());
    }
    // SAFETY: `sig_addr..+expected_sig.len()` is mapped title code.
    let actual = unsafe { std::slice::from_raw_parts(sig_addr as *const u8, expected_sig.len()) };
    if actual != expected_sig {
        return Err(format!(
            "Site B mismatch at {sig_addr:#x}: expected {:02x?}, found {:02x?}",
            expected_sig, actual
        ));
    }

    let stub_b = *stub_cursor;
    let mut code = Vec::with_capacity(146);
    // Preserve rflags and caller-saved GPRs (8 * 8 = 0x40 bytes; rsp stays 16-byte aligned).
    code.extend_from_slice(&[0x9C]); // pushfq
    code.extend_from_slice(&[0x50]); // push rax
    code.extend_from_slice(&[0x51]); // push rcx
    code.extend_from_slice(&[0x52]); // push rdx
    code.extend_from_slice(&[0x41, 0x50]); // push r8
    code.extend_from_slice(&[0x41, 0x51]); // push r9
    code.extend_from_slice(&[0x41, 0x52]); // push r10
    code.extend_from_slice(&[0x41, 0x53]); // push r11
    code.extend_from_slice(&[0x8B, 0x4E, 0x28]); // mov ecx, dword ptr [rsi+28h]
    code.extend_from_slice(&[0x48, 0x8B, 0x94, 0x24, 0x80, 0x00, 0x00, 0x00]); // mov rdx, qword ptr [rsp+80h]
    // Allocate 0x20 shadow space + 0x60 for xmm0..xmm5 (rsp stays 16-byte aligned before call).
    code.extend_from_slice(&[0x48, 0x81, 0xEC, 0x80, 0x00, 0x00, 0x00]); // sub rsp, 80h
    code.extend_from_slice(&[0xF3, 0x0F, 0x7F, 0x44, 0x24, 0x20]); // movdqu [rsp+20h], xmm0
    code.extend_from_slice(&[0xF3, 0x0F, 0x7F, 0x4C, 0x24, 0x30]); // movdqu [rsp+30h], xmm1
    code.extend_from_slice(&[0xF3, 0x0F, 0x7F, 0x54, 0x24, 0x40]); // movdqu [rsp+40h], xmm2
    code.extend_from_slice(&[0xF3, 0x0F, 0x7F, 0x5C, 0x24, 0x50]); // movdqu [rsp+50h], xmm3
    code.extend_from_slice(&[0xF3, 0x0F, 0x7F, 0x64, 0x24, 0x60]); // movdqu [rsp+60h], xmm4
    code.extend_from_slice(&[0xF3, 0x0F, 0x7F, 0x6C, 0x24, 0x70]); // movdqu [rsp+70h], xmm5
    code.extend_from_slice(&[0x48, 0xB8]); // mov rax, detour_fn
    code.extend_from_slice(&(detour_fn as u64).to_le_bytes());
    code.extend_from_slice(&[0xFF, 0xD0]); // call rax
    code.extend_from_slice(&[0x48, 0x89, 0xC7]); // mov rdi, rax
    code.extend_from_slice(&[0xF3, 0x0F, 0x6F, 0x6C, 0x24, 0x70]); // movdqu xmm5, [rsp+70h]
    code.extend_from_slice(&[0xF3, 0x0F, 0x6F, 0x64, 0x24, 0x60]); // movdqu xmm4, [rsp+60h]
    code.extend_from_slice(&[0xF3, 0x0F, 0x6F, 0x5C, 0x24, 0x50]); // movdqu xmm3, [rsp+50h]
    code.extend_from_slice(&[0xF3, 0x0F, 0x6F, 0x54, 0x24, 0x40]); // movdqu xmm2, [rsp+40h]
    code.extend_from_slice(&[0xF3, 0x0F, 0x6F, 0x4C, 0x24, 0x30]); // movdqu xmm1, [rsp+30h]
    code.extend_from_slice(&[0xF3, 0x0F, 0x6F, 0x44, 0x24, 0x20]); // movdqu xmm0, [rsp+20h]
    code.extend_from_slice(&[0x48, 0x81, 0xC4, 0x80, 0x00, 0x00, 0x00]); // add rsp, 80h
    code.extend_from_slice(&[0x41, 0x5B]); // pop r11
    code.extend_from_slice(&[0x41, 0x5A]); // pop r10
    code.extend_from_slice(&[0x41, 0x59]); // pop r9
    code.extend_from_slice(&[0x41, 0x58]); // pop r8
    code.extend_from_slice(&[0x5A]); // pop rdx
    code.extend_from_slice(&[0x59]); // pop rcx
    code.extend_from_slice(&[0x58]); // pop rax
    code.extend_from_slice(&[0x9D]); // popfq
    code.extend_from_slice(&[0x48, 0x89, 0x7C, 0x24, 0x40]); // mov qword ptr [rsp+40h], rdi
    let jmp_back = rel32_jump(stub_b + code.len(), patch_addr + 5)?;
    code.extend_from_slice(&jmp_back); // jmp patch_addr + 5

    // SAFETY: `stub_b` is inside the RWX stub page.
    unsafe {
        std::ptr::copy_nonoverlapping(code.as_ptr(), stub_b as *mut u8, code.len());
    }
    *stub_cursor = (stub_b + code.len()).next_multiple_of(16);

    let jmp_to_stub = rel32_jump(patch_addr, stub_b)?;
    // SAFETY: `patch_addr..+5` is inside mapped title code.
    unsafe { write_protected_bytes(patch_addr, &jmp_to_stub)? };
    Ok(())
}

/// Returns true if `bytes` contains any UTF-8 encoded Arabic script codepoint
/// (Basic Arabic `U+0600..=U+06FF` or Presentation Forms `U+FB50..=U+FDFF`, `U+FE70..=U+FEFF`).
pub fn contains_arabic_utf8(bytes: &[u8]) -> bool {
    let Ok(s) = std::str::from_utf8(bytes) else {
        return false;
    };
    s.chars().any(|ch| {
        let cp = ch as u32;
        (0x0600..=0x06FF).contains(&cp)
            || (0xFB50..=0xFDFF).contains(&cp)
            || (0xFE70..=0xFEFF).contains(&cp)
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ExistingJmp {
    Rel32(usize),
    RipIndirect { target: usize },
    Abs64(usize),
}

impl ExistingJmp {
    fn target(self) -> usize {
        match self {
            Self::Rel32(t) | Self::RipIndirect { target: t } | Self::Abs64(t) => t,
        }
    }
}

/// Parses a pre-existing `E9 rel32` or `FF 25` JMP at `target_addr` (from VISE / MinHook / another mod).
/// For `E9 rel32` and 6-byte `FF 25 disp32` (`disp32 != 0`), verifies the trailing `GetTextString`
/// bytes (`45 31 C9 31 F6` at `+7..+12`). For 14-byte `FF 25 00 00 00 00 <abs64>`, reads the inline target.
///
/// # Safety
/// `target_addr..target_addr + 14` must be mapped readable code, and if `FF 25 disp32` (`disp32 != 0`),
/// the referenced pointer slot must be mapped readable memory.
unsafe fn parse_existing_jmp(target_addr: usize) -> Option<ExistingJmp> {
    // SAFETY: caller guarantees at least 14 readable bytes at `target_addr`.
    let head = unsafe { std::slice::from_raw_parts(target_addr as *const u8, 14) };
    if head[0] == 0xE9 {
        if head[SITE_A_TAIL_OFFSET..SITE_A_TAIL_OFFSET + SITE_A_TAIL.len()] != SITE_A_TAIL {
            return None;
        }
        let rel = i32::from_le_bytes([head[1], head[2], head[3], head[4]]);
        let target = (target_addr + 5).wrapping_add_signed(rel as isize);
        return (target != 0).then_some(ExistingJmp::Rel32(target));
    }
    if head[0] == 0xFF && head[1] == 0x25 {
        let disp = i32::from_le_bytes([head[2], head[3], head[4], head[5]]);
        if disp == 0 {
            let target = u64::from_le_bytes(head[6..14].try_into().ok()?) as usize;
            return (target != 0).then_some(ExistingJmp::Abs64(target));
        }
        if head[SITE_A_TAIL_OFFSET..SITE_A_TAIL_OFFSET + SITE_A_TAIL.len()] != SITE_A_TAIL {
            return None;
        }
        let ptr_addr = (target_addr + 6).wrapping_add_signed(disp as isize);
        // SAFETY: RIP-relative indirect jump slot pointed to by executable code.
        let target = unsafe { std::ptr::read_unaligned(ptr_addr as *const usize) };
        return (target != 0).then_some(ExistingJmp::RipIndirect { target });
    }
    None
}

/// Installs Site A (`GetTextString`), either by detouring the untouched 1.0.2.1 prologue or by
/// chaining onto a pre-existing `E9 rel32` / `FF 25` JMP without copying displaced relative bytes.
/// Returns `Ok(true)` when chained onto a pre-existing JMP.
///
/// # Safety
/// `target_addr..target_addr + 14` must be mapped title code.
pub unsafe fn install_site_a_hook(
    target_addr: usize,
    stub_cursor: &mut usize,
    detour_fn: usize,
    orig_slot: &AtomicUsize,
) -> Result<bool, String> {
    // SAFETY: caller guarantees `target_addr..+14` is mapped readable code.
    let actual = unsafe { std::slice::from_raw_parts(target_addr as *const u8, SITE_A_SIG.len()) };
    if actual == SITE_A_SIG {
        // SAFETY: signature matches untouched 1.0.2.1 prologue.
        unsafe {
            install_prologue_hook(
                target_addr,
                &SITE_A_SIG,
                SITE_A_STOLEN_LEN,
                stub_cursor,
                detour_fn,
                orig_slot,
            )?;
        }
        return Ok(false);
    }

    // SAFETY: caller guarantees `target_addr..+14` is mapped readable code.
    let Some(existing) = (unsafe { parse_existing_jmp(target_addr) }) else {
        return Err(format!(
            "prologue mismatch at {target_addr:#x}: expected {:02x?} (or chainable E9/FF25 jmp), found {:02x?}",
            SITE_A_SIG, actual
        ));
    };

    orig_slot.store(existing.target(), Ordering::Release);
    match existing {
        ExistingJmp::Abs64(_) => {
            let target_bytes = (detour_fn as u64).to_le_bytes();
            // SAFETY: overwrites only the 8-byte inline target operand after `FF 25 00 00 00 00`.
            unsafe { write_protected_bytes(target_addr + 6, &target_bytes)? };
        }
        ExistingJmp::Rel32(_) | ExistingJmp::RipIndirect { .. } => {
            let relay = *stub_cursor;
            let mut relay_bytes = [0u8; 12];
            relay_bytes[0] = 0x48;
            relay_bytes[1] = 0xB8;
            relay_bytes[2..10].copy_from_slice(&(detour_fn as u64).to_le_bytes());
            relay_bytes[10] = 0xFF;
            relay_bytes[11] = 0xE0;
            // SAFETY: `relay` is inside the freshly allocated RWX stub page.
            unsafe {
                std::ptr::copy_nonoverlapping(relay_bytes.as_ptr(), relay as *mut u8, relay_bytes.len());
            }
            *stub_cursor = (relay + relay_bytes.len()).next_multiple_of(16);

            let jmp_to_relay = rel32_jump(target_addr, relay)?;
            let patch_len = if matches!(existing, ExistingJmp::RipIndirect { .. }) { 6 } else { 5 };
            let mut patch = [0x90u8; 6];
            patch[..5].copy_from_slice(&jmp_to_relay);
            // SAFETY: `target_addr..+patch_len` holds the pre-existing jmp instruction.
            unsafe { write_protected_bytes(target_addr, &patch[..patch_len])? };
        }
    }
    tracing::info!(
        target = format_args!("{target_addr:#x}"),
        chained_to = format_args!("{:#x}", existing.target()),
        "arabic: chained Site A onto pre-existing jmp"
    );
    Ok(true)
}

#[inline]
unsafe fn resolve_with_pack(
    pack: Option<&LarPack>,
    hash: u32,
    orig: *const u8,
    is_widget: bool,
) -> *const u8 {
    if orig.is_null() {
        return orig;
    }
    let Some(pack) = pack else {
        return orig;
    };
    let Some((ptr, _len)) = pack.lookup_cstr(hash) else {
        HOOK_MISSES.fetch_add(1, Ordering::Relaxed);
        return orig;
    };
    let hits = if is_widget {
        HOOK_HITS_WIDGET.fetch_add(1, Ordering::Relaxed)
            + HOOK_HITS_GET.load(Ordering::Relaxed)
            + 1
    } else {
        HOOK_HITS_GET.fetch_add(1, Ordering::Relaxed)
            + HOOK_HITS_WIDGET.load(Ordering::Relaxed)
            + 1
    };
    if hits == 1 || hits == 100 || hits == 1000 || hits.is_multiple_of(10_000) {
        tracing::info!(
            hits_get = HOOK_HITS_GET.load(Ordering::Relaxed),
            hits_widget = HOOK_HITS_WIDGET.load(Ordering::Relaxed),
            hits_sub = HOOK_HITS_SUBTITLE.load(Ordering::Relaxed),
            misses = HOOK_MISSES.load(Ordering::Relaxed),
            "arabic: text hooks active"
        );
    }
    ptr
}

#[inline]
unsafe fn resolve_arabic(hash: u32, orig: *const u8, is_widget: bool) -> *const u8 {
    // SAFETY: forwarded from caller.
    unsafe { resolve_with_pack(STRING_PACK.get(), hash, orig, is_widget) }
}

/// Resolves an Arabic override for `hash`, returning `orig` immediately when
/// `STRING_PACK` is uninitialized or has no override.
///
/// # Safety
/// `orig` must be null or a valid NUL-terminated UTF-8 C string.
#[cfg_attr(not(test), allow(dead_code))]
#[inline]
pub(crate) unsafe fn resolve_text(hash: u32, orig: *const i8) -> *const i8 {
    if orig.is_null() || STRING_PACK.get().is_none() {
        return orig;
    }
    // SAFETY: `orig` is non-null NUL-terminated C string; `i8` and `u8` share layout.
    unsafe { resolve_arabic(hash, orig.cast::<u8>(), false).cast::<i8>() }
}

unsafe extern "win64" fn detour_get_text(ctx: *mut u8, hash: u32, raw: u8) -> *const u8 {
    let tramp = ORIG_GET_TEXT.load(Ordering::Acquire);
    // SAFETY: `tramp` is the stolen-prologue trampoline pointing to `GetTextString`.
    let orig_fn: unsafe extern "win64" fn(*mut u8, u32, u8) -> *const u8 =
        unsafe { std::mem::transmute(tramp) };
    // SAFETY: forwards original arguments to original `GetTextString`.
    let orig = unsafe { orig_fn(ctx, hash, raw) };
    // SAFETY: `orig` comes directly from `GetTextString` (null or NUL-terminated C string).
    unsafe { resolve_arabic(hash, orig, false) }
}

unsafe extern "win64" fn detour_widget_text(hash: u32, orig: *const u8) -> *const u8 {
    // SAFETY: `orig` comes directly from Site B's `rax`/`[rsp+40h]`.
    unsafe { resolve_arabic(hash, orig, true) }
}

unsafe extern "win64" fn detour_subtitle_format(
    out_buf: *mut u8,
    arg2: u64,
    color: u32,
    speaker: *const u8,
    dialogue: *const u8,
) -> usize {
    let call_orig = || -> usize {
        let tramp = ORIG_SUBTITLE_FORMAT.load(Ordering::Acquire);
        // SAFETY: `tramp` is the stolen-prologue trampoline for Site C.
        let orig_fn: unsafe extern "win64" fn(*mut u8, u64, u32, *const u8, *const u8) -> usize =
            unsafe { std::mem::transmute(tramp) };
        // SAFETY: forwards original arguments to original subtitle formatter.
        unsafe { orig_fn(out_buf, arg2, color, speaker, dialogue) }
    };

    if out_buf.is_null() || speaker.is_null() || dialogue.is_null() {
        return call_orig();
    }
    // SAFETY: `speaker` and `dialogue` are NUL-terminated C strings passed by the engine.
    let spk = unsafe { CStr::from_ptr(speaker.cast::<i8>()).to_bytes() };
    // SAFETY: `dialogue` is a NUL-terminated C string passed by the engine.
    let dlg = unsafe { CStr::from_ptr(dialogue.cast::<i8>()).to_bytes() };
    if !contains_arabic_utf8(spk) && !contains_arabic_utf8(dlg) {
        return call_orig();
    }

    HOOK_HITS_SUBTITLE.fetch_add(1, Ordering::Relaxed);

    let nl_tilde = dlg.windows(3).position(|w| w == b"~n~");
    let nl_byte = dlg.iter().position(|&b| b == b'\n');
    let split_at = match (nl_tilde, nl_byte) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (None, None) => None,
    };
    let (first_line, rest) = match split_at {
        Some(idx) => (&dlg[..idx], &dlg[idx..]),
        None => (dlg, &[][..]),
    };

    let mut buf = [0u8; 0x1800];
    let mut pos = 0usize;
    let mut push_bytes = |src: &[u8]| {
        let avail = (buf.len() - 1).saturating_sub(pos);
        let n = src.len().min(avail);
        buf[pos..pos + n].copy_from_slice(&src[..n]);
        pos += n;
    };

    push_bytes(first_line);
    if !spk.is_empty() {
        let tag = format!(" ~HC_0x{color:08x}~:");
        push_bytes(tag.as_bytes());
        push_bytes(spk);
        push_bytes(b"~s~");
    }
    push_bytes(rest);

    // SAFETY: `out_buf` is the engine's subtitle output buffer (>= 0x1800 bytes).
    unsafe {
        std::ptr::copy_nonoverlapping(buf.as_ptr(), out_buf, pos + 1);
    }
    let post = SUBTITLE_POST_FN.load(Ordering::Acquire);
    if post != 0 {
        // SAFETY: `post` points to `SITE_C_POST_RVA` inside the mapped title image.
        let post_fn: unsafe extern "win64" fn(*mut u8) -> usize =
            unsafe { std::mem::transmute(post) };
        // SAFETY: `out_buf` now holds valid NUL-terminated UTF-8.
        return unsafe { post_fn(out_buf) };
    }
    pos
}

/// Installs Site A (`GetTextString`), Site B (UI widget resolver), and Site C (subtitle RTL formatter)
/// directly on the mapped title image before execution enters the title's entry point.
///
/// # Safety
/// `image_base..image_base + image_size` must be the mapped title image of `title::BUILD`.
pub unsafe fn install_text_hooks(
    image_base: usize,
    image_size: usize,
    pack: LarPack,
    hook_widgets: bool,
) -> Result<usize, String> {
    let entries_count = pack.entries.len();
    let _ = STRING_PACK.set(pack);

    let no_site_a = std::env::var("LARP_ARABIC_NO_SITE_A").is_ok_and(|v| v.trim() == "1");
    let no_site_b = std::env::var("LARP_ARABIC_NO_SITE_B").is_ok_and(|v| v.trim() == "1");
    let no_site_c = std::env::var("LARP_ARABIC_NO_SITE_C").is_ok_and(|v| v.trim() == "1");
    if (!no_site_a && SITE_A_RVA + 14 > image_size)
        || (!no_site_b && hook_widgets && SITE_B_RVA + 8 > image_size)
    {
        return Err(format!("image too small ({image_size:#x}) for text hooks"));
    }

    let site_a_addr = image_base + SITE_A_RVA;
    let site_b_patch_addr = image_base + SITE_B_RVA;
    let site_b_sig_addr = site_b_patch_addr - SITE_B_SIG_OFFSET;
    let site_c_addr = image_base + SITE_C_RVA;

    let anchors = [site_a_addr, site_b_patch_addr, site_c_addr];
    // SAFETY: allocates a 4 KiB RWX page within rel32 jump distance of all 3 sites.
    let page = unsafe { alloc_near_code_page(image_base, &anchors)? };
    let mut cursor = page;

    let mut installed = if no_site_a {
        tracing::info!("arabic: Site A skipped via LARP_ARABIC_NO_SITE_A=1");
        0usize
    } else {
        // SAFETY: `site_a_addr` is inside the mapped title image.
        unsafe {
            install_site_a_hook(
                site_a_addr,
                &mut cursor,
                detour_get_text as *const () as usize,
                &ORIG_GET_TEXT,
            )?;
        }
        1usize
    };
    if hook_widgets {
        if no_site_b {
            tracing::info!("arabic: Site B skipped via LARP_ARABIC_NO_SITE_B=1");
        } else {
            // SAFETY: `site_b_patch_addr` and `site_b_sig_addr` are inside the mapped title image.
            unsafe {
                install_site_b_hook(
                    site_b_patch_addr,
                    site_b_sig_addr,
                    &SITE_B_SIG,
                    &mut cursor,
                    detour_widget_text as *const () as usize,
                )?;
            }
            installed += 1;
        }
    }

    if no_site_c {
        tracing::info!("arabic: Site C skipped via LARP_ARABIC_NO_SITE_C=1");
    } else if SITE_C_RVA + SITE_C_SIG.len() <= image_size && SITE_C_POST_RVA < image_size {
        SUBTITLE_POST_FN.store(image_base + SITE_C_POST_RVA, Ordering::Release);
        // SAFETY: `site_c_addr` is inside the mapped title image.
        match unsafe {
            install_prologue_hook(
                site_c_addr,
                &SITE_C_SIG,
                SITE_C_STOLEN_LEN,
                &mut cursor,
                detour_subtitle_format as *const () as usize,
                &ORIG_SUBTITLE_FORMAT,
            )
        } {
            Ok(()) => installed += 1,
            Err(e) => tracing::warn!("arabic: Site C subtitle RTL hook skipped: {e}"),
        }
    }

    let mut old = 0u32;
    // SAFETY: `page` is our freshly allocated 4 KiB stub page; lock it down to RX and flush I-cache.
    unsafe {
        let _ = VirtualProtect(page.cast_void(), CODE_PAGE_LEN, PAGE_EXECUTE_READ, &mut old);
        FlushInstructionCache(GetCurrentProcess(), page.cast_void(), CODE_PAGE_LEN);
    }

    tracing::info!(
        installed,
        entries = entries_count,
        hook_widgets,
        site_a = format_args!("{site_a_addr:#x}"),
        "arabic: installed native text hooks"
    );
    Ok(installed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build_lar1(items: &[(u32, &str)], shape_rtl: bool) -> Vec<u8> {
        let mut sorted = items.to_vec();
        sorted.sort_by_key(|&(h, _)| h);
        let mut index = Vec::new();
        let mut blob = Vec::new();
        for (h, text) in &sorted {
            let off = blob.len() as u32;
            let raw = text.as_bytes();
            let ln = raw.len() as u32;
            index.extend_from_slice(&h.to_le_bytes());
            index.extend_from_slice(&off.to_le_bytes());
            index.extend_from_slice(&ln.to_le_bytes());
            blob.extend_from_slice(raw);
            blob.push(0);
        }
        let mut out = Vec::new();
        out.extend_from_slice(b"LAR1");
        out.extend_from_slice(&1u32.to_le_bytes());
        out.extend_from_slice(&(sorted.len() as u32).to_le_bytes());
        out.extend_from_slice(&(u32::from(shape_rtl)).to_le_bytes());
        out.extend_from_slice(&index);
        out.extend_from_slice(&blob);
        out
    }

    #[test]
    fn resolve_text_passthrough_and_active_pack_lookup() {
        let orig = c"Hello";
        // SAFETY: `orig` is a valid NUL-terminated C string.
        unsafe {
            assert_eq!(resolve_with_pack(None, 0x1111_2222, orig.as_ptr().cast::<u8>(), false), orig.as_ptr().cast::<u8>());
            assert!(resolve_text(0x1111_2222, std::ptr::null()).is_null());

            let pack = LarPack::from_bytes(build_lar1(&[(0x1111_2222, "مرحبا")], true)).unwrap();
            let hit = resolve_with_pack(Some(&pack), 0x1111_2222, orig.as_ptr().cast::<u8>(), false);
            assert_eq!(CStr::from_ptr(hit.cast::<i8>()).to_str().unwrap(), "مرحبا");
            let miss = resolve_with_pack(Some(&pack), 0x9999_8888, orig.as_ptr().cast::<u8>(), false);
            assert_eq!(miss, orig.as_ptr().cast::<u8>());
        }
    }

    #[cfg(all(windows, target_arch = "x86_64"))]
    #[test]
    fn site_a_chains_existing_rel32_and_ff25_jmps() {
        use windows_sys::Win32::System::Memory::{MEM_RELEASE, VirtualFree};

        static CHAIN_ORIG: AtomicUsize = AtomicUsize::new(0);
        static CALLED: AtomicU64 = AtomicU64::new(0);

        unsafe extern "win64" fn fake_orig(_ctx: *mut u8, hash: u32, _raw: u8) -> *const u8 {
            hash as usize as *const u8
        }
        unsafe extern "win64" fn fake_detour(ctx: *mut u8, hash: u32, raw: u8) -> *const u8 {
            CALLED.fetch_add(1, Ordering::Relaxed);
            let f: unsafe extern "win64" fn(*mut u8, u32, u8) -> *const u8 =
                unsafe { std::mem::transmute(CHAIN_ORIG.load(Ordering::Acquire)) };
            unsafe { f(ctx, hash, raw) }
        }

        // SAFETY: allocates synthetic RWX pages for target entries and relay stubs.
        unsafe {
            let target_page = VirtualAlloc(
                std::ptr::null(),
                CODE_PAGE_LEN,
                MEM_COMMIT | MEM_RESERVE,
                PAGE_EXECUTE_READWRITE,
            ) as usize;
            assert_ne!(target_page, 0);
            let stub_page = alloc_near_code_page(target_page, &[target_page, target_page + 0x100, target_page + 0x300]).unwrap();
            let mut cursor = stub_page;

            // Place a 14-byte FF 25 trampoline to `fake_orig` inside `target_page` so
            // `entry_rel -> orig_stub` is always within i32 rel32 range regardless of ASLR.
            let orig_stub = target_page + 0x400;
            let mut orig_tramp = [0u8; 14];
            orig_tramp[0..6].copy_from_slice(&[0xFF, 0x25, 0, 0, 0, 0]);
            orig_tramp[6..14].copy_from_slice(&(fake_orig as *const () as usize as u64).to_le_bytes());
            std::ptr::copy_nonoverlapping(orig_tramp.as_ptr(), orig_stub as *mut u8, orig_tramp.len());

            // 1. Pre-existing E9 rel32 + 2 NOPs + SITE_A_TAIL.
            let entry_rel = target_page;
            let jmp_rel = rel32_jump(entry_rel, orig_stub).unwrap();
            std::ptr::copy_nonoverlapping(jmp_rel.as_ptr(), entry_rel as *mut u8, 5);
            std::ptr::write((entry_rel + 5) as *mut u8, 0x90);
            std::ptr::write((entry_rel + 6) as *mut u8, 0x90);
            std::ptr::copy_nonoverlapping(SITE_A_TAIL.as_ptr(), (entry_rel + SITE_A_TAIL_OFFSET) as *mut u8, SITE_A_TAIL.len());

            CHAIN_ORIG.store(0, Ordering::Release);
            CALLED.store(0, Ordering::Relaxed);
            let chained = install_site_a_hook(entry_rel, &mut cursor, fake_detour as *const () as usize, &CHAIN_ORIG).unwrap();
            assert!(chained);
            assert_eq!(CHAIN_ORIG.load(Ordering::Acquire), orig_stub);
            let f_rel: unsafe extern "win64" fn(*mut u8, u32, u8) -> *const u8 = std::mem::transmute(entry_rel);
            assert_eq!(f_rel(std::ptr::null_mut(), 0xABCD, 0) as usize, 0xABCD);
            assert_eq!(CALLED.load(Ordering::Relaxed), 1);

            // 2. Pre-existing 6-byte FF 25 disp32 + NOP + SITE_A_TAIL.
            let entry_ind = target_page + 0x100;
            let ptr_slot = target_page + 0x200;
            std::ptr::write(ptr_slot as *mut usize, fake_orig as *const () as usize);
            let disp = (ptr_slot as isize - (entry_ind as isize + 6)) as i32;
            let mut ind = [0u8; 7];
            ind[0..2].copy_from_slice(&[0xFF, 0x25]);
            ind[2..6].copy_from_slice(&disp.to_le_bytes());
            ind[6] = 0x90;
            std::ptr::copy_nonoverlapping(ind.as_ptr(), entry_ind as *mut u8, ind.len());
            std::ptr::copy_nonoverlapping(SITE_A_TAIL.as_ptr(), (entry_ind + SITE_A_TAIL_OFFSET) as *mut u8, SITE_A_TAIL.len());

            CHAIN_ORIG.store(0, Ordering::Release);
            CALLED.store(0, Ordering::Relaxed);
            let chained = install_site_a_hook(entry_ind, &mut cursor, fake_detour as *const () as usize, &CHAIN_ORIG).unwrap();
            assert!(chained);
            assert_eq!(CHAIN_ORIG.load(Ordering::Acquire), fake_orig as *const () as usize);
            let f_ind: unsafe extern "win64" fn(*mut u8, u32, u8) -> *const u8 = std::mem::transmute(entry_ind);
            assert_eq!(f_ind(std::ptr::null_mut(), 0x4321, 0) as usize, 0x4321);
            assert_eq!(CALLED.load(Ordering::Relaxed), 1);

            // 3. Pre-existing 14-byte FF 25 00 00 00 00 <abs64>.
            let entry_abs = target_page + 0x300;
            let mut abs_jmp = [0u8; 14];
            abs_jmp[0..6].copy_from_slice(&[0xFF, 0x25, 0, 0, 0, 0]);
            abs_jmp[6..14].copy_from_slice(&(fake_orig as *const () as usize as u64).to_le_bytes());
            std::ptr::copy_nonoverlapping(abs_jmp.as_ptr(), entry_abs as *mut u8, abs_jmp.len());

            CHAIN_ORIG.store(0, Ordering::Release);
            CALLED.store(0, Ordering::Relaxed);
            let chained = install_site_a_hook(entry_abs, &mut cursor, fake_detour as *const () as usize, &CHAIN_ORIG).unwrap();
            assert!(chained);
            assert_eq!(CHAIN_ORIG.load(Ordering::Acquire), fake_orig as *const () as usize);
            let f_abs: unsafe extern "win64" fn(*mut u8, u32, u8) -> *const u8 = std::mem::transmute(entry_abs);
            assert_eq!(f_abs(std::ptr::null_mut(), 0x7777, 0) as usize, 0x7777);
            assert_eq!(CALLED.load(Ordering::Relaxed), 1);

            let _ = VirtualFree(stub_page as *mut _, 0, MEM_RELEASE);
            let _ = VirtualFree(target_page as *mut _, 0, MEM_RELEASE);
        }
    }
}

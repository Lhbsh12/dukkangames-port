//! The PC program (docs/PC_SYSTEM.md, "The program"): the game's own exe, made into one that Windows starts by itself.
//!
//! The exe is an ordinary 64-bit Windows program; only some of the libraries it asks for are a console's. [`make`] writes a copy that asks
//! Windows for all that Windows has, and our library for one function, in which it begins; our beginning ([`START`]) sees to the rest and hands
//! over to the program's own. Not a byte of the original moves: what is new stands in two sections at its end, and header fields point there.
//! Being the process's program, it has the first thread-local index, which its code counts on, and Windows calls its thread callbacks (they call
//! functions of Windows: those have to be there before the first thread). The copy is game data and stays on the user's disk.

use larp_pe::layout::{self, dir, read_u32};
use larp_pe::{ImageInfo, ImportEntry, ImportModule, ImportSymbol, SectionInfo};
use std::io::{Read, Seek, SeekFrom};
use std::os::windows::ffi::OsStrExt;
use std::path::Path;

/// Our library, beside the program, and the function of it the program begins with.
pub const LIBRARY: &str = "tequila_native.dll";
pub const START: &str = "tequila_start";

/// Libraries Windows has too, but which only ours may answer: the network (the game stays on this computer) and the gamepads.
const OURS: [&str; 3] = ["ws2_32.dll", "winhttp.dll", "gameinput.dll"];

/// Microsoft's Direct3D 12 runtime beside the program: the system's Direct3D asks the program's exports for its version and folder.
const D3D12_VERSION: u32 = 620;
const D3D12_FOLDER: &str = ".\\D3D12\\";

const DATA: &[u8; 8] = b".pcdata\0";
const CODE: &[u8; 8] = b".pctext\0";
const MAGIC: [u8; 8] = *b"HUSTLER2";
/// Bytes of one entry of the section table, and of the relocation block for one address.
const SECTION: usize = 40;
const RELOCATION: u32 = 12;

/// What the copy keeps of the original, at the beginning of its `.pcdata`.
#[repr(C)]
#[derive(Clone, Copy)]
struct Kept {
    magic: [u8; 8],
    /// BLAKE3 of the original file.
    hash: [u8; 32],
    image_base: u64,
    size_of_image: u32,
    entry: u32,
    /// The original's import table, which Windows is not shown.
    imports: u32,
    sections: u32,
    /// Where the version's name stands.
    name: u32,
    /// Zero in programs made before in-image Story entries.
    story_count: u32,
}

// Keep the entry points in the main image for clients that chain the host's
// save services. Code is RX throughout; only the separate address table is RW.
const STORY_COUNT: usize = super::services::STORY.len();
const SERVICE_COUNT: usize = STORY_COUNT + super::storage::ENTRIES;
const STRIDE: u32 = 16;

#[derive(Clone, Copy)]
pub(super) struct StoryEntries {
    slots: u32,
    code: u32,
    count: usize,
}

impl StoryEntries {
    /// # Safety
    /// The program is mapped at base. Bind each entry once before publishing it.
    pub(super) unsafe fn bind(self, base: usize, index: usize, target: usize) -> usize {
        assert!(index < self.count);
        let slot = (base + self.slots as usize) as *mut usize;
        // SAFETY: make reserves one aligned address per entry in .pcdata.
        unsafe { slot.add(index).write(target) };
        base + self.code as usize + index * STRIDE as usize
    }

    pub(super) unsafe fn storage(self, base: usize, functions: [usize; super::storage::ENTRIES]) -> Option<(*mut super::storage::Layout, [usize; super::storage::ENTRIES])> {
        if self.count != SERVICE_COUNT { return None; }
        let data = base + self.slots as usize + self.count * size_of::<usize>();
        // SAFETY: the maker reserves a separate data block and one service per function.
        let code = std::array::from_fn(|i| unsafe { self.bind(base, STORY_COUNT + i, functions[i]) });
        Some((data as *mut _, code))
    }
}

fn read_u16(data: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(data.get(at..at + 2)?.try_into().ok()?))
}

/// The bytes of a section being put together, and where they will stand in the image.
struct Block {
    rva: u32,
    bytes: Vec<u8>,
}

impl Block {
    fn at(&self) -> u32 {
        self.rva + self.bytes.len() as u32
    }

    fn put(&mut self, align: usize, bytes: &[u8]) -> u32 {
        self.bytes.resize(self.bytes.len().next_multiple_of(align), 0);
        let at = self.at();
        self.bytes.extend_from_slice(bytes);
        at
    }

    fn room(&mut self, align: usize, len: usize) -> u32 {
        self.put(align, &vec![0; len])
    }

    fn text(&mut self, text: &str) -> u32 {
        let at = self.put(1, text.as_bytes());
        self.bytes.push(0);
        at
    }

    fn set(&mut self, rva: u32, bytes: &[u8]) {
        let at = (rva - self.rva) as usize;
        self.bytes[at..at + bytes.len()].copy_from_slice(bytes);
    }
}

/// A row of the table of what a program asks for (an empty row ends it): the names, two words of dates, the library, and where the addresses
/// go. `entries` stand one behind the other there.
fn asked(data: &mut Block, library: &str, entries: &[ImportEntry]) -> [u32; 5] {
    let mut names: Vec<u64> = Vec::new();
    for entry in entries {
        names.push(match &entry.symbol {
            ImportSymbol::Ordinal(number) => 1 << 63 | u64::from(*number),
            ImportSymbol::Name { hint, name } => {
                let at = data.put(2, &hint.to_le_bytes());
                data.text(name);
                u64::from(at)
            }
        });
    }
    names.push(0);
    let library = data.text(library);
    let names = data.put(8, &names.iter().flat_map(|name| name.to_le_bytes()).collect::<Vec<u8>>());
    [names, 0, 0, library, entries[0].iat_slot_rva]
}

/// Whether this Windows has a function, by its library's name.
pub fn windows_has(library: &str, symbol: &ImportSymbol) -> bool {
    of_windows(library, symbol).is_some()
}

/// Whether a program made here ([`make`]) gets a function from Windows itself.
#[cfg(test)]
pub(super) fn given(library: &str, symbol: &ImportSymbol) -> bool {
    !OURS.contains(&library.to_ascii_lowercase().as_str()) && windows_has(library, symbol)
}

/// A function of this Windows'.
pub(super) fn of_windows(library: &str, symbol: &ImportSymbol) -> Option<usize> {
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
    let wide: Vec<u16> = library.encode_utf16().chain(Some(0)).collect();
    // SAFETY: a name that ends in a zero; the system's own folder alone is looked in.
    let module = unsafe { LoadLibraryExW(wide.as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32) };
    let name;
    let symbol = match symbol {
        ImportSymbol::Name { name: text, .. } => {
            name = std::ffi::CString::new(text.as_str()).unwrap_or_default();
            name.as_ptr().cast()
        }
        ImportSymbol::Ordinal(number) => std::ptr::without_provenance(usize::from(*number)),
    };
    if module.is_null() {
        return None;
    }
    // SAFETY: a library just loaded, and a name or a number as the call takes them.
    unsafe { GetProcAddress(module, symbol) }.map(|at| at as *const () as usize)
}

/// What [`make`] made.
pub struct Made {
    pub bytes: Vec<u8>,
    /// How many of the functions the program asks for Windows itself will give it, and how many our library has to.
    pub from_windows: usize,
    pub from_us: usize,
}

/// The PC program made of `original` (the game's exe; `hash`: BLAKE3 of the file as it was dumped, which names the build). `has` tells what this
/// Windows has ([`windows_has`]). `name`: what this version is called (nothing: it has no name). What is new in a version is in our library, but
/// launchers tell programs apart by their files, so the name is in this one.
pub fn make(original: &[u8], hash: [u8; 32], name: &str, has: &dyn Fn(&str, &ImportSymbol) -> bool) -> Result<Made, String> {
    make_with_mod_tls(original, hash, name, has, false)
}

/// The standalone FasterMP host discovers TLS via the Larp loader's getter.
/// Add it to the generated Native program only when the pair is enabled.
pub fn make_with_mod_tls(original: &[u8], hash: [u8; 32], name: &str, has: &dyn Fn(&str, &ImportSymbol) -> bool, mod_tls: bool) -> Result<Made, String> {
    let info = ImageInfo::parse(original).map_err(|e| e.to_string())?;
    if info.is_dll() || info.entry_rva == 0 || !info.delay_imports.is_empty() {
        return Err("not a program of the kind expected (a library, no beginning, or libraries asked for late)".to_owned());
    }
    let short = || "the headers are cut short".to_owned();
    let (file, opt) = (layout::file_header_offset(original).ok_or_else(short)?, layout::optional_header_offset(original).ok_or_else(short)?);
    let word = |at: usize| read_u32(original, at).ok_or_else(short);
    let (section_align, file_align, headers) = (word(opt + 32)?, word(opt + 36)? as usize, word(opt + 60)? as usize);
    if !section_align.is_power_of_two() || !file_align.is_power_of_two() {
        return Err("alignments that are no powers of two".to_owned());
    }
    let table = opt + usize::from(read_u16(original, file + 16).ok_or_else(short)?);
    let count = info.sections.len();
    let free = original.get(table + count * SECTION..table + (count + 2) * SECTION).ok_or_else(short)?;
    if table + (count + 2) * SECTION > headers || free.iter().any(|&b| b != 0) {
        return Err("no room for two more sections in the section table".to_owned());
    }
    let directory = |index: usize| -> Result<(usize, u32, u32), String> {
        let at = layout::data_directory_offset(original, index).ok_or_else(short)?;
        Ok((at, word(at)?, word(at + 4)?))
    };

    let mut data = Block { rva: info.size_of_image.next_multiple_of(section_align), bytes: Vec::new() };
    let first = data.room(8, size_of::<Kept>());
    let slots = data.room(8, SERVICE_COUNT * size_of::<usize>());
    data.room(8, size_of::<super::storage::Layout>());
    let kept = Kept {
        magic: MAGIC,
        hash,
        image_base: info.image_base,
        size_of_image: info.size_of_image,
        entry: info.entry_rva,
        imports: directory(dir::IMPORT)?.1,
        sections: count as u32,
        name: data.text(name),
        story_count: SERVICE_COUNT as u32,
    };
    // SAFETY: plain words without gaps between them.
    data.set(first, unsafe { std::slice::from_raw_parts((&raw const kept).cast::<u8>(), size_of::<Kept>()) });

    // What it asks for: one function of our library, and of the others what Windows has of them, whose addresses go where the game's code looks.
    let mut rows = Vec::new();
    let slot = data.room(8, 16);
    rows.push(asked(&mut data, LIBRARY, &[ImportEntry { symbol: ImportSymbol::Name { hint: 0, name: START.to_owned() }, iat_slot_rva: slot }]));
    // (Windows passes over a library whose first address is empty: until it is filled in, the name stands there, as in the original's.)
    let name = (rows[0][0] - data.rva) as usize;
    let name = data.bytes[name..name + 8].to_vec();
    data.set(slot, &name);
    for module in info.imports.iter().filter(|m| !OURS.contains(&m.dll.to_ascii_lowercase().as_str())) {
        let had: Vec<(bool, &ImportEntry)> = module.entries.iter().map(|e| (has(&module.dll, &e.symbol), e)).collect();
        for run in had.chunk_by(|a, b| a.0 == b.0).filter(|run| run[0].0) {
            let run: Vec<ImportEntry> = run.iter().map(|(_, e)| (*e).clone()).collect();
            rows.push(asked(&mut data, &module.dll, &run));
        }
    }
    let table_len = size_of::<[u32; 5]>() * (rows.len() + 1);
    let imports = data.room(4, table_len);
    for (at, word) in (imports..).step_by(4).zip(rows.iter().flatten()) {
        data.set(at, &word.to_le_bytes());
    }

    // What it shows: the original's own exports, the Direct3D runtime to take, and the wish for the fast card of a notebook.
    let version = data.put(4, &D3D12_VERSION.to_le_bytes());
    let fast = data.put(4, &1u32.to_le_bytes());
    // Native graphics plugins look up the host's NGX entry points in writable
    // main-image data. Reserve a data export outside the export directory.
    let ngx = data.room(8, 6 * size_of::<usize>());
    let folder = data.text(D3D12_FOLDER);
    let path = data.put(8, &(info.image_base + u64::from(folder)).to_le_bytes());
    let mut exports: Vec<(String, u32)> = info.exports.iter().filter_map(|e| Some((e.name.clone()?, e.rva?))).collect();
    exports.push(("TequilaNativeNgxD3D12".to_owned(), ngx));
    for (name, at) in
        [("D3D12SDKVersion", version), ("D3D12SDKPath", path), ("NvOptimusEnablement", fast), ("AmdPowerXpressRequestHighPerformance", fast)]
    {
        exports.push((name.to_owned(), at));
    }
    const TLS_GETTER: &str = "TequilaNativeTlsSlot";
    if mod_tls {
        exports.push((TLS_GETTER.to_owned(), 0));
    }
    exports.sort();
    // (Readers look for the directory's tables and names in its own range; what is exported stands before it, as an address inside that range
    // is read as the name of another library's export.)
    let shown = data.room(4, 40);
    let functions = data.room(4, 4 * exports.len());
    let titles = data.room(4, 4 * exports.len());
    let numbers = data.room(2, 2 * exports.len());
    let own_name = data.text("tequila.exe");
    for (i, (name, at)) in exports.iter().enumerate() {
        let text = data.text(name);
        data.set(functions + 4 * i as u32, &at.to_le_bytes());
        data.set(titles + 4 * i as u32, &text.to_le_bytes());
        data.set(numbers + 2 * i as u32, &(i as u16).to_le_bytes());
    }
    let (n, shown_len) = (exports.len() as u32, data.at() - shown);
    for (at, value) in [(12, own_name), (16, 1), (20, n), (24, n), (28, functions), (32, titles), (36, numbers)] {
        data.set(shown + at, &value.to_le_bytes());
    }

    // Where it begins: `jmp [our start]`.
    let mut code = Block { rva: data.at().next_multiple_of(section_align), bytes: Vec::new() };
    code.put(1, &[0xFF, 0x25]);
    code.put(1, &slot.wrapping_sub(code.rva + 6).to_le_bytes());
    // After the process entry, one aligned tail jump per service. RIP-relative
    // addressing works at any load address and preserves the entire Windows ABI.
    for index in 0..SERVICE_COUNT as u32 {
        let at = code.put(STRIDE as usize, &[0xFF, 0x25]);
        let cell = slots + index * size_of::<usize>() as u32;
        let delta = i32::try_from(i64::from(cell) - i64::from(at + 6)).map_err(|_| "Story service table out of range")?;
        code.put(1, &delta.to_le_bytes());
        code.put(1, &[0xCC; STRIDE as usize - 6]);
    }
    if mod_tls {
        let getter = code.put(16, &larp_loader::native_tls_slot_getter());
        let i = exports.iter().position(|(name, _)| name == TLS_GETTER).unwrap();
        data.set(functions + 4 * i as u32, &getter.to_le_bytes());
    }

    let mut out = original.to_vec();
    let set = |out: &mut Vec<u8>, at: usize, bytes: &[u8]| out[at..at + bytes.len()].copy_from_slice(bytes);
    for (i, (name, block, flags)) in [(DATA, &data, 0xC000_0040u32), (CODE, &code, 0x6000_0020)].into_iter().enumerate() {
        out.resize(out.len().next_multiple_of(file_align), 0);
        let from = out.len();
        out.extend_from_slice(&block.bytes);
        out.resize(out.len().next_multiple_of(file_align), 0);
        let (row, raw) = (table + (count + i) * SECTION, (out.len() - from) as u32);
        set(&mut out, row, name);
        for (at, value) in [(8, block.bytes.len() as u32), (12, block.rva), (16, raw), (20, from as u32), (36, flags)] {
            set(&mut out, row + at, &value.to_le_bytes());
        }
    }

    // The folder's text is found through an address, which moves with the image: one more block of relocations, right behind the last.
    let (relocations, first, bytes) = directory(dir::BASERELOC)?;
    let end = first + bytes;
    let (i, section) = (info.sections.iter().enumerate())
        .find(|(_, s)| s.rva <= first && end + RELOCATION <= s.rva + s.file_size)
        .ok_or("no room behind the relocations")?;
    let behind = (section.file_offset + end - section.rva) as usize;
    if out[behind..behind + RELOCATION as usize].iter().any(|&b| b != 0) || !end.is_multiple_of(4) {
        return Err("the bytes behind the relocations are in use".to_owned());
    }
    set(&mut out, behind, &(path & !0xFFF).to_le_bytes());
    set(&mut out, behind + 4, &RELOCATION.to_le_bytes());
    set(&mut out, behind + 8, &(10u16 << 12 | (path & 0xFFF) as u16).to_le_bytes());
    let row = table + i * SECTION;
    set(&mut out, row + 8, &section.virtual_size.max(end + RELOCATION - section.rva).to_le_bytes());

    // The headers.
    set(&mut out, file + 2, &((count + 2) as u16).to_le_bytes());
    let size = code.at().next_multiple_of(section_align);
    for (at, value) in [(layout::OPT_ADDRESS_OF_ENTRY_POINT, code.rva), (56, size), (layout::OPT_CHECKSUM, 0)] {
        set(&mut out, opt + at, &value.to_le_bytes());
    }
    const SECURITY: usize = 4;
    // (The range of addresses Windows fills in, `dir::IAT`, stays the original's: ours stand where one can write anyway.)
    for (index, at, len) in [
        (0, shown, shown_len),
        (dir::IMPORT, imports, table_len as u32),
        (dir::BOUND_IMPORT, 0, 0),
        (SECURITY, 0, 0),
    ] {
        let entry = directory(index)?.0;
        set(&mut out, entry, &at.to_le_bytes());
        set(&mut out, entry + 4, &len.to_le_bytes());
    }
    set(&mut out, relocations + 4, &(bytes + RELOCATION).to_le_bytes());
    let checksum = pe_checksum(&out, opt + layout::OPT_CHECKSUM);
    set(&mut out, opt + layout::OPT_CHECKSUM, &checksum.to_le_bytes());

    // Read back as any reader of such files would.
    let made = ImageInfo::parse(&out).map_err(|e| format!("the program made does not read back: {e}"))?;
    let ours = made.imports.first().is_some_and(|m| m.dll == LIBRARY && m.entries.len() == 1);
    if !ours || made.imports.len() != rows.len() || made.entry_rva != code.rva || made.sections.len() != count + 2 {
        return Err("the program made does not read back as it was meant".to_owned());
    }
    let from_windows = made.import_count() - 1;
    Ok(Made { bytes: out, from_windows, from_us: info.import_count() - from_windows })
}

/// Computes the standard Windows PE header checksum (matching `imagehlp::CheckSumMappedFile`),
/// treating the 4-byte `OptionalHeader.CheckSum` field at `checksum_offset` as zero.
fn pe_checksum(bytes: &[u8], checksum_offset: usize) -> u32 {
    let mut sum = 0u32;
    for (index, chunk) in bytes.chunks(2).enumerate() {
        let offset = index * 2;
        let byte = |at: usize, value: u8| if (checksum_offset..checksum_offset + 4).contains(&at) { 0 } else { value };
        let word = u16::from_le_bytes([byte(offset, chunk[0]), byte(offset + 1, chunk.get(1).copied().unwrap_or(0))]);
        sum += u32::from(word);
        sum = (sum & 0xFFFF) + (sum >> 16);
    }
    sum = (sum & 0xFFFF) + (sum >> 16);
    sum.wrapping_add(bytes.len() as u32)
}

/// The process's program, when it is one of [`make`]'s.
pub struct Own {
    pub(super) story: Option<StoryEntries>,
    /// The original as it describes itself: its sections, what it asks for, where it begins.
    pub info: ImageInfo,
    /// BLAKE3 of the original file.
    pub hash: [u8; 32],
    /// What this version is called, if it has a name.
    pub name: String,
    /// Where the original's import table stands; the headers Windows was given point at another.
    pub(crate) import_table: u32,
}

/// Check the Native program's own getter before starting a mod. The exported
/// function returns a thread-specific slot address, never cache it across threads.
#[cfg(windows)]
pub(crate) fn mod_tls_ready() -> bool {
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    // SAFETY: this is the current Tequila program, already verified by start.
    unsafe {
        let exe = GetModuleHandleW(std::ptr::null());
        if exe.is_null() { return false; }
        let Some(get) = GetProcAddress(exe, c"TequilaNativeTlsSlot".as_ptr().cast()) else { return false };
        let slot: unsafe extern "system" fn() -> *const usize = std::mem::transmute(get);
        let p = slot();
        !p.is_null() && p.is_aligned() && p.read() != 0
    }
}

/// The program this process was started as, if [`make`] wrote it.
pub fn own() -> Option<Own> {
    // SAFETY: the handle of the process's program; no reference is taken.
    let base = unsafe { windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(std::ptr::null()) } as usize;
    // SAFETY: Windows has mapped it whole and checked its headers.
    unsafe { read(base) }
}

/// The original title's `SizeOfImage`, if `base` is a program [`make`] wrote. Allocates nothing, so it is safe in a `DllMain`.
///
/// # Safety
/// `base` is an image Windows has mapped.
pub(crate) unsafe fn original_size_of_image(base: usize) -> Option<u32> {
    // SAFETY: the first page of an image holds its headers.
    let head = unsafe { std::slice::from_raw_parts(base as *const u8, 0x1000) };
    let (file, opt) = (layout::file_header_offset(head)?, layout::optional_header_offset(head)?);
    let table = opt + usize::from(read_u16(head, file + 16)?);
    let row = (0..usize::from(read_u16(head, file + 2)?))
        .filter_map(|i| head.get(table + i * SECTION..table + (i + 1) * SECTION))
        .find(|row| row[..8] == DATA[..])?;
    let (size, rva) = (read_u32(row, 8)?, read_u32(row, 12)?);
    if (size as usize) < size_of::<Kept>() {
        return None;
    }
    // SAFETY: a mapped section at least as large as what is read.
    let kept = unsafe { std::ptr::read_unaligned((base + rva as usize) as *const Kept) };
    (kept.magic == MAGIC).then_some(kept.size_of_image)
}

/// # Safety
/// `base` is an image Windows has mapped.
unsafe fn read(base: usize) -> Option<Own> {
    // SAFETY: the first page of an image holds its headers.
    let head = unsafe { std::slice::from_raw_parts(base as *const u8, 0x1000) };
    let (file, opt) = (layout::file_header_offset(head)?, layout::optional_header_offset(head)?);
    let half = |at| read_u16(head, at);
    let word = |at| read_u32(head, at);
    let long = |at| Some(u64::from(word(at)?) | u64::from(word(at + 4)?) << 32);
    let table = opt + usize::from(half(file + 16)?);
    let sections: Option<Vec<SectionInfo>> = (0..usize::from(half(file + 2)?))
        .map(|i| {
            let row = table + i * SECTION;
            let name = head.get(row..row + 8)?;
            Some(SectionInfo {
                name: String::from_utf8_lossy(&name[..name.iter().position(|&b| b == 0).unwrap_or(8)]).into_owned(),
                virtual_size: word(row + 8)?,
                rva: word(row + 12)?,
                file_size: word(row + 16)?,
                file_offset: word(row + 20)?,
                characteristics: word(row + 36)?,
            })
        })
        .collect();
    let mut sections = sections?;
    // Ememas07/tequila (GPL-3.0-or-later). A compatibility patch for classic mods may shrink
    // `OptionalHeader.SizeOfImage` back to the original game's size, below `.pcdata`.
    // Cover the actual section table so `read()` still locates `.pcdata` and imports.
    let sections_end = sections
        .iter()
        .map(|s| s.rva.saturating_add(s.virtual_size.max(s.file_size)))
        .max()
        .unwrap_or(0);
    let image = Mapped { base, size: word(opt + 56)?.max(sections_end) };
    let data = sections.iter().find(|s| s.name.as_bytes() == &DATA[..7])?;
    let kept: Kept = image.word(data.rva)?;
    if kept.magic != MAGIC
        || sections.get(kept.sections as usize).is_none_or(|s| s.name.as_bytes() != &DATA[..7])
        || kept.sections as usize + 2 > sections.len()
    {
        return None;
    }
    let story = match kept.story_count {
        0 => None,
        n if matches!(n as usize, STORY_COUNT | SERVICE_COUNT) => {
            let code = sections.iter().find(|s| s.name.as_bytes() == &CODE[..7])?;
            let extra = if n as usize == SERVICE_COUNT { size_of::<super::storage::Layout>() } else { 0 };
            if data.virtual_size < (size_of::<Kept>() + n as usize * size_of::<usize>() + extra) as u32
                || code.virtual_size < (n + 1) * STRIDE
            {
                return None;
            }
            Some(StoryEntries { slots: data.rva + size_of::<Kept>() as u32, code: code.rva + STRIDE, count: n as usize })
        }
        _ => return None,
    };
    sections.truncate(kept.sections as usize);
    let info = ImageInfo {
        machine: half(file)?,
        characteristics: half(file + layout::FILE_HEADER_CHARACTERISTICS)?,
        timestamp: word(file + 4)?,
        subsystem: half(opt + 68)?,
        dll_characteristics: half(opt + layout::OPT_DLL_CHARACTERISTICS)?,
        image_base: kept.image_base,
        size_of_image: kept.size_of_image,
        entry_rva: kept.entry,
        stack_reserve: long(opt + 72)?,
        stack_commit: long(opt + 80)?,
        sections,
        imports: image.imports(kept.imports)?,
        delay_imports: Vec::new(),
        exports: Vec::new(),
        // (Windows sets its thread-local data up and calls its callbacks: nobody else has to know them.)
        tls: None,
        has_relocations: true,
        has_exception_table: true,
        has_load_config: true,
        codeview: None,
    };
    Some(Own { story, info, hash: kept.hash, name: image.text(kept.name)?, import_table: kept.imports })
}

/// An image in memory, read by the places it names itself.
struct Mapped {
    base: usize,
    size: u32,
}

impl Mapped {
    fn word<T: Copy>(&self, rva: u32) -> Option<T> {
        let inside = rva as usize + size_of::<T>() <= self.size as usize;
        // SAFETY: inside the image; the tables read lie in sections that can be read.
        inside.then(|| unsafe { ((self.base + rva as usize) as *const T).read_unaligned() })
    }

    fn text(&self, rva: u32) -> Option<String> {
        let bytes: Option<Vec<u8>> = (rva..rva.checked_add(1024)?).map(|at| self.word::<u8>(at)).take_while(|b| *b != Some(0)).collect();
        String::from_utf8(bytes?).ok()
    }

    /// The import table at `rva`, by its lists of names (the lists of addresses may hold addresses by now).
    fn imports(&self, rva: u32) -> Option<Vec<ImportModule>> {
        let mut modules = Vec::new();
        for row in (rva..).step_by(20) {
            let [names, _, _, library, slots]: [u32; 5] = self.word(row)?;
            if library == 0 {
                break;
            }
            let mut entries = Vec::new();
            for i in 0.. {
                let name: u64 = self.word(names + 8 * i)?;
                if name == 0 {
                    break;
                }
                let symbol = if name >> 63 != 0 {
                    ImportSymbol::Ordinal(name as u16)
                } else {
                    ImportSymbol::Name { hint: self.word(name as u32)?, name: self.text(name as u32 + 2)? }
                };
                entries.push(ImportEntry { symbol, iat_slot_rva: slots + 8 * i });
            }
            modules.push(ImportModule { dll: self.text(library)?, entries });
        }
        Some(modules)
    }
}

const RT_ICON: *const u16 = 3 as *const u16;
const RT_GROUP_ICON: *const u16 = 14 as *const u16;
const RT_VERSION: *const u16 = 16 as *const u16;
const LANG_EN_US: u16 = 0x0409;
const BRAND_FILE_DESCRIPTION: &str = "Grand Theft Auto 6";

fn wide_path(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain(Some(0)).collect()
}

fn push_align4(buf: &mut Vec<u8>) {
    while !buf.len().is_multiple_of(4) {
        buf.push(0);
    }
}

fn push_utf16z(buf: &mut Vec<u8>, text: &str) {
    for unit in text.encode_utf16().chain(Some(0)) {
        buf.extend_from_slice(&unit.to_le_bytes());
    }
}

fn version_node(key: &str, w_type: u16, w_value_len: u16, value: &[u8], children: &[Vec<u8>]) -> Vec<u8> {
    let mut buf = Vec::new();
    buf.extend_from_slice(&0u16.to_le_bytes()); // wLength placeholder
    buf.extend_from_slice(&w_value_len.to_le_bytes());
    buf.extend_from_slice(&w_type.to_le_bytes());
    push_utf16z(&mut buf, key);
    if !value.is_empty() {
        push_align4(&mut buf);
        buf.extend_from_slice(value);
    }
    for child in children {
        push_align4(&mut buf);
        buf.extend_from_slice(child);
    }
    let len = buf.len() as u16;
    buf[0..2].copy_from_slice(&len.to_le_bytes());
    buf
}

fn build_version_info() -> Vec<u8> {
    let fixed: [u32; 13] = [
        0xFEEF_04BD, // dwSignature
        0x0001_0000, // dwStrucVersion
        0x0001_0000, // dwFileVersionMS (1.0)
        0x0000_0000, // dwFileVersionLS (0.0)
        0x0001_0000, // dwProductVersionMS (1.0)
        0x0000_0000, // dwProductVersionLS (0.0)
        0x0000_003F, // dwFileFlagsMask
        0x0000_0000, // dwFileFlags
        0x0004_0004, // dwFileOS (VOS_NT_WINDOWS32)
        0x0000_0001, // dwFileType (VFT_APP)
        0x0000_0000, // dwFileSubtype
        0x0000_0000, // dwFileDateMS
        0x0000_0000, // dwFileDateLS
    ];
    let mut fixed_bytes = Vec::with_capacity(52);
    for word in fixed {
        fixed_bytes.extend_from_slice(&word.to_le_bytes());
    }

    let entries = [
        ("CompanyName", "DukkanGames"),
        ("FileDescription", BRAND_FILE_DESCRIPTION),
        ("FileVersion", "1.0.0.0"),
        ("InternalName", "Grand Theft Auto 6"),
        ("OriginalFilename", "Grand Theft Auto 6.exe"),
        ("ProductName", "Grand Theft Auto 6"),
        ("ProductVersion", "1.0.0.0"),
    ];
    let string_nodes: Vec<Vec<u8>> = entries
        .iter()
        .map(|(k, v)| {
            let units: Vec<u16> = v.encode_utf16().chain(Some(0)).collect();
            let mut value_bytes = Vec::with_capacity(units.len() * 2);
            for unit in &units {
                value_bytes.extend_from_slice(&unit.to_le_bytes());
            }
            version_node(k, 1, units.len() as u16, &value_bytes, &[])
        })
        .collect();
    let string_table = version_node("040904b0", 1, 0, &[], &string_nodes);
    let string_file_info = version_node("StringFileInfo", 1, 0, &[], &[string_table]);

    let translation = [0x09u8, 0x04, 0xB0, 0x04]; // 0x0409, 0x04B0 LE
    let var_node = version_node("Translation", 0, translation.len() as u16, &translation, &[]);
    let var_file_info = version_node("VarFileInfo", 1, 0, &[], &[var_node]);

    version_node("VS_VERSION_INFO", 0, fixed_bytes.len() as u16, &fixed_bytes, &[string_file_info, var_file_info])
}

struct IconResource {
    id: u16,
    data: Vec<u8>,
}

fn parse_ico(ico: &[u8]) -> Result<(Vec<IconResource>, Vec<u8>), String> {
    if ico.len() < 6 {
        return Err("icon file is too short".to_owned());
    }
    let reserved = read_u16(ico, 0).ok_or("icon header truncated")?;
    let icon_type = read_u16(ico, 2).ok_or("icon header truncated")?;
    let count = read_u16(ico, 4).ok_or("icon header truncated")?;
    if reserved != 0 || icon_type != 1 || count == 0 {
        return Err("invalid ICO header".to_owned());
    }
    let dir_end = 6usize
        .checked_add(usize::from(count).checked_mul(16).ok_or("icon directory overflow")?)
        .ok_or("icon directory overflow")?;
    if ico.len() < dir_end {
        return Err("icon directory is truncated".to_owned());
    }
    let mut icons = Vec::with_capacity(usize::from(count));
    let mut group = Vec::with_capacity(6 + usize::from(count) * 14);
    group.extend_from_slice(&ico[0..6]);
    for i in 0..usize::from(count) {
        let entry_at = 6 + i * 16;
        let bytes_in_res = read_u32(ico, entry_at + 8).ok_or("icon entry truncated")? as usize;
        let image_offset = read_u32(ico, entry_at + 12).ok_or("icon entry truncated")? as usize;
        let image_end = image_offset.checked_add(bytes_in_res).ok_or("icon image offset overflow")?;
        let data = ico.get(image_offset..image_end).ok_or_else(|| format!("icon image {i} extends past end of file"))?;
        let id = u16::try_from(i + 1).map_err(|_| "too many icon entries")?;
        group.extend_from_slice(&ico[entry_at..entry_at + 12]);
        group.extend_from_slice(&id.to_le_bytes());
        icons.push(IconResource { id, data: data.to_vec() });
    }
    Ok((icons, group))
}

fn align_up_u32(value: u32, align: u32) -> Result<u32, String> {
    if align == 0 || !align.is_power_of_two() {
        return Err(format!("invalid PE alignment: {align}"));
    }
    let mask = align - 1;
    value
        .checked_add(mask)
        .map(|v| v & !mask)
        .ok_or_else(|| "PE alignment overflow".to_owned())
}

fn align_up_usize(value: usize, align: usize) -> Result<usize, String> {
    if align == 0 || !align.is_power_of_two() {
        return Err(format!("invalid PE alignment: {align}"));
    }
    let mask = align - 1;
    value
        .checked_add(mask)
        .map(|v| v & !mask)
        .ok_or_else(|| "PE alignment overflow".to_owned())
}

fn append_dir_header(buf: &mut Vec<u8>, id_entries: u16) {
    buf.extend_from_slice(&0u32.to_le_bytes()); // Characteristics
    buf.extend_from_slice(&0u32.to_le_bytes()); // TimeDateStamp
    buf.extend_from_slice(&0u16.to_le_bytes()); // MajorVersion
    buf.extend_from_slice(&0u16.to_le_bytes()); // MinorVersion
    buf.extend_from_slice(&0u16.to_le_bytes()); // NumberOfNamedEntries
    buf.extend_from_slice(&id_entries.to_le_bytes()); // NumberOfIdEntries
}

fn append_dir_entry(buf: &mut Vec<u8>, id: u32, offset: u32, is_dir: bool) {
    let encoded = if is_dir { offset | 0x8000_0000 } else { offset };
    buf.extend_from_slice(&id.to_le_bytes());
    buf.extend_from_slice(&encoded.to_le_bytes());
}

fn append_rsrc_section(pe: &[u8], icons: &[IconResource], group_icon: &[u8], version_info: &[u8]) -> Result<Vec<u8>, String> {
    const RSRC_NAME: &[u8; 8] = b".rsrc\0\0\0";
    const RSRC_CHARACTERISTICS: u32 = 0x4000_0040; // IMAGE_SCN_CNT_INITIALIZED_DATA | IMAGE_SCN_MEM_READ
    const DIR_HEADER_SIZE: usize = 16;
    const DIR_ENTRY_SIZE: usize = 8;
    const DATA_ENTRY_SIZE: usize = 16;

    if pe.get(0..2) != Some(b"MZ") {
        return Err("missing MZ header".to_owned());
    }
    let pe_off = read_u32(pe, 0x3C).ok_or("missing PE header offset")? as usize;
    if pe.get(pe_off..pe_off.checked_add(4).ok_or("PE header offset overflow")?) != Some(b"PE\0\0") {
        return Err("missing PE signature".to_owned());
    }
    let file_off = pe_off.checked_add(4).ok_or("COFF header offset overflow")?;
    let opt_off = file_off.checked_add(20).ok_or("optional header offset overflow")?;
    let num_sections = usize::from(read_u16(pe, file_off + 2).ok_or("missing section count")?);
    let opt_size = usize::from(read_u16(pe, file_off + 16).ok_or("missing optional header size")?);
    if opt_size < 112 + 3 * 8 {
        return Err("PE32+ optional header is too small for resource directory".to_owned());
    }
    let magic = read_u16(pe, opt_off).ok_or("missing optional header magic")?;
    if magic != 0x020B {
        return Err(format!("expected PE32+ image (0x20B), got {magic:#x}"));
    }
    let section_align = read_u32(pe, opt_off + 32).ok_or("missing SectionAlignment")?;
    let file_align = read_u32(pe, opt_off + 36).ok_or("missing FileAlignment")?;
    let size_of_image = read_u32(pe, opt_off + 56).ok_or("missing SizeOfImage")?;
    let headers_len = read_u32(pe, opt_off + 60).ok_or("missing SizeOfHeaders")? as usize;
    if headers_len > pe.len() {
        return Err("SizeOfHeaders exceeds file size".to_owned());
    }
    let num_data_dirs = read_u32(pe, opt_off + 108).ok_or("missing NumberOfRvaAndSizes")?;
    if num_data_dirs <= 2 {
        return Err("PE has fewer than 3 data directories".to_owned());
    }
    let data_dirs_off = opt_off.checked_add(112).ok_or("data directory offset overflow")?;
    let rsrc_dir_off = data_dirs_off + 2 * 8;
    let existing_rsrc_rva = read_u32(pe, rsrc_dir_off).ok_or("missing resource directory RVA")?;
    let existing_rsrc_size = read_u32(pe, rsrc_dir_off + 4).ok_or("missing resource directory size")?;
    if existing_rsrc_rva != 0 || existing_rsrc_size != 0 {
        return Err("PE already has a non-empty resource data directory".to_owned());
    }

    let table_off = opt_off.checked_add(opt_size).ok_or("section table offset overflow")?;
    let new_table_end = num_sections
        .checked_add(1)
        .and_then(|n| n.checked_mul(SECTION))
        .and_then(|bytes| table_off.checked_add(bytes))
        .ok_or("section table overflow")?;
    if new_table_end > headers_len {
        return Err("no room in PE headers for trailing .rsrc section header".to_owned());
    }
    for i in 0..num_sections {
        let sec_off = table_off + i * SECTION;
        if pe.get(sec_off..sec_off + 8) == Some(RSRC_NAME.as_slice()) {
            return Err("PE already has a .rsrc section".to_owned());
        }
    }
    if num_sections == usize::from(u16::MAX) {
        return Err("PE section count overflow".to_owned());
    }

    let rsrc_rva = align_up_u32(size_of_image, section_align)?;
    let rsrc_file_off_usize = align_up_usize(pe.len(), usize::try_from(file_align).map_err(|_| "invalid FileAlignment")?)?;
    let rsrc_file_off = u32::try_from(rsrc_file_off_usize).map_err(|_| "PE file offset exceeds u32")?;

    let mut sorted_icons: Vec<&IconResource> = icons.iter().collect();
    sorted_icons.sort_by_key(|icon| icon.id);
    for pair in sorted_icons.windows(2) {
        if pair[0].id == pair[1].id {
            return Err(format!("duplicate icon resource ID {}", pair[0].id));
        }
    }

    let mut groups: Vec<(u32, Vec<(u32, &[u8])>)> = Vec::with_capacity(3);
    if !sorted_icons.is_empty() {
        groups.push((
            u32::from(RT_ICON as usize as u16),
            sorted_icons.iter().map(|icon| (u32::from(icon.id), icon.data.as_slice())).collect(),
        ));
    }
    if !group_icon.is_empty() {
        groups.push((u32::from(RT_GROUP_ICON as usize as u16), vec![(1, group_icon)]));
    }
    if !version_info.is_empty() {
        groups.push((u32::from(RT_VERSION as usize as u16), vec![(1, version_info)]));
    }
    if groups.is_empty() {
        return Err("no branding resources to embed".to_owned());
    }

    // 3-level PE .rsrc layout: root -> type -> ID -> language -> IMAGE_RESOURCE_DATA_ENTRY -> payloads.
    let mut cursor = DIR_HEADER_SIZE + groups.len() * DIR_ENTRY_SIZE;
    let mut name_dir_offs = Vec::with_capacity(groups.len());
    for (_, entries) in &groups {
        name_dir_offs.push(cursor);
        cursor = cursor
            .checked_add(DIR_HEADER_SIZE + entries.len() * DIR_ENTRY_SIZE)
            .ok_or(".rsrc size overflow")?;
    }
    let mut lang_dir_offs = Vec::with_capacity(groups.len());
    for (_, entries) in &groups {
        let mut group_offs = Vec::with_capacity(entries.len());
        for _ in entries {
            group_offs.push(cursor);
            cursor = cursor.checked_add(DIR_HEADER_SIZE + DIR_ENTRY_SIZE).ok_or(".rsrc size overflow")?;
        }
        lang_dir_offs.push(group_offs);
    }
    let mut data_entry_offs = Vec::with_capacity(groups.len());
    for (_, entries) in &groups {
        let mut group_offs = Vec::with_capacity(entries.len());
        for _ in entries {
            group_offs.push(cursor);
            cursor = cursor.checked_add(DATA_ENTRY_SIZE).ok_or(".rsrc size overflow")?;
        }
        data_entry_offs.push(group_offs);
    }
    let mut payload_offs = Vec::with_capacity(groups.len());
    for (_, entries) in &groups {
        let mut group_offs = Vec::with_capacity(entries.len());
        for (_, data) in entries {
            cursor = align_up_usize(cursor, 8)?;
            group_offs.push(cursor);
            cursor = cursor.checked_add(data.len()).ok_or(".rsrc size overflow")?;
        }
        payload_offs.push(group_offs);
    }

    let rsrc_vsize = u32::try_from(cursor).map_err(|_| ".rsrc section exceeds u32")?;
    let rsrc_raw_size = align_up_u32(rsrc_vsize, file_align)?;
    let new_size_of_image = align_up_u32(rsrc_rva.checked_add(rsrc_vsize).ok_or("SizeOfImage overflow")?, section_align)?;

    let mut rsrc = Vec::with_capacity(cursor);
    let root_count = u16::try_from(groups.len()).map_err(|_| "too many resource types")?;
    append_dir_header(&mut rsrc, root_count);
    for (g, (type_id, _)) in groups.iter().enumerate() {
        let off = u32::try_from(name_dir_offs[g]).map_err(|_| ".rsrc offset exceeds u32")?;
        append_dir_entry(&mut rsrc, *type_id, off, true);
    }
    for (g, (_, entries)) in groups.iter().enumerate() {
        let count = u16::try_from(entries.len()).map_err(|_| "too many resource IDs")?;
        append_dir_header(&mut rsrc, count);
        for (e, (res_id, _)) in entries.iter().enumerate() {
            let off = u32::try_from(lang_dir_offs[g][e]).map_err(|_| ".rsrc offset exceeds u32")?;
            append_dir_entry(&mut rsrc, *res_id, off, true);
        }
    }
    for (g, (_, entries)) in groups.iter().enumerate() {
        for e in 0..entries.len() {
            append_dir_header(&mut rsrc, 1);
            let off = u32::try_from(data_entry_offs[g][e]).map_err(|_| ".rsrc offset exceeds u32")?;
            append_dir_entry(&mut rsrc, u32::from(LANG_EN_US), off, false);
        }
    }
    for (g, (_, entries)) in groups.iter().enumerate() {
        for (e, (_, data)) in entries.iter().enumerate() {
            let payload_off = u32::try_from(payload_offs[g][e]).map_err(|_| ".rsrc offset exceeds u32")?;
            let data_rva = rsrc_rva.checked_add(payload_off).ok_or(".rsrc data RVA overflow")?;
            let data_len = u32::try_from(data.len()).map_err(|_| "resource exceeds u32 size")?;
            rsrc.extend_from_slice(&data_rva.to_le_bytes());
            rsrc.extend_from_slice(&data_len.to_le_bytes());
            rsrc.extend_from_slice(&0u32.to_le_bytes()); // CodePage
            rsrc.extend_from_slice(&0u32.to_le_bytes()); // Reserved
        }
    }
    for (g, (_, entries)) in groups.iter().enumerate() {
        for (e, (_, data)) in entries.iter().enumerate() {
            rsrc.resize(payload_offs[g][e], 0);
            rsrc.extend_from_slice(data);
        }
    }
    debug_assert_eq!(rsrc.len(), cursor);

    let total_len = rsrc_file_off_usize
        .checked_add(usize::try_from(rsrc_raw_size).map_err(|_| ".rsrc raw size overflow")?)
        .ok_or("output PE size overflow")?;
    let mut out = Vec::with_capacity(total_len);
    out.extend_from_slice(pe);
    out.resize(rsrc_file_off_usize, 0);
    out.extend_from_slice(&rsrc);
    out.resize(total_len, 0);

    let sec_off = table_off + num_sections * SECTION;
    out[sec_off..sec_off + SECTION].fill(0);
    out[sec_off..sec_off + 8].copy_from_slice(RSRC_NAME);
    out[sec_off + 8..sec_off + 12].copy_from_slice(&rsrc_vsize.to_le_bytes());
    out[sec_off + 12..sec_off + 16].copy_from_slice(&rsrc_rva.to_le_bytes());
    out[sec_off + 16..sec_off + 20].copy_from_slice(&rsrc_raw_size.to_le_bytes());
    out[sec_off + 20..sec_off + 24].copy_from_slice(&rsrc_file_off.to_le_bytes());
    out[sec_off + 36..sec_off + 40].copy_from_slice(&RSRC_CHARACTERISTICS.to_le_bytes());

    let new_num_sections = (num_sections + 1) as u16;
    out[file_off + 2..file_off + 4].copy_from_slice(&new_num_sections.to_le_bytes());
    out[opt_off + 56..opt_off + 60].copy_from_slice(&new_size_of_image.to_le_bytes());
    out[rsrc_dir_off..rsrc_dir_off + 4].copy_from_slice(&rsrc_rva.to_le_bytes());
    out[rsrc_dir_off + 4..rsrc_dir_off + 8].copy_from_slice(&rsrc_vsize.to_le_bytes());
    out[opt_off + 64..opt_off + 68].fill(0); // Zero PE CheckSum

    Ok(out)
}

/// Embeds PE `VERSIONINFO` metadata and `RT_ICON` / `RT_GROUP_ICON` resources into `exe_path`
/// by appending a trailing `.rsrc` section without moving any existing section or data directory.
pub fn apply_branding_resources(exe_path: &Path, icon_ico: &[u8]) -> Result<(), String> {
    let (icons, group_icon) = parse_ico(icon_ico)?;
    let version_info = build_version_info();
    let pe = std::fs::read(exe_path).map_err(|e| format!("failed to read {}: {e}", exe_path.display()))?;
    let branded = append_rsrc_section(&pe, &icons, &group_icon, &version_info)?;

    let parent = exe_path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
    let file_name = exe_path.file_name().ok_or_else(|| format!("invalid executable path: {}", exe_path.display()))?;
    let temp_path = parent.join(format!(
        ".{}.brand-{}-{:?}.tmp",
        file_name.to_string_lossy(),
        std::process::id(),
        std::thread::current().id()
    ));
    if let Err(err) = std::fs::write(&temp_path, &branded) {
        let _ = std::fs::remove_file(&temp_path);
        return Err(format!("failed to write temporary branded executable {}: {err}", temp_path.display()));
    }
    if let Err(err) = std::fs::rename(&temp_path, exe_path) {
        let _ = std::fs::remove_file(&temp_path);
        return Err(format!("failed to replace {}: {err}", exe_path.display()));
    }
    Ok(())
}

fn read_version_string(exe_path: &Path, sub_block: &str) -> Option<String> {
    use windows_sys::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};

    let wide = wide_path(exe_path);
    let mut handle = 0u32;
    // SAFETY: `wide` is NUL-terminated UTF-16 and `handle` is writable.
    let size = unsafe { GetFileVersionInfoSizeW(wide.as_ptr(), &mut handle) };
    if size == 0 {
        return None;
    }
    let mut buf = vec![0u8; size as usize];
    // SAFETY: `buf` has length `size`.
    if unsafe { GetFileVersionInfoW(wide.as_ptr(), handle, size, buf.as_mut_ptr().cast()) } == 0 {
        return None;
    }
    let sub: Vec<u16> = sub_block.encode_utf16().chain(Some(0)).collect();
    let mut val_ptr: *mut std::ffi::c_void = std::ptr::null_mut();
    let mut val_len = 0u32;
    // SAFETY: `buf` contains valid version info data and `sub` is NUL-terminated UTF-16.
    if unsafe { VerQueryValueW(buf.as_ptr().cast(), sub.as_ptr(), &mut val_ptr, &mut val_len) } == 0 || val_ptr.is_null() || val_len == 0 {
        return None;
    }
    // SAFETY: `VerQueryValueW` points into `buf` for `val_len` UTF-16 code units.
    let units = unsafe { std::slice::from_raw_parts(val_ptr.cast::<u16>(), val_len as usize) };
    let end = units.iter().position(|&u| u == 0).unwrap_or(units.len());
    Some(String::from_utf16_lossy(&units[..end]))
}

/// Returns whether `exe_path` has the expected `FileDescription` version string and `RT_GROUP_ICON` resource ID `1`.
pub fn has_branding_resources(exe_path: &Path) -> bool {
    use windows_sys::Win32::Foundation::FreeLibrary;
    use windows_sys::Win32::System::LibraryLoader::{FindResourceW, LOAD_LIBRARY_AS_DATAFILE, LoadLibraryExW};

    if read_version_string(exe_path, r"\StringFileInfo\040904b0\FileDescription").as_deref() != Some(BRAND_FILE_DESCRIPTION) {
        return false;
    }
    let wide = wide_path(exe_path);
    // SAFETY: `wide` is NUL-terminated UTF-16; datafile mapping runs no code.
    let hmod = unsafe { LoadLibraryExW(wide.as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_AS_DATAFILE) };
    if hmod.is_null() {
        return false;
    }
    // SAFETY: `hmod` is loaded as a datafile; resource IDs are integers.
    let found = unsafe { FindResourceW(hmod, 1 as *const u16, RT_GROUP_ICON) };
    // SAFETY: release the module handle opened above.
    unsafe { FreeLibrary(hmod) };
    !found.is_null()
}

fn read_kept_from_file(exe_path: &Path) -> Option<([u8; 32], String)> {
    let mut file = std::fs::File::open(exe_path).ok()?;
    let mut head = vec![0u8; 0x1000];
    let n = file.read(&mut head).ok()?;
    head.truncate(n);

    let file_off = layout::file_header_offset(&head)?;
    let opt_off = layout::optional_header_offset(&head)?;
    let num_sections = usize::from(read_u16(&head, file_off + 2)?);
    let table_off = opt_off.checked_add(usize::from(read_u16(&head, file_off + 16)?))?;
    let table_end = table_off.checked_add(num_sections.checked_mul(SECTION)?)?;
    if table_end > head.len() {
        head.resize(table_end, 0);
        file.seek(SeekFrom::Start(0)).ok()?;
        file.read_exact(&mut head).ok()?;
    }

    let mut data_section: Option<(usize, u32, u32, u32)> = None;
    for i in 0..num_sections {
        let row = table_off + i * SECTION;
        let name = head.get(row..row + 8)?;
        if name == DATA {
            let rva = read_u32(&head, row + 12)?;
            let file_size = read_u32(&head, row + 16)?;
            let file_offset = read_u32(&head, row + 20)?;
            data_section = Some((i, rva, file_size, file_offset));
            break;
        }
    }
    let (data_index, data_rva, data_file_size, data_file_offset) = data_section?;
    if (data_file_size as usize) < size_of::<Kept>() {
        return None;
    }

    let mut kept_bytes = [0u8; size_of::<Kept>()];
    file.seek(SeekFrom::Start(u64::from(data_file_offset))).ok()?;
    file.read_exact(&mut kept_bytes).ok()?;
    // SAFETY: `Kept` is `#[repr(C)]` plain data with no invalid bit patterns.
    let kept: Kept = unsafe { kept_bytes.as_ptr().cast::<Kept>().read_unaligned() };
    if kept.magic != MAGIC || kept.sections as usize != data_index || kept.sections as usize + 2 > num_sections {
        return None;
    }

    let name_rel = kept.name.checked_sub(data_rva)?;
    if name_rel >= data_file_size {
        return None;
    }
    let max_len = (data_file_size - name_rel).min(1024) as usize;
    let mut name_buf = vec![0u8; max_len];
    file.seek(SeekFrom::Start(u64::from(data_file_offset.checked_add(name_rel)?))).ok()?;
    file.read_exact(&mut name_buf).ok()?;
    let end = name_buf.iter().position(|&b| b == 0)?;
    let name = String::from_utf8(name_buf[..end].to_vec()).ok()?;
    Some((kept.hash, name))
}

/// Fast pre-write check: returns `true` when `exe_path` already contains a matching `.pcdata` `Kept` header
/// (`expected_hash` and `expected_name`) and has the embedded branding resources (`VERSIONINFO` + `RT_GROUP_ICON`).
pub fn is_up_to_date_and_branded(exe_path: &Path, expected_hash: [u8; 32], expected_name: &str) -> bool {
    read_kept_from_file(exe_path).is_some_and(|(hash, name)| hash == expected_hash && name == expected_name) && has_branding_resources(exe_path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::FreeLibrary;
    use windows_sys::Win32::System::LibraryLoader::{DONT_RESOLVE_DLL_REFERENCES, GetProcAddress, LoadLibraryExW};

    /// A copy of `original` as [`make`] writes it, mapped by Windows (which runs none of it), shown to `look` with its base.
    fn mapped(original: &[u8], look: impl FnOnce(windows_sys::Win32::Foundation::HMODULE)) {
        let made = make(original, [7; 32], "Seven (d7)", &windows_has).unwrap();
        println!("from Windows {}, from us {}", made.from_windows, made.from_us);
        assert!(made.from_windows > 0);
        mapped_as_made(&made, look);
    }

    fn mapped_as_made(made: &Made, look: impl FnOnce(windows_sys::Win32::Foundation::HMODULE)) {
        let path = std::env::temp_dir().join(format!("tequila-program-{}-{:?}.exe", std::process::id(), std::thread::current().id()));
        std::fs::write(&path, &made.bytes).unwrap();
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        // SAFETY: the flag maps and relocates the image and runs nothing of it.
        let module = unsafe { LoadLibraryExW(wide.as_ptr(), std::ptr::null_mut(), DONT_RESOLVE_DLL_REFERENCES) };
        let error = std::io::Error::last_os_error();
        if !module.is_null() {
            look(module);
            // SAFETY: loaded above, nothing of it is kept.
            unsafe { FreeLibrary(module) };
        }
        let _ = std::fs::remove_file(&path);
        assert!(!module.is_null(), "Windows does not take it: {error}");
    }

    /// Where the table of what an image in memory asks for is.
    fn table(base: usize) -> u32 {
        // SAFETY: the first page of an image holds its headers.
        let head = unsafe { std::slice::from_raw_parts(base as *const u8, 0x1000) };
        read_u32(head, layout::data_directory_offset(head, dir::IMPORT).unwrap()).unwrap()
    }

    fn check(original: &[u8]) {
        let info = ImageInfo::parse(original).unwrap();
        mapped(original, |module| {
            let base = module as usize;
            // SAFETY: Windows has just mapped it.
            let own = unsafe { read(base) }.expect("one of ours");
            assert_eq!((own.hash, own.name.as_str()), ([7; 32], "Seven (d7)"));
            assert_eq!((own.info.entry_rva, own.info.size_of_image), (info.entry_rva, info.size_of_image));
            assert_eq!((own.info.timestamp, own.info.image_base), (info.timestamp, info.image_base));
            let places = |i: &ImageInfo| {
                let rows = i.imports.iter().flat_map(|m| m.entries.iter().map(|e| (m.dll.clone(), e.symbol.clone(), e.iat_slot_rva)));
                (rows.collect::<Vec<_>>(), i.sections.iter().map(|s| (s.name.clone(), s.rva, s.virtual_size.min(1))).collect::<Vec<_>>())
            };
            assert!(places(&own.info) == places(&info), "what it asks for, or its sections, read otherwise than in the file");
            // What Direct3D reads: the version, and the folder through an address moved with the image.
            // SAFETY: names that end in a zero; the exports are data of the image.
            unsafe {
                let export = |name: &std::ffi::CStr| GetProcAddress(module, name.as_ptr().cast()).map(|f| f as usize).expect("exported");
                assert_eq!((export(c"D3D12SDKVersion") as *const u32).read(), D3D12_VERSION);
                let folder = (export(c"D3D12SDKPath") as *const usize).read();
                assert!((base..base + 0x1000_0000).contains(&folder), "not moved with the image: {folder:#x} of {base:#x}");
                assert_eq!(std::ffi::CStr::from_ptr(folder as *const _).to_str().unwrap(), D3D12_FOLDER);
                assert_eq!((export(c"NvOptimusEnablement") as *const u32).read(), 1);
                let table = export(c"TequilaNativeNgxD3D12") as *mut [usize; 6];
                assert!(table.is_aligned());
                assert_eq!(table.read(), [0; 6]);
                table.write([1, 2, 3, 4, 5, 6]);
                assert_eq!(table.read()[4], 5);
            }
            for export in info.exports.iter().filter(|e| e.rva.is_some()) {
                let name = std::ffi::CString::new(export.name.clone().unwrap()).unwrap();
                // SAFETY: as above.
                let at = unsafe { GetProcAddress(module, name.as_ptr().cast()) }.map(|f| f as usize);
                assert_eq!(at, Some(base + export.rva.unwrap() as usize));
            }
            // Where it begins: a jump through the slot of our start, whose name stands there until it is bound.
            // SAFETY: inside the image, as its headers say.
            unsafe {
                let begins = base + ((base + layout::optional_header_offset(std::slice::from_raw_parts(base as *const u8, 0x1000)).unwrap() + 16) as *const u32).read() as usize;
                assert_eq!((begins as *const [u8; 2]).read(), [0xFF, 0x25]);
                let slot = (begins + 6).wrapping_add_signed(((begins + 2) as *const i32).read_unaligned() as isize);
                let imports = Mapped { base, size: (own.info.size_of_image).next_multiple_of(0x1000) + 0x10_0000 }.imports(table(base)).unwrap();
                assert_eq!((imports[0].dll.as_str(), imports[0].entries[0].symbol.to_string().as_str()), (LIBRARY, START));
                assert_eq!(base + imports[0].entries[0].iat_slot_rva as usize, slot);
                for row in &imports {
                    assert_ne!(((base + row.entries[0].iat_slot_rva as usize) as *const u64).read(), 0, "{}: Windows would pass over it", row.dll);
                }
                // The others put their addresses where the original wants them, each its own.
                let wanted: Vec<_> = own.info.imports.iter().flat_map(|m| m.entries.iter().map(|e| (m.dll.clone(), e.symbol.to_string(), e.iat_slot_rva))).collect();
                for (dll, symbol, slot) in imports[1..].iter().flat_map(|m| m.entries.iter().map(|e| (m.dll.clone(), e.symbol.to_string(), e.iat_slot_rva))) {
                    assert!(wanted.contains(&(dll.clone(), symbol.clone(), slot)), "{dll} {symbol} {slot:#x}");
                }
            }
        });
    }

    fn small_program() -> Vec<u8> {
        // (Not every program has room for one more relocation; the game's exe has.)
        let small = ["csrss.exe", "wuapihost.exe", "xgamecontrol.exe", "tttracer.exe", "setupcl.exe"];
        let fits = small.iter().filter_map(|name| std::fs::read(format!(r"C:\Windows\System32\{name}")).ok()).find(|exe| make(exe, [0; 32], "", &windows_has).is_ok());
        fits.expect("a program of the system's with room")
    }

    #[test]
    fn windows_maps_the_program_made_and_everything_is_where_it_says() {
        check(&small_program());
        // A program without the console's ways is left alone: this one is a library.
        assert!(make(&std::fs::read(r"C:\Windows\System32\version.dll").unwrap(), [0; 32], "", &windows_has).is_err());
        assert!(own().is_none(), "the test's own program is not one of ours");
    }

    #[test]
    fn only_with_fastermp_the_program_shows_where_its_thread_slot_is() {
        const GETTER: &std::ffi::CStr = c"TequilaNativeTlsSlot";
        let original = small_program();
        let [without, with] = [false, true].map(|tls| make_with_mod_tls(&original, [7; 32], "", &windows_has, tls).unwrap());
        assert!(without.bytes == make(&original, [7; 32], "", &windows_has).unwrap().bytes);
        mapped_as_made(&without, |module| {
            // SAFETY: a name that ends in a zero.
            assert!(unsafe { GetProcAddress(module, GETTER.as_ptr().cast()) }.is_none());
        });
        mapped_as_made(&with, |module| {
            // SAFETY: mapped by Windows as one of ours; the getter reads this thread's own block and nothing else.
            unsafe {
                assert_eq!(read(module as usize).expect("one of ours").hash, [7; 32]);
                let getter = GetProcAddress(module, GETTER.as_ptr().cast()).expect("exported");
                let getter: unsafe extern "system" fn() -> usize = std::mem::transmute(getter);
                let slots: usize;
                std::arch::asm!("mov {}, gs:[0x58]", out(reg) slots, options(nostack, readonly, preserves_flags));
                assert_ne!(slots, 0);
                assert_eq!(getter(), slots);
            }
        });
    }

    #[test]
    fn read_succeeds_after_size_of_image_shrunk_below_pcdata() {
        let original = small_program();
        let info = ImageInfo::parse(&original).unwrap();
        mapped(&original, |module| {
            use windows_sys::Win32::System::Memory::{PAGE_READWRITE, VirtualProtect};
            let base = module as usize;
            // SAFETY: Windows mapped a readable header page.
            let head = unsafe { std::slice::from_raw_parts(base as *const u8, 0x1000) };
            let opt = layout::optional_header_offset(head).unwrap();
            let size_of_image_off = opt + 56;
            let orig_size = read_u32(head, size_of_image_off).unwrap();
            assert!(info.size_of_image < orig_size, "expected expanded SizeOfImage");
            let mut old = 0u32;
            // SAFETY: modifying the PE header in our own test copy of the mapped module.
            unsafe {
                assert_ne!(VirtualProtect(base as *mut _, 0x1000, PAGE_READWRITE, &mut old), 0);
                ((base + size_of_image_off) as *mut u32).write_unaligned(info.size_of_image);
                let mut tmp = 0u32;
                assert_ne!(VirtualProtect(base as *mut _, 0x1000, old, &mut tmp), 0);
            }
            // SAFETY: module is mapped by Windows and section table still covers `.pcdata`.
            let own = unsafe { read(base) }.expect("read should succeed even when SizeOfImage is shrunk");
            assert_eq!(own.hash, [7; 32]);
            assert_eq!(own.info.size_of_image, info.size_of_image);
            assert_eq!(own.info.entry_rva, info.entry_rva);
            assert_eq!(own.info.import_count(), info.import_count());
        });
    }

    #[test]
    fn original_size_is_read_from_the_mapped_program_alone() {
        let original = small_program();
        let info = ImageInfo::parse(&original).unwrap();
        mapped(&original, |module| {
            // SAFETY: a module Windows mapped.
            let size = unsafe { original_size_of_image(module as usize) };
            assert_eq!(size, Some(info.size_of_image));
        });
        // SAFETY: the test program itself, which `make` did not write.
        let own = unsafe { windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(std::ptr::null()) };
        assert_eq!(unsafe { original_size_of_image(own as usize) }, None);
    }

    #[test]
    fn what_windows_has_is_asked_of_windows() {
        let name = |name: &str| ImportSymbol::Name { hint: 0, name: name.to_owned() };
        assert!(windows_has("api-ms-win-core-synch-l1-1-0.dll", &name("SetEvent")));
        assert!(!windows_has("api-ms-win-core-synch-l1-1-0.dll", &name("NoSuchFunction")));
        assert!(windows_has("WS2_32.dll", &ImportSymbol::Ordinal(115)));
        assert!(!windows_has("no-such-library.dll", &name("SetEvent")));
    }

    const GAME_ICON_BYTES: &[u8] = include_bytes!("../../../../../apps/larp/resources/game-icon.ico");

    fn pe_import_dir_and_sections(pe: &[u8]) -> Result<([u8; 8], Vec<([u8; 8], u32)>), String> {
        let pe_off = read_u32(pe, 0x3C).ok_or("missing PE offset")? as usize;
        let file_off = pe_off.checked_add(4).ok_or("PE header overflow")?;
        let num_sections = usize::from(read_u16(pe, file_off + 2).ok_or("missing section count")?);
        let opt_size = usize::from(read_u16(pe, file_off + 16).ok_or("missing optional header size")?);
        let opt_off = file_off.checked_add(20).ok_or("optional header overflow")?;
        let import_off = opt_off.checked_add(112 + 8).ok_or("import directory overflow")?;
        let import_bytes: [u8; 8] = pe
            .get(import_off..import_off + 8)
            .ok_or("import directory truncated")?
            .try_into()
            .unwrap();
        let table_off = opt_off.checked_add(opt_size).ok_or("section table overflow")?;
        let mut sections = Vec::with_capacity(num_sections);
        for i in 0..num_sections {
            let sec_off = table_off.checked_add(i * SECTION).ok_or("section header overflow")?;
            let name: [u8; 8] = pe
                .get(sec_off..sec_off + 8)
                .ok_or("section name truncated")?
                .try_into()
                .unwrap();
            let rva = read_u32(pe, sec_off + 12).ok_or("section RVA truncated")?;
            sections.push((name, rva));
        }
        Ok((import_bytes, sections))
    }

    #[test]
    fn apply_and_verify_branding_resources() {
        use windows_sys::Win32::UI::Shell::ExtractIconExW;
        use windows_sys::Win32::UI::WindowsAndMessaging::DestroyIcon;

        let temp = std::env::temp_dir().join(format!("tequila-brand-{}-{:?}.exe", std::process::id(), std::thread::current().id()));
        let current = std::env::current_exe().expect("current_exe");
        std::fs::copy(&current, &temp).expect("copy current_exe");

        let mut branded_bytes = Vec::new();
        let res = (|| -> Result<(), String> {
            let before = std::fs::read(&temp).map_err(|e| format!("read before branding: {e}"))?;
            let (before_import, before_sections) = pe_import_dir_and_sections(&before)?;
            let before_pcdata_rva = before_sections.iter().find(|(name, _)| name == DATA).map(|&(_, rva)| rva);

            apply_branding_resources(&temp, GAME_ICON_BYTES)?;

            let after = std::fs::read(&temp).map_err(|e| format!("read after branding: {e}"))?;
            let (after_import, after_sections) = pe_import_dir_and_sections(&after)?;
            if after_import != before_import {
                return Err(format!("DataDirectory[1] (IMPORT) changed: {before_import:?} -> {after_import:?}"));
            }
            if after_sections.len() != before_sections.len() + 1 {
                return Err(format!("unexpected section count: {} -> {}", before_sections.len(), after_sections.len()));
            }
            for (i, (before_sec, after_sec)) in before_sections.iter().zip(after_sections.iter()).enumerate() {
                if before_sec != after_sec {
                    return Err(format!("section {i} shifted: {before_sec:?} -> {after_sec:?}"));
                }
            }
            if let Some(expected_rva) = before_pcdata_rva {
                let actual_rva = after_sections.iter().find(|(name, _)| name == DATA).map(|&(_, rva)| rva);
                if actual_rva != Some(expected_rva) {
                    return Err(format!(".pcdata RVA changed: {expected_rva:#x} -> {actual_rva:?}"));
                }
            }
            if after_sections.last().map(|(name, _)| name) != Some(b".rsrc\0\0\0") {
                return Err(format!("last section is not .rsrc: {:?}", after_sections.last()));
            }
            branded_bytes = after;

            if !has_branding_resources(&temp) {
                return Err("has_branding_resources returned false after apply".to_owned());
            }
            let desc = read_version_string(&temp, r"\StringFileInfo\040904b0\FileDescription");
            if desc.as_deref() != Some("Grand Theft Auto 6") {
                return Err(format!("unexpected FileDescription: {desc:?}"));
            }
            let company = read_version_string(&temp, r"\StringFileInfo\040904b0\CompanyName");
            if company.as_deref() != Some("DukkanGames") {
                return Err(format!("unexpected CompanyName: {company:?}"));
            }
            let wide = wide_path(&temp);
            let mut large = std::ptr::null_mut();
            let mut small = std::ptr::null_mut();
            // SAFETY: `wide` is NUL-terminated UTF-16 and output pointers are valid.
            let count = unsafe { ExtractIconExW(wide.as_ptr(), 0, &mut large, &mut small, 1) };
            // SAFETY: destroy any returned icon handles.
            unsafe {
                if !large.is_null() {
                    DestroyIcon(large);
                }
                if !small.is_null() {
                    DestroyIcon(small);
                }
            }
            if count == 0 {
                return Err("ExtractIconExW found no icons".to_owned());
            }
            Ok(())
        })();

        let _ = std::fs::remove_file(&temp);
        res.unwrap();
        let _ = ImageInfo::parse(&branded_bytes).expect("ImageInfo::parse failed after branding");
    }

    #[test]
    fn read_accepts_trailing_rsrc_section_after_pcdata() {
        let original = small_program();
        let info = ImageInfo::parse(&original).unwrap();
        let made = make(&original, [7; 32], "Seven (d7)", &windows_has).unwrap();
        let made_info = ImageInfo::parse(&made.bytes).unwrap();

        let file_off = layout::file_header_offset(&made.bytes).unwrap();
        let opt_off = layout::optional_header_offset(&made.bytes).unwrap();
        let headers_len = read_u32(&made.bytes, opt_off + 60).unwrap() as usize;
        let num_sections = usize::from(read_u16(&made.bytes, file_off + 2).unwrap());
        let table_off = opt_off + usize::from(read_u16(&made.bytes, file_off + 16).unwrap());
        assert!(table_off + (num_sections + 1) * SECTION <= 0x1000, "no room in header page for trailing .rsrc");

        let rsrc_rva = made_info.size_of_image.next_multiple_of(0x1000);
        let rsrc_vsize = 0x200u32;
        let total_size = (rsrc_rva + 0x1000) as usize;
        let mut image = vec![0u8; total_size];
        image[..headers_len].copy_from_slice(&made.bytes[..headers_len]);
        for s in &made_info.sections {
            let src_start = s.file_offset as usize;
            let src_end = src_start + s.file_size as usize;
            let dst_start = s.rva as usize;
            let dst_end = dst_start + s.file_size as usize;
            if src_end <= made.bytes.len() && dst_end <= image.len() {
                image[dst_start..dst_end].copy_from_slice(&made.bytes[src_start..src_end]);
            }
        }

        // Append a trailing `.rsrc` section after `.pcdata` and `.pccode` in memory (no temp PE rewrite on disk).
        let rsrc_row = table_off + num_sections * SECTION;
        image[rsrc_row..rsrc_row + 8].copy_from_slice(b".rsrc\0\0\0");
        image[rsrc_row + 8..rsrc_row + 12].copy_from_slice(&rsrc_vsize.to_le_bytes());
        image[rsrc_row + 12..rsrc_row + 16].copy_from_slice(&rsrc_rva.to_le_bytes());
        image[rsrc_row + 16..rsrc_row + 20].copy_from_slice(&rsrc_vsize.to_le_bytes());
        image[rsrc_row + 36..rsrc_row + 40].copy_from_slice(&0x4000_0040u32.to_le_bytes());
        image[file_off + 2..file_off + 4].copy_from_slice(&((num_sections + 1) as u16).to_le_bytes());
        image[opt_off + 56..opt_off + 60].copy_from_slice(&(total_size as u32).to_le_bytes());

        // SAFETY: `image` is a valid in-memory PE layout covering `0x1000` header bytes and all mapped section RVAs.
        let own = unsafe { read(image.as_ptr() as usize) }.expect("read() should accept trailing .rsrc section after .pcdata");
        assert_eq!(own.hash, [7; 32]);
        assert_eq!(own.name, "Seven (d7)");
        assert_eq!(own.info.sections.len(), info.sections.len());
    }

    #[test]
    fn storage_services_are_separate_from_story_and_work_after_mapping() {
        extern "system" fn sample(x: usize) -> usize { x + 17 }
        mapped(&small_program(), |module| {
            let base = module as usize;
            // SAFETY: fresh fixture mapped above, never started.
            unsafe {
                let entries = read(base).unwrap().story.unwrap();
                let story = entries.bind(base, STORY_COUNT-1, sample as *const () as usize);
                let (data, addresses) = entries.storage(base, [sample as *const () as usize; super::super::storage::ENTRIES]).unwrap();
                assert_eq!(addresses[0], story + STRIDE as usize);
                data.write_bytes(0, 1);
                for entry in addresses.into_iter().chain([story]) {
                    let call: extern "system" fn(usize) -> usize = std::mem::transmute(entry);
                    assert_eq!(call(3), 20);
                }
                assert_eq!(read(base).unwrap().name, "Seven (d7)");
            }
        });
    }

    #[test]
    fn story_entries_belong_to_the_program_and_forward_stack_arguments() {
        use windows_sys::Win32::System::LibraryLoader::{
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, GetModuleHandleExW,
        };
        extern "system" fn sample(a: usize, b: usize, c: usize, d: usize, e: usize) -> usize {
            a + 2 * b + 3 * c + 4 * d + 5 * e
        }
        mapped(&small_program(), |module| {
            let base = module as usize;
            // SAFETY: our mapped program, with no other users. Each entry is
            // called only after binding it to a function of exactly this type.
            unsafe {
                let story = read(base).unwrap().story.unwrap();
                assert_eq!(STORY_COUNT, 9);
                for i in 0..STORY_COUNT {
                    let at = story.bind(base, i, sample as *const () as usize);
                    let mut owner = std::ptr::null_mut();
                    let flags = GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT;
                    assert_ne!(GetModuleHandleExW(flags, at as *const u16, &mut owner), 0);
                    assert_eq!(owner, module);
                    assert_ne!((at as *const [u8; 6]).read(), [0xFF, 0x25, 0, 0, 0, 0]);
                    let call: extern "system" fn(usize, usize, usize, usize, usize) -> usize = std::mem::transmute(at);
                    assert_eq!(call(1, 2, 3, 4, i), sample(1, 2, 3, 4, i));
                }
            }
        });
    }

    /// The game's own: `TEQUILA_TEST_PROGRAM=<its exe>`.
    #[test]
    #[ignore = "needs the game's exe"]
    fn the_games_exe_becomes_a_program_windows_maps() {
        check(&std::fs::read(std::env::var("TEQUILA_TEST_PROGRAM").unwrap()).unwrap());
    }

    #[test]
    fn checksum_in_made_program_matches_imagehlp() {
        use windows_sys::Win32::Foundation::FreeLibrary;
        use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
        let original = small_program();
        let made = make(&original, [7; 32], "Seven (d7)", &windows_has).unwrap();
        let opt = layout::optional_header_offset(&made.bytes).unwrap();
        let stored = read_u32(&made.bytes, opt + layout::OPT_CHECKSUM).unwrap();
        assert_ne!(stored, 0);

        let lib: Vec<u16> = "imagehlp.dll\0".encode_utf16().collect();
        // SAFETY: system library loaded strictly from System32 and freed before return.
        let module = unsafe { LoadLibraryExW(lib.as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32) };
        assert!(!module.is_null(), "imagehlp.dll could not be loaded");
        type CheckSumMappedFileFn = unsafe extern "system" fn(*mut std::ffi::c_void, u32, *mut u32, *mut u32) -> *mut std::ffi::c_void;
        // SAFETY: `CheckSumMappedFile` signature from `imagehlp.h`.
        let func = unsafe { GetProcAddress(module, c"CheckSumMappedFile".as_ptr().cast()) }.expect("CheckSumMappedFile export");
        // SAFETY: verified export ABI.
        let checksum_mapped: CheckSumMappedFileFn = unsafe { std::mem::transmute(func) };
        let mut buf = made.bytes.clone();
        let (mut header_sum, mut check_sum) = (0u32, 0u32);
        // SAFETY: `buf` is a live buffer of `buf.len()` bytes holding a valid PE image.
        let nt = unsafe { checksum_mapped(buf.as_mut_ptr().cast(), buf.len() as u32, &mut header_sum, &mut check_sum) };
        // SAFETY: loaded above in this test.
        unsafe { FreeLibrary(module) };
        assert!(!nt.is_null());
        assert_eq!(header_sum, stored);
        assert_eq!(stored, check_sum);
    }
}

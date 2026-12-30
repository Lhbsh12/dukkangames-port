//! Reads the header of a mod file, to say why Windows would refuse to load it.
//! The file is only read: nothing is loaded or run.
//!
//! The header checks are adapted from larp-more-better v0.8.1 (LMB,
//! GPL-3.0-or-later), `launcher/apps/larp-launcher/src/mods/pe.rs`. The import
//! table reader is DukkanGames Port's own.

use std::{
    fs::File,
    io::{self, ErrorKind, Read, Seek, SeekFrom},
    path::Path,
};

const MACHINE_X64: u16 = 0x8664;
const FILE_IS_DLL: u16 = 0x2000;
const PE32_PLUS: u16 = 0x020B;
const MAX_SECTIONS: usize = 96;
const MAX_IMPORTS: usize = 512;

/// Why a file cannot be a mod.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    /// Not a Windows program file, or cut short.
    Broken,
    /// 32-bit, or for another processor.
    Not64Bit,
    /// A program (.exe) under a mod's name.
    NotDll,
}

impl Fault {
    pub fn code(self) -> &'static str {
        match self {
            Fault::Broken => "broken",
            Fault::Not64Bit => "not64Bit",
            Fault::NotDll => "notDll",
        }
    }
}

/// The DLL names that `path` needs at load time, or what is wrong with it.
/// `Err` means that the file could not be read.
pub fn inspect(path: &Path) -> io::Result<Result<Vec<String>, Fault>> {
    read(&mut File::open(path)?)
}

fn read(file: &mut (impl Read + Seek)) -> io::Result<Result<Vec<String>, Fault>> {
    let Some(dos) = bytes(file, 0, 0x40)? else {
        return Ok(Err(Fault::Broken));
    };
    let pe = u64::from(u32_at(&dos, 0x3C));
    if &dos[..2] != b"MZ" || pe < 0x40 {
        return Ok(Err(Fault::Broken));
    }
    let Some(coff) = bytes(file, pe, 24)? else {
        return Ok(Err(Fault::Broken));
    };
    if &coff[..4] != b"PE\0\0" {
        return Ok(Err(Fault::Broken));
    }
    if u16_at(&coff, 4) != MACHINE_X64 {
        return Ok(Err(Fault::Not64Bit));
    }
    if u16_at(&coff, 22) & FILE_IS_DLL == 0 {
        return Ok(Err(Fault::NotDll));
    }
    let sections = usize::from(u16_at(&coff, 6)).min(MAX_SECTIONS);
    let optional_len = u64::from(u16_at(&coff, 20));
    // The optional header up to the import directory's entry.
    let optional = match bytes(file, pe + 24, 128)? {
        Some(optional) if optional_len >= 128 && u16_at(&optional, 0) == PE32_PLUS => optional,
        _ => return Ok(Err(Fault::Broken)),
    };
    let Some(table) = bytes(file, pe + 24 + optional_len, sections * 40)? else {
        return Ok(Err(Fault::Broken));
    };
    let has_imports = u32_at(&optional, 108) > 1;
    let import_rva = if has_imports {
        u32_at(&optional, 120)
    } else {
        0
    };
    imports(file, &table, import_rva).map(Ok)
}

/// The names in the import directory. A damaged one gives fewer names: only
/// Windows can say for certain whether such a file loads.
fn imports(file: &mut (impl Read + Seek), sections: &[u8], rva: u32) -> io::Result<Vec<String>> {
    let mut names = Vec::new();
    let Some(start) = (rva != 0).then(|| offset(sections, rva)).flatten() else {
        return Ok(names);
    };
    for index in 0..MAX_IMPORTS as u64 {
        let Some(entry) = bytes(file, start + index * 20, 20)? else {
            break;
        };
        let name = u32_at(&entry, 12);
        if name == 0 {
            break;
        }
        let Some(at) = offset(sections, name) else {
            break;
        };
        if let Some(name) = text(file, at)? {
            names.push(name);
        }
    }
    Ok(names)
}

/// The place in the file of a loaded address.
fn offset(sections: &[u8], rva: u32) -> Option<u64> {
    sections.as_chunks::<40>().0.iter().find_map(|section| {
        let from = u32_at(section, 12);
        let inside = rva.checked_sub(from)?;
        (inside < u32_at(section, 16)).then(|| u64::from(u32_at(section, 20)) + u64::from(inside))
    })
}

/// A file name of at most 255 characters that ends with a zero byte.
fn text(file: &mut (impl Read + Seek), at: u64) -> io::Result<Option<String>> {
    file.seek(SeekFrom::Start(at))?;
    let mut raw = Vec::new();
    file.take(256).read_to_end(&mut raw)?;
    let Some(end) = raw.iter().position(|byte| *byte == 0) else {
        return Ok(None);
    };
    let name = &raw[..end];
    let plain = !name.is_empty()
        && name
            .iter()
            .all(|byte| byte.is_ascii_graphic() && !b"/\\:*?\"<>|".contains(byte));
    Ok(plain.then(|| String::from_utf8_lossy(name).into_owned()))
}

/// `len` bytes at `at`, or `None` where the file is too short.
fn bytes(file: &mut (impl Read + Seek), at: u64, len: usize) -> io::Result<Option<Vec<u8>>> {
    file.seek(SeekFrom::Start(at))?;
    let mut data = vec![0; len];
    match file.read_exact(&mut data) {
        Ok(()) => Ok(Some(data)),
        Err(error) if error.kind() == ErrorKind::UnexpectedEof => Ok(None),
        Err(error) => Err(error),
    }
}

fn u16_at(data: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([data[at], data[at + 1]])
}

fn u32_at(data: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([data[at], data[at + 1], data[at + 2], data[at + 3]])
}

/// Made-up DLLs for the tests here and in the other files.
#[cfg(test)]
pub mod sample {
    /// A header-only file with one section, which holds the import table.
    pub fn file(machine: u16, characteristics: u16, imports: &[&str]) -> Vec<u8> {
        const PE: usize = 0x80;
        const OPTIONAL: usize = PE + 24;
        const SECTION: usize = OPTIONAL + 240;
        const RAW: usize = 0x400;
        const RVA: u32 = 0x1000;
        let mut data = vec![0u8; RAW + 0x400];
        let mut put = |at: usize, value: &[u8]| data[at..at + value.len()].copy_from_slice(value);
        put(0, b"MZ");
        put(0x3C, &(PE as u32).to_le_bytes());
        put(PE, b"PE\0\0");
        put(PE + 4, &machine.to_le_bytes());
        put(PE + 6, &1u16.to_le_bytes());
        put(PE + 20, &240u16.to_le_bytes());
        put(PE + 22, &characteristics.to_le_bytes());
        put(OPTIONAL, &super::PE32_PLUS.to_le_bytes());
        put(OPTIONAL + 108, &16u32.to_le_bytes());
        if !imports.is_empty() {
            put(OPTIONAL + 120, &RVA.to_le_bytes());
        }
        put(SECTION + 8, &0x400u32.to_le_bytes());
        put(SECTION + 12, &RVA.to_le_bytes());
        put(SECTION + 16, &0x400u32.to_le_bytes());
        put(SECTION + 20, &(RAW as u32).to_le_bytes());
        let mut name_at = 0x200;
        for (index, name) in imports.iter().enumerate() {
            put(RAW + index * 20 + 12, &(RVA + name_at as u32).to_le_bytes());
            put(RAW + name_at, name.as_bytes());
            name_at += name.len() + 1;
        }
        data
    }

    pub fn dll(imports: &[&str]) -> Vec<u8> {
        file(super::MACHINE_X64, super::FILE_IS_DLL, imports)
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    fn check(data: Vec<u8>) -> Result<Vec<String>, Fault> {
        read(&mut Cursor::new(data)).unwrap()
    }

    #[test]
    fn a_64_bit_dll_gives_the_dlls_it_needs() {
        assert_eq!(check(sample::dll(&[])), Ok(vec![]));
        assert_eq!(
            check(sample::dll(&["KERNEL32.dll", "vise_core.dll"])),
            Ok(vec!["KERNEL32.dll".into(), "vise_core.dll".into()])
        );
    }

    #[test]
    fn files_that_windows_refuses_are_named() {
        assert_eq!(check(b"mod".to_vec()), Err(Fault::Broken));
        assert_eq!(check(vec![0; 4096]), Err(Fault::Broken));
        assert_eq!(
            check(sample::file(0x014C, FILE_IS_DLL, &[])),
            Err(Fault::Not64Bit)
        );
        assert_eq!(
            check(sample::file(0xAA64, FILE_IS_DLL, &[])),
            Err(Fault::Not64Bit)
        );
        assert_eq!(check(sample::file(MACHINE_X64, 0, &[])), Err(Fault::NotDll));
    }

    #[test]
    fn a_damaged_file_never_panics() {
        let whole = sample::dll(&["one.dll", "two.dll"]);
        for len in 0..whole.len() {
            let _ = check(whole[..len].to_vec());
        }
        for at in 0..0x500 {
            for value in [0x00, 0x7F, 0xFF] {
                let mut data = whole.clone();
                data[at] = value;
                let _ = check(data);
            }
        }
    }
}

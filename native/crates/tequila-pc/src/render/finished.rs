//! Which pipelines are finished for this program (`docs/PC_RENDER.md`, "Pipelines before play").
//!
//! What [`super::compiled`] keeps is the first half of the compiler's work. The other half, the code the card runs, the driver gives to Windows, which keeps
//! it in a folder that belongs to the path of the program ([`Place`]) and says nowhere what it has. So the names of those that are finished are written
//! down here, one file for each such folder. It begins with the card, its driver and the time Windows' file was made: if somebody empties the folder,
//! as Windows offers when it tidies up, there is another file afterwards, and everything is finished once more.
use std::collections::HashSet;
use std::fs::{File, OpenOptions};
use std::hash::BuildHasherDefault;
use std::io::{BufWriter, Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use super::compiled::{HEAD, Name};
use super::driver::Place;
use super::fast::Sum;
use super::prepare::Access;

/// (What the first kind named was not always there: [`super::driver::without_its_own`].)
const TAG: &[u8; 8] = b"HPCDONE2";
const EACH: usize = size_of::<Name>();
const BUFFER: usize = 64 << 10;
type Names = HashSet<Name, BuildHasherDefault<Sum>>;

/// See the module.
pub(super) struct Finished {
    /// The file, written at its end only, and what stands in it.
    known: Access<(BufWriter<File>, Names)>,
    failed: AtomicBool,
}

impl Finished {
    /// `folder`: where the first halves are kept, `head`: what theirs begin with ([`super::compiled::card`]).
    pub(super) fn open(folder: &Path, head: &[u8; HEAD], place: &Place) -> std::io::Result<Finished> {
        Self::open_with(folder, head, place, super::prepare::fast())
    }

    fn open_with(folder: &Path, head: &[u8; HEAD], place: &Place, fast: bool) -> std::io::Result<Finished> {
        let begins = [&TAG[..], head, &place.made.to_le_bytes()].concat();
        let mut file = OpenOptions::new().read(true).write(true).create(true).truncate(false).open(folder.join(format!("finished-{}.bin", place.name)))?;
        let mut have = Vec::with_capacity(file.metadata()?.len() as usize);
        file.read_to_end(&mut have)?;
        let mut known = Names::default();
        if let Some(names) = have.strip_prefix(&begins[..]) {
            known.reserve(names.len() / EACH);
            known.extend(names.as_chunks::<EACH>().0.iter().map(|name| Name::from_le_bytes(*name)));
            // (The last one may have been cut short.)
            let whole = (begins.len() + names.len() / EACH * EACH) as u64;
            file.set_len(whole)?;
            file.seek(SeekFrom::Start(whole))?;
        } else {
            file.set_len(0)?;
            file.seek(SeekFrom::Start(0))?;
            file.write_all(&begins)?;
        }
        let file = BufWriter::with_capacity(if fast { BUFFER } else { 0 }, file);
        Ok(Finished { known: Access::new((file, known), fast), failed: AtomicBool::new(false) })
    }

    pub(super) fn has(&self, name: Name) -> bool {
        self.known.read(|(_, names)| names.contains(&name))
    }

    /// The driver has finished it. (If that cannot be written down, it is done once more at another start.)
    pub(super) fn add(&self, name: Name) {
        self.known.write(|(file, names)| {
            if !names.insert(name) {
                return;
            }
            let write = file.write_all(&name.to_le_bytes()).and_then(|()| {
                if file.buffer().len() >= BUFFER { file.flush() } else { Ok(()) }
            });
            if let Err(why) = write {
                self.failed.store(true, Relaxed);
                tracing::warn!(%why, "PC renderer: could not record a finished pipeline");
            }
        });
    }

    pub(super) fn flush(&self) -> bool {
        if let Err(why) = self.known.write(|(file, _)| file.flush()) {
            self.failed.store(true, Relaxed);
            tracing::warn!(%why, "PC renderer: could not flush finished pipelines");
        }
        !self.failed.load(Relaxed)
    }
}

impl Drop for Finished {
    fn drop(&mut self) {
        self.flush();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::compiled::tests::folder;

    #[test]
    fn pages_and_the_last_partial_page_survive_reopen_and_torn_names() {
        for fast in [false, true] {
            let at = folder(if fast { "finished-buffered" } else { "finished-direct" });
            std::fs::create_dir_all(&at).unwrap();
            let place = Place { name: "test".into(), made: 99, bytes: 0 };
            let open = || Finished::open_with(&at, &[5; HEAD], &place, fast).unwrap();
            let file = at.join("finished-test.bin");
            let len = || std::fs::metadata(&file).unwrap().len() as usize - TAG.len() - HEAD - 8;
            let cache = open();
            let page = (BUFFER / EACH) as Name;
            assert_eq!((BUFFER, page), (65_536, 4096));
            for n in 0..page - 1 {
                cache.add(n);
                assert!(cache.has(n));
            }
            assert_eq!(len(), if fast { 0 } else { BUFFER - EACH });
            cache.add(page - 1);
            assert_eq!(len(), BUFFER);
            cache.add(page);
            cache.add(page);
            drop(cache);
            assert_eq!(len(), BUFFER + EACH);
            OpenOptions::new().append(true).open(&file).unwrap().write_all(&[7; EACH - 1]).unwrap();
            let cache = open();
            assert_eq!(len(), BUFFER + EACH);
            assert!((0..=page).all(|n| cache.has(n)));
            cache.add(page + 1);
            assert!(cache.flush());
            assert_eq!(len(), BUFFER + 2 * EACH);
            drop(cache);
            let cache = open();
            assert!((0..=page + 1).all(|n| cache.has(n)));
            drop(cache);
            let bytes = std::fs::read(&file).unwrap();
            let names = &bytes[TAG.len() + HEAD + 8..];
            assert!(names.chunks_exact(EACH).enumerate().all(|(i, name)| name == (i as Name).to_le_bytes()));
            std::fs::remove_dir_all(at).unwrap();
        }
    }

    #[test]
    fn a_failed_final_flush_cannot_mark_the_preparation_complete() {
        let at = folder("finished-failed");
        std::fs::create_dir_all(&at).unwrap();
        let place = Place { name: "test".into(), made: 99, bytes: 0 };
        let cache = Finished::open_with(&at, &[9; HEAD], &place, true).unwrap();
        let read_only = File::open(at.join("finished-test.bin")).unwrap();
        cache.known.write(|(file, _)| *file = BufWriter::with_capacity(BUFFER, read_only));
        cache.add(7);
        assert!(!cache.flush());
        drop(cache);
        assert!(!Finished::open_with(&at, &[9; HEAD], &place, true).unwrap().has(7));
        std::fs::remove_dir_all(at).unwrap();
    }

    #[test]
    fn what_is_finished_is_known_the_next_time_for_the_same_driver_and_place() {
        let at = folder("finished");
        std::fs::create_dir_all(&at).unwrap();
        let place = |name: &str, made| Place { name: name.into(), made, bytes: 0 };
        let open = |head: u8, place: &Place| Finished::open(&at, &[head; HEAD], place).unwrap();
        let here = place("5b2c", 100);
        let first = open(1, &here);
        assert!(!first.has(7));
        [7, 8, 7, u128::MAX].into_iter().for_each(|name| first.add(name));
        assert!(first.has(7) && first.has(u128::MAX) && !first.has(9));
        drop(first);
        let file = at.join("finished-5b2c.bin");
        let len = || std::fs::metadata(&file).unwrap().len();
        assert_eq!(len() as usize, 8 + HEAD + 8 + 3 * EACH, "each once");
        // Another program's are its own.
        assert!(!open(1, &place("77", 100)).has(7));
        // Killed while it wrote the last one.
        OpenOptions::new().write(true).open(&file).unwrap().set_len(len() - 1).unwrap();
        let again = open(1, &here);
        assert!(again.has(7) && again.has(8) && !again.has(u128::MAX));
        again.add(9);
        drop(again);
        let again = open(1, &here);
        assert!(again.has(8) && again.has(9));
        drop(again);
        // Another driver, or the folder was emptied: nothing is.
        assert!(!open(2, &here).has(7));
        open(2, &here).add(7);
        assert!(open(2, &here).has(7) && !open(2, &place("5b2c", 101)).has(7));
        let _ = std::fs::remove_dir_all(&at);
    }
}

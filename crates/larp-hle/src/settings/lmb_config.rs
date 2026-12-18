//! Unified v0.7.0 `lmb.toml` parser, lossless atomic serializer, and engine-mapping helpers.
//!
//! Zero external dependencies (`Cargo.lock` stays untouched). Preserves unknown sections and
//! unknown keys losslessly, tolerates Notepad hand-edits (UTF-8 BOM, `#`/`;` comments,
//! unescaped Windows backslashes inside `"..."`, unquoted tokens, `on`/`off`/`1`/`0` bools),
//! and serializes strictly valid TOML v1.0 with `'...'` literal strings for Windows paths.

use std::collections::{BTreeMap, HashMap};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// Canonical section ordering for deterministic TOML output.
pub const CANONICAL_SECTIONS: &[&str] = &[
    "meta",
    "display",
    "graphics",
    "graphics.game",
    "controls",
    "controls.bindings",
    "addons",
    "ui",
    "achievements",
    "overrides",
];

/// Heatwave pipeline shader hashes skipped when `[graphics] heatwave = false`.
pub const HEATWAVE_SKIP_HASHES: &[&str] = &[
    "0ae87df57872cddb",
    "a9f81cb27f8acf70",
    "731a39171b568298",
];

static ACTIVE_CONFIG_PATH: Mutex<Option<PathBuf>> = Mutex::new(None);
static IO_LOCK: Mutex<()> = Mutex::new(());
static TMP_NONCE: AtomicU64 = AtomicU64::new(1);

/// Sets (or clears) the active `lmb.toml` path for this process.
pub fn set_active_path(path: Option<PathBuf>) {
    *ACTIVE_CONFIG_PATH.lock().unwrap_or_else(|e| e.into_inner()) = path;
}

/// Returns the active `lmb.toml` path if `--config` or `LARP_CONFIG` enabled unified config.
pub fn active_path() -> Option<PathBuf> {
    ACTIVE_CONFIG_PATH.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Resolves `--config <path>` with `LARP_CONFIG` env var fallback.
pub fn resolve_active_path(cli_config: Option<&Path>) -> Option<PathBuf> {
    if let Some(p) = cli_config {
        if !p.as_os_str().is_empty() {
            return Some(p.to_path_buf());
        }
    }
    std::env::var_os("LARP_CONFIG")
        .map(PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty())
}

#[derive(Clone, Debug, PartialEq)]
pub enum LmbValue {
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    Array(Vec<String>),
}

impl LmbValue {
    pub fn as_str(&self) -> Option<String> {
        match self {
            LmbValue::Str(s) => Some(s.clone()),
            LmbValue::Bool(b) => Some(if *b { "true" } else { "false" }.to_owned()),
            LmbValue::Int(i) => Some(i.to_string()),
            LmbValue::Float(f) => Some(format_float(*f)),
            LmbValue::Array(_) => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            LmbValue::Bool(b) => Some(*b),
            LmbValue::Int(0) => Some(false),
            LmbValue::Int(1) => Some(true),
            LmbValue::Str(s) => parse_tolerant_bool(s),
            _ => None,
        }
    }

    pub fn as_i64(&self) -> Option<i64> {
        match self {
            LmbValue::Int(i) => Some(*i),
            LmbValue::Float(f) if f.is_finite() => Some(f.round() as i64),
            LmbValue::Str(s) => s.trim().parse::<i64>().ok(),
            _ => None,
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            LmbValue::Float(f) if f.is_finite() => Some(*f),
            LmbValue::Int(i) => Some(*i as f64),
            LmbValue::Str(s) => s.trim().parse::<f64>().ok().filter(|f| f.is_finite()),
            _ => None,
        }
    }

    pub fn as_array(&self) -> Option<Vec<String>> {
        match self {
            LmbValue::Array(items) => Some(items.clone()),
            LmbValue::Str(s) => {
                let items: Vec<String> = s
                    .split(',')
                    .map(|p| p.trim().to_owned())
                    .filter(|p| !p.is_empty())
                    .collect();
                Some(items)
            }
            _ => None,
        }
    }
}

pub fn parse_tolerant_bool(s: &str) -> Option<bool> {
    match s.trim().to_ascii_lowercase().as_str() {
        "true" | "on" | "1" | "yes" => Some(true),
        "false" | "off" | "0" | "no" => Some(false),
        _ => None,
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
struct LmbSection {
    name: String,
    entries: Vec<(String, LmbValue)>,
}

/// Lossless, ordered TOML-subset document preserving unknown sections and keys.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LmbDocument {
    sections: Vec<LmbSection>,
}

impl LmbDocument {
    pub fn new() -> Self {
        Self::default()
    }

    /// Tolerant parser for `lmb.toml` supporting UTF-8 BOM, `#`/`;` comments,
    /// `[section]`/`[section.sub]`, `'...'` literal strings, Windows-backslash-tolerant
    /// `"..."` strings, unquoted tokens, numbers, booleans, and string arrays.
    pub fn parse(text: &str) -> Self {
        let text = text.strip_prefix('\u{FEFF}').unwrap_or(text);
        let mut doc = Self::new();
        let mut current_section = String::new();

        for raw_line in text.lines() {
            let line = strip_comment_outside_quotes(raw_line).trim();
            if line.is_empty() {
                continue;
            }
            if line.starts_with('[') && line.ends_with(']') && !line.starts_with("[[") {
                let name = line[1..line.len() - 1].trim();
                if !name.is_empty() {
                    current_section = name.to_owned();
                    doc.ensure_section(&current_section);
                }
                continue;
            }
            let Some((raw_key, raw_val)) = split_key_value(line) else {
                continue;
            };
            let key = unquote_key(raw_key.trim());
            if key.is_empty() {
                continue;
            }
            let val = parse_value(raw_val.trim());
            doc.set(&current_section, &key, val);
        }
        doc
    }

    pub fn load_file(path: &Path) -> std::io::Result<Self> {
        if let Some(doc) = async_dirty_doc(path) {
            return Ok(doc);
        }
        let text = std::fs::read_to_string(path)?;
        Ok(Self::parse(&text))
    }

    fn ensure_section(&mut self, section: &str) -> usize {
        if let Some(idx) = self.sections.iter().position(|s| s.name == section) {
            idx
        } else {
            self.sections.push(LmbSection {
                name: section.to_owned(),
                entries: Vec::new(),
            });
            self.sections.len() - 1
        }
    }

    pub fn get(&self, section: &str, key: &str) -> Option<&LmbValue> {
        self.sections
            .iter()
            .find(|s| s.name == section)?
            .entries
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v)
    }

    pub fn get_str(&self, section: &str, key: &str) -> Option<String> {
        self.get(section, key).and_then(LmbValue::as_str)
    }

    pub fn get_bool(&self, section: &str, key: &str) -> Option<bool> {
        self.get(section, key).and_then(LmbValue::as_bool)
    }

    pub fn get_i64(&self, section: &str, key: &str) -> Option<i64> {
        self.get(section, key).and_then(LmbValue::as_i64)
    }

    pub fn get_f64(&self, section: &str, key: &str) -> Option<f64> {
        self.get(section, key).and_then(LmbValue::as_f64)
    }

    pub fn get_array(&self, section: &str, key: &str) -> Option<Vec<String>> {
        self.get(section, key).and_then(LmbValue::as_array)
    }

    pub fn set(&mut self, section: &str, key: &str, value: LmbValue) {
        let idx = self.ensure_section(section);
        let entries = &mut self.sections[idx].entries;
        if let Some((_, existing)) = entries.iter_mut().find(|(k, _)| k == key) {
            *existing = value;
        } else {
            entries.push((key.to_owned(), value));
        }
    }

    pub fn remove(&mut self, section: &str, key: &str) {
        if let Some(sec) = self.sections.iter_mut().find(|s| s.name == section) {
            sec.entries.retain(|(k, _)| k != key);
        }
    }

    pub fn section_entries(&self, section: &str) -> Vec<(&str, &LmbValue)> {
        self.sections
            .iter()
            .find(|s| s.name == section)
            .map(|s| s.entries.iter().map(|(k, v)| (k.as_str(), v)).collect())
            .unwrap_or_default()
    }

    /// Strict valid TOML v1.0 serializer preserving unknown sections and keys losslessly.
    pub fn serialize(&self) -> String {
        let mut out = String::new();
        let mut emitted = Vec::new();

        if let Some(root) = self.sections.iter().find(|s| s.name.is_empty()) {
            for (k, v) in &root.entries {
                out.push_str(&format_key(k));
                out.push_str(" = ");
                out.push_str(&format_value(v));
                out.push('\n');
            }
            if !root.entries.is_empty() {
                emitted.push("");
            }
        }

        for &sec_name in CANONICAL_SECTIONS {
            if let Some(sec) = self.sections.iter().find(|s| s.name == sec_name) {
                if sec.entries.is_empty() {
                    continue;
                }
                if !out.is_empty() {
                    out.push('\n');
                }
                out.push('[');
                out.push_str(&sec.name);
                out.push_str("]\n");
                for (k, v) in &sec.entries {
                    out.push_str(&format_key(k));
                    out.push_str(" = ");
                    out.push_str(&format_value(v));
                    out.push('\n');
                }
                emitted.push(sec_name);
            }
        }

        for sec in &self.sections {
            if sec.name.is_empty() || sec.entries.is_empty() || emitted.contains(&sec.name.as_str()) {
                continue;
            }
            if !out.is_empty() {
                out.push('\n');
            }
            out.push('[');
            out.push_str(&sec.name);
            out.push_str("]\n");
            for (k, v) in &sec.entries {
                out.push_str(&format_key(k));
                out.push_str(" = ");
                out.push_str(&format_value(v));
                out.push('\n');
            }
        }

        out
    }

    /// Atomically writes `self` to `path` via sibling temp file + `sync_all` + replace.
    pub fn save_atomic(&self, path: &Path) -> std::io::Result<()> {
        let text = self.serialize();
        write_atomic_bytes(path, text.as_bytes())
    }
}

const ASYNC_COALESCE_DELAY: Duration = Duration::from_millis(250);
const ASYNC_ERROR_BACKOFF_INITIAL: Duration = Duration::from_secs(2);
const ASYNC_ERROR_BACKOFF_MAX: Duration = Duration::from_secs(30);

struct AsyncSlot {
    doc: LmbDocument,
    dirty: bool,
    generation: u64,
    flushed_generation: u64,
    flush_count: u64,
    deadline: Instant,
    consecutive_errors: u32,
    backoff_until: Option<Instant>,
}

fn error_backoff_delay(consecutive_errors: u32, initial: Duration, max: Duration) -> Duration {
    let shift = consecutive_errors.saturating_sub(1).min(16);
    let mult = 1u32.checked_shl(shift).unwrap_or(u32::MAX);
    initial.saturating_mul(mult).min(max)
}

fn record_async_write_error(
    writer: &AsyncWriter,
    path: &Path,
    now: Instant,
    initial: Duration,
    max: Duration,
) -> Option<(u32, Duration, bool)> {
    let mut guard = writer.state.lock().unwrap_or_else(|e| e.into_inner());
    let slot = guard.get_mut(path)?;
    if !slot.dirty {
        return None;
    }
    let first_failure = slot.consecutive_errors == 0;
    let backoff_elapsed = slot.backoff_until.is_none_or(|until| now >= until);
    let should_warn = first_failure || backoff_elapsed;
    slot.consecutive_errors = slot.consecutive_errors.saturating_add(1);
    let backoff = error_backoff_delay(slot.consecutive_errors, initial, max);
    let next_deadline = now + backoff;
    slot.deadline = slot.deadline.max(next_deadline);
    slot.backoff_until = Some(next_deadline);
    Some((slot.consecutive_errors, backoff, should_warn))
}

struct AsyncWriter {
    state: Mutex<HashMap<PathBuf, AsyncSlot>>,
    cv: Condvar,
}

static ASYNC_WRITER: OnceLock<Arc<AsyncWriter>> = OnceLock::new();
static ASYNC_FLUSH_COUNT: AtomicU64 = AtomicU64::new(0);

fn async_writer() -> &'static Arc<AsyncWriter> {
    ASYNC_WRITER.get_or_init(|| {
        let writer = Arc::new(AsyncWriter {
            state: Mutex::new(HashMap::new()),
            cv: Condvar::new(),
        });
        let bg = Arc::clone(&writer);
        let _ = std::thread::Builder::new()
            .name("larp-lmb-writer".to_owned())
            .spawn(move || async_writer_loop(&bg));
        writer
    })
}

fn async_dirty_doc(path: &Path) -> Option<LmbDocument> {
    let writer = ASYNC_WRITER.get()?;
    let guard = writer.state.lock().unwrap_or_else(|e| e.into_inner());
    guard.get(path).filter(|slot| slot.dirty).map(|slot| slot.doc.clone())
}

#[cfg(test)]
fn slot_flush_count(path: &Path) -> u64 {
    ASYNC_WRITER
        .get()
        .and_then(|writer| {
            let guard = writer.state.lock().unwrap_or_else(|e| e.into_inner());
            guard.get(path).map(|slot| slot.flush_count)
        })
        .unwrap_or(0)
}

fn flush_slot_under_io_lock_with(
    writer: &AsyncWriter,
    path: &Path,
    mut write_fn: impl FnMut(&Path, &[u8]) -> std::io::Result<()>,
) -> std::io::Result<()> {
    let _io = IO_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    loop {
        let snapshot = {
            let guard = writer.state.lock().unwrap_or_else(|e| e.into_inner());
            match guard.get(path) {
                Some(slot) if slot.dirty => Some((slot.doc.serialize(), slot.generation)),
                _ => None,
            }
        };
        let Some((text, target_gen)) = snapshot else {
            return Ok(());
        };
        let res = write_fn(path, text.as_bytes());
        let mut guard = writer.state.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(slot) = guard.get_mut(path) {
            match &res {
                Ok(()) => {
                    ASYNC_FLUSH_COUNT.fetch_add(1, Ordering::Relaxed);
                    slot.flush_count = slot.flush_count.saturating_add(1);
                    slot.flushed_generation = slot.flushed_generation.max(target_gen);
                    slot.consecutive_errors = 0;
                    slot.backoff_until = None;
                    if slot.generation == target_gen {
                        slot.dirty = false;
                        return Ok(());
                    }
                }
                Err(_) => return res,
            }
        } else {
            return res;
        }
    }
}

fn flush_slot_under_io_lock(writer: &AsyncWriter, path: &Path) -> std::io::Result<()> {
    flush_slot_under_io_lock_with(writer, path, write_atomic_bytes)
}

fn async_writer_loop_with(
    writer: &AsyncWriter,
    stop: Option<&AtomicBool>,
    initial_backoff: Duration,
    max_backoff: Duration,
    mut write_fn: impl FnMut(&Path, &[u8]) -> std::io::Result<()>,
    mut on_warn: impl FnMut(&Path, u32, Duration, &std::io::Error),
) {
    loop {
        let due_paths: Vec<PathBuf> = {
            let mut guard = writer.state.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                if stop.is_some_and(|flag| flag.load(Ordering::Acquire)) {
                    return;
                }
                let now = Instant::now();
                let mut due = Vec::new();
                let mut earliest: Option<Instant> = None;
                for (path, slot) in guard.iter() {
                    if !slot.dirty {
                        continue;
                    }
                    if now >= slot.deadline {
                        due.push(path.clone());
                    } else {
                        earliest = Some(earliest.map_or(slot.deadline, |e| e.min(slot.deadline)));
                    }
                }
                if !due.is_empty() {
                    break due;
                }
                match earliest {
                    Some(deadline) => {
                        let wait = deadline.saturating_duration_since(Instant::now());
                        let (next, _) = writer
                            .cv
                            .wait_timeout(guard, wait)
                            .unwrap_or_else(|e| e.into_inner());
                        guard = next;
                    }
                    None => {
                        guard = writer.cv.wait(guard).unwrap_or_else(|e| e.into_inner());
                    }
                }
            }
        };
        for path in due_paths {
            if stop.is_some_and(|flag| flag.load(Ordering::Acquire)) {
                return;
            }
            if let Err(error) = flush_slot_under_io_lock_with(writer, &path, &mut write_fn) {
                if let Some((failures, backoff, should_warn)) = record_async_write_error(
                    writer,
                    &path,
                    Instant::now(),
                    initial_backoff,
                    max_backoff,
                ) {
                    if should_warn {
                        on_warn(&path, failures, backoff, &error);
                    }
                }
            }
        }
    }
}

fn async_writer_loop(writer: &AsyncWriter) {
    async_writer_loop_with(
        writer,
        None,
        ASYNC_ERROR_BACKOFF_INITIAL,
        ASYNC_ERROR_BACKOFF_MAX,
        write_atomic_bytes,
        |path, failures, backoff, error| {
            tracing::warn!(
                path = %path.display(),
                failures,
                backoff_secs = backoff.as_secs(),
                %error,
                "lmb.toml async background write failed; backing off"
            );
        },
    );
}

/// Mutates the in-memory `LmbDocument` for `path` immediately (zero disk flush on the
/// caller thread) and schedules a coalesced atomic disk write (`250 ms` debounce) on a
/// background writer thread.
pub fn update_async_returning<R>(
    path: &Path,
    mutate: impl FnOnce(&mut LmbDocument) -> R,
) -> std::io::Result<R> {
    let writer = async_writer();
    let mut guard = writer.state.lock().unwrap_or_else(|e| e.into_inner());
    let slot = if let Some(slot) = guard.get_mut(path) {
        if !slot.dirty {
            // Refresh from disk if clean so external edits are never clobbered.
            if let Ok(text) = std::fs::read_to_string(path) {
                slot.doc = LmbDocument::parse(&text);
            }
        }
        slot
    } else {
        let doc = match std::fs::read_to_string(path) {
            Ok(text) => LmbDocument::parse(&text),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => LmbDocument::new(),
            Err(e) => return Err(e),
        };
        guard.entry(path.to_path_buf()).or_insert_with(|| AsyncSlot {
            doc,
            dirty: false,
            generation: 0,
            flushed_generation: 0,
            flush_count: 0,
            deadline: Instant::now(),
            consecutive_errors: 0,
            backoff_until: None,
        })
    };
    let result = mutate(&mut slot.doc);
    slot.dirty = true;
    slot.generation = slot.generation.wrapping_add(1);
    slot.deadline = Instant::now() + ASYNC_COALESCE_DELAY;
    drop(guard);
    writer.cv.notify_one();
    Ok(result)
}

/// Mutates `path` in memory and schedules a coalesced atomic background write (`250 ms` debounce).
pub fn update_async(path: &Path, mutate: impl FnOnce(&mut LmbDocument)) -> std::io::Result<()> {
    update_async_returning(path, mutate)
}

/// Synchronously flushes all pending coalesced `lmb.toml` writes to disk via atomic replace.
/// Safe to call on Settings close and clean process shutdown.
pub fn flush_lmb_writes_sync() -> std::io::Result<()> {
    let Some(writer) = ASYNC_WRITER.get() else {
        return Ok(());
    };
    let dirty_paths: Vec<PathBuf> = {
        let guard = writer.state.lock().unwrap_or_else(|e| e.into_inner());
        guard
            .iter()
            .filter_map(|(path, slot)| slot.dirty.then(|| path.clone()))
            .collect()
    };
    let mut first_err: Option<std::io::Error> = None;
    for path in dirty_paths {
        if let Err(err) = flush_slot_under_io_lock(writer, &path) {
            if first_err.is_none() {
                first_err = Some(err);
            }
        }
    }
    match first_err {
        Some(err) => Err(err),
        None => Ok(()),
    }
}

fn update_atomic_with(
    path: &Path,
    mutate: impl FnOnce(&mut LmbDocument),
    write_fn: impl FnOnce(&Path, &[u8]) -> std::io::Result<()>,
) -> std::io::Result<()> {
    let _guard = IO_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(writer) = ASYNC_WRITER.get() {
        let (text, target_gen, prev_doc, prev_dirty, was_new) = {
            let mut state = writer.state.lock().unwrap_or_else(|e| e.into_inner());
            let was_new = !state.contains_key(path);
            let slot = if let Some(slot) = state.get_mut(path) {
                if !slot.dirty {
                    match std::fs::read_to_string(path) {
                        Ok(text) => slot.doc = LmbDocument::parse(&text),
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                            slot.doc = LmbDocument::new();
                        }
                        Err(e) => return Err(e),
                    }
                }
                slot
            } else {
                let doc = match std::fs::read_to_string(path) {
                    Ok(text) => LmbDocument::parse(&text),
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => LmbDocument::new(),
                    Err(e) => return Err(e),
                };
                state.entry(path.to_path_buf()).or_insert_with(|| AsyncSlot {
                    doc,
                    dirty: false,
                    generation: 0,
                    flushed_generation: 0,
                    flush_count: 0,
                    deadline: Instant::now() + ASYNC_COALESCE_DELAY,
                    consecutive_errors: 0,
                    backoff_until: None,
                })
            };
            let prev_doc = slot.doc.clone();
            let prev_dirty = slot.dirty;
            mutate(&mut slot.doc);
            slot.generation = slot.generation.wrapping_add(1);
            let target_gen = slot.generation;
            if !slot.dirty {
                slot.dirty = true;
                slot.deadline = Instant::now() + ASYNC_COALESCE_DELAY;
            }
            let text = slot.doc.serialize();
            (text, target_gen, prev_doc, prev_dirty, was_new)
        };
        let res = write_fn(path, text.as_bytes());
        let mut state = writer.state.lock().unwrap_or_else(|e| e.into_inner());
        match res {
            Ok(()) => {
                if let Some(slot) = state.get_mut(path) {
                    slot.flushed_generation = slot.flushed_generation.max(target_gen);
                    slot.consecutive_errors = 0;
                    slot.backoff_until = None;
                    if slot.generation == target_gen {
                        slot.dirty = false;
                    }
                }
                Ok(())
            }
            Err(err) => {
                if let Some(slot) = state.get_mut(path) {
                    if slot.generation == target_gen {
                        if was_new {
                            state.remove(path);
                        } else {
                            slot.doc = prev_doc;
                            slot.dirty = prev_dirty;
                        }
                    }
                }
                Err(err)
            }
        }
    } else {
        let mut doc = match std::fs::read_to_string(path) {
            Ok(text) => LmbDocument::parse(&text),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => LmbDocument::new(),
            Err(e) => return Err(e),
        };
        mutate(&mut doc);
        let text = doc.serialize();
        write_fn(path, text.as_bytes())
    }
}

/// Atomically loads (or creates) `path`, applies `mutate`, and writes back under `IO_LOCK`.
/// Merges with any pending coalesced async edits for `path` so writes never race or drop.
pub fn update_atomic(path: &Path, mutate: impl FnOnce(&mut LmbDocument)) -> std::io::Result<()> {
    update_atomic_with(path, mutate, write_atomic_bytes)
}

/// Writes `bytes` to a sibling temp file, calls `sync_all`, and atomically replaces `path`.
pub fn write_atomic_bytes(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("lmb.toml");
    let nonce = TMP_NONCE.fetch_add(1, Ordering::Relaxed);
    let tmp_name = format!("{file_name}.tmp.{}.{nonce}", std::process::id());
    let tmp_path = path.with_file_name(tmp_name);

    let write_res = (|| -> std::io::Result<()> {
        let mut f = std::fs::File::create(&tmp_path)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        Ok(())
    })();
    if let Err(e) = write_res {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(e);
    }

    if let Err(e) = replace_file_atomic(&tmp_path, path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(e);
    }
    Ok(())
}

#[cfg(windows)]
fn replace_file_atomic(src: &Path, dst: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW,
    };

    let src_w: Vec<u16> = src.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    let dst_w: Vec<u16> = dst.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    // SAFETY: NUL-terminated UTF-16 paths valid for the duration of the Win32 call.
    let ok = unsafe {
        MoveFileExW(
            src_w.as_ptr(),
            dst_w.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if ok != 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

#[cfg(not(windows))]
fn replace_file_atomic(src: &Path, dst: &Path) -> std::io::Result<()> {
    std::fs::rename(src, dst)
}

fn strip_comment_outside_quotes(line: &str) -> &str {
    let bytes = line.as_bytes();
    let mut in_single = false;
    let mut in_double = false;
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if in_single {
            if b == b'\'' {
                in_single = false;
            }
        } else if in_double {
            if b == b'\\' && i + 1 < bytes.len() {
                if bytes[i + 1] == b'"' || bytes[i + 1] == b'\\' {
                    i += 2;
                    continue;
                }
            } else if b == b'"' {
                in_double = false;
            }
        } else {
            match b {
                b'\'' => in_single = true,
                b'"' => in_double = true,
                b'#' | b';' => return &line[..i],
                _ => {}
            }
        }
        i += 1;
    }
    line
}

fn split_key_value(line: &str) -> Option<(&str, &str)> {
    let bytes = line.as_bytes();
    let mut in_single = false;
    let mut in_double = false;
    for (i, &b) in bytes.iter().enumerate() {
        if in_single {
            if b == b'\'' {
                in_single = false;
            }
        } else if in_double {
            if b == b'"' && (i == 0 || bytes[i - 1] != b'\\') {
                in_double = false;
            }
        } else {
            match b {
                b'\'' => in_single = true,
                b'"' => in_double = true,
                b'=' => return Some((&line[..i], &line[i + 1..])),
                _ => {}
            }
        }
    }
    None
}

fn unquote_key(raw: &str) -> String {
    if raw.len() >= 2 && raw.starts_with('"') && raw.ends_with('"') {
        parse_double_quoted(&raw[1..raw.len() - 1])
    } else if raw.len() >= 2 && raw.starts_with('\'') && raw.ends_with('\'') {
        raw[1..raw.len() - 1].to_owned()
    } else {
        raw.to_owned()
    }
}

fn parse_double_quoted(inner: &str) -> String {
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('"') => out.push('"'),
                Some('\\') => out.push('\\'),
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some('t') => out.push('\t'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn parse_value(raw: &str) -> LmbValue {
    if raw.len() >= 2 && raw.starts_with('\'') && raw.ends_with('\'') {
        return LmbValue::Str(raw[1..raw.len() - 1].to_owned());
    }
    if raw.len() >= 2 && raw.starts_with('"') && raw.ends_with('"') {
        return LmbValue::Str(parse_double_quoted(&raw[1..raw.len() - 1]));
    }
    if raw.starts_with('[') && raw.ends_with(']') {
        return LmbValue::Array(parse_array(&raw[1..raw.len() - 1]));
    }
    let lower = raw.to_ascii_lowercase();
    if lower == "true" {
        return LmbValue::Bool(true);
    }
    if lower == "false" {
        return LmbValue::Bool(false);
    }
    if let Ok(i) = raw.parse::<i64>() {
        return LmbValue::Int(i);
    }
    if raw.contains('.') {
        if let Ok(f) = raw.parse::<f64>() {
            if f.is_finite() {
                return LmbValue::Float(f);
            }
        }
    }
    LmbValue::Str(raw.to_owned())
}

fn parse_array(inner: &str) -> Vec<String> {
    let mut items = Vec::new();
    let mut cur = String::new();
    let mut in_single = false;
    let mut in_double = false;
    let mut chars = inner.chars().peekable();

    while let Some(c) = chars.next() {
        if in_single {
            if c == '\'' {
                in_single = false;
            }
            cur.push(c);
        } else if in_double {
            if c == '\\' {
                cur.push(c);
                if let Some(next) = chars.next() {
                    cur.push(next);
                }
            } else {
                if c == '"' {
                    in_double = false;
                }
                cur.push(c);
            }
        } else {
            match c {
                '\'' => {
                    in_single = true;
                    cur.push(c);
                }
                '"' => {
                    in_double = true;
                    cur.push(c);
                }
                ',' => {
                    push_array_item(&mut items, cur.trim());
                    cur.clear();
                }
                _ => cur.push(c),
            }
        }
    }
    push_array_item(&mut items, cur.trim());
    items
}

fn push_array_item(items: &mut Vec<String>, token: &str) {
    if token.is_empty() {
        return;
    }
    match parse_value(token) {
        LmbValue::Str(s) => items.push(s),
        other => {
            if let Some(s) = other.as_str() {
                items.push(s);
            }
        }
    }
}

fn format_key(key: &str) -> String {
    let bare_ok = !key.is_empty()
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    if bare_ok {
        key.to_owned()
    } else {
        format_string(key)
    }
}

fn format_string(s: &str) -> String {
    let has_bs = s.contains('\\');
    let has_sq = s.contains('\'');
    let has_ctrl = s.contains('\n') || s.contains('\r') || s.contains('\t');
    if has_bs && !has_sq && !has_ctrl {
        format!("'{s}'")
    } else {
        let mut out = String::with_capacity(s.len() + 2);
        out.push('"');
        for c in s.chars() {
            match c {
                '\\' => out.push_str("\\\\"),
                '"' => out.push_str("\\\""),
                '\n' => out.push_str("\\n"),
                '\r' => out.push_str("\\r"),
                '\t' => out.push_str("\\t"),
                other => out.push(other),
            }
        }
        out.push('"');
        out
    }
}

fn format_float(f: f64) -> String {
    if !f.is_finite() {
        return "0.00".to_owned();
    }
    let scaled = f * 100.0;
    if (scaled - scaled.round()).abs() < 1e-6 {
        format!("{f:.2}")
    } else {
        let s = format!("{f}");
        if s.contains('.') { s } else { format!("{s}.0") }
    }
}

fn format_value(val: &LmbValue) -> String {
    match val {
        LmbValue::Bool(b) => if *b { "true" } else { "false" }.to_owned(),
        LmbValue::Int(i) => i.to_string(),
        LmbValue::Float(f) => format_float(*f),
        LmbValue::Str(s) => format_string(s),
        LmbValue::Array(items) => {
            if items.is_empty() {
                "[]".to_owned()
            } else {
                let joined: Vec<String> = items.iter().map(|s| format_string(s)).collect();
                format!("[{}]", joined.join(", "))
            }
        }
    }
}

/// Canonical `(section, key)` where a `larp-game::settings::SETTINGS` key lives in `lmb.toml`.
pub fn game_setting_location<'a>(key: &'a str) -> (&'static str, &'a str) {
    match key {
        "resolution" | "frame_rate" | "hdr_peak_nits" => ("display", key),
        "hdr_game_nits" => ("display", "hdr_paper_white"),
        "first_person" => ("controls", key),
        "upscaler"
        | "upscaler_mode"
        | "rr_mode"
        | "frame_generator"
        | "frame_generation"
        | "reflex"
        | "vram_limit"
        | "tree_tessellation_enabled" => ("graphics", key),
        _ => ("graphics.game", key),
    }
}

/// Canonical `(section, key, engine_key)` for canonical game settings outside `[graphics.game]`.
pub const CANONICAL_GAME_KEYS: &[(&str, &str, &str)] = &[
    ("display", "resolution", "resolution"),
    ("display", "frame_rate", "frame_rate"),
    ("display", "hdr_peak_nits", "hdr_peak_nits"),
    ("display", "hdr_paper_white", "hdr_game_nits"),
    ("controls", "first_person", "first_person"),
    ("graphics", "upscaler", "upscaler"),
    ("graphics", "upscaler_mode", "upscaler_mode"),
    ("graphics", "rr_mode", "rr_mode"),
    ("graphics", "frame_generator", "frame_generator"),
    ("graphics", "frame_generation", "frame_generation"),
    ("graphics", "reflex", "reflex"),
    ("graphics", "vram_limit", "vram_limit"),
    ("graphics", "tree_tessellation_enabled", "tree_tessellation_enabled"),
];

/// Converts an `lmb.toml` value for a `SETTINGS` key into the text token expected by
/// `settings::parse(def, text)`. Returns `None` when the key should remain at engine default.
pub fn toml_to_engine_game_value(key: &str, val: &LmbValue) -> Option<String> {
    match key {
        "resolution" => {
            let s = val.as_str()?;
            let t = s.trim();
            if t.is_empty()
                || t.eq_ignore_ascii_case("match_monitor")
                || t.eq_ignore_ascii_case("default")
            {
                None
            } else {
                Some(t.to_ascii_lowercase())
            }
        }
        "frame_rate" => {
            if let Some(n) = val.as_i64() {
                if n <= 0 {
                    Some("unlimited".to_owned())
                } else {
                    Some(n.to_string())
                }
            } else {
                let s = val.as_str()?;
                let t = s.trim();
                if t.is_empty() || t == "0" || t.eq_ignore_ascii_case("unlimited") {
                    Some("unlimited".to_owned())
                } else {
                    Some(t.to_owned())
                }
            }
        }
        "hdr_peak_nits" => {
            if let Some(n) = val.as_i64() {
                if n <= 0 {
                    Some("display".to_owned())
                } else {
                    Some(n.to_string())
                }
            } else {
                let s = val.as_str()?;
                let t = s.trim();
                if t.is_empty() || t == "0" || t.eq_ignore_ascii_case("display") {
                    Some("display".to_owned())
                } else {
                    Some(t.to_owned())
                }
            }
        }
        "hdr_game_nits" => {
            if let Some(n) = val.as_i64() {
                if (80..=500).contains(&n) {
                    Some(n.to_string())
                } else {
                    None
                }
            } else {
                let s = val.as_str()?;
                let t = s.trim();
                if t.is_empty() || t.eq_ignore_ascii_case("default") {
                    None
                } else {
                    Some(t.to_owned())
                }
            }
        }
        "upscaler_mode" => {
            let s = val.as_str()?;
            match s.trim().to_ascii_lowercase().as_str() {
                "" | "default" => None,
                "ultra-perf" | "ultra_perf" | "ultra performance" => Some("ultra performance".to_owned()),
                "perf" | "performance" => Some("performance".to_owned()),
                "ultra-quality" | "ultra_quality" | "ultra quality" => Some("quality".to_owned()),
                other => Some(other.to_owned()),
            }
        }
        "rr_mode" => {
            let s = val.as_str()?;
            match s.trim().to_ascii_lowercase().as_str() {
                "" | "default" | "auto" => None,
                "ultra-perf" | "ultra_perf" | "ultra performance" => Some("ultra performance".to_owned()),
                "perf" | "performance" => Some("performance".to_owned()),
                other => Some(other.to_owned()),
            }
        }
        "vram_limit" => {
            let s = val.as_str()?;
            let t = s.trim().to_ascii_lowercase();
            if t.is_empty() || t == "off" || t == "0" || t == "default" {
                Some("off".to_owned())
            } else if t.ends_with('%') {
                Some(t)
            } else {
                Some(format!("{t}%"))
            }
        }
        "tree_tessellation_enabled" | "motion_blur" | "first_person" => {
            let b = val.as_bool()?;
            Some(if b { "on" } else { "off" }.to_owned())
        }
        _ => {
            let s = val.as_str()?;
            let t = s.trim();
            if t.is_empty() || t.eq_ignore_ascii_case("default") {
                None
            } else {
                Some(t.to_owned())
            }
        }
    }
}

/// Converts an engine `SETTINGS` text choice into the canonical `LmbValue` for `lmb.toml`.
/// Returns `None` when a `[graphics.game]` key is reset to `"default"` (remove from file).
pub fn engine_game_value_to_toml(key: &str, text: &str) -> Option<LmbValue> {
    let t = text.trim();
    match key {
        "resolution" => {
            if t.is_empty() || t.eq_ignore_ascii_case("default") {
                Some(LmbValue::Str("match_monitor".to_owned()))
            } else {
                Some(LmbValue::Str(t.to_ascii_lowercase()))
            }
        }
        "frame_rate" => {
            if t.is_empty() || t.eq_ignore_ascii_case("default") || t.eq_ignore_ascii_case("unlimited") {
                Some(LmbValue::Int(0))
            } else if let Ok(n) = t.parse::<i64>() {
                Some(LmbValue::Int(n))
            } else {
                Some(LmbValue::Str(t.to_owned()))
            }
        }
        "hdr_peak_nits" => {
            if t.is_empty() || t.eq_ignore_ascii_case("default") || t.eq_ignore_ascii_case("display") {
                Some(LmbValue::Int(0))
            } else if let Ok(n) = t.parse::<i64>() {
                Some(LmbValue::Int(n))
            } else {
                Some(LmbValue::Str(t.to_owned()))
            }
        }
        "hdr_game_nits" => {
            if t.is_empty() || t.eq_ignore_ascii_case("default") {
                Some(LmbValue::Int(200))
            } else if let Ok(n) = t.parse::<i64>() {
                Some(LmbValue::Int(n))
            } else {
                Some(LmbValue::Str(t.to_owned()))
            }
        }
        "upscaler" => {
            if t.is_empty() || t.eq_ignore_ascii_case("default") {
                Some(LmbValue::Str("dlss-rr".to_owned()))
            } else {
                Some(LmbValue::Str(t.to_ascii_lowercase()))
            }
        }
        "upscaler_mode" => match t.to_ascii_lowercase().as_str() {
            "" | "default" => Some(LmbValue::Str("balanced".to_owned())),
            "ultra performance" => Some(LmbValue::Str("ultra-perf".to_owned())),
            "performance" => Some(LmbValue::Str("perf".to_owned())),
            other => Some(LmbValue::Str(other.to_owned())),
        },
        "rr_mode" => match t.to_ascii_lowercase().as_str() {
            "" | "default" | "auto" => Some(LmbValue::Str("default".to_owned())),
            "ultra performance" => Some(LmbValue::Str("ultra-perf".to_owned())),
            "performance" => Some(LmbValue::Str("perf".to_owned())),
            other => Some(LmbValue::Str(other.to_owned())),
        },
        "frame_generator" => {
            if t.is_empty() || t.eq_ignore_ascii_case("default") {
                Some(LmbValue::Str("dlss".to_owned()))
            } else {
                Some(LmbValue::Str(t.to_ascii_lowercase()))
            }
        }
        "frame_generation" => {
            if t.is_empty() || t.eq_ignore_ascii_case("default") {
                Some(LmbValue::Str("off".to_owned()))
            } else {
                Some(LmbValue::Str(t.to_ascii_lowercase()))
            }
        }
        "reflex" => {
            if t.is_empty() || t.eq_ignore_ascii_case("default") {
                Some(LmbValue::Str("on".to_owned()))
            } else {
                Some(LmbValue::Str(t.to_ascii_lowercase()))
            }
        }
        "vram_limit" => {
            let trimmed = t.trim_end_matches('%').trim();
            if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("default") || trimmed.eq_ignore_ascii_case("off") {
                Some(LmbValue::Str("off".to_owned()))
            } else {
                Some(LmbValue::Str(trimmed.to_owned()))
            }
        }
        "tree_tessellation_enabled" | "first_person" => Some(LmbValue::Bool(parse_tolerant_bool(t).unwrap_or(false))),
        _ => {
            if t.is_empty() || t.eq_ignore_ascii_case("default") {
                None
            } else {
                Some(LmbValue::Str(t.to_owned()))
            }
        }
    }
}

/// Applies a single `SETTINGS` key edit to `doc`, placing canonical keys in `[display]`/`[graphics]`
/// and cleaning any duplicate copy in `[graphics.game]`.
pub fn set_game_setting(doc: &mut LmbDocument, key: &str, text: &str) {
    let (section, canonical_key) = game_setting_location(key);
    if section != "graphics.game" {
        doc.remove("graphics.game", key);
    }
    match engine_game_value_to_toml(key, text) {
        Some(val) => doc.set(section, canonical_key, val),
        None => doc.remove(section, canonical_key),
    }
}

/// Reads all `SETTINGS` entries from `doc` as `(engine_key, engine_value_text)`.
/// Canonical `[display]`/`[graphics]` entries win over duplicates in `[graphics.game]`.
pub fn read_game_settings(doc: &LmbDocument) -> Vec<(String, String)> {
    let mut map: BTreeMap<String, String> = BTreeMap::new();

    for (k, v) in doc.section_entries("graphics.game") {
        if let Some(val) = toml_to_engine_game_value(k, v) {
            map.insert(k.to_owned(), val);
        }
    }
    for &(sec, toml_key, engine_key) in CANONICAL_GAME_KEYS {
        if let Some(v) = doc.get(sec, toml_key) {
            match toml_to_engine_game_value(engine_key, v) {
                Some(val) => {
                    map.insert(engine_key.to_owned(), val);
                }
                None => {
                    map.remove(engine_key);
                }
            }
        }
    }
    map.into_iter().collect()
}

/// DLSS Super Resolution choices shared by the in-game menu and startup.
pub fn dlss_preset_choice(raw: &str) -> Option<&'static str> {
    Some(match raw.trim().to_ascii_lowercase().as_str() {
        "" | "auto" | "default" | "0" => "",
        "j" | "10" => "j",
        "k" | "11" => "k",
        "l" | "12" => "l",
        "m" | "13" => "m",
        _ => return None,
    })
}

/// Canonical controller prompt selector shared by the menu and startup plan.
pub(super) fn prompt_choice(raw: &str) -> Option<&'static str> {
    Some(match raw.trim().to_ascii_lowercase().as_str() {
        "auto" | "" => "",
        "xbox" => "xbox",
        "playstation" | "ps" | "ps4" | "ps5" | "dualsense" => "playstation",
        "keys" | "keycaps" | "keyboard" | "kb" | "kbm" | "mnk" => "keys",
        "steam" | "steamdeck" | "sc" => "steam",
        _ => return None,
    })
}

const MENU_BOOL_KEYS: &[(&str, &str, &str, bool)] = &[
    ("display", "vsync", "vsync", false),
    ("graphics", "heatwave", "heatwave", true),
    ("graphics", "vignette", "vignette", true),
    ("graphics", "rt_gi_ultra", "rt_gi_ultra", false),
    ("controls", "ds_touchpad_map", "ds_touchpad_map", true),
    ("controls", "ds_haptics", "ds_haptics", true),
    ("ui", "pad_chord", "overlay_pad_chord", true),
];

pub(super) const HDR_BRIGHTNESS_RANGE: (f64, f64) = (0.25, 4.0);

pub(super) fn hdr_brightness_choice(raw: f64) -> Option<String> {
    let (min, max) = HDR_BRIGHTNESS_RANGE;
    (raw.is_finite() && (min..=max).contains(&raw)).then(|| format!("{raw:.2}"))
}

pub(super) fn sharpen_mode_choice(raw: &str) -> Option<&'static str> {
    Some(match raw.trim().to_ascii_lowercase().as_str() {
        "nis" | "nvidia" | "default" => "nis",
        "cas" | "fidelityfx" | "ffx" => "cas",
        _ => return None,
    })
}

fn hud_mode(raw: &str) -> Option<&'static str> {
    Some(match raw.trim().to_ascii_lowercase().as_str() {
        "off" | "0" => "off",
        "compact" | "mini" | "small" => "compact",
        "expanded" | "medium" | "1" => "expanded",
        _ => return None,
    })
}

fn get_section_ci<'a>(doc: &'a LmbDocument, section: &str, key: &str) -> Option<&'a LmbValue> {
    doc.sections
        .iter()
        .rev()
        .filter(|s| s.name.eq_ignore_ascii_case(section))
        .find_map(|s| {
            s.entries
                .iter()
                .rev()
                .find(|(k, _)| k.eq_ignore_ascii_case(key))
                .map(|(_, v)| v)
        })
}

/// Reads `[achievements]` settings out of `lmb.toml`, falling back to defaults.
pub fn read_achievements_config(doc: &LmbDocument) -> crate::achievements::AchievementsConfig {
    use crate::achievements::{AchievementsConfig, ToastPosition, ToastsMode};

    let mut cfg = AchievementsConfig::default();
    if let Some(enabled) = get_section_ci(doc, "achievements", "enabled").and_then(LmbValue::as_bool)
    {
        cfg.enabled = enabled;
    }
    if let Some(toasts) = get_section_ci(doc, "achievements", "toasts").and_then(LmbValue::as_str) {
        cfg.toasts = match toasts.trim().to_ascii_lowercase().as_str() {
            "on" | "always" | "yes" | "force" | "true" | "1" => ToastsMode::On,
            "off" | "never" | "no" | "false" | "0" => ToastsMode::Off,
            _ => ToastsMode::Auto,
        };
    }
    if let Some(sound) = get_section_ci(doc, "achievements", "sound").and_then(LmbValue::as_bool) {
        cfg.sound = sound;
    }
    if let Some(vol) = get_section_ci(doc, "achievements", "volume").and_then(LmbValue::as_i64) {
        cfg.volume = vol.clamp(0, 100) as u8;
    }
    if let Some(pos) = get_section_ci(doc, "achievements", "position").and_then(LmbValue::as_str) {
        cfg.position = match pos.trim().to_ascii_lowercase().as_str() {
            "bottom_center" | "bottom-center" | "bottomcenter" => ToastPosition::BottomCenter,
            "top_right" | "top-right" | "topright" => ToastPosition::TopRight,
            "bottom_right" | "bottom-right" | "bottomright" => ToastPosition::BottomRight,
            _ => ToastPosition::TopCenter,
        };
    }
    if let Some(hide) =
        get_section_ci(doc, "achievements", "hide_secrets").and_then(LmbValue::as_bool)
    {
        cfg.hide_secrets = hide;
    }
    if let Some(progress) =
        get_section_ci(doc, "achievements", "progress_toasts").and_then(LmbValue::as_bool)
    {
        cfg.progress_toasts = progress;
    }
    cfg
}

/// Writes `[achievements]` settings into `lmb.toml`.
pub fn write_achievements_config(
    doc: &mut LmbDocument,
    cfg: &crate::achievements::AchievementsConfig,
) {
    doc.set("achievements", "enabled", LmbValue::Bool(cfg.enabled));
    doc.set(
        "achievements",
        "toasts",
        LmbValue::Str(cfg.toasts.as_toml_str().to_owned()),
    );
    doc.set("achievements", "sound", LmbValue::Bool(cfg.sound));
    doc.set(
        "achievements",
        "volume",
        LmbValue::Int(i64::from(cfg.volume.min(100))),
    );
    doc.set(
        "achievements",
        "position",
        LmbValue::Str(cfg.position.as_toml_str().to_owned()),
    );
    doc.set("achievements", "hide_secrets", LmbValue::Bool(cfg.hide_secrets));
    doc.set(
        "achievements",
        "progress_toasts",
        LmbValue::Bool(cfg.progress_toasts),
    );
}

/// Reads legacy `menu_style.ini`-compatible values out of `lmb.toml`.
pub fn read_menu_values(doc: &LmbDocument) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for &(section, key, menu_key, _) in MENU_BOOL_KEYS {
        if let Some(enabled) = doc.get_bool(section, key) {
            out.insert(menu_key.to_owned(), if enabled { "1" } else { "0" }.to_owned());
        }
    }
    for key in ["preset", "pad_first_person"] {
        if let Some(choice) = doc.get_str("controls", key) {
            out.insert(key.to_owned(), choice.trim().to_ascii_lowercase());
        }
    }
    if let Some(c) = doc.get_str("meta", "console") {
        let c = c.trim().to_ascii_lowercase();
        if matches!(c.as_str(), "series-x" | "series-s") {
            out.insert("console".to_owned(), c);
        }
    }
    if let Some(b) = doc.get_bool("display", "hdr") {
        if b {
            out.insert("hdr".to_owned(), "1".to_owned());
        }
    }
    if let Some(b) = doc.get_bool("display", "stretch") {
        if b {
            out.insert("stretch".to_owned(), "1".to_owned());
        }
    }
    if let Some(wm) = doc.get_str("display", "window_mode") {
        let wm = wm.trim().to_ascii_lowercase();
        if matches!(wm.as_str(), "borderless" | "windowed" | "fullscreen") {
            out.insert("display_mode".to_owned(), wm);
        }
    }
    if let Some(brightness) = doc.get_f64("display", "hdr_brightness").and_then(hdr_brightness_choice) {
        out.insert("hdr_brightness".to_owned(), brightness);
    }
    if let Some(mode) = doc.get_str("graphics", "sharpen_mode").as_deref().and_then(sharpen_mode_choice) {
        out.insert("sharpen_mode".to_owned(), mode.to_owned());
    }
    if let Some(rt) = doc.get_str("graphics", "rt_ultra") {
        let rt = rt.trim().to_ascii_lowercase();
        if !rt.is_empty() && rt != "off" {
            out.insert("rt_ultra".to_owned(), rt);
        }
    }
    if let Some(preset) = doc.get_str("graphics", "dlss_preset").as_deref().and_then(dlss_preset_choice) {
        let saved = if preset.is_empty() { "default" } else { preset };
        out.insert("dlss_preset".to_owned(), saved.to_owned());
    }
    if let Some(fw) = doc.get_str("graphics", "frame_warp") {
        if parse_tolerant_bool(&fw) == Some(true) {
            out.insert("frame_warp".to_owned(), "on".to_owned());
        }
    }
    if let Some(b) = doc.get_bool("graphics", "dlss_nr") {
        if b {
            out.insert("dlss_nr".to_owned(), "1".to_owned());
        }
    }
    if let Some(b) = doc.get_bool("graphics", "depth_of_field") {
        out.insert("depth_of_field".to_owned(), if b { "on" } else { "off" }.to_owned());
    }
    if let Some(sl) = doc.get_str("graphics", "streamline").or_else(|| doc.get_str("graphics", "fg_backend")) {
        let sl = sl.trim().to_ascii_lowercase();
        if matches!(sl.as_str(), "on" | "streamline") {
            out.insert("fg_backend".to_owned(), "streamline".to_owned());
        } else if matches!(sl.as_str(), "off" | "ngx") {
            out.insert("fg_backend".to_owned(), "ngx".to_owned());
        }
    }
    if let Some(mfg) = doc.get_str("graphics", "mfg_unlocker") {
        match mfg.trim().to_ascii_lowercase().as_str() {
            "on" | "1" | "true" => {
                out.insert("mfg_unlocker".to_owned(), "1".to_owned());
            }
            "off" | "0" | "false" => {
                out.insert("mfg_unlocker".to_owned(), "0".to_owned());
            }
            _ => {}
        }
    }
    if let Some(sb) = doc.get_i64("graphics", "stream_budget") {
        if sb > 0 {
            out.insert("stream_budget".to_owned(), sb.to_string());
        }
    }
    if let Some(cb) = doc.get_i64("graphics", "card_budget") {
        if cb > 0 {
            out.insert("card_budget".to_owned(), cb.to_string());
        }
    }
    if let Some(choice) = doc.get_str("controls", "prompts").as_deref().and_then(prompt_choice) {
        out.insert("prompts".to_owned(), choice.to_owned());
    }
    if let Some(b) = doc.get_bool("controls", "ds_triggers") {
        out.insert("ds_triggers".to_owned(), if b { "1" } else { "0" }.to_owned());
    }
    if let Some(b) = doc.get_bool("controls", "mixed_input") {
        out.insert("mixed_input".to_owned(), if b { "on" } else { "off" }.to_owned());
    }
    // Prefer the launcher key; accept the earlier engine spelling on existing files.
    if let Some(mode) = doc.get_str("ui", "perf_overlay")
        .or_else(|| doc.get_str("ui", "overlay_hud"))
        .as_deref()
        .and_then(hud_mode)
    {
        out.insert("overlay_hud".to_owned(), mode.to_owned());
        let legacy = match mode { "compact" => "mini", "expanded" => "1", _ => "0" };
        out.insert("perf_overlay".to_owned(), legacy.to_owned());
    }
    if !out.contains_key("overlay_pad_chord")
        && let Some(legacy) = doc.get_str("ui", "overlay_pad_chord")
    {
        out.insert("overlay_pad_chord".to_owned(), legacy);
    }
    if let Some(b) = doc.get_bool("ui", "hud_specs") {
        out.insert("hud_specs".to_owned(), if b { "1" } else { "0" }.to_owned());
    }
    if let Some(v) = doc.get_str("ui", "panel_corner") {
        out.insert("panel_corner".to_owned(), v);
    }
    if let Some(v) = doc.get_i64("ui", "panel_opacity") {
        out.insert("panel_opacity".to_owned(), v.to_string());
    }
    if let Some(v) = doc.get_i64("ui", "panel_scale") {
        out.insert("panel_scale".to_owned(), v.to_string());
    }
    if let Some(v) = doc.get_str("ui", "panel_color") {
        out.insert("panel_color".to_owned(), v);
    }
    if let Some(b) = doc.get_bool("ui", "advisor") {
        out.insert("advisor".to_owned(), if b { "1" } else { "0" }.to_owned());
    }
    if let Some(b) = doc.get_bool("ui", "reduce_motion") {
        if b {
            out.insert("overlay_reduce_motion".to_owned(), "1".to_owned());
        }
    }
    for extra_ui_key in [
        "overlay_hint",
        "panel_small_detail",
        "see",
        "style",
        "text",
        "performance_preset_backup",
        "performance_preset_backup_upscaler_mode",
        "performance_preset_backup_texture_detail",
    ] {
        if let Some(v) = doc.get_str("ui", extra_ui_key) {
            out.insert(extra_ui_key.to_owned(), v);
        }
    }
    out
}

/// Writes a `menu::set_value` key/value pair into the canonical section of `lmb.toml`.
pub fn set_menu_value(doc: &mut LmbDocument, key: &str, to: Option<&str>) {
    if let Some(&(section, canonical, _, default)) = MENU_BOOL_KEYS.iter().find(|&&(_, _, menu, _)| menu == key) {
        doc.set(section, canonical, LmbValue::Bool(to.and_then(parse_tolerant_bool).unwrap_or(default)));
        if canonical != key {
            doc.remove(section, key);
        }
        return;
    }
    match key {
        "preset" => set_control_entry(doc, key, to),
        "pad_first_person" => doc.set("controls", key, LmbValue::Str(to.unwrap_or("stick_clicks").to_owned())),
        "console" => match to {
            Some(v) => doc.set("meta", "console", LmbValue::Str(v.to_owned())),
            None => doc.set("meta", "console", LmbValue::Str("series-x".to_owned())),
        },
        "hdr" => doc.set("display", "hdr", LmbValue::Bool(to.and_then(parse_tolerant_bool).unwrap_or(false))),
        "stretch" => doc.set("display", "stretch", LmbValue::Bool(to.and_then(parse_tolerant_bool).unwrap_or(false))),
        "display_mode" => {
            let v = to.unwrap_or("borderless");
            doc.set("display", "window_mode", LmbValue::Str(v.to_owned()));
        }
        "rt_ultra" => {
            let v = to.filter(|s| !s.is_empty()).unwrap_or("off");
            doc.set("graphics", "rt_ultra", LmbValue::Str(v.to_owned()));
        }
        "dlss_preset" => {
            let preset = to.and_then(dlss_preset_choice).filter(|p| !p.is_empty()).unwrap_or("default");
            doc.set("graphics", "dlss_preset", LmbValue::Str(preset.to_owned()));
        }
        "fg_backend" => {
            let v = match to {
                Some("streamline") => "on",
                Some("ngx") => "off",
                Some("") | None => "auto",
                Some(other) => other,
            };
            doc.set("graphics", "streamline", LmbValue::Str(v.to_owned()));
        }
        "frame_warp" => {
            let on = to.and_then(parse_tolerant_bool).unwrap_or(false);
            doc.set("graphics", "frame_warp", LmbValue::Str(if on { "on" } else { "off" }.to_owned()));
        }
        "hdr_brightness" => {
            let brightness = to.and_then(|v| v.trim().parse::<f64>().ok()).filter(|v| hdr_brightness_choice(*v).is_some());
            doc.set("display", "hdr_brightness", LmbValue::Float(brightness.unwrap_or(1.0)));
        }
        "sharpen_mode" => {
            let mode = to.and_then(sharpen_mode_choice).unwrap_or("nis");
            doc.set("graphics", "sharpen_mode", LmbValue::Str(mode.to_owned()));
        }
        "dlss_nr" => doc.set("graphics", "dlss_nr", LmbValue::Bool(to.and_then(parse_tolerant_bool).unwrap_or(false))),
        "depth_of_field" => doc.set("graphics", "depth_of_field", LmbValue::Bool(to.and_then(parse_tolerant_bool).unwrap_or(true))),
        "mfg_unlocker" => {
            let v = match to {
                Some("1") | Some("on") => "on",
                Some("0") | Some("off") => "off",
                _ => "auto",
            };
            doc.set("graphics", "mfg_unlocker", LmbValue::Str(v.to_owned()));
        }
        "stream_budget" => {
            let n = to.and_then(|s| s.parse::<i64>().ok()).unwrap_or(0);
            doc.set("graphics", "stream_budget", LmbValue::Int(n));
        }
        "card_budget" => {
            let n = to.and_then(|s| s.parse::<i64>().ok()).unwrap_or(0);
            doc.set("graphics", "card_budget", LmbValue::Int(n));
        }
        "prompts" => {
            let choice = to.and_then(prompt_choice).filter(|s| !s.is_empty()).unwrap_or("auto");
            doc.set("controls", "prompts", LmbValue::Str(choice.to_owned()));
        }
        "ds_triggers" => doc.set("controls", "ds_triggers", LmbValue::Bool(to.and_then(parse_tolerant_bool).unwrap_or(true))),
        "mixed_input" => doc.set("controls", "mixed_input", LmbValue::Bool(to.and_then(parse_tolerant_bool).unwrap_or(true))),
        "perf_overlay" | "overlay_hud" => {
            let value = match to.and_then(hud_mode) {
                Some("compact") => "mini",
                Some("expanded") => "medium",
                _ => "off",
            };
            doc.set("ui", "perf_overlay", LmbValue::Str(value.to_owned()));
            doc.remove("ui", "overlay_hud");
        }
        "hud_specs" => doc.set("ui", "hud_specs", LmbValue::Bool(to.and_then(parse_tolerant_bool).unwrap_or(false))),
        "panel_corner" => doc.set("ui", "panel_corner", LmbValue::Str(to.unwrap_or("top-right").to_owned())),
        "panel_opacity" => {
            let n = to.and_then(|s| s.parse::<i64>().ok()).unwrap_or(75);
            doc.set("ui", "panel_opacity", LmbValue::Int(n));
        }
        "panel_scale" => {
            let n = to.and_then(|s| s.parse::<i64>().ok()).unwrap_or(100);
            doc.set("ui", "panel_scale", LmbValue::Int(n));
        }
        "panel_color" => doc.set("ui", "panel_color", LmbValue::Str(to.unwrap_or("graphite").to_owned())),
        "advisor" => doc.set("ui", "advisor", LmbValue::Bool(to.and_then(parse_tolerant_bool).unwrap_or(true))),
        "overlay_reduce_motion" => {
            doc.set("ui", "reduce_motion", LmbValue::Bool(to.and_then(parse_tolerant_bool).unwrap_or(false)));
        }
        "overlay_style" => {
            let v = match to.map(|s| s.to_ascii_lowercase()).as_deref() {
                Some("classic") | Some("modern") | Some("full") => "full",
                _ => "quick",
            };
            doc.set("ui", "overlay_style", LmbValue::Str(v.to_owned()));
        }
        other => match to {
            Some(v) => doc.set("ui", other, LmbValue::Str(v.to_owned())),
            None => doc.remove("ui", other),
        },
    }
}

pub(super) const GRAPHICS_PRESETS: [&str; 6] = ["custom", "low-end", "series-s", "series-x", "ps5-pro", "high-end"];

pub(super) fn graphics_preset_name(raw: &str) -> Option<&'static str> {
    Some(match raw.trim().to_ascii_lowercase().as_str() {
        "low-end" | "low-end pc" | "low-end (6 gb)" | "low" => "low-end",
        "series-s" | "series s" | "series s (xss)" | "xss" => "series-s",
        "series-x" | "series x" | "series x (xsx)" | "xsx" => "series-x",
        "ps5-pro" | "ps5 pro" | "default" | "auto" => "ps5-pro",
        "high-end" | "high-end pc" | "high end pc" | "cinematic" | "ultra" => "high-end",
        "custom" => "custom",
        _ => return None,
    })
}

pub(super) fn graphics_preset_choice(doc: &LmbDocument) -> u8 {
    let name = doc.get_str("meta", "profile").as_deref().and_then(graphics_preset_name);
    name.and_then(|name| GRAPHICS_PRESETS.iter().position(|preset| *preset == name)).map_or(0, |index| index as u8)
}

struct GraphicsPreset {
    name: &'static str,
    console: &'static str,
    frame_rate: i64,
    upscaler: &'static str,
    upscaler_mode: &'static str,
    frame_generation: &'static str,
    reflex: &'static str,
    low_memory: &'static str,
    ui_half: &'static str,
    stream_budget: i64,
    card_budget: i64,
    game: &'static [(&'static str, &'static str)],
}

const HIGH_END_GAME: &[(&str, &str)] = &[
    ("particle_quality", "ultra"),
    ("subsurface_scatter_quality", "ultra"),
    ("tessellation", "ultra"),
    ("texture_quality", "ultra"),
    ("volumetrics_quality", "ultra"),
    ("water_quality", "high"),
    ("decal_quality", "ultra"),
    ("deepsurface_quality", "high"),
    ("fur_display_quality", "ultra"),
    ("hair_gpu_memory_budget", "ultra"),
    ("hair_simulation_quality", "ultra"),
    ("texture_streaming_quality", "ultra"),
    ("ped_max_texture_quality", "ultra"),
    ("ped_prop_max_texture_quality", "ultra"),
    ("pom_quality", "ultra"),
    ("shadow_alpha_shadow_quality", "ultra"),
    ("shadow_grass_shadows", "ultra"),
    ("shadow_long_shadows", "on"),
    ("shadow_particle_shadows", "on"),
    ("ssro_sample_count", "8"),
    ("vehicle_lod_bias", "-0.5"),
    ("vehicle_max_texture_quality", "ultra"),
    ("vehicle_hd_count", "8"),
    ("volumetrics_lighting_quality", "ultra"),
    ("volumetrics_raymarch_resolution_unclamped", "on"),
    ("water_lighting_quality", "ultra"),
    ("water_simulation_quality", "ultra"),
    ("water_surface_wave_sim_quality", "ultra"),
    ("water_tessellation_quality", "ultra"),
    ("weapon_max_texture_quality", "ultra"),
    ("timecycle_quality", "ultra"),
    ("bvh_quality", "ultra+"),
    ("directional_shadow_quality", "ultra"),
    ("local_shadow_quality", "ultra"),
    ("shadow_soft_shadows", "ultra"),
];

const PRESET_GAME_RESETS: [&str; 3] = ["shadow_quality", "sync_interval", "alpha_transmission"];

const PRESET_CANONICAL_GAME_KEYS: [&str; 8] = [
    "frame_rate",
    "upscaler",
    "upscaler_mode",
    "frame_generator",
    "frame_generation",
    "reflex",
    "vram_limit",
    "tree_tessellation_enabled",
];

const PRESET_START_KEYS: [&str; 10] = [
    "low_memory",
    "ui_half",
    "stream_budget",
    "card_budget",
    "rt_ultra",
    "rt_gi_ultra",
    "rr_rt_blend",
    "hair_tile_shadows",
    "aniso_16",
    "weather_fix",
];

const GRAPHICS_PRESET_TABLE: [GraphicsPreset; 5] = [
    GraphicsPreset {
        name: "low-end",
        console: "series-s",
        frame_rate: 30,
        upscaler: "dlss",
        upscaler_mode: "perf",
        frame_generation: "off",
        reflex: "on",
        low_memory: "on",
        ui_half: "half",
        stream_budget: 4096,
        card_budget: 512,
        game: &[("texture_quality", "medium"), ("shadow_quality", "low"), ("volumetrics_quality", "low")],
    },
    GraphicsPreset {
        name: "series-s",
        console: "series-s",
        frame_rate: 0,
        upscaler: "dlss",
        upscaler_mode: "balanced",
        frame_generation: "off",
        reflex: "on",
        low_memory: "auto",
        ui_half: "default",
        stream_budget: 0,
        card_budget: 0,
        game: &[("texture_quality", "high")],
    },
    GraphicsPreset {
        name: "series-x",
        console: "series-x",
        frame_rate: 0,
        upscaler: "dlss",
        upscaler_mode: "quality",
        frame_generation: "off",
        reflex: "on",
        low_memory: "auto",
        ui_half: "default",
        stream_budget: 0,
        card_budget: 0,
        game: &[("texture_quality", "high")],
    },
    GraphicsPreset {
        name: "ps5-pro",
        console: "series-x",
        frame_rate: 0,
        upscaler: "dlss-rr",
        upscaler_mode: "quality",
        frame_generation: "off",
        reflex: "boost",
        low_memory: "auto",
        ui_half: "default",
        stream_budget: 0,
        card_budget: 0,
        game: &[("texture_quality", "ultra"), ("bvh_quality", "high")],
    },
    GraphicsPreset {
        name: "high-end",
        console: "series-x",
        frame_rate: 0,
        upscaler: "dlss-rr",
        upscaler_mode: "balanced",
        frame_generation: "2x",
        reflex: "boost",
        low_memory: "auto",
        ui_half: "default",
        stream_budget: 0,
        card_budget: 0,
        game: HIGH_END_GAME,
    },
];

fn preset_game_resets() -> impl Iterator<Item = &'static str> {
    HIGH_END_GAME.iter().map(|&(key, _)| key).chain(PRESET_GAME_RESETS).chain(PRESET_CANONICAL_GAME_KEYS)
}

pub(super) fn graphics_preset_game_keys() -> impl Iterator<Item = &'static str> {
    preset_game_resets().chain(["rr_mode"])
}

pub(super) fn graphics_preset_start(doc: &LmbDocument) -> Vec<(String, String)> {
    let mut owned = LmbDocument::new();
    for key in PRESET_START_KEYS {
        if let Some(value) = doc.get("graphics", key) {
            owned.set("graphics", key, value.clone());
        }
    }
    let plan = build_startup_plan(&owned, false);
    let budget = |name: &str, megabytes: Option<u64>| megabytes.map(|megabytes| (name.to_owned(), megabytes.to_string()));
    plan.menu_vars
        .into_iter()
        .map(|(var, value)| (var.to_owned(), value))
        .chain(budget("stream_budget", plan.stream_budget_mb))
        .chain(budget("card_budget", plan.card_budget_mb))
        .collect()
}

pub(super) fn apply_graphics_preset(doc: &mut LmbDocument, profile: &str) -> bool {
    let Some(name) = graphics_preset_name(profile) else {
        return false;
    };
    let text = |value: &str| LmbValue::Str(value.to_owned());
    doc.set("meta", "profile", text(name));
    let Some(preset) = GRAPHICS_PRESET_TABLE.iter().find(|preset| preset.name == name) else {
        return true;
    };
    for key in preset_game_resets() {
        doc.remove("graphics.game", key);
    }
    doc.set("meta", "console", text(preset.console));
    doc.set("display", "frame_rate", LmbValue::Int(preset.frame_rate));
    doc.set("graphics", "upscaler", text(preset.upscaler));
    doc.set("graphics", "upscaler_mode", text(preset.upscaler_mode));
    if preset.upscaler == "dlss-rr" {
        let kept = doc
            .get_str("graphics", "rr_mode")
            .or_else(|| doc.get_str("graphics.game", "rr_mode"))
            .filter(|mode| !mode.is_empty() && !mode.eq_ignore_ascii_case("default"));
        doc.remove("graphics.game", "rr_mode");
        doc.set("graphics", "rr_mode", text(kept.as_deref().unwrap_or("balanced")));
    }
    doc.set("graphics", "frame_generator", text("dlss"));
    doc.set("graphics", "frame_generation", text(preset.frame_generation));
    doc.set("graphics", "reflex", text(preset.reflex));
    doc.set("graphics", "low_memory", text(preset.low_memory));
    doc.set("graphics", "ui_half", text(preset.ui_half));
    doc.set("graphics", "stream_budget", LmbValue::Int(preset.stream_budget));
    doc.set("graphics", "card_budget", LmbValue::Int(preset.card_budget));
    doc.set("graphics", "tree_tessellation_enabled", LmbValue::Bool(false));
    doc.set("graphics", "rt_ultra", text("off"));
    doc.set("graphics", "rt_gi_ultra", LmbValue::Bool(false));
    doc.set("graphics", "rr_rt_blend", text("default"));
    doc.set("graphics", "hair_tile_shadows", LmbValue::Bool(true));
    doc.set("graphics", "aniso_16", LmbValue::Bool(true));
    doc.set("graphics", "weather_fix", LmbValue::Bool(true));
    doc.set("graphics", "dlss_preset", text("default"));
    doc.set("graphics", "vram_limit", text("off"));
    for &(key, value) in preset.game {
        doc.set("graphics.game", key, text(value));
    }
    true
}

/// The variables `[graphics] low_memory = "on"` sets, the same bundle the launcher applies for Low RAM.
pub const LOW_MEMORY_VARS: [(&str, &str); 7] = [
    ("LARP_KEEP_DRAWN_PIPELINES", "1"),
    ("LARP_KEEP_LASTING_PIPELINES", "0"),
    ("LARP_SHED_DXIL", "1"),
    ("LARP_INFLATE_CACHE_MB", "0"),
    ("LARP_TEX_UPLOAD_BOUND_MB", "64"),
    ("LARP_COPY_SLABS_MB", "64"),
    ("LARP_WC_KEEP", "16"),
];

/// One change startup makes to the process environment, in order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StartupEnv {
    /// An `[overrides]` entry left empty: the variable is removed and nothing else may set it.
    Unset(String),
    /// An `[overrides]` entry, applied without `set_by_menu` so its F10 row stays locked.
    Override(String, String),
    /// A normal `lmb.toml` setting, applied with `set_by_menu` so its F10 row stays editable.
    Menu(&'static str, String),
}

/// Ordered startup environment variables derived from `lmb.toml`.
#[derive(Clone, Debug, Default)]
pub struct LmbStartupPlan {
    /// Raw `[overrides]` entries applied WITHOUT `set_by_menu` (these lock F10 rows).
    pub overrides: Vec<(String, Option<String>)>,
    /// Normal `lmb.toml` settings applied WITH `set_by_menu` (F10 rows stay 100% unlocked).
    pub menu_vars: Vec<(&'static str, String)>,
    pub heatwave_off: bool,
    pub stream_budget_mb: Option<u64>,
    pub card_budget_mb: Option<u64>,
    pub skodar_at_start: bool,
}

impl LmbStartupPlan {
    /// Whether `[overrides]` clears `var` with an empty entry.
    pub fn clears(&self, var: &str) -> bool {
        self.overrides.iter().any(|(key, value)| value.is_none() && key.eq_ignore_ascii_case(var))
    }

    /// The environment changes startup makes, given which variables the process already has. The
    /// shell wins over `[overrides]`, `[overrides]` wins over normal settings, a cleared variable is
    /// never set again, and `LARP_FRAME_PACING` is never added next to an effective `LARP_FRAME_RATE`.
    pub fn resolve(&self, inherited: impl Fn(&str) -> bool) -> Vec<StartupEnv> {
        let mut out = Vec::new();
        let mut set: Vec<String> = Vec::new();
        for (key, value) in &self.overrides {
            match value {
                None => out.push(StartupEnv::Unset(key.clone())),
                Some(value) if !inherited(key) && !set.iter().any(|s| s.eq_ignore_ascii_case(key)) => {
                    set.push(key.clone());
                    out.push(StartupEnv::Override(key.clone(), value.clone()));
                }
                Some(_) => {}
            }
        }
        let effective =
            |set: &[String], var: &str| !self.clears(var) && (inherited(var) || set.iter().any(|s| s.eq_ignore_ascii_case(var)));
        for (var, value) in &self.menu_vars {
            if self.clears(var) || effective(&set, var) {
                continue;
            }
            set.push((*var).to_owned());
            out.push(StartupEnv::Menu(var, value.clone()));
        }
        if effective(&set, "LARP_FRAME_RATE") {
            let auto_pacing = |var: &str, value: &str| {
                var.eq_ignore_ascii_case("LARP_FRAME_PACING") && value.trim().eq_ignore_ascii_case("auto")
            };
            out.retain(|change| match change {
                StartupEnv::Override(var, value) => !auto_pacing(var, value),
                StartupEnv::Menu(var, value) => !auto_pacing(var, value),
                StartupEnv::Unset(_) => true,
            });
        }
        out
    }
}

fn nr_fraction(value: &LmbValue) -> Option<String> {
    let fraction = match value {
        LmbValue::Int(percent) => *percent as f64 / 100.0,
        other => {
            let v = other.as_f64()?;
            if v > 1.0 { v / 100.0 } else { v }
        }
    };
    Some(format!("{:.2}", fraction.clamp(0.0, 1.0)))
}

pub fn build_startup_plan(doc: &LmbDocument, bench: bool) -> LmbStartupPlan {
    let mut plan = LmbStartupPlan::default();

    for (k, v) in doc.section_entries("overrides") {
        let val = v.as_str().unwrap_or_default();
        if val.trim().is_empty() {
            plan.overrides.push((k.to_owned(), None));
        } else {
            plan.overrides.push((k.to_owned(), Some(val)));
        }
    }

    let mut push = |var: &'static str, val: String| {
        if !val.is_empty() {
            plan.menu_vars.push((var, val));
        }
    };

    if let Some(cache_dir) = doc.get_str("meta", "cache_dir") {
        let trimmed = cache_dir.trim();
        if !trimmed.is_empty() {
            push("LARP_CACHE_DIR", trimmed.to_owned());
        }
    }

    if let Some(monitor) = doc.get_str("display", "monitor") {
        let t = monitor.trim();
        if !t.is_empty() && !t.eq_ignore_ascii_case("primary") {
            push("LARP_MONITOR", t.to_owned());
        }
    }
    match doc.get_str("display", "window_mode").map(|wm| wm.trim().to_ascii_lowercase()).as_deref() {
        Some("windowed") => push("LARP_DISPLAY_MODE", "windowed".to_owned()),
        Some("fullscreen") => push("LARP_DISPLAY_MODE", "fullscreen".to_owned()),
        Some("borderless") | None => push("LARP_DISPLAY_MODE", "borderless".to_owned()),
        Some(_) => {}
    }
    let frame_rate = doc.get_i64("display", "frame_rate").unwrap_or(0);
    if let Some(fp) = doc.get_str("display", "frame_pacing") {
        if fp.trim().eq_ignore_ascii_case("auto_vrr") && frame_rate <= 0 {
            push("LARP_FRAME_PACING", "auto".to_owned());
        }
    }
    if let Some(vsync) = doc.get_bool("display", "vsync") {
        push("LARP_VSYNC", if vsync { "1" } else { "0" }.to_owned());
    }
    if let Some(no_tear) = doc.get_bool("display", "no_tearing") {
        if no_tear {
            push("LARP_NO_TEARING", "1".to_owned());
        }
    }
    let hdr_on = doc.get_bool("display", "hdr").unwrap_or(false);
    if !bench && hdr_on {
        push("LARP_HDR", "1".to_owned());
    }
    if let Some(hdr_auto) = doc.get_bool("display", "hdr_auto") {
        push("LARP_HDR_AUTO", if hdr_auto { "1" } else { "0" }.to_owned());
    }
    if let Some(tm) = doc.get_str("display", "hdr_tonemap") {
        let t = tm.trim().to_ascii_lowercase();
        if !t.is_empty() {
            push("LARP_HDR_TONEMAP", t);
        }
    }
    if let Some(pw) = doc.get_i64("display", "hdr_paper_white") {
        if (80..=600).contains(&pw) {
            push("LARP_HDR_PAPER_WHITE", pw.to_string());
            push("LARP_HDR_GAME_NITS", pw.clamp(80, 500).to_string());
        }
    }
    if let Some(peak) = doc.get_i64("display", "hdr_peak_nits") {
        if peak > 0 {
            push("LARP_HDR_MAX_NITS", peak.to_string());
            push("LARP_HDR_PEAK_NITS", peak.to_string());
        }
    }
    if let Some(brightness) = doc.get_f64("display", "hdr_brightness").and_then(hdr_brightness_choice) {
        push("LARP_HDR_BRIGHTNESS", brightness);
    }
    if let Some(bg_fps) = doc.get_i64("display", "background_fps").filter(|fps| *fps >= 0) {
        push(larp_gpu::frame::UNFOCUSED_FPS_VAR, bg_fps.to_string());
    }
    if let Some(stretch) = doc.get_bool("display", "stretch") {
        if stretch {
            push("LARP_STRETCH", "1".to_owned());
        }
    }

    // Publish renderer choices before any adapter, interposer or presenter can
    // snapshot startup state. The settings manager reads the same normalized
    // choices later and owns edits to them for the rest of the session.
    if !bench {
        for (key, value) in read_game_settings(doc) {
            let Some(def) = super::SETTINGS.iter().find(|def| def.key == key) else { continue };
            if matches!(def.target, super::Target::FrameGeneration | super::Target::FrameGenerator
                | super::Target::Upscaler | super::Target::UpscalerScale | super::Target::RrScale
                | super::Target::RrPreset | super::Target::Reflex | super::Target::Sharpening)
                && let Some(var) = def.env
                && super::env_value(def, &value).is_some()
            {
                push(var, value);
            }
        }
    }

    let frame_generator = doc
        .get_str("graphics", "frame_generator")
        .unwrap_or_else(|| "dlss".to_owned())
        .trim()
        .to_ascii_lowercase();
    let frame_generation = doc
        .get_str("graphics", "frame_generation")
        .unwrap_or_else(|| "off".to_owned())
        .trim()
        .to_ascii_lowercase();
    let frame_warp_on = doc
        .get_str("graphics", "frame_warp")
        .and_then(|s| parse_tolerant_bool(&s))
        .unwrap_or(false);
    let is_skodar = frame_generator == "skodar";
    plan.skodar_at_start = is_skodar && !frame_warp_on;

    if !bench {
        if let Some(preset) = doc
            .get_str("graphics", "dlss_preset")
            .as_deref()
            .and_then(dlss_preset_choice)
            .filter(|p| !p.is_empty())
        {
            push("LARP_DLSS_PRESET", preset.to_owned());
        }
        if frame_warp_on {
            push("LARP_FRAME_WARP", "on".to_owned());
        }
        if let Some(rt_ultra) = doc.get_str("graphics", "rt_ultra") {
            let r = rt_ultra.trim().to_ascii_lowercase();
            if matches!(r.as_str(), "auto" | "crisp" | "max" | "raw" | "rr") {
                push("LARP_RT_ULTRA", r);
            }
        }
        if doc.get_bool("graphics", "dlss_nr").unwrap_or(false) {
            push("LARP_DLSS_NR", "1".to_owned());
            if let Some(b) = doc.get_str("graphics", "dlss_nr_build") {
                let b = b.trim().to_ascii_lowercase();
                if matches!(b.as_str(), "fp8" | "fp16" | "standard") {
                    push("LARP_DLSS_NR_BUILD", b);
                }
            }
            for (key, var) in [
                ("dlss_nr_intensity", "LARP_DLSS_NR_INTENSITY"),
                ("dlss_nr_structure", "LARP_DLSS_NR_STRUCTURE"),
                ("dlss_nr_tone", "LARP_DLSS_NR_TONE"),
                ("dlss_nr_skin", "LARP_DLSS_NR_SKIN"),
            ] {
                if let Some(fraction) = doc.get("graphics", key).and_then(nr_fraction) {
                    push(var, fraction);
                }
            }
        }
    }
    if doc.get_bool("graphics", "frame_warp_with_fg").unwrap_or(false) {
        push("LARP_FRAME_WARP_WITH_FG", "1".to_owned());
    }

    let streamline = doc
        .get_str("graphics", "streamline")
        .or_else(|| doc.get_str("graphics", "fg_backend"))
        .unwrap_or_else(|| "auto".to_owned())
        .trim()
        .to_ascii_lowercase();
    if !is_skodar && !frame_warp_on {
        match streamline.as_str() {
            "off" | "ngx" => push("LARP_FG_BACKEND", "ngx".to_owned()),
            "streamline" | "on" => push("LARP_FG_BACKEND", "streamline".to_owned()),
            "auto" if frame_generator == "dlss" && frame_generation != "off" => {
                push("LARP_FG_BACKEND", "streamline".to_owned());
            }
            _ => {}
        }
    }

    let mfg = doc
        .get_str("graphics", "mfg_unlocker")
        .unwrap_or_else(|| "auto".to_owned())
        .trim()
        .to_ascii_lowercase();
    match mfg.as_str() {
        "on" | "1" | "true" => {
            if !is_skodar && !frame_warp_on {
                push("LARP_MFG_UNLOCKER", "1".to_owned());
            } else {
                push("LARP_MFG_UNLOCKER", "0".to_owned());
            }
        }
        "off" | "0" | "false" => push("LARP_MFG_UNLOCKER", "0".to_owned()),
        _ => {
            if is_skodar || frame_warp_on {
                push("LARP_MFG_UNLOCKER", "0".to_owned());
            }
        }
    }

    let xess_fg = doc
        .get_str("graphics", "xess_fg")
        .unwrap_or_else(|| "auto".to_owned())
        .trim()
        .to_ascii_lowercase();
    match xess_fg.as_str() {
        "on" | "1" | "true" if !frame_warp_on => push("LARP_XESS_FG", "1".to_owned()),
        "off" | "0" | "false" => push("LARP_XESS_FG", "0".to_owned()),
        "auto" if frame_generator == "xess" && !frame_warp_on => push("LARP_XESS_FG", "1".to_owned()),
        _ => {}
    }

    if let Some(mode) = doc.get_str("graphics", "sharpen_mode").as_deref().and_then(sharpen_mode_choice) {
        push("LARP_SHARPEN_MODE", mode.to_owned());
    }
    if doc.get_bool("graphics", "rt_gi_ultra").unwrap_or(false) {
        push("LARP_RT_GI_ULTRA", "1".to_owned());
    }
    if let Some(dof) = doc.get_bool("graphics", "depth_of_field") {
        push("LARP_DOF", if dof { "1" } else { "0" }.to_owned());
    }
    if let Some(vig) = doc.get_bool("graphics", "vignette") {
        push("LARP_VIGNETTE", if vig { "1" } else { "0" }.to_owned());
        if !vig {
            push("LARP_HDR_VIGNETTE", "0".to_owned());
        }
    }
    if doc.get_bool("graphics", "heatwave") == Some(false) {
        plan.heatwave_off = true;
    }
    if let Some(vd) = doc.get_str("graphics", "view_distance") {
        let t = vd.trim();
        if !t.is_empty() {
            push("LARP_LOD_SCALE_DEFAULT", t.to_owned());
        }
    }
    if let Some(movies) = doc.get_str("graphics", "movies") {
        match movies.trim().to_ascii_lowercase().as_str() {
            "intro" => push("LARP_SKIP_INTRO", "1".to_owned()),
            "off" => push("LARP_SKIP_BINK", "all".to_owned()),
            "once" => push("LARP_SKIP_BINK", "1".to_owned()),
            _ => {}
        }
    }
    if let Some(hair) = doc.get_bool("graphics", "hair_tile_shadows") {
        push("LARP_HAIR_TILE_SHADOWS", if hair { "1" } else { "0" }.to_owned());
    }
    if let Some(rr_blend) = doc.get_str("graphics", "rr_rt_blend") {
        let t = rr_blend.trim().to_ascii_lowercase();
        if matches!(t.as_str(), "on" | "off" | "1" | "0") {
            push("LARP_RR_RT_BLEND", t);
        }
    }
    if let Some(aniso) = doc.get_bool("graphics", "aniso_16") {
        push("LARP_ANISO_16", if aniso { "1" } else { "0" }.to_owned());
    }
    if let Some(wfix) = doc.get_bool("graphics", "weather_fix") {
        push("LARP_WEATHER_FIX", if wfix { "1" } else { "0" }.to_owned());
    }
    if let Some(ui_half) = doc.get_str("graphics", "ui_half") {
        match ui_half.trim().to_ascii_lowercase().as_str() {
            "half" | "on" | "1" => push("LARP_UI_HALF", "1".to_owned()),
            "off" | "0" => push("LARP_UI_HALF", "0".to_owned()),
            _ => {}
        }
    }
    let low_memory = doc
        .get_str("graphics", "low_memory")
        .is_some_and(|v| v.trim().eq_ignore_ascii_case("on"));
    if low_memory {
        for (var, value) in LOW_MEMORY_VARS {
            push(var, value.to_owned());
        }
    }
    let prewarm = doc.get_str("graphics", "prewarm_tier").map(|pt| pt.trim().to_ascii_lowercase());
    match prewarm.as_deref() {
        Some(tier @ ("essential" | "fast" | "off")) => push("LARP_PREWARM_TIER", tier.to_owned()),
        Some("none") => push("LARP_PREWARM_TIER", "off".to_owned()),
        Some("full") | None if low_memory => push("LARP_PREWARM_TIER", "essential".to_owned()),
        Some("full") => push("LARP_PREWARM_TIER", "full".to_owned()),
        _ => {}
    }
    if let Some(sr) = doc.get_str("graphics", "shader_replace") {
        match sr.trim().to_ascii_lowercase().as_str() {
            "on" | "1" => push("LARP_SHADER_REPLACE", "1".to_owned()),
            "off" | "0" => push("LARP_SHADER_REPLACE", "0".to_owned()),
            _ => {}
        }
    }
    if let Some(sb) = doc.get_i64("graphics", "stream_budget") {
        if sb > 0 {
            plan.stream_budget_mb = Some(sb as u64);
        }
    }
    if let Some(cb) = doc.get_i64("graphics", "card_budget") {
        if cb > 0 {
            plan.card_budget_mb = Some(cb as u64);
        }
    }

    if let Some(mi) = doc.get_bool("controls", "mixed_input") {
        push("LARP_MIXED_INPUT", if mi { "1" } else { "0" }.to_owned());
    }
    if let Some(choice) = doc.get_str("controls", "prompts").as_deref().and_then(prompt_choice)
        && !choice.is_empty()
    {
        push("LARP_PROMPTS", choice.to_owned());
    }
    if let Some(enabled) = doc.get_bool("controls", "ds_touchpad_map") {
        push("LARP_DS_TOUCHPAD_MAP", if enabled { "1" } else { "0" }.to_owned());
    }
    if let Some(choice) = doc.get_str("controls", "pad_first_person") {
        push("LARP_PAD_FIRST_PERSON", choice.trim().to_ascii_lowercase());
    }
    if let Some(b) = doc.get_bool("controls", "ds_haptics") {
        push("LARP_DS_HAPTICS", if b { "1" } else { "0" }.to_owned());
    }
    if let Some(g) = doc.get_i64("controls", "ds_haptics_gain").filter(|g| *g != 0) {
        push("LARP_HAPTICS_GAIN_DB", g.to_string());
    }
    if let Some(b) = doc.get_bool("controls", "ds_triggers") {
        push("LARP_DS_TRIGGERS", if b { "1" } else { "0" }.to_owned());
    }
    if let Some(s) = doc.get_i64("controls", "ds_trigger_strength") {
        push("LARP_DS_TRIGGER_STRENGTH", s.clamp(0, 100).to_string());
    }
    if doc.get_bool("controls", "ds_trigger_rumble") == Some(false) {
        push("LARP_DS_TRIGGER_RUMBLE", "0".to_owned());
    }
    if let Some(b) = doc.get_bool("controls", "ds_speaker") {
        push("LARP_DS_SPEAKER", if b { "1" } else { "0" }.to_owned());
    }
    if let Some(g) = doc.get_i64("controls", "ds_speaker_gain") {
        push("LARP_DS_SPEAKER_GAIN_DB", g.to_string());
    }
    if let Some(b) = doc.get_bool("controls", "ds_police_radio") {
        push("LARP_DS_POLICE_RADIO", if b { "1" } else { "0" }.to_owned());
    }
    if doc.get_bool("controls", "ds_lightbar") == Some(false) {
        push("LARP_DS_LIGHTBAR", "off".to_owned());
    }

    let mut owned: Vec<String> = Vec::new();
    let mut add_owned = |id: &str| {
        let t = id.trim();
        if !t.is_empty() && !owned.iter().any(|x| x.eq_ignore_ascii_case(t)) {
            owned.push(t.to_owned());
        }
    };
    if doc.get_bool("addons", "ultimate_edition").unwrap_or(false) {
        add_owned("9PN4LLBR8RCH");
    }
    if doc.get_bool("addons", "vice_city_pack").unwrap_or(false) {
        add_owned("9PLVSSH8849X");
    }
    if let Some(extra) = doc.get_array("addons", "extra_ids") {
        for id in extra {
            add_owned(&id);
        }
    }
    if !owned.is_empty() {
        push("LARP_OWNED", owned.join(","));
    }

    if !bench {
        let menu = read_menu_values(doc);
        if let Some(mode) = menu.get("perf_overlay") {
            push("LARP_PERF_OVERLAY", if mode == "1" { "medium".to_owned() } else { mode.clone() });
        }
        if let Some(chord) = menu.get("overlay_pad_chord") {
            push("LARP_OVERLAY_PAD_CHORD", chord.clone());
        }
    }
    if let Some(b) = doc.get_bool("ui", "hud_specs") {
        if b {
            push("LARP_HUD_SPECS", "1".to_owned());
        }
    }
    if let Some(pc) = doc.get_str("ui", "panel_corner") {
        let t = pc.trim().to_ascii_lowercase();
        if matches!(t.as_str(), "top-left" | "top-right" | "bottom-left" | "bottom-right") {
            push("LARP_PANEL_CORNER", t);
        }
    }
    if let Some(op) = doc.get_i64("ui", "panel_opacity") {
        if matches!(op, 0 | 25 | 50 | 75 | 100) {
            push("LARP_PANEL_OPACITY", op.to_string());
        }
    }
    if let Some(sc) = doc.get_i64("ui", "panel_scale") {
        if (50..=150).contains(&sc) {
            push("LARP_PANEL_SCALE", sc.to_string());
        }
    }
    if let Some(col) = doc.get_str("ui", "panel_color") {
        let t = col.trim().to_ascii_lowercase();
        if matches!(
            t.as_str(),
            "graphite" | "navy" | "plum" | "petrol" | "forest" | "wine" | "violet" | "brown" | "midnight"
        ) {
            push("LARP_PANEL_COLOR", t);
        }
    }
    if doc.get_bool("ui", "advisor") == Some(false) {
        push("LARP_NO_ADVISOR", "1".to_owned());
    }

    plan
}

/// Appends `hashes` to a comma-separated `LARP_SKIP_PIPELINES` string without clobbering existing entries.
pub fn append_skip_pipelines(existing: Option<&str>, hashes: &[&str]) -> String {
    let mut parts: Vec<String> = existing
        .unwrap_or("")
        .split([',', ';', ' ', '\t'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect();
    for &h in hashes {
        if !parts.iter().any(|p| p.eq_ignore_ascii_case(h)) {
            parts.push(h.to_owned());
        }
    }
    parts.join(",")
}

/// Reads `[controls]` and `[controls.bindings]` from `lmb.toml` as `controls.ini`-style key/value pairs.
pub fn read_controls_entries(doc: &LmbDocument) -> (BTreeMap<String, String>, BTreeMap<String, String>) {
    let mut controls = BTreeMap::new();
    let mut bindings = BTreeMap::new();

    if let Some(b) = doc.get_bool("controls", "kbm_enabled") {
        controls.insert("enabled".to_owned(), if b { "1" } else { "0" }.to_owned());
    }
    if let Some(b) = doc.get_bool("controls", "keyboard_driving") {
        controls.insert("keyboard_driving".to_owned(), if b { "1" } else { "0" }.to_owned());
    }
    if let Some(f) = doc.get_f64("controls", "sensitivity") {
        controls.insert("sensitivity".to_owned(), format_float(f));
    }
    if let Some(b) = doc.get_bool("controls", "invert_y") {
        controls.insert("invert_y".to_owned(), if b { "1" } else { "0" }.to_owned());
    }
    if let Some(b) = doc.get_bool("controls", "wheel_invert") {
        controls.insert("wheel_invert".to_owned(), if b { "1" } else { "0" }.to_owned());
    }
    if let Some(b) = doc.get_bool("controls", "native_aim") {
        controls.insert("native_aim".to_owned(), if b { "1" } else { "0" }.to_owned());
    }
    if let Some(b) = doc.get_bool("controls", "menu_mouse") {
        controls.insert("menu_mouse".to_owned(), if b { "1" } else { "0" }.to_owned());
    }
    if let Some(s) = doc.get_str("controls", "preset") {
        let t = s.trim();
        if !t.is_empty() {
            controls.insert("profile".to_owned(), t.to_ascii_lowercase());
        }
    }
    if let Some(s) = doc.get_str("controls", "vehicle_auto_center") {
        let t = s.trim();
        if !t.is_empty() {
            controls.insert("vehicle_auto_center".to_owned(), t.to_ascii_lowercase());
        }
    }
    if let Some(b) = doc.get_bool("controls", "shift_sprint_toggle") {
        controls.insert("shift_sprint_toggle".to_owned(), if b { "1" } else { "0" }.to_owned());
    }
    for (k, v) in doc.section_entries("controls.bindings") {
        if let Some(s) = v.as_str() {
            bindings.insert(k.to_owned(), s);
        }
    }
    (controls, bindings)
}

/// Applies `controls.ini`-style key updates into `[controls]` / `[controls.bindings]` of `lmb.toml`.
pub fn set_control_entry(doc: &mut LmbDocument, key: &str, value: Option<&str>) {
    let k = key.trim();
    match k {
        "enabled" | "kbm_enabled" => {
            doc.set(
                "controls",
                "kbm_enabled",
                LmbValue::Bool(value.and_then(parse_tolerant_bool).unwrap_or(true)),
            );
        }
        "keyboard_driving" => {
            doc.set(
                "controls",
                "keyboard_driving",
                LmbValue::Bool(value.and_then(parse_tolerant_bool).unwrap_or(false)),
            );
        }
        "sensitivity" => {
            if let Some(f) = value.and_then(|v| v.trim().parse::<f64>().ok()).filter(|f| f.is_finite()) {
                doc.set("controls", "sensitivity", LmbValue::Float(f));
            }
        }
        "invert_y" => {
            doc.set(
                "controls",
                "invert_y",
                LmbValue::Bool(value.and_then(parse_tolerant_bool).unwrap_or(false)),
            );
        }
        "wheel_invert" => {
            doc.set(
                "controls",
                "wheel_invert",
                LmbValue::Bool(value.and_then(parse_tolerant_bool).unwrap_or(false)),
            );
        }
        "native_aim" => {
            doc.set(
                "controls",
                "native_aim",
                LmbValue::Bool(value.and_then(parse_tolerant_bool).unwrap_or(true)),
            );
        }
        "menu_mouse" => {
            doc.set(
                "controls",
                "menu_mouse",
                LmbValue::Bool(value.and_then(parse_tolerant_bool).unwrap_or(true)),
            );
        }
        "profile" | "preset" => {
            let v = value.unwrap_or("default").trim().to_ascii_lowercase();
            let normalized = if v == "modern" { "default".to_owned() } else { v };
            doc.set("controls", "preset", LmbValue::Str(normalized));
        }
        "vehicle_auto_center" => {
            if let Some(v) = value {
                doc.set("controls", "vehicle_auto_center", LmbValue::Str(v.trim().to_owned()));
            } else {
                doc.remove("controls", "vehicle_auto_center");
            }
        }
        "shift_sprint_toggle" => {
            doc.set(
                "controls",
                "shift_sprint_toggle",
                LmbValue::Bool(value.and_then(parse_tolerant_bool).unwrap_or(false)),
            );
        }
        "" => {}
        _ if k.starts_with('_') => {}
        _ => match value {
            Some(v) => doc.set("controls.bindings", k, LmbValue::Str(v.to_owned())),
            None => doc.remove("controls.bindings", k),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dlss_auto_leaves_startup_unset_and_preset_m_stays_explicit() {
        for (input, saved, env) in [
            ("", "default", None),
            ("default", "default", None),
            ("m", "m", Some("m")),
        ] {
            let mut doc = LmbDocument::new();
            set_menu_value(&mut doc, "dlss_preset", Some(input));
            let doc = LmbDocument::parse(&doc.serialize());
            assert_eq!(doc.get_str("graphics", "dlss_preset").as_deref(), Some(saved));
            assert_eq!(read_menu_values(&doc)["dlss_preset"], saved);
            let plan = build_startup_plan(&doc, false);
            let actual = plan.menu_vars.iter().find(|(key, _)| *key == "LARP_DLSS_PRESET");
            assert_eq!(actual.map(|(_, value)| value.as_str()), env);
        }
    }

    #[test]
    fn native_pc_port_keys_roundtrip_and_reach_startup() {
        let mut doc = LmbDocument::new();
        for (key, value) in [
            ("hdr_brightness", "1.35"),
            ("sharpen_mode", "cas"),
            ("ds_haptics", "0"),
            ("ds_triggers", "0"),
            ("display_mode", "fullscreen"),
            ("pad_first_person", "steam_grip"),
        ] {
            set_menu_value(&mut doc, key, Some(value));
        }
        let doc = LmbDocument::parse(&doc.serialize());
        let menu = read_menu_values(&doc);
        assert_eq!(menu["hdr_brightness"], "1.35");
        assert_eq!(menu["sharpen_mode"], "cas");
        assert_eq!(menu["ds_haptics"], "0");
        assert_eq!(menu["ds_triggers"], "0");
        assert_eq!(menu["display_mode"], "fullscreen");
        let plan = build_startup_plan(&doc, false);
        let vars: BTreeMap<&str, &str> = plan.menu_vars.iter().map(|(k, v)| (*k, v.as_str())).collect();
        assert_eq!(vars.get("LARP_HDR_BRIGHTNESS"), Some(&"1.35"));
        assert_eq!(vars.get("LARP_SHARPEN_MODE"), Some(&"cas"));
        assert_eq!(vars.get("LARP_DS_HAPTICS"), Some(&"0"));
        assert_eq!(vars.get("LARP_DS_TRIGGERS"), Some(&"0"));
        assert_eq!(doc.get_str("controls", "pad_first_person").as_deref(), Some("steam_grip"));
    }

    #[test]
    fn cleared_pc_port_keys_fall_back_to_their_defaults() {
        let mut doc = LmbDocument::new();
        for key in ["hdr_brightness", "sharpen_mode", "display_mode", "pad_first_person", "ds_haptics"] {
            set_menu_value(&mut doc, key, None);
        }
        set_menu_value(&mut doc, "hdr_brightness", Some("9.0"));
        let doc = LmbDocument::parse(&doc.serialize());
        assert_eq!(doc.get_f64("display", "hdr_brightness"), Some(1.0));
        assert_eq!(doc.get_str("graphics", "sharpen_mode").as_deref(), Some("nis"));
        assert_eq!(doc.get_str("display", "window_mode").as_deref(), Some("borderless"));
        assert_eq!(doc.get_str("controls", "pad_first_person").as_deref(), Some("stick_clicks"));
        assert_eq!(doc.get_bool("controls", "ds_haptics"), Some(true));
        for (raw, expected) in [(0.5, Some("0.50")), (4.0, Some("4.00")), (0.2, None), (f64::NAN, None)] {
            assert_eq!(hdr_brightness_choice(raw).as_deref(), expected);
        }
        for (raw, expected) in [("NIS", Some("nis")), (" fidelityfx ", Some("cas")), ("xess", None)] {
            assert_eq!(sharpen_mode_choice(raw), expected);
        }
    }

    #[test]
    fn parses_bom_comments_windows_paths_and_roundtrips_losslessly() {
        let raw = "\u{FEFF}# Top comment\n\
            [meta]\n\
            schema_version = 1 ; inline semicolon comment\n\
            game_dir = \"D:\\Games\\GTA6\\Content\" # unescaped Windows backslashes\n\
            cache_dir = 'C:\\Users\\Alice\\AppData\\Local\\larp\\cache-v07'\n\
            setup_done = on\n\
            custom_meta_keep = \"stay\"\n\
            \n\
            [display]\n\
            resolution = 2560x1080\n\
            hdr = true\n\
            hdr_peak_nits = 1200\n\
            \n\
            [addons]\n\
            ultimate_edition = true\n\
            extra_ids = [\"9AAA\", \"9BBB\"]\n\
            \n\
            [user.custom_section]\n\
            mystery_flag = 42\n";

        let doc = LmbDocument::parse(raw);
        assert_eq!(doc.get_i64("meta", "schema_version"), Some(1));
        assert_eq!(doc.get_str("meta", "game_dir").as_deref(), Some(r"D:\Games\GTA6\Content"));
        assert_eq!(
            doc.get_str("meta", "cache_dir").as_deref(),
            Some(r"C:\Users\Alice\AppData\Local\larp\cache-v07")
        );
        assert_eq!(doc.get_bool("meta", "setup_done"), Some(true));
        assert_eq!(doc.get_str("display", "resolution").as_deref(), Some("2560x1080"));
        assert_eq!(doc.get_i64("display", "hdr_peak_nits"), Some(1200));
        assert_eq!(
            doc.get_array("addons", "extra_ids"),
            Some(vec!["9AAA".to_owned(), "9BBB".to_owned()])
        );
        assert_eq!(doc.get_i64("user.custom_section", "mystery_flag"), Some(42));

        let serialized = doc.serialize();
        assert!(serialized.contains("game_dir = 'D:\\Games\\GTA6\\Content'"), "{serialized}");
        assert!(serialized.contains("custom_meta_keep = \"stay\""), "{serialized}");
        assert!(serialized.contains("[user.custom_section]\nmystery_flag = 42"), "{serialized}");

        let reparsed = LmbDocument::parse(&serialized);
        assert_eq!(reparsed.get_str("meta", "game_dir"), doc.get_str("meta", "game_dir"));
        assert_eq!(reparsed.get_i64("user.custom_section", "mystery_flag"), Some(42));
        assert_eq!(reparsed.get_str("meta", "custom_meta_keep").as_deref(), Some("stay"));
    }

    #[test]
    fn async_writer_coalesces_burst_edits_and_flushes_synchronously_without_loss() {
        let dir = std::env::temp_dir().join(format!(
            "larp-lmb-async-test-{}",
            TMP_NONCE.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("lmb.toml");
        std::fs::write(&path, "[graphics]
vignette = true
").unwrap();

        let flushes_before = slot_flush_count(&path);
        for i in 0..20i64 {
            update_async(&path, |doc| {
                doc.set("display", "hdr_peak_nits", LmbValue::Int(400 + i * 100));
            })
            .unwrap();
        }
        // In-memory read-after-write immediately reflects the 20th edit before disk flush.
        let mem = LmbDocument::load_file(&path).unwrap();
        assert_eq!(mem.get_i64("display", "hdr_peak_nits"), Some(2300));
        assert_eq!(mem.get_bool("graphics", "vignette"), Some(true));

        // Explicit sync flush writes atomically to disk immediately with zero data loss.
        flush_lmb_writes_sync().unwrap();
        let disk = LmbDocument::parse(&std::fs::read_to_string(&path).unwrap());
        assert_eq!(disk.get_i64("display", "hdr_peak_nits"), Some(2300));
        assert_eq!(disk.get_bool("graphics", "vignette"), Some(true));
        let flushes_after_sync = slot_flush_count(&path);
        assert!(flushes_after_sync >= flushes_before + 1);

        // Background coalescing: 10 rapid edits coalesce into 1 disk write after the 250ms debounce.
        let before_bg = slot_flush_count(&path);
        for i in 0..10i64 {
            update_async(&path, |doc| {
                doc.set("display", "hdr_paper_white_nits", LmbValue::Int(100 + i * 20));
            })
            .unwrap();
        }
        std::thread::sleep(Duration::from_millis(450));
        let disk_bg = LmbDocument::parse(&std::fs::read_to_string(&path).unwrap());
        assert_eq!(disk_bg.get_i64("display", "hdr_paper_white_nits"), Some(280));
        assert_eq!(
            slot_flush_count(&path) - before_bg,
            1,
            "10 rapid writes should coalesce into a single background flush"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn atomic_update_preserves_unknowns_and_canonical_game_keys() {
        let dir = std::env::temp_dir().join(format!("larp-lmb-cfg-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("lmb.toml");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            &path,
            "[meta]\nschema_version = 1\n[graphics.game]\nupscaler = \"fsr\"\nshadow_quality = \"high\"\n[custom]\nkeep = \"yes\"\n",
        )
        .unwrap();

        update_atomic(&path, |doc| {
            set_game_setting(doc, "upscaler", "dlss-rr");
            set_game_setting(doc, "resolution", "2560x1080");
            set_menu_value(doc, "dlss_preset", Some("m"));
        })
        .unwrap();

        let reloaded = LmbDocument::load_file(&path).unwrap();
        assert_eq!(reloaded.get_str("graphics", "upscaler").as_deref(), Some("dlss-rr"));
        assert_eq!(reloaded.get("graphics.game", "upscaler"), None, "duplicate cleaned");
        assert_eq!(reloaded.get_str("graphics.game", "shadow_quality").as_deref(), Some("high"));
        assert_eq!(reloaded.get_str("display", "resolution").as_deref(), Some("2560x1080"));
        assert_eq!(reloaded.get_str("graphics", "dlss_preset").as_deref(), Some("m"));
        assert_eq!(reloaded.get_str("custom", "keep").as_deref(), Some("yes"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn startup_plan_separates_overrides_and_keeps_mfg_off_for_skodar_and_frame_warp() {
        let doc = LmbDocument::parse(
            "[display]\n\
             hdr = true\n\
             hdr_peak_nits = 1400\n\
             vsync = true\n\
             [graphics]\n\
             dlss_preset = \"m\"\n\
             frame_generator = \"skodar\"\n\
             frame_generation = \"4x\"\n\
             streamline = \"auto\"\n\
             mfg_unlocker = \"auto\"\n\
             heatwave = false\n\
             [addons]\n\
             ultimate_edition = true\n\
             vice_city_pack = true\n\
             extra_ids = [\"9PN4LLBR8RCH\", \"9EXTRA\"]\n\
             [ui]\n\
             hud_specs = true\n\
             [overrides]\n\
             LARP_CUSTOM_PIN = \"42\"\n\
             LARP_CLEAR_ME = \"\"\n",
        );

        let plan = build_startup_plan(&doc, false);
        assert!(plan.skodar_at_start);
        assert!(plan.heatwave_off);
        assert_eq!(
            plan.overrides,
            vec![
                ("LARP_CUSTOM_PIN".to_owned(), Some("42".to_owned())),
                ("LARP_CLEAR_ME".to_owned(), None),
            ]
        );
        let menu_map: BTreeMap<&str, &str> = plan
            .menu_vars
            .iter()
            .map(|(k, v)| (*k, v.as_str()))
            .collect();
        assert_eq!(menu_map.get("LARP_DLSS_PRESET"), Some(&"m"));
        assert_eq!(menu_map.get("LARP_MFG_UNLOCKER"), Some(&"0"));
        assert_eq!(menu_map.get("LARP_FG_BACKEND"), None, "skodar must not export streamline");
        assert_eq!(menu_map.get("LARP_HUD_SPECS"), Some(&"1"));
        assert_eq!(menu_map.get("LARP_HDR"), Some(&"1"));
        assert_eq!(menu_map.get("LARP_HDR_PEAK_NITS"), Some(&"1400"));
        assert_eq!(
            menu_map.get("LARP_OWNED"),
            Some(&"9PN4LLBR8RCH,9PLVSSH8849X,9EXTRA")
        );

        let appended = append_skip_pipelines(Some("deadbeef"), HEATWAVE_SKIP_HASHES);
        assert_eq!(
            appended,
            "deadbeef,0ae87df57872cddb,a9f81cb27f8acf70,731a39171b568298"
        );
    }

    fn startup(doc: &str, inherited: &[&str]) -> Vec<StartupEnv> {
        let plan = build_startup_plan(&LmbDocument::parse(doc), false);
        plan.resolve(|var| inherited.iter().any(|v| v.eq_ignore_ascii_case(var)))
    }

    fn set_by(changes: &[StartupEnv], var: &str) -> Option<String> {
        changes.iter().find_map(|change| match change {
            StartupEnv::Override(k, v) if k.eq_ignore_ascii_case(var) => Some(v.clone()),
            StartupEnv::Menu(k, v) if k.eq_ignore_ascii_case(var) => Some(v.clone()),
            _ => None,
        })
    }

    #[test]
    fn numeric_hdr_vignette_survives_unrelated_native_and_f10_writes() {
        let mut doc = LmbDocument::parse("[graphics]\nvignette = true\n[graphics.game]\nhdr_vignette = \"0.50\"\nmotion_blur = \"on\"\n");
        set_menu_value(&mut doc, "sharpen_mode", Some("cas"));
        set_menu_value(&mut doc, "display_mode", Some("fullscreen"));
        set_menu_value(&mut doc, "vignette", Some("1"));
        set_menu_value(&mut doc, "ds_haptics", Some("0"));
        set_game_setting(&mut doc, "upscaler", "dlss");
        set_game_setting(&mut doc, "hdr_peak_nits", "1500");
        set_game_setting(&mut doc, "motion_blur", "off");
        let doc = LmbDocument::parse(&doc.serialize());
        assert_eq!(doc.get_str("graphics.game", "hdr_vignette").as_deref(), Some("0.50"));
        let game: BTreeMap<String, String> = read_game_settings(&doc).into_iter().collect();
        assert_eq!(game.get("hdr_vignette").map(String::as_str), Some("0.50"));
        assert_eq!(game.get("hdr_peak_nits").map(String::as_str), Some("1500"));
    }

    #[test]
    fn auto_vrr_pacing_never_joins_an_effective_frame_rate() {
        let auto_vrr = "[display]\nframe_pacing = \"auto_vrr\"\nframe_rate = 0\n";
        assert_eq!(set_by(&startup(auto_vrr, &[]), "LARP_FRAME_PACING").as_deref(), Some("auto"));
        assert_eq!(set_by(&startup(auto_vrr, &["LARP_FRAME_RATE"]), "LARP_FRAME_PACING"), None);
        let pinned = format!("{auto_vrr}[overrides]\nLARP_FRAME_RATE = \"141\"\nLARP_FRAME_PACING = \"auto\"\n");
        let changes = startup(&pinned, &[]);
        assert_eq!(set_by(&changes, "LARP_FRAME_RATE").as_deref(), Some("141"));
        assert_eq!(set_by(&changes, "LARP_FRAME_PACING"), None);
        let cleared = format!("{auto_vrr}[overrides]\nLARP_FRAME_RATE = \"\"\n");
        assert_eq!(set_by(&startup(&cleared, &["LARP_FRAME_RATE"]), "LARP_FRAME_PACING").as_deref(), Some("auto"));
    }

    #[test]
    fn an_empty_override_keeps_its_variable_unset_through_every_startup_export() {
        for key in ["LARP_SHARPEN_MODE", "larp_sharpen_mode"] {
            let changes = startup(&format!("[graphics]\nsharpen_mode = \"cas\"\n[overrides]\n{key} = \"\"\n"), &[]);
            assert_eq!(changes.first(), Some(&StartupEnv::Unset(key.to_owned())));
            assert_eq!(set_by(&changes, "LARP_SHARPEN_MODE"), None);
        }
        let low = "[graphics]\nlow_memory = \"on\"\nheatwave = false\n[overrides]\nLARP_WC_KEEP = \"\"\nLARP_SKIP_PIPELINES = \"\"\n";
        let plan = build_startup_plan(&LmbDocument::parse(low), false);
        assert!(plan.clears("larp_skip_pipelines"));
        assert_eq!(set_by(&plan.resolve(|_| false), "LARP_WC_KEEP"), None);
        assert_eq!(set_by(&plan.resolve(|_| false), "LARP_SHED_DXIL").as_deref(), Some("1"));
    }

    #[test]
    fn dualsense_rows_export_what_the_pad_code_reads() {
        let vars = |doc: &str| startup(&format!("[controls]\n{doc}"), &[]);
        let custom = vars("ds_haptics_gain = -6\nds_trigger_strength = 50\nds_trigger_rumble = false\nds_lightbar = false\n");
        assert_eq!(set_by(&custom, "LARP_HAPTICS_GAIN_DB").as_deref(), Some("-6"));
        assert_eq!(set_by(&custom, "LARP_DS_HAPTICS_GAIN_DB"), None);
        assert_eq!(set_by(&custom, "LARP_DS_TRIGGER_STRENGTH").as_deref(), Some("50"));
        assert_eq!(set_by(&custom, "LARP_DS_TRIGGER_RUMBLE").as_deref(), Some("0"));
        assert_eq!(set_by(&custom, "LARP_DS_LIGHTBAR").as_deref(), Some("off"));
        let defaults = vars("ds_haptics_gain = 0\nds_trigger_strength = 100\nds_trigger_rumble = true\nds_lightbar = true\n");
        assert_eq!(set_by(&defaults, "LARP_HAPTICS_GAIN_DB"), None);
        assert_eq!(set_by(&defaults, "LARP_DS_TRIGGER_RUMBLE"), None);
        assert_eq!(set_by(&defaults, "LARP_DS_LIGHTBAR"), None);
    }

    #[test]
    fn neural_rendering_percentages_reach_the_runtime_as_fractions() {
        let changes = startup(
            "[graphics]\ndlss_nr = true\ndlss_nr_build = \"fp8\"\ndlss_nr_intensity = 100\ndlss_nr_structure = 50\ndlss_nr_tone = 5\ndlss_nr_skin = 0.25\n",
            &[],
        );
        for (var, expected) in [
            ("LARP_DLSS_NR_BUILD", "fp8"),
            ("LARP_DLSS_NR_INTENSITY", "1.00"),
            ("LARP_DLSS_NR_STRUCTURE", "0.50"),
            ("LARP_DLSS_NR_TONE", "0.05"),
            ("LARP_DLSS_NR_SKIN", "0.25"),
        ] {
            assert_eq!(set_by(&changes, var).as_deref(), Some(expected), "{var}");
        }
        for (raw, expected) in [(LmbValue::Int(250), "1.00"), (LmbValue::Str("75".into()), "0.75"), (LmbValue::Float(-3.0), "0.00")] {
            assert_eq!(nr_fraction(&raw).as_deref(), Some(expected));
        }
    }

    #[test]
    fn background_cap_uses_the_frame_clock_variable() {
        let changes = startup("[display]\nbackground_fps = 30\n", &[]);
        assert_eq!(set_by(&changes, "LARP_UNFOCUSED_FPS").as_deref(), Some("30"));
        assert_eq!(set_by(&changes, "LARP_BACKGROUND_FPS"), None);
        assert_eq!(
            larp_gpu::frame::parse_unfocused_fps(set_by(&changes, larp_gpu::frame::UNFOCUSED_FPS_VAR).as_deref()),
            Some(30)
        );
    }

    #[test]
    fn low_memory_applies_the_launcher_bundle_and_prewarm_off_is_kept() {
        let low = startup("[graphics]\nlow_memory = \"on\"\nprewarm_tier = \"full\"\n", &["LARP_COPY_SLABS_MB"]);
        for (var, value) in LOW_MEMORY_VARS.into_iter().filter(|(var, _)| *var != "LARP_COPY_SLABS_MB") {
            assert_eq!(set_by(&low, var).as_deref(), Some(value), "{var}");
        }
        assert_eq!(set_by(&low, "LARP_COPY_SLABS_MB"), None);
        assert_eq!(set_by(&low, "LARP_PREWARM_TIER").as_deref(), Some("essential"));
        let auto = startup("[graphics]\nlow_memory = \"auto\"\nprewarm_tier = \"full\"\n", &[]);
        assert_eq!(set_by(&auto, "LARP_SHED_DXIL"), None);
        assert_eq!(set_by(&auto, "LARP_PREWARM_TIER").as_deref(), Some("full"));
        for (tier, expected) in [("off", "off"), ("none", "off"), ("fast", "fast")] {
            let doc = format!("[graphics]\nlow_memory = \"on\"\nprewarm_tier = \"{tier}\"\n");
            assert_eq!(set_by(&startup(&doc, &[]), "LARP_PREWARM_TIER").as_deref(), Some(expected));
        }
    }

    #[test]
    fn a_missing_window_mode_starts_borderless_like_the_launcher() {
        assert_eq!(set_by(&startup("[display]\n", &[]), "LARP_DISPLAY_MODE").as_deref(), Some("borderless"));
        assert_eq!(
            set_by(&startup("[display]\nwindow_mode = \"windowed\"\n", &[]), "LARP_DISPLAY_MODE").as_deref(),
            Some("windowed")
        );
    }

    const PRESET_SEEDS: [(&str, &str); 2] = [
        (include_str!("preset_parity/seed_s.toml"), include_str!("preset_parity/launcher_s.txt")),
        (include_str!("preset_parity/seed_x.toml"), include_str!("preset_parity/launcher_x.txt")),
    ];

    fn tagged(value: &LmbValue) -> String {
        match value {
            LmbValue::Str(text) => format!("s:{text}"),
            LmbValue::Bool(on) => format!("b:{on}"),
            other => format!("n:{}", format_value(other)),
        }
    }

    fn entries(doc: &LmbDocument) -> BTreeMap<(String, String), String> {
        doc.sections
            .iter()
            .flat_map(|section| section.entries.iter().map(|(key, value)| ((section.name.clone(), key.clone()), tagged(value))))
            .collect()
    }

    fn preset_changes(seed: &str, profile: &str) -> Vec<String> {
        let before = LmbDocument::parse(seed);
        let mut after = before.clone();
        assert!(apply_graphics_preset(&mut after, profile), "{profile}");
        let (before, after) = (entries(&before), entries(&LmbDocument::parse(&after.serialize())));
        let keys: std::collections::BTreeSet<_> = before.keys().chain(after.keys()).collect();
        keys.into_iter()
            .filter(|key| before.get(*key) != after.get(*key))
            .map(|key| format!("{profile}|{}|{}|{}", key.0, key.1, after.get(key).map_or("<removed>", String::as_str)))
            .collect()
    }

    #[test]
    fn every_graphics_preset_changes_exactly_the_keys_and_values_the_launcher_changes() {
        for (seed, launcher) in PRESET_SEEDS {
            let ours: Vec<String> = GRAPHICS_PRESETS[1..]
                .iter()
                .chain(&GRAPHICS_PRESETS[..1])
                .flat_map(|profile| preset_changes(seed, profile))
                .collect();
            let theirs: Vec<&str> = launcher.lines().collect();
            assert_eq!(theirs.len(), if seed.contains("console = \"series-s\"") { 295 } else { 292 });
            assert_eq!(ours, theirs);
        }
    }

    #[test]
    fn every_graphics_preset_writes_its_launcher_fields_into_an_empty_file() {
        let shared = "tree_tessellation_enabled = false\nrt_ultra = \"off\"\nrt_gi_ultra = false\nrr_rt_blend = \"default\"\n\
                      hair_tile_shadows = true\naniso_16 = true\nweather_fix = true\ndlss_preset = \"default\"\nvram_limit = \"off\"\n";
        let high_end: String = HIGH_END_GAME.iter().map(|(key, value)| format!("{key} = \"{value}\"\n")).collect();
        for (profile, console, frame_rate, graphics, game) in [
            (
                "low-end",
                "series-s",
                30,
                "upscaler = \"dlss\"\nupscaler_mode = \"perf\"\nframe_generator = \"dlss\"\nframe_generation = \"off\"\nreflex = \"on\"\n\
                 low_memory = \"on\"\nui_half = \"half\"\nstream_budget = 4096\ncard_budget = 512\n",
                "texture_quality = \"medium\"\nshadow_quality = \"low\"\nvolumetrics_quality = \"low\"\n",
            ),
            (
                "series-s",
                "series-s",
                0,
                "upscaler = \"dlss\"\nupscaler_mode = \"balanced\"\nframe_generator = \"dlss\"\nframe_generation = \"off\"\nreflex = \"on\"\n\
                 low_memory = \"auto\"\nui_half = \"default\"\nstream_budget = 0\ncard_budget = 0\n",
                "texture_quality = \"high\"\n",
            ),
            (
                "series-x",
                "series-x",
                0,
                "upscaler = \"dlss\"\nupscaler_mode = \"quality\"\nframe_generator = \"dlss\"\nframe_generation = \"off\"\nreflex = \"on\"\n\
                 low_memory = \"auto\"\nui_half = \"default\"\nstream_budget = 0\ncard_budget = 0\n",
                "texture_quality = \"high\"\n",
            ),
            (
                "ps5-pro",
                "series-x",
                0,
                "upscaler = \"dlss-rr\"\nupscaler_mode = \"quality\"\nrr_mode = \"balanced\"\nframe_generator = \"dlss\"\n\
                 frame_generation = \"off\"\nreflex = \"boost\"\nlow_memory = \"auto\"\nui_half = \"default\"\nstream_budget = 0\ncard_budget = 0\n",
                "texture_quality = \"ultra\"\nbvh_quality = \"high\"\n",
            ),
            (
                "high-end",
                "series-x",
                0,
                "upscaler = \"dlss-rr\"\nupscaler_mode = \"balanced\"\nrr_mode = \"balanced\"\nframe_generator = \"dlss\"\n\
                 frame_generation = \"2x\"\nreflex = \"boost\"\nlow_memory = \"auto\"\nui_half = \"default\"\nstream_budget = 0\ncard_budget = 0\n",
                high_end.as_str(),
            ),
        ] {
            let expected = LmbDocument::parse(&format!(
                "[meta]\nprofile = \"{profile}\"\nconsole = \"{console}\"\n[display]\nframe_rate = {frame_rate}\n\
                 [graphics]\n{graphics}{shared}[graphics.game]\n{game}"
            ));
            let mut doc = LmbDocument::new();
            assert!(apply_graphics_preset(&mut doc, profile));
            assert_eq!(entries(&LmbDocument::parse(&doc.serialize())), entries(&expected), "{profile}");
        }
        assert_eq!(HIGH_END_GAME.len(), 35);
        assert!(HIGH_END_GAME.iter().all(|(key, _)| !matches!(*key, "sync_interval" | "alpha_transmission")));
    }

    #[test]
    fn switching_down_from_high_end_clears_its_quality_keys_and_keeps_the_players_own() {
        let own = "[display]\nresolution = \"3840x2160\"\nwindow_mode = \"fullscreen\"\nvsync = true\nhdr = true\nhdr_peak_nits = 1500\n\
                   [graphics]\ndepth_of_field = false\nvignette = false\nheatwave = false\nsharpen_mode = \"cas\"\n\
                   [graphics.game]\nhdr_vignette = \"0.50\"\nmotion_blur = \"on\"\nmotion_blur_scale = \"0.5\"\n\
                   [controls]\npreset = \"vodka\"\nds_haptics = false\n[ui]\npanel_opacity = 50\n";
        let kept = entries(&LmbDocument::parse(own));
        let mut doc = LmbDocument::parse(own);
        assert!(apply_graphics_preset(&mut doc, "high-end"));
        assert_eq!(doc.section_entries("graphics.game").len(), 3 + HIGH_END_GAME.len());
        assert!(apply_graphics_preset(&mut doc, "series-s"));
        let doc = LmbDocument::parse(&doc.serialize());
        let game: Vec<(&str, String)> = doc.section_entries("graphics.game").into_iter().map(|(key, value)| (key, tagged(value))).collect();
        assert_eq!(
            game,
            [
                ("hdr_vignette", "s:0.50".to_owned()),
                ("motion_blur", "s:on".to_owned()),
                ("motion_blur_scale", "s:0.5".to_owned()),
                ("texture_quality", "s:high".to_owned()),
            ]
        );
        let saved = entries(&doc);
        for (key, value) in &kept {
            assert_eq!(saved.get(key), Some(value), "{key:?}");
        }
        assert_eq!(doc.get_str("meta", "profile").as_deref(), Some("series-s"));
        assert_eq!(doc.get_str("graphics", "frame_generation").as_deref(), Some("off"));
    }

    #[test]
    fn a_graphics_preset_leaves_frame_pacing_and_vsync_alone() {
        let pacing = "[display]\nframe_pacing = \"auto_vrr\"\nvsync_before_auto = true\nvsync = false\n";
        for profile in GRAPHICS_PRESETS {
            let mut doc = LmbDocument::parse(pacing);
            assert!(apply_graphics_preset(&mut doc, profile));
            assert_eq!(doc.get_str("display", "frame_pacing").as_deref(), Some("auto_vrr"), "{profile}");
            assert_eq!(doc.get_bool("display", "vsync_before_auto"), Some(true), "{profile}");
            assert_eq!(doc.get_bool("display", "vsync"), Some(false), "{profile}");
        }
    }

    #[test]
    fn ray_reconstruction_presets_keep_a_chosen_rr_mode_and_fill_in_an_unset_one() {
        for (saved, expected) in [
            ("", "balanced"),
            ("[graphics]\nrr_mode = \"default\"\n", "balanced"),
            ("[graphics]\nrr_mode = \"\"\n", "balanced"),
            ("[graphics]\nrr_mode = \"quality\"\n", "quality"),
            ("[graphics.game]\nrr_mode = \"performance\"\n", "performance"),
        ] {
            for profile in ["ps5-pro", "high-end"] {
                let mut doc = LmbDocument::parse(saved);
                assert!(apply_graphics_preset(&mut doc, profile));
                assert_eq!(doc.get_str("graphics", "rr_mode").as_deref(), Some(expected), "{profile}: {saved}");
                assert_eq!(doc.get("graphics.game", "rr_mode"), None, "{profile}: {saved}");
            }
        }
        let mut doc = LmbDocument::parse("[graphics]\nrr_mode = \"quality\"\n");
        assert!(apply_graphics_preset(&mut doc, "series-x"));
        assert_eq!(doc.get_str("graphics", "rr_mode").as_deref(), Some("quality"));
        let mut unset = LmbDocument::new();
        assert!(apply_graphics_preset(&mut unset, "series-x"));
        assert_eq!(unset.get("graphics", "rr_mode"), None);
    }

    #[test]
    fn the_saved_profile_reads_back_as_a_preset_choice_through_the_launcher_aliases() {
        for (saved, choice) in [
            ("custom", 0),
            ("low-end", 1),
            ("Low-End PC", 1),
            ("low", 1),
            ("series-s", 2),
            ("Series S (XSS)", 2),
            ("xss", 2),
            ("series-x", 3),
            ("Series X", 3),
            ("xsx", 3),
            ("ps5-pro", 4),
            ("PS5 Pro", 4),
            ("default", 4),
            ("auto", 4),
            ("high-end", 5),
            ("High End PC", 5),
            ("cinematic", 5),
            (" Ultra ", 5),
            ("", 0),
            ("potato", 0),
        ] {
            let doc = LmbDocument::parse(&format!("[meta]\nprofile = \"{saved}\"\n"));
            assert_eq!(graphics_preset_choice(&doc), choice, "{saved}");
        }
        assert_eq!(graphics_preset_choice(&LmbDocument::new()), 0);
        assert_eq!(graphics_preset_choice(&LmbDocument::parse("[meta]\nconsole = \"series-s\"\n")), 0);
    }

    #[test]
    fn custom_only_renames_the_profile_and_an_unknown_name_changes_nothing() {
        let (seed, _) = PRESET_SEEDS[0];
        let before = LmbDocument::parse(seed);
        let mut unknown = before.clone();
        assert!(!apply_graphics_preset(&mut unknown, "potato"));
        assert_eq!(unknown, before);
        let mut custom = before.clone();
        assert!(apply_graphics_preset(&mut custom, "Custom"));
        let mut renamed = before;
        renamed.set("meta", "profile", LmbValue::Str("custom".to_owned()));
        assert_eq!(custom, renamed);
    }

    #[test]
    fn the_restart_signature_follows_start_only_preset_keys_and_ignores_live_ones() {
        let boot = |profile: &str| {
            let mut doc = LmbDocument::new();
            assert!(apply_graphics_preset(&mut doc, profile));
            doc
        };
        let series_x = boot("series-x");
        assert_eq!(graphics_preset_start(&series_x), graphics_preset_start(&boot("series-s")));
        assert_eq!(graphics_preset_start(&series_x), graphics_preset_start(&boot("high-end")));
        assert_ne!(graphics_preset_start(&series_x), graphics_preset_start(&boot("low-end")));
        let mut live = series_x.clone();
        live.set("graphics", "upscaler_mode", LmbValue::Str("perf".to_owned()));
        live.set("graphics", "reflex", LmbValue::Str("off".to_owned()));
        live.set("display", "frame_rate", LmbValue::Int(30));
        live.set("graphics", "dlss_preset", LmbValue::Str("k".to_owned()));
        assert_eq!(graphics_preset_start(&series_x), graphics_preset_start(&live));
        for (key, value) in [
            ("rt_ultra", LmbValue::Str("max".to_owned())),
            ("rt_gi_ultra", LmbValue::Bool(true)),
            ("stream_budget", LmbValue::Int(2048)),
            ("card_budget", LmbValue::Int(256)),
            ("low_memory", LmbValue::Str("on".to_owned())),
            ("ui_half", LmbValue::Str("half".to_owned())),
            ("hair_tile_shadows", LmbValue::Bool(false)),
            ("aniso_16", LmbValue::Bool(false)),
            ("weather_fix", LmbValue::Bool(false)),
            ("rr_rt_blend", LmbValue::Str("on".to_owned())),
        ] {
            let mut start = series_x.clone();
            start.set("graphics", key, value);
            assert_ne!(graphics_preset_start(&series_x), graphics_preset_start(&start), "{key}");
        }
    }

    #[test]
    fn achievements_section_round_trips_and_clamps_values() {
        use crate::achievements::{AchievementsConfig, ToastPosition, ToastsMode};

        let mut doc = LmbDocument::new();
        assert_eq!(read_achievements_config(&doc), AchievementsConfig::default());

        let custom = AchievementsConfig {
            enabled: true,
            toasts: ToastsMode::On,
            sound: false,
            volume: 85,
            position: ToastPosition::BottomRight,
            hide_secrets: false,
            progress_toasts: true,
        };
        write_achievements_config(&mut doc, &custom);
        let text = doc.serialize();
        assert!(text.contains("[achievements]"));
        let reparsed = LmbDocument::parse(&text);
        assert_eq!(read_achievements_config(&reparsed), custom);

        let noisy = LmbDocument::parse(
            "[achievements]\nenabled = off\ntoasts = off\nsound = 0\nvolume = 250\nposition = bottom_center\nhide_secrets = false\nprogress_toasts = on\n",
        );
        let parsed = read_achievements_config(&noisy);
        assert!(!parsed.enabled);
        assert_eq!(parsed.toasts, ToastsMode::Off);
        assert!(!parsed.sound);
        assert_eq!(parsed.volume, 100);
        assert_eq!(parsed.position, ToastPosition::BottomCenter);
        assert!(!parsed.hide_secrets);
        assert!(parsed.progress_toasts);

        // Unified toast aliases + case-insensitive section/key matching.
        for (raw, expected) in [
            ("auto", ToastsMode::Auto),
            ("AUTO", ToastsMode::Auto),
            ("on", ToastsMode::On),
            ("always", ToastsMode::On),
            ("ALWAYS", ToastsMode::On),
            ("yes", ToastsMode::On),
            ("force", ToastsMode::On),
            ("true", ToastsMode::On),
            ("1", ToastsMode::On),
            ("off", ToastsMode::Off),
            ("never", ToastsMode::Off),
            ("NEVER", ToastsMode::Off),
            ("no", ToastsMode::Off),
            ("false", ToastsMode::Off),
            ("0", ToastsMode::Off),
        ] {
            let alias_doc = LmbDocument::parse(&format!("[Achievements]\nTOASTS = \"{raw}\"\n"));
            assert_eq!(read_achievements_config(&alias_doc).toasts, expected, "alias {raw}");
        }
    }

    #[test]
    fn async_writer_backs_off_on_persistent_error_and_recovers_on_success() {
        // Production backoff schedule doubles from 2s up to 30s.
        assert_eq!(
            error_backoff_delay(1, ASYNC_ERROR_BACKOFF_INITIAL, ASYNC_ERROR_BACKOFF_MAX),
            Duration::from_secs(2)
        );
        assert_eq!(
            error_backoff_delay(2, ASYNC_ERROR_BACKOFF_INITIAL, ASYNC_ERROR_BACKOFF_MAX),
            Duration::from_secs(4)
        );
        assert_eq!(
            error_backoff_delay(3, ASYNC_ERROR_BACKOFF_INITIAL, ASYNC_ERROR_BACKOFF_MAX),
            Duration::from_secs(8)
        );
        assert_eq!(
            error_backoff_delay(4, ASYNC_ERROR_BACKOFF_INITIAL, ASYNC_ERROR_BACKOFF_MAX),
            Duration::from_secs(16)
        );
        assert_eq!(
            error_backoff_delay(5, ASYNC_ERROR_BACKOFF_INITIAL, ASYNC_ERROR_BACKOFF_MAX),
            Duration::from_secs(30)
        );
        assert_eq!(
            error_backoff_delay(9, ASYNC_ERROR_BACKOFF_INITIAL, ASYNC_ERROR_BACKOFF_MAX),
            Duration::from_secs(30)
        );

        let writer = Arc::new(AsyncWriter {
            state: Mutex::new(HashMap::new()),
            cv: Condvar::new(),
        });
        let path = PathBuf::from("mock-readonly-lmb.toml");
        {
            let mut guard = writer.state.lock().unwrap();
            let mut doc = LmbDocument::new();
            doc.set("graphics", "vignette", LmbValue::Bool(false));
            guard.insert(
                path.clone(),
                AsyncSlot {
                    doc,
                    dirty: true,
                    generation: 1,
                    flushed_generation: 0,
                    flush_count: 0,
                    deadline: Instant::now(),
                    consecutive_errors: 0,
                    backoff_until: None,
                },
            );
        }

        let stop = Arc::new(AtomicBool::new(false));
        let allow_success = Arc::new(AtomicBool::new(false));
        let attempts = Arc::new(AtomicU64::new(0));
        let warns = Arc::new(AtomicU64::new(0));

        let bg_writer = Arc::clone(&writer);
        let bg_stop = Arc::clone(&stop);
        let bg_allow = Arc::clone(&allow_success);
        let bg_attempts = Arc::clone(&attempts);
        let bg_warns = Arc::clone(&warns);
        let handle = std::thread::spawn(move || {
            async_writer_loop_with(
                &bg_writer,
                Some(&bg_stop),
                Duration::from_millis(60),
                Duration::from_millis(240),
                move |_p, _bytes| {
                    bg_attempts.fetch_add(1, Ordering::Relaxed);
                    if bg_allow.load(Ordering::Acquire) {
                        Ok(())
                    } else {
                        Err(std::io::Error::new(
                            std::io::ErrorKind::PermissionDenied,
                            "simulated read-only lmb.toml",
                        ))
                    }
                },
                move |_p, _failures, _backoff, _err| {
                    bg_warns.fetch_add(1, Ordering::Relaxed);
                },
            );
        });

        // Over ~220ms with 60ms -> 120ms -> 240ms backoff, persistent failure must only
        // attempt ~2-3 times (never hot-spin hundreds/thousands of times).
        std::thread::sleep(Duration::from_millis(220));
        let count_during_failure = attempts.load(Ordering::Relaxed);
        let warns_during_failure = warns.load(Ordering::Relaxed);
        assert!(
            (1..=4).contains(&count_during_failure),
            "expected exponential backoff (1..=4 attempts), got {count_during_failure}"
        );
        assert!(
            (1..=count_during_failure).contains(&warns_during_failure),
            "expected warnings on first failure and post-backoff only, got {warns_during_failure}"
        );
        // Slot stays dirty so a final sync flush on exit can still make one last attempt.
        {
            let guard = writer.state.lock().unwrap();
            let slot = guard.get(&path).unwrap();
            assert!(slot.dirty);
            assert!(slot.consecutive_errors >= 1);
            assert!(slot.deadline > Instant::now());
        }

        // Flip to writable and verify explicit sync flush clears dirty & resets error backoff.
        allow_success.store(true, Ordering::Release);
        flush_slot_under_io_lock_with(&writer, &path, |_p, _bytes| Ok(())).unwrap();
        {
            let guard = writer.state.lock().unwrap();
            let slot = guard.get(&path).unwrap();
            assert!(!slot.dirty);
            assert_eq!(slot.consecutive_errors, 0);
            assert!(slot.backoff_until.is_none());
        }

        stop.store(true, Ordering::Release);
        writer.cv.notify_all();
        handle.join().unwrap();
    }

    #[test]
    fn update_atomic_preserves_concurrent_async_update_during_fsync_window() {
        let dir = std::env::temp_dir().join(format!(
            "larp-lmb-atomic-race-test-{}",
            TMP_NONCE.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("lmb.toml");
        std::fs::write(&path, "[graphics]\nvignette = true\n").unwrap();

        // Prime the async slot for this path and flush it clean first.
        update_async(&path, |doc| {
            doc.set("graphics", "vignette", LmbValue::Bool(true));
        })
        .unwrap();
        flush_lmb_writes_sync().unwrap();

        // Run update_atomic_with and inject a concurrent update_async right inside the
        // fsync window (while writer.state is unlocked and generation can advance).
        let path_for_async = path.clone();
        update_atomic_with(
            &path,
            |doc| {
                doc.set("controls", "mouse_sens", LmbValue::Int(42));
            },
            |p, bytes| {
                write_atomic_bytes(p, bytes)?;
                update_async(&path_for_async, |doc| {
                    doc.set("display", "hdr_peak_nits", LmbValue::Int(1400));
                })?;
                Ok(())
            },
        )
        .unwrap();

        // Because slot.generation advanced during fsync, dirty must stay true!
        assert!(
            async_dirty_doc(&path).is_some(),
            "dirty flag must stay set when update_async advanced generation during fsync"
        );

        // Flushing now must preserve BOTH the atomic edit and the concurrent async edit.
        flush_lmb_writes_sync().unwrap();
        let on_disk = LmbDocument::parse(&std::fs::read_to_string(&path).unwrap());
        assert_eq!(on_disk.get_i64("controls", "mouse_sens"), Some(42));
        assert_eq!(on_disk.get_i64("display", "hdr_peak_nits"), Some(1400));
        assert_eq!(on_disk.get_bool("graphics", "vignette"), Some(true));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn set_control_entry_ignores_empty_and_internal_keys() {
        let mut doc = LmbDocument::new();
        set_control_entry(&mut doc, "", Some("Space"));
        set_control_entry(&mut doc, "   ", Some("E"));
        set_control_entry(&mut doc, "_vodka_flight", Some("1"));
        set_control_entry(&mut doc, "move_forward", Some("W"));

        let bindings = doc.section_entries("controls.bindings");
        assert_eq!(bindings.len(), 1);
        assert_eq!(doc.get_str("controls.bindings", "move_forward").as_deref(), Some("W"));
        assert_eq!(doc.get_str("controls.bindings", ""), None);
        assert_eq!(doc.get_str("controls.bindings", "_vodka_flight"), None);

        set_control_entry(&mut doc, "move_forward", None);
        assert!(doc.section_entries("controls.bindings").is_empty());
    }
}

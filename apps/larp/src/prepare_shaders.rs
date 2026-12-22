//! Offline shader cache pre-warming (`prepare-shaders`) for DukkanGames Port.
//!
//! 1. Scans `LARP_GAME_DIR` (or explicit paths) with a bounded 1 MiB sliding window
//!    and a bounded 256 MiB work queue (`SGD5` packed records and raw `DXBC` spans),
//!    warming `<cache_dir>/shaders/shaders.{data,index}` via `larp_gpu::shader_cache`.
//! 2. Flushes the shader packfile to disk and, unless `--mode fast`, chains into
//!    `precompile::run_counting` if `<cache_dir>/pipelines/created-pipelines.bin` exists.
//!    On fresh installs without a pipeline catalog yet, exits 0 cleanly.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashSet, VecDeque};
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use larp_game::sgd5;
use larp_shader::Container;
use memchr::memmem;

const SMALL_FILE_BYTES: u64 = 8 << 20;
const BLOCK_BYTES: usize = 1 << 20;
const WINDOW_OVERLAP: usize = 16;
const HEADER_TAIL: usize = 32;
const MAX_DXBC_PARTS: usize = 256;
const SGD5_MARKER: [u8; 4] = 0x000D_DCE7_u32.to_le_bytes();
const MAX_SGD5_UNPACKED: usize = 64 << 20;
const MAX_QUEUE_BYTES: usize = 256 << 20;
const PROGRESS_STEP: usize = 64;
const PROGRESS_INTERVAL: Duration = Duration::from_secs(1);
const SCAN_INTERVAL: Duration = Duration::from_millis(500);
const MAX_REASON_LEN: usize = 140;
const PIPELINE_CATALOG_FILE: &str = "created-pipelines.bin";

#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub(crate) enum PrepareMode {
    Fast,
    Balanced,
    Full,
}

impl PrepareMode {
    pub(crate) fn resolve(mode: Option<Self>, pipelines: bool) -> Self {
        mode.unwrap_or(if pipelines { Self::Full } else { Self::Fast })
    }
}

pub(crate) fn run(paths: Vec<PathBuf>, mode: PrepareMode, jobs: Option<usize>) -> Result<()> {
    let failures_before = larp_gpu::shader_cache::store_failures();
    let (hits_before, misses_before) = larp_gpu::shader_cache::counts();
    let paths = crate::default_paths(paths)?;
    let cfg = larp_core::Config::load()?;
    let cache_dir = &cfg.cache_dir;

    // Pass pipelines subdir (not cache_dir root) so `OnceLock` DIR matches `precompile.rs`.
    let shaders_dir = cache_dir.join("shaders");
    let pipelines_dir = cache_dir.join("pipelines");
    larp_hle::modules::d3d12x::use_shader_cache(shaders_dir, pipelines_dir.clone());
    check_cache_writes(larp_gpu::shader_cache::store_failures().saturating_sub(failures_before))?;
    larp_hle::modules::d3d12x::shader_replace::open().map_err(anyhow::Error::msg)?;
    if larp_pipeline::packfile_cache_enabled() {
        if let Err(err) = larp_gpu::shader_cache::require_writable_packfile() {
            let failures = (larp_gpu::shader_cache::store_failures().saturating_sub(failures_before)).max(1);
            eprintln!("Shader preparation: {failures} shader cache errors.");
            return Err(anyhow::Error::msg(err));
        }
    }
    larp_gpu::shader_cache::prepare_host().map_err(anyhow::Error::msg)?;

    println!("cache_dir    {}", cache_dir.display());
    println!("containers   scanning for shaders");
    let _ = io::stdout().flush();

    let logical = std::thread::available_parallelism().map_or(4, std::num::NonZeroUsize::get);
    let workers = jobs.unwrap_or_else(|| default_worker_threads(logical));

    let queue = WorkQueue::new(MAX_QUEUE_BYTES);
    let stats = Mutex::new(WarmStats::default());
    let output_lock = Mutex::new(());
    let emit = |line: String| {
        let _guard = lock(&output_lock);
        println!("{line}");
        let _ = io::stdout().flush();
    };
    let files_scanned = AtomicUsize::new(0);
    let unique_shaders = AtomicUsize::new(0);
    let mut scan_progress = ScanReporter::new(SCAN_INTERVAL);
    let mut producer_panicked = false;

    std::thread::scope(|scope| {
        let producer = scope.spawn(|| {
            let mut seen: HashSet<blake3::Hash> = HashSet::new();
            for root in &paths {
                for entry in walkdir::WalkDir::new(root).into_iter().filter_map(Result::ok) {
                    if !entry.file_type().is_file() {
                        continue;
                    }
                    files_scanned.fetch_add(1, Ordering::Relaxed);
                    let path = entry.path();
                    if let Err(err) = scan_file(path, &mut seen, &queue, &unique_shaders) {
                        tracing::warn!(path = %path.display(), %err, "prepare-shaders: skipping unreadable file");
                    }
                    scan_progress.maybe_report(
                        (
                            files_scanned.load(Ordering::Relaxed),
                            unique_shaders.load(Ordering::Relaxed),
                            lock(&stats).done,
                        ),
                        &emit,
                    );
                }
            }
            let total = unique_shaders.load(Ordering::Relaxed);
            scan_progress.report_final((files_scanned.load(Ordering::Relaxed), total, lock(&stats).done), &emit);
            queue.finish();
            lock(&stats).set_total(total, &emit);
        });

        for _ in 0..workers {
            scope.spawn(|| {
                while let Some(shader) = queue.pop() {
                    let outcome = larp_gpu::shader_cache::warm_container(&shader);
                    let mut st = lock(&stats);
                    st.record(outcome.err());
                    st.maybe_report(&emit);
                }
            });
        }

        if producer.join().is_err() {
            producer_panicked = true;
            queue.finish();
        }
    });

    let mut st = stats.into_inner().unwrap_or_else(|e| e.into_inner());
    if st.total != 0 {
        st.report_final(&emit);
    }

    let mut flush_errors = 0u64;
    if let Err(err) = larp_gpu::shader_cache::flush_checked() {
        tracing::error!(error = %err, "prepare-shaders: failed to flush shader packfile");
        flush_errors += 1;
    }

    if producer_panicked {
        bail!("prepare-shaders: shader discovery thread panicked");
    }

    let pre_precompile_failures = larp_gpu::shader_cache::store_failures()
        .saturating_sub(failures_before)
        .saturating_add(flush_errors);

    let total = st.total;
    if total == 0 {
        println!("prepared     0/0 shaders (no shader containers found)");
        let _ = io::stdout().flush();
        return check_cache_writes(pre_precompile_failures);
    }

    st.skipped.print();
    check_cache_writes(pre_precompile_failures)?;

    let (hits_after, misses_after) = larp_gpu::shader_cache::counts();
    let hits = hits_after.saturating_sub(hits_before);
    let misses = misses_after.saturating_sub(misses_before);
    let prepared = total.saturating_sub(st.skipped.total);

    let pipelines = maybe_run_precompile(cache_dir, &pipelines_dir, mode)?;

    println!(
        "prepared     {prepared}/{total} shaders ({hits} cached, {misses} newly translated, {pipelines} pipelines, {} skipped)",
        st.skipped.total
    );
    let _ = io::stdout().flush();

    let failures = larp_gpu::shader_cache::store_failures()
        .saturating_sub(failures_before)
        .saturating_add(flush_errors);
    check_cache_writes(failures)
}

fn default_worker_threads(logical: usize) -> usize {
    #[cfg(windows)]
    {
        crate::precompile::translate_threads(logical, crate::total_ram_gib()).max(1)
    }
    #[cfg(not(windows))]
    {
        let _ = crate::total_ram_gib();
        logical.max(1)
    }
}

fn check_cache_writes(failures: u64) -> Result<()> {
    if failures != 0 {
        eprintln!("Shader preparation: {failures} shader cache errors.");
        anyhow::bail!(
            "Shader preparation incomplete. Check free space and write access in the cache folder, then retry."
        );
    }
    Ok(())
}

#[cfg(windows)]
fn maybe_run_precompile(cache_dir: &Path, pipelines_dir: &Path, mode: PrepareMode) -> Result<usize> {
    if mode == PrepareMode::Fast {
        return Ok(0);
    }
    if !pipelines_dir.join(PIPELINE_CATALOG_FILE).is_file() {
        println!(
            "precompile: no {PIPELINE_CATALOG_FILE} yet — shaders packfile warmed; D3D12 pipelines warm on first launch"
        );
        let _ = io::stdout().flush();
        return Ok(0);
    }
    let tier = if mode == PrepareMode::Balanced || crate::precompile::is_low_ram_host() {
        crate::precompile::Tier::Essential
    } else {
        crate::precompile::Tier::Full
    };
    let args = crate::precompile::Args::for_prepare(cache_dir.to_path_buf(), tier);
    crate::precompile::run_counting(&args)
}

#[cfg(not(windows))]
fn maybe_run_precompile(_cache_dir: &Path, _pipelines_dir: &Path, mode: PrepareMode) -> Result<usize> {
    if mode != PrepareMode::Fast {
        println!(
            "precompile: no {PIPELINE_CATALOG_FILE} yet — shaders packfile warmed; D3D12 pipelines warm on first launch"
        );
    }
    Ok(0)
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

struct QueueInner {
    items: VecDeque<Vec<u8>>,
    bytes: usize,
    closed: bool,
}

struct WorkQueue {
    state: Mutex<QueueInner>,
    not_empty: Condvar,
    not_full: Condvar,
    max_bytes: usize,
}

impl WorkQueue {
    fn new(max_bytes: usize) -> Self {
        Self {
            state: Mutex::new(QueueInner {
                items: VecDeque::new(),
                bytes: 0,
                closed: false,
            }),
            not_empty: Condvar::new(),
            not_full: Condvar::new(),
            max_bytes: max_bytes.max(1),
        }
    }

    fn push(&self, item: Vec<u8>) -> bool {
        let len = item.len();
        let mut q = lock(&self.state);
        while !q.closed && !q.items.is_empty() && q.bytes.saturating_add(len) > self.max_bytes {
            q = self.not_full.wait(q).unwrap_or_else(|e| e.into_inner());
        }
        if q.closed {
            return false;
        }
        q.bytes = q.bytes.saturating_add(len);
        q.items.push_back(item);
        self.not_empty.notify_one();
        true
    }

    fn pop(&self) -> Option<Vec<u8>> {
        let mut q = lock(&self.state);
        loop {
            if let Some(item) = q.items.pop_front() {
                q.bytes = q.bytes.saturating_sub(item.len());
                self.not_full.notify_one();
                return Some(item);
            }
            if q.closed {
                return None;
            }
            q = self.not_empty.wait(q).unwrap_or_else(|e| e.into_inner());
        }
    }

    fn finish(&self) {
        let mut q = lock(&self.state);
        q.closed = true;
        self.not_empty.notify_all();
        self.not_full.notify_all();
    }
}

struct ScanReporter {
    interval: Duration,
    last_emit: Instant,
    last_counts: Option<(usize, usize, usize)>,
}

impl ScanReporter {
    fn new(interval: Duration) -> Self {
        Self {
            interval,
            last_emit: Instant::now(),
            last_counts: None,
        }
    }

    fn maybe_report(&mut self, counts: (usize, usize, usize), emit: &impl Fn(String)) {
        if self.last_counts == Some(counts) || self.last_emit.elapsed() < self.interval {
            return;
        }
        self.emit(counts, emit);
    }

    fn report_final(&mut self, counts: (usize, usize, usize), emit: &impl Fn(String)) {
        if self.last_counts != Some(counts) {
            self.emit(counts, emit);
        }
    }

    fn emit(&mut self, counts @ (files, unique, processed): (usize, usize, usize), emit: &impl Fn(String)) {
        self.last_emit = Instant::now();
        self.last_counts = Some(counts);
        emit(format!(
            "containers   scanning for shaders (files scanned: {files}, unique shaders: {unique}, processed: {processed})"
        ));
    }
}

#[derive(Default)]
struct Skipped {
    total: usize,
    reasons: BTreeMap<String, usize>,
}

impl Skipped {
    fn add(&mut self, err: &str) {
        self.total += 1;
        let line = err.lines().next().unwrap_or("unknown error").trim();
        let key: String = line.chars().take(MAX_REASON_LEN).collect();
        *self.reasons.entry(key).or_default() += 1;
    }

    fn print(&self) {
        if self.total == 0 {
            return;
        }
        for (reason, count) in &self.reasons {
            eprintln!("skipped      {count:>4} x {reason}");
        }
    }
}

struct WarmStats {
    done: usize,
    total: usize,
    total_known: bool,
    last_reported: Option<usize>,
    last_emit: Instant,
    skipped: Skipped,
}

impl Default for WarmStats {
    fn default() -> Self {
        Self {
            done: 0,
            total: 0,
            total_known: false,
            last_reported: None,
            last_emit: Instant::now(),
            skipped: Skipped::default(),
        }
    }
}

impl WarmStats {
    fn record(&mut self, err: Option<String>) {
        self.done += 1;
        if let Some(reason) = err {
            self.skipped.add(&reason);
        }
    }

    fn set_total(&mut self, total: usize, mut emit: impl FnMut(String)) {
        self.total = total;
        self.total_known = true;
        if total > 0 && self.last_reported.is_none() {
            self.emit_progress(&mut emit);
        }
    }

    fn maybe_report(&mut self, mut emit: impl FnMut(String)) {
        if !self.total_known || self.total == 0 || self.last_reported == Some(self.done) {
            return;
        }
        if self.done == self.total
            || self.done % PROGRESS_STEP == 0
            || self.last_emit.elapsed() >= PROGRESS_INTERVAL
        {
            self.emit_progress(&mut emit);
        }
    }

    fn report_final(&mut self, mut emit: impl FnMut(String)) {
        if self.total_known && self.total > 0 && self.last_reported != Some(self.done) {
            self.emit_progress(&mut emit);
        }
    }

    fn emit_progress(&mut self, mut emit: impl FnMut(String)) {
        self.last_emit = Instant::now();
        self.last_reported = Some(self.done);
        emit(format!("PROGRESS {}/{}", self.done, self.total));
    }
}

fn scan_file(
    path: &Path,
    seen: &mut HashSet<blake3::Hash>,
    queue: &WorkQueue,
    unique_shaders: &AtomicUsize,
) -> io::Result<()> {
    let meta = std::fs::metadata(path)?;
    let len = meta.len();
    if len == 0 {
        return Ok(());
    }
    let mut push_unique = |container: Cow<'_, [u8]>| -> bool {
        let Ok(parsed) = Container::parse(&container) else {
            return true;
        };
        let hash = blake3::hash(parsed.raw);
        if seen.insert(hash) {
            unique_shaders.fetch_add(1, Ordering::Relaxed);
            return queue.push(parsed.raw.to_vec());
        }
        true
    };
    if len <= SMALL_FILE_BYTES {
        let data = std::fs::read(path)?;
        let _ = emit_from_slice(&data, sgd5::is_sgd5(&data), true, &mut push_unique);
        return Ok(());
    }
    let mut file = File::open(path)?;
    let total_len = usize::try_from(len).unwrap_or(usize::MAX);
    scan_reader(&mut file, total_len, &mut push_unique)
}

fn emit_from_slice(
    data: &[u8],
    packed: bool,
    raw: bool,
    emit: &mut impl FnMut(Cow<'_, [u8]>) -> bool,
) -> bool {
    if packed {
        for rec in sgd5::records(data) {
            if let Some(bytes) = rec.unpack()
                && !emit(Cow::Owned(bytes))
            {
                return false;
            }
        }
    }
    if raw {
        for at in memmem::find_iter(data, b"DXBC") {
            if let Ok(shader) = Container::parse(&data[at..])
                && !emit(Cow::Borrowed(shader.raw))
            {
                return false;
            }
        }
    }
    true
}

fn scan_reader(
    input: &mut (impl Read + Seek),
    mut len: usize,
    mut emit: impl FnMut(Cow<'_, [u8]>) -> bool,
) -> io::Result<()> {
    let mut archive = false;
    let mut packed: Vec<Range<usize>> = Vec::new();
    let mut raw: Vec<Range<usize>> = Vec::new();
    let mut buf = Vec::new();
    let mut start = 0usize;

    while start < len {
        let until = start.saturating_add(BLOCK_BYTES).min(len);
        let left = start.saturating_sub(WINDOW_OVERLAP);
        let want = until.saturating_add(HEADER_TAIL).min(len) - left;

        input.seek(SeekFrom::Start(left as u64))?;
        buf.clear();
        buf.try_reserve_exact(want).map_err(io::Error::other)?;
        if input.by_ref().take(want as u64).read_to_end(&mut buf)? == 0 {
            break;
        }
        let actual_end = left + buf.len();
        let until = until.min(actual_end);
        if until <= start {
            break;
        }
        archive = archive || sgd5::is_sgd5(&buf);

        let from = start - left;
        let marker_end = (until - left + 3).min(buf.len());
        let markers = &buf[from..marker_end];

        for pos in memmem::find_iter(markers, b"DXBC") {
            let at = start + pos;
            let header = from + pos;
            if buf.len() - header >= 32 && len - at >= 32 {
                let size = u32::from_le_bytes(buf[header + 24..header + 28].try_into().unwrap()) as usize;
                let parts = u32::from_le_bytes(buf[header + 28..header + 32].try_into().unwrap()) as usize;
                let max_raw = (len - at).min(MAX_SGD5_UNPACKED);
                if (32..=max_raw).contains(&size)
                    && parts <= MAX_DXBC_PARTS
                    && parts <= (size - 32) / 4
                {
                    cover(&mut raw, at..at + size);
                }
            }
        }

        for pos in memmem::find_iter(markers, &SGD5_MARKER) {
            let at = start + pos;
            let header = from + pos;
            if header >= 6 && buf.len() - header >= 12 && buf[header - 6] == 0 {
                let n = u32::from_le_bytes(buf[header - 4..header].try_into().unwrap()) as usize;
                let n2 = u32::from_le_bytes(buf[header + 4..header + 8].try_into().unwrap()) as usize;
                let unpacked = u32::from_le_bytes(buf[header + 8..header + 12].try_into().unwrap()) as usize;
                let max_packed = (MAX_SGD5_UNPACKED + 4096).min(len - at);
                if (12..=max_packed).contains(&n) && n == n2 && unpacked <= MAX_SGD5_UNPACKED {
                    cover(&mut packed, at - 6..at + n);
                }
            }
        }

        start = until;
    }

    for (spans, is_packed) in [(&packed, true), (&raw, false)] {
        if is_packed && !archive {
            continue;
        }
        for range in spans {
            if range.start >= len {
                break;
            }
            input.seek(SeekFrom::Start(range.start as u64))?;
            let size = range.end.min(len) - range.start;
            buf.clear();
            buf.try_reserve_exact(size).map_err(io::Error::other)?;
            if input.by_ref().take(size as u64).read_to_end(&mut buf)? < size {
                len = range.start + buf.len();
            }
            if !emit_from_slice(&buf, is_packed, !is_packed, &mut emit) {
                return Ok(());
            }
        }
    }

    Ok(())
}

const MAX_MERGED_SPAN_BYTES: usize = 32 * 1024 * 1024;

fn cover(spans: &mut Vec<Range<usize>>, range: Range<usize>) {
    if let Some(last) = spans.last_mut()
        && range.start <= last.end
        && last.end.max(range.end).saturating_sub(last.start) <= MAX_MERGED_SPAN_BYTES
    {
        last.end = last.end.max(range.end);
        return;
    }
    spans.push(range);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    // Raw deflate record containing a minimal valid 32-byte empty DXBC header.
    const PACKED: &[u8] =
        b"\x00\x32\x17\0\0\0\xe7\xdc\x0d\0\x17\0\0\0\x20\0\0\0\x73\x89\x70\x72\x66\xc0\x02\x14\xa0\x34\x00";

    fn raw_dxbc(id: u8, size: usize) -> Vec<u8> {
        let mut data = vec![0; size];
        data[..4].copy_from_slice(b"DXBC");
        data[4] = id;
        data[24..28].copy_from_slice(&(size as u32).to_le_bytes());
        data
    }

    #[test]
    fn prepare_mode_matches_cli_flag_precedence() {
        assert_eq!(PrepareMode::resolve(None, false), PrepareMode::Fast);
        assert_eq!(PrepareMode::resolve(None, true), PrepareMode::Full);
        assert_eq!(PrepareMode::resolve(Some(PrepareMode::Balanced), false), PrepareMode::Balanced);
        assert_eq!(PrepareMode::resolve(Some(PrepareMode::Fast), true), PrepareMode::Fast);
        assert_eq!(PrepareMode::resolve(Some(PrepareMode::Full), false), PrepareMode::Full);
    }

    #[test]
    fn streaming_scanner_finds_packed_before_raw_and_handles_boundary() {
        let mut data = raw_dxbc(1, 32);
        data.resize(BLOCK_BYTES - 5, 0);
        data.extend_from_slice(&raw_dxbc(2, 32));
        data.resize(2 * BLOCK_BYTES - 2, 0);
        data.extend_from_slice(PACKED);
        data.extend_from_slice(b"SGD5");

        let mut seen = Vec::new();
        scan_reader(&mut Cursor::new(&data), data.len(), |bytes| {
            seen.push(bytes[4]);
            true
        })
        .unwrap();
        assert_eq!(seen, [0, 1, 2]);
    }

    #[test]
    fn queue_bounds_memory_and_drains_cleanly() {
        let queue = WorkQueue::new(16);
        assert!(queue.push(vec![1; 10]));
        std::thread::scope(|s| {
            let consumer = s.spawn(|| {
                let first = queue.pop().unwrap();
                let second = queue.pop().unwrap();
                assert_eq!(first.len() + second.len(), 20);
                assert!(queue.pop().is_none());
            });
            assert!(queue.push(vec![2; 10]));
            queue.finish();
            consumer.join().unwrap();
        });
    }

    #[test]
    fn short_read_inside_overlap_stops_without_panicking() {
        struct ShortReader {
            data: Vec<u8>,
            pos: u64,
            truncated_window: bool,
        }
        impl Read for ShortReader {
            fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
                let start = (self.pos as usize).min(self.data.len());
                let limit = if self.truncated_window {
                    (BLOCK_BYTES - 6).min(self.data.len())
                } else {
                    self.data.len()
                };
                let rem = limit.saturating_sub(start);
                let n = out.len().min(rem);
                out[..n].copy_from_slice(&self.data[start..start + n]);
                self.pos += n as u64;
                Ok(n)
            }
        }
        impl Seek for ShortReader {
            fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
                match pos {
                    SeekFrom::Start(p) => self.pos = p,
                    SeekFrom::End(d) => self.pos = (self.data.len() as i64 + d).max(0) as u64,
                    SeekFrom::Current(d) => self.pos = (self.pos as i64 + d).max(0) as u64,
                }
                self.truncated_window = self.pos == (BLOCK_BYTES - WINDOW_OVERLAP) as u64;
                Ok(self.pos)
            }
        }

        let mut data = raw_dxbc(7, 32);
        data.resize(BLOCK_BYTES + 64, 0);
        let len = data.len();
        let mut reader = ShortReader {
            data,
            pos: 0,
            truncated_window: false,
        };
        let mut seen = Vec::new();
        scan_reader(&mut reader, len, |bytes| {
            seen.push(bytes[4]);
            true
        })
        .unwrap();
        assert_eq!(seen, [7]);
    }

    #[test]
    fn warm_stats_emits_monotonic_progress_only_after_total_is_known() {
        let mut st = WarmStats::default();
        let mut lines = Vec::new();

        for _ in 0..64 {
            st.record(None);
            st.maybe_report(|line| lines.push(line));
        }
        assert!(lines.is_empty());

        st.set_total(129, |line| lines.push(line));
        for _ in 64..129 {
            st.record(Some("unsupported opcode".to_owned()));
            st.maybe_report(|line| lines.push(line));
        }
        st.report_final(|line| lines.push(line));
        assert_eq!(lines, ["PROGRESS 64/129", "PROGRESS 128/129", "PROGRESS 129/129"]);
        assert_eq!(st.skipped.total, 65);
    }

    #[test]
    fn cover_caps_merged_span_size() {
        let mut spans = Vec::new();
        cover(&mut spans, 0..20 * 1024 * 1024);
        cover(&mut spans, 10 * 1024 * 1024..32 * 1024 * 1024);
        assert_eq!(spans, [0..32 * 1024 * 1024]);

        cover(&mut spans, 32 * 1024 * 1024..32 * 1024 * 1024 + 1);
        assert_eq!(
            spans,
            [0..32 * 1024 * 1024, 32 * 1024 * 1024..32 * 1024 * 1024 + 1]
        );
    }
}

//! The console's audio decoder (`xapu.dll`): Opus packets in, float PCM out,
//! and its sample-rate converter (Opus decoded then converted, or float PCM
//! converted), driven by a pitch that ramps toward a target.
//!
//! A title connects once for one kind of processing, gets a block of memory
//! for its packets and output, and then queues per-stream commands
//! (activate, process, reset, deactivate) and dequeues one result per
//! command. We decode each command when it is queued, so its result is ready
//! at once; the order of results is the order of commands.
#![allow(non_snake_case)]
#![allow(clippy::not_unsafe_ptr_arg_deref)]

use std::alloc::Layout;
use std::borrow::Borrow;
use std::collections::{HashMap, VecDeque};
use std::ffi::c_void;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Condvar, Mutex, OnceLock};

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::System::Threading::{CreateEventW, SetEvent};

pub(super) mod workers;

use workers::{Pool, Workers};

fn parse_opt_toggle(raw: Option<&str>) -> Option<bool> {
    let v = raw?.trim();
    if v.is_empty() {
        return None;
    }
    if v == "1"
        || v.eq_ignore_ascii_case("true")
        || v.eq_ignore_ascii_case("on")
        || v.eq_ignore_ascii_case("yes")
    {
        Some(true)
    } else if v == "0"
        || v.eq_ignore_ascii_case("false")
        || v.eq_ignore_ascii_case("off")
        || v.eq_ignore_ascii_case("no")
    {
        Some(false)
    } else {
        None
    }
}

/// Explicit async offload override. When unset, `LARP_ASYNC_OPUS` applies.
fn apu_ahead_override() -> Option<bool> {
    static OVERRIDE: OnceLock<Option<bool>> = OnceLock::new();
    *OVERRIDE.get_or_init(|| parse_opt_toggle(std::env::var("LARP_APU_AHEAD").ok().as_deref()))
}

/// Runtime toggle for offloading `PROCESS` commands onto the async Opus
/// pool (`LARP_APU_AHEAD=1|0` overrides; otherwise `LARP_ASYNC_OPUS=0` forces
/// synchronous decode on the caller thread).
fn async_opus_enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let ahead = apu_ahead_override();
        let on = if let Some(v) = ahead {
            v
        } else {
            !matches!(
                std::env::var("LARP_ASYNC_OPUS")
                    .ok()
                    .map(|v| v.trim().to_ascii_lowercase())
                    .as_deref(),
                Some("0" | "false" | "off" | "no")
            )
        };
        tracing::info!(
            async_opus = on,
            apu_ahead = ?ahead,
            "audio decoder: async Opus worker pool (LARP_APU_AHEAD / LARP_ASYNC_OPUS)"
        );
        on
    })
}

struct OpusJob {
    conn: usize,
    stream_idx: usize,
    stream: Arc<Mutex<Stream>>,
    id: CommandId,
    command: Process,
    options: u32,
    process: u32,
    chunk: usize,
}

// SAFETY: `XApuDisconnect` drains `total_in_flight == 0` before releasing
// `Connection` and its memory; raw pointers in `command` stay valid until then.
unsafe impl Send for OpusJob {}

fn opus_pool() -> &'static Workers<OpusJob> {
    static POOL: OnceLock<Workers<OpusJob>> = OnceLock::new();
    POOL.get_or_init(|| Workers::new(Pool::Apu, run_opus_job))
}

fn run_opus_job(job: OpusJob) {
    let mut result = ApuResult {
        id: job.id,
        state: 0,
        state_data: 0,
        usec: 0,
        error: S_OK,
        frames: 0,
        output_length: 0,
        output: std::ptr::null_mut(),
        pitch: 1.0,
        input_length: 0,
        input: std::ptr::null(),
    };
    {
        let mut s = job.stream.lock().unwrap_or_else(|e| e.into_inner());
        match &mut *s {
            Stream { decoder: Some(d), converter: None, pcm } => {
                process(d, pcm, job.options, &job.command, &mut result);
            }
            s => s.convert(job.options, job.chunk, &job.command, &mut result),
        }
    }
    #[cfg(feature = "diagnostics")]
    opus_log(job.conn as *const Connection, job.stream_idx, Some(result.frames));
    report(&job.id, job.process, &result);
    // SAFETY: `XApuDisconnect` waits for `total_in_flight == 0` before freeing `Connection`.
    let connection = unsafe { &*(job.conn as *const Connection) };
    let mut state = lock(connection);
    state.results.push_back(result);
    if job.id.options & SIGNAL != 0 && !connection.event.is_null() {
        // SAFETY: this job still owns its in-flight slot.
        unsafe { SetEvent(connection.event) };
    }
    state.in_flight[job.stream_idx] -= 1;
    state.total_in_flight -= 1;
    if state.in_flight[job.stream_idx] == 0 || state.total_in_flight == 0 {
        connection.done_cv.notify_all();
    }
}

/// Runtime toggle for native SIMD C `libopus` (`LARP_NATIVE_OPUS=0` falls back
/// to pure-Rust `opus-pure` for clean A/B benchmarking).
#[cfg(native_opus)]
fn use_native_opus() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = !matches!(
            std::env::var("LARP_NATIVE_OPUS").ok().as_deref().map(str::trim),
            Some("0" | "false" | "off" | "no")
        );
        tracing::info!(native_opus = on, "audio decoder: Opus backend selected");
        on
    })
}

#[cfg(native_opus)]
mod native_opus {
    use std::ffi::c_void;

    const OPUS_OK: i32 = 0;
    const OPUS_RESET_STATE: i32 = 4028;

    unsafe extern "C" {
        fn opus_decoder_create(fs: i32, channels: i32, error: *mut i32) -> *mut c_void;
        fn opus_decoder_destroy(st: *mut c_void);
        fn opus_decode_float(
            st: *mut c_void,
            data: *const u8,
            len: i32,
            pcm: *mut f32,
            frame_size: i32,
            decode_fec: i32,
        ) -> i32;
        fn opus_decoder_ctl(st: *mut c_void, request: i32, ...) -> i32;
    }

    pub struct NativeOpusDecoder {
        raw: *mut c_void,
        channels: usize,
    }

    // SAFETY: each libopus decoder state is self-contained and only accessed
    // under the owning `Connection::state` mutex.
    unsafe impl Send for NativeOpusDecoder {}

    impl NativeOpusDecoder {
        pub fn new(sample_rate: i32, channels: usize) -> Result<Self, i32> {
            let mut err = 0i32;
            // SAFETY: libopus allocates an independent decoder state.
            let raw = unsafe { opus_decoder_create(sample_rate, channels as i32, &mut err) };
            if raw.is_null() || err != OPUS_OK {
                if !raw.is_null() {
                    unsafe { opus_decoder_destroy(raw) };
                }
                return Err(err);
            }
            Ok(Self { raw, channels })
        }

        #[inline]
        pub fn channels(&self) -> usize {
            self.channels
        }

        #[inline]
        pub fn decode(&mut self, packet: &[u8], max_frames: usize, pcm: &mut [f32]) -> Result<usize, i32> {
            debug_assert!(pcm.len() >= max_frames * self.channels);
            let (ptr, len) = if packet.is_empty() {
                (std::ptr::null(), 0)
            } else {
                (packet.as_ptr(), packet.len() as i32)
            };
            // SAFETY: `self.raw` is valid; `pcm` holds at least `max_frames * channels` f32s.
            let n = unsafe { opus_decode_float(self.raw, ptr, len, pcm.as_mut_ptr(), max_frames as i32, 0) };
            if n < 0 { Err(n) } else { Ok(n as usize) }
        }

        pub fn reset_state(&mut self) -> Result<(), i32> {
            // SAFETY: `OPUS_RESET_STATE` takes no varargs.
            let r = unsafe { opus_decoder_ctl(self.raw, OPUS_RESET_STATE) };
            if r == OPUS_OK { Ok(()) } else { Err(r) }
        }
    }

    impl Drop for NativeOpusDecoder {
        fn drop(&mut self) {
            if !self.raw.is_null() {
                // SAFETY: created by `opus_decoder_create`.
                unsafe { opus_decoder_destroy(self.raw) };
            }
        }
    }
}

const DEFAULT_OPUS_CACHE_MB: usize = 128;
const MIN_OPUS_CACHE_MB: usize = 4;
const MAX_OPUS_CACHE_MB: usize = 1024;
const OPUS_CACHE_MAX_SKIP: usize = 8;
const OPUS_CHAIN_SEED: u64 = 0x4C41_5250_4F50_5553;

fn parse_opus_cache_mb(raw: Option<&str>) -> usize {
    raw.and_then(|v| v.trim().parse::<usize>().ok())
        .unwrap_or(DEFAULT_OPUS_CACHE_MB)
        .clamp(MIN_OPUS_CACHE_MB, MAX_OPUS_CACHE_MB)
}

fn opus_cache_limit_bytes() -> usize {
    static LIMIT: OnceLock<usize> = OnceLock::new();
    *LIMIT.get_or_init(|| {
        parse_opus_cache_mb(std::env::var("LARP_OPUS_CACHE_MB").ok().as_deref()) * 1024 * 1024
    })
}

/// Runtime opt-in for decoded Opus PCM caching (`LARP_OPUS_CACHE=1`; default OFF).
fn opus_cache_enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = parse_opt_toggle(std::env::var("LARP_OPUS_CACHE").ok().as_deref())
            .unwrap_or(false);
        if on {
            tracing::info!(
                opus_cache = on,
                limit_mb = opus_cache_limit_bytes() / (1024 * 1024),
                "audio decoder: Opus PCM cache enabled (LARP_OPUS_CACHE)"
            );
        }
        on
    })
}

#[inline]
fn advance_chain_hash(prev: u64, packet: &[u8]) -> u64 {
    let mut hasher = blake3::Hasher::new();
    hasher.update(b"larp-opus-chain-v1");
    hasher.update(&prev.to_le_bytes());
    hasher.update(&(packet.len() as u64).to_le_bytes());
    hasher.update(packet);
    let out = hasher.finalize();
    u64::from_le_bytes(out.as_bytes()[..8].try_into().unwrap())
}

#[derive(Clone)]
struct OpusCacheKey {
    sample_rate: u32,
    channels: usize,
    prev_chain_hash: u64,
    packet: Arc<[u8]>,
}

trait OpusCacheKeyView {
    fn key_parts(&self) -> (u32, usize, u64, &[u8]);
}

impl OpusCacheKeyView for OpusCacheKey {
    #[inline]
    fn key_parts(&self) -> (u32, usize, u64, &[u8]) {
        (
            self.sample_rate,
            self.channels,
            self.prev_chain_hash,
            &self.packet,
        )
    }
}

impl PartialEq for OpusCacheKey {
    fn eq(&self, other: &Self) -> bool {
        self.key_parts() == other.key_parts()
    }
}

impl Eq for OpusCacheKey {}

impl Hash for OpusCacheKey {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.key_parts().hash(state);
    }
}

struct OpusCacheLookup<'a> {
    sample_rate: u32,
    channels: usize,
    prev_chain_hash: u64,
    packet: &'a [u8],
}

impl OpusCacheKeyView for OpusCacheLookup<'_> {
    #[inline]
    fn key_parts(&self) -> (u32, usize, u64, &[u8]) {
        (
            self.sample_rate,
            self.channels,
            self.prev_chain_hash,
            self.packet,
        )
    }
}

impl PartialEq for dyn OpusCacheKeyView + '_ {
    fn eq(&self, other: &Self) -> bool {
        self.key_parts() == other.key_parts()
    }
}

impl Eq for dyn OpusCacheKeyView + '_ {}

impl Hash for dyn OpusCacheKeyView + '_ {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.key_parts().hash(state);
    }
}

impl<'a> Borrow<dyn OpusCacheKeyView + 'a> for OpusCacheKey {
    fn borrow(&self) -> &(dyn OpusCacheKeyView + 'a) {
        self
    }
}

#[derive(Clone)]
struct CachedPcm {
    samples: Arc<[f32]>,
    decoded_frames: usize,
    payload_bytes: usize,
}

struct OpusPcmCache {
    entries: HashMap<OpusCacheKey, CachedPcm>,
    fifo: VecDeque<OpusCacheKey>,
    total_bytes: usize,
    limit_bytes: usize,
    #[cfg(test)]
    hits: u64,
    #[cfg(test)]
    misses: u64,
    #[cfg(test)]
    evictions: u64,
}

impl OpusPcmCache {
    fn new(limit_bytes: usize) -> Self {
        Self {
            entries: HashMap::new(),
            fifo: VecDeque::new(),
            total_bytes: 0,
            limit_bytes,
            #[cfg(test)]
            hits: 0,
            #[cfg(test)]
            misses: 0,
            #[cfg(test)]
            evictions: 0,
        }
    }

    fn get(
        &mut self,
        sample_rate: u32,
        channels: usize,
        prev_chain_hash: u64,
        packet: &[u8],
    ) -> Option<CachedPcm> {
        let lookup = OpusCacheLookup {
            sample_rate,
            channels,
            prev_chain_hash,
            packet,
        };
        let found = self.entries.get(&lookup as &dyn OpusCacheKeyView).cloned();
        #[cfg(test)]
        if found.is_some() {
            self.hits += 1;
        } else {
            self.misses += 1;
        }
        found
    }

    fn insert_if_absent(
        &mut self,
        sample_rate: u32,
        channels: usize,
        prev_chain_hash: u64,
        packet: &[u8],
        samples: &[f32],
        decoded_frames: usize,
    ) {
        let payload_bytes = packet.len().saturating_add(std::mem::size_of_val(samples));
        if payload_bytes > self.limit_bytes {
            return;
        }
        let lookup = OpusCacheLookup {
            sample_rate,
            channels,
            prev_chain_hash,
            packet,
        };
        if self.entries.contains_key(&lookup as &dyn OpusCacheKeyView) {
            return;
        }
        while self.total_bytes.saturating_add(payload_bytes) > self.limit_bytes {
            let Some(oldest) = self.fifo.pop_front() else {
                break;
            };
            if let Some(removed) = self.entries.remove(&oldest) {
                self.total_bytes = self.total_bytes.saturating_sub(removed.payload_bytes);
                #[cfg(test)]
                {
                    self.evictions += 1;
                }
            }
        }
        if self.total_bytes.saturating_add(payload_bytes) > self.limit_bytes {
            return;
        }
        let key = OpusCacheKey {
            sample_rate,
            channels,
            prev_chain_hash,
            packet: Arc::from(packet),
        };
        let entry = CachedPcm {
            samples: Arc::from(samples),
            decoded_frames,
            payload_bytes,
        };
        self.fifo.push_back(key.clone());
        self.entries.insert(key, entry);
        self.total_bytes += payload_bytes;
    }
}

fn global_opus_cache() -> &'static Mutex<OpusPcmCache> {
    static CACHE: OnceLock<Mutex<OpusPcmCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(OpusPcmCache::new(opus_cache_limit_bytes())))
}

enum OpusBackend {
    #[cfg(native_opus)]
    Native(native_opus::NativeOpusDecoder),
    Pure(Box<opus_pure::OpusDecoder>),
}

impl OpusBackend {
    fn new(sample_rate: i32, channels: usize) -> Result<Self, ()> {
        #[cfg(native_opus)]
        if use_native_opus() {
            return native_opus::NativeOpusDecoder::new(sample_rate, channels)
                .map(Self::Native)
                .map_err(|_| ());
        }
        opus_pure::OpusDecoder::new(sample_rate, channels)
            .map(|d| Self::Pure(Box::new(d)))
            .map_err(|_| ())
    }

    #[inline]
    fn channels(&self) -> usize {
        match self {
            #[cfg(native_opus)]
            Self::Native(d) => d.channels(),
            Self::Pure(d) => d.channels(),
        }
    }

    #[inline]
    fn decode(&mut self, packet: &[u8], max_frames: usize, pcm: &mut [f32]) -> Result<usize, ()> {
        match self {
            #[cfg(native_opus)]
            Self::Native(d) => d.decode(packet, max_frames, pcm).map_err(|_| ()),
            Self::Pure(d) => d.decode(packet, max_frames, pcm).map_err(|_| ()),
        }
    }

    fn reset_state(&mut self) -> Result<(), ()> {
        match self {
            #[cfg(native_opus)]
            Self::Native(d) => d.reset_state().map_err(|_| ()),
            Self::Pure(d) => d.reset_state().map_err(|_| ()),
        }
    }
}

struct OpusDecoderInner {
    backend: OpusBackend,
    sample_rate: u32,
    chain_hash: Option<u64>,
    skipped_packets: VecDeque<Vec<u8>>,
    #[cfg(test)]
    live_decodes: u64,
    #[cfg(test)]
    replayed_packets: u64,
}

struct OpusDecoder {
    inner: Box<OpusDecoderInner>,
}

const _: () = assert!(std::mem::size_of::<OpusDecoder>() <= 24);

impl OpusDecoder {
    fn new(sample_rate: i32, channels: usize) -> Result<Self, ()> {
        if sample_rate <= 0 {
            return Err(());
        }
        let backend = OpusBackend::new(sample_rate, channels)?;
        Ok(Self {
            inner: Box::new(OpusDecoderInner {
                backend,
                sample_rate: sample_rate as u32,
                chain_hash: Some(OPUS_CHAIN_SEED),
                skipped_packets: VecDeque::new(),
                #[cfg(test)]
                live_decodes: 0,
                #[cfg(test)]
                replayed_packets: 0,
            }),
        })
    }

    #[inline]
    fn channels(&self) -> usize {
        self.inner.backend.channels()
    }

    #[inline]
    fn decode(&mut self, packet: &[u8], max_frames: usize, pcm: &mut [f32]) -> Result<usize, ()> {
        if opus_cache_enabled() {
            self.decode_with_cache(packet, max_frames, pcm, global_opus_cache())
        } else {
            self.decode_uncached(packet, max_frames, pcm)
        }
    }

    #[inline]
    fn decode_uncached(
        &mut self,
        packet: &[u8],
        max_frames: usize,
        pcm: &mut [f32],
    ) -> Result<usize, ()> {
        self.inner.backend.decode(packet, max_frames, pcm)
    }

    #[inline]
    fn decode_live(
        &mut self,
        packet: &[u8],
        max_frames: usize,
        pcm: &mut [f32],
    ) -> Result<usize, ()> {
        #[cfg(test)]
        {
            self.inner.live_decodes += 1;
        }
        self.inner.backend.decode(packet, max_frames, pcm)
    }

    fn replay_skipped(&mut self, pcm: &mut [f32]) -> Result<(), ()> {
        if self.inner.skipped_packets.is_empty() {
            return Ok(());
        }
        let channels = self.inner.backend.channels();
        let needed = MAX_FRAMES * channels;
        let mut owned_scratch;
        let scratch: &mut [f32] = if pcm.len() >= needed {
            &mut pcm[..needed]
        } else {
            owned_scratch = vec![0.0f32; needed];
            &mut owned_scratch
        };
        while let Some(pkt) = self.inner.skipped_packets.pop_front() {
            #[cfg(test)]
            {
                self.inner.replayed_packets += 1;
            }
            if self.inner.backend.decode(&pkt, MAX_FRAMES, scratch).is_err() {
                self.inner.skipped_packets.clear();
                self.inner.chain_hash = None;
                return Err(());
            }
        }
        Ok(())
    }

    fn decode_with_cache(
        &mut self,
        packet: &[u8],
        max_frames: usize,
        pcm: &mut [f32],
        cache: &Mutex<OpusPcmCache>,
    ) -> Result<usize, ()> {
        if packet.is_empty() {
            self.replay_skipped(pcm)?;
            self.inner.chain_hash = None;
            return self.decode_live(packet, max_frames, pcm);
        }

        let Some(prev_hash) = self.inner.chain_hash else {
            debug_assert!(self.inner.skipped_packets.is_empty());
            return self.decode_live(packet, max_frames, pcm);
        };

        let sample_rate = self.inner.sample_rate;
        let channels = self.inner.backend.channels();

        if self.inner.skipped_packets.len() < OPUS_CACHE_MAX_SKIP {
            let hit = {
                let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
                guard.get(sample_rate, channels, prev_hash, packet)
            };
            if let Some(cached) = hit
                && cached.decoded_frames <= max_frames
                && pcm.len() >= cached.samples.len()
            {
                pcm[..cached.samples.len()].copy_from_slice(&cached.samples);
                self.inner.skipped_packets.push_back(packet.to_vec());
                self.inner.chain_hash = Some(advance_chain_hash(prev_hash, packet));
                return Ok(cached.decoded_frames);
            }
        }

        self.replay_skipped(pcm)?;
        match self.decode_live(packet, max_frames, pcm) {
            Ok(decoded_frames) => {
                let next_hash = advance_chain_hash(prev_hash, packet);
                self.inner.chain_hash = Some(next_hash);
                let sample_count = decoded_frames * channels;
                let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
                guard.insert_if_absent(
                    sample_rate,
                    channels,
                    prev_hash,
                    packet,
                    &pcm[..sample_count],
                    decoded_frames,
                );
                Ok(decoded_frames)
            }
            Err(()) => {
                self.inner.chain_hash = None;
                Err(())
            }
        }
    }

    fn reset_state(&mut self) -> Result<(), ()> {
        self.inner.skipped_packets.clear();
        match self.inner.backend.reset_state() {
            Ok(()) => {
                self.inner.chain_hash = Some(OPUS_CHAIN_SEED);
                Ok(())
            }
            Err(()) => {
                self.inner.chain_hash = None;
                Err(())
            }
        }
    }
}

use super::xasync::E_INVALIDARG;
use super::xgameruntime::{HRESULT, S_OK};
use crate::{HleModule, hle_export};

const E_NOTIMPL: HRESULT = 0x8000_4001_u32 as i32;
const E_OUTOFMEMORY: HRESULT = 0x8007_000E_u32 as i32;
const QUEUE_FULL: HRESULT = 0x8AC8_1000_u32 as i32;
/// No result yet, which titles poll for.
pub(crate) const PENDING_RESULTS: HRESULT = 0x8AC8_1001_u32 as i32;
const INVALID_COMMAND: HRESULT = 0x8AC8_1002_u32 as i32;
const INVALID_STREAM: HRESULT = 0x8AC8_1003_u32 as i32;
const ALREADY_ACTIVE: HRESULT = 0x8AC8_1005_u32 as i32;
const BAD_PACKET: HRESULT = 0x8AC8_1008_u32 as i32;

/// Processing kinds (`XApuProcessType`).
const DECODE_OPUS: u32 = 1;
const DECODE_CONVERT_OPUS: u32 = 2;
const CONVERT_PCM: u32 = 3;

const ACTIVATE: u32 = 1;
const DEACTIVATE: u32 = 2;
const PROCESS: u32 = 3;
const NOTIFY: u32 = 4;
const RESET: u32 = 5;

/// Command options: signal the connection's event when the result is ready;
/// give out converted frames without waiting for a whole output; (with a
/// reset) reset the decoder only.
const SIGNAL: u32 = 1;
const FLUSH: u32 = 2;
const RESET_DECODER: u32 = 4;
/// Connect options.
const DEINTERLEAVED_INPUT: u32 = 2;
const DEINTERLEAVED_OUTPUT: u32 = 4;
const RESULT_EVENT: u32 = 8;

/// The longest Opus packet duration at 48 kHz (120 ms).
const MAX_FRAMES: usize = 5760;

#[repr(C)]
pub struct ConnectInput {
    process: u32,
    streams: u32,
    commands_per_stream: u32,
    memory: u32,
    frames_per_output: u32,
    options: u32,
}

#[repr(C)]
pub struct ConnectOutput {
    memory: *mut c_void,
    result_event: HANDLE,
}

/// What every command starts with, and what its result echoes.
#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct CommandId {
    kind: u32,
    stream: u32,
    sequence: u32,
    options: u32,
    context: u64,
}

#[repr(C, packed)]
struct Activate {
    id: CommandId,
    channels: u32,
    init_length: u32,
    init: *const c_void,
    start_pitch: f32,
    processing_length: u32,
    processing: *mut c_void,
}

#[repr(C, packed)]
#[derive(Clone, Copy)]
struct Process {
    id: CommandId,
    pitch_ramp: f32,
    target_pitch: f32,
    first_frame: u32,
    frame_count: u32,
    input_length: u32,
    input: *const u8,
    output_length: u32,
    output: *mut u8,
}

#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct ApuResult {
    id: CommandId,
    state: u32,
    state_data: u64,
    usec: u64,
    error: HRESULT,
    frames: u32,
    output_length: u32,
    output: *mut u8,
    pitch: f32,
    input_length: u32,
    input: *const u8,
}

// SAFETY: the raw pointers are title addresses carried through, never
// dereferenced after the result is made.
unsafe impl Send for ApuResult {}

pub struct Connection {
    memory: *mut u8,
    layout: Layout,
    event: HANDLE,
    options: u32,
    per_stream: u32,
    /// `XApuProcessType`, and the frames of each converted output.
    process: u32,
    chunk: usize,
    state: Mutex<State>,
    done_cv: Condvar,
}

struct State {
    streams: Vec<Option<Arc<Mutex<Stream>>>>,
    /// Results not yet dequeued, per stream (includes in-flight async commands).
    queued: Vec<u32>,
    /// Async `PROCESS` commands currently running or queued on workers, per stream.
    in_flight: Vec<u32>,
    total_in_flight: u32,
    results: VecDeque<ApuResult>,
    commands: u32,
    dequeued: u32,
}

fn lock(c: &Connection) -> std::sync::MutexGuard<'_, State> {
    c.state.lock().unwrap_or_else(|e| e.into_inner())
}

pub extern "system" fn XApuConnect(
    input: *const ConnectInput,
    output: *mut ConnectOutput,
    handle: *mut *mut Connection,
) -> HRESULT {
    if input.is_null() || output.is_null() || handle.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: checked non-null.
    let input = unsafe { &*input };
    if !(1..=500).contains(&input.streams)
        || !(1..=16).contains(&input.commands_per_stream)
        || input.memory == 0
    {
        return E_INVALIDARG;
    }
    // Converted outputs come in one of these sizes; decoding alone has none.
    match (input.process, input.frames_per_output) {
        (DECODE_OPUS, 0) => {}
        (DECODE_CONVERT_OPUS | CONVERT_PCM, 256 | 480 | 512 | 960 | 1024) => {}
        (DECODE_OPUS | DECODE_CONVERT_OPUS | CONVERT_PCM, _) => return E_INVALIDARG,
        (process, _) => {
            tracing::warn!(process, "audio decoder: unknown processing kind");
            return E_NOTIMPL;
        }
    }
    let Ok(layout) = Layout::from_size_align(input.memory as usize, 16) else {
        return E_INVALIDARG;
    };
    // SAFETY: non-zero size.
    let memory = unsafe { std::alloc::alloc_zeroed(layout) };
    if memory.is_null() {
        return E_OUTOFMEMORY;
    }
    let event = if input.options & RESULT_EVENT != 0 {
        // SAFETY: plain auto-reset event, no name.
        let event = unsafe { CreateEventW(std::ptr::null(), 0, 0, std::ptr::null()) };
        if event.is_null() {
            // SAFETY: allocated above with `layout`.
            unsafe { std::alloc::dealloc(memory, layout) };
            return E_OUTOFMEMORY;
        }
        event
    } else {
        std::ptr::null_mut()
    };
    let streams = input.streams as usize;
    tracing::info!(
        streams,
        memory = input.memory,
        options = input.options,
        "audio decoder connected"
    );
    let connection = Box::new(Connection {
        memory,
        layout,
        event,
        options: input.options,
        per_stream: input.commands_per_stream,
        process: input.process,
        chunk: input.frames_per_output as usize,
        state: Mutex::new(State {
            streams: (0..streams).map(|_| None).collect(),
            queued: vec![0; streams],
            in_flight: vec![0; streams],
            total_in_flight: 0,
            results: VecDeque::new(),
            commands: 0,
            dequeued: 0,
        }),
        done_cv: Condvar::new(),
    });
    // SAFETY: checked non-null.
    unsafe {
        output.write(ConnectOutput {
            memory: memory.cast(),
            result_event: event,
        });
        handle.write(Box::into_raw(connection));
    }
    S_OK
}

pub extern "system" fn XApuDisconnect(handle: *mut Connection) -> HRESULT {
    if handle.is_null() {
        return E_INVALIDARG;
    }
    // Wait for every in-flight async decode job referencing this connection to finish.
    // SAFETY: made by `XApuConnect`; disconnected once.
    {
        let connection = unsafe { &*handle };
        let mut state = lock(connection);
        while state.total_in_flight > 0 {
            state = connection.done_cv.wait(state).unwrap_or_else(|e| e.into_inner());
        }
    }
    // SAFETY: made by `XApuConnect`; disconnected once, and all workers drained above.
    let connection = unsafe { Box::from_raw(handle) };
    if !connection.event.is_null() {
        // SAFETY: our event.
        unsafe { CloseHandle(connection.event) };
    }
    // SAFETY: allocated in `XApuConnect` with this layout.
    unsafe { std::alloc::dealloc(connection.memory, connection.layout) };
    S_OK
}

pub extern "system" fn XApuEnqueueCommand(
    handle: *mut Connection,
    command: *const CommandId,
    total: *mut u32,
) -> HRESULT {
    if handle.is_null() || command.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: a connection from `XApuConnect`; every command starts with an id.
    let (connection, id) = unsafe { (&*handle, command.read_unaligned()) };
    let mut state = lock(connection);
    let stream = id.stream as usize;
    if stream >= state.streams.len() {
        return INVALID_STREAM;
    }
    if state.queued[stream] >= connection.per_stream {
        return QUEUE_FULL;
    }
    if id.kind == PROCESS && async_opus_enabled()
        && let Some(stream_arc) = state.streams[stream].as_ref().map(Arc::clone)
    {
        // SAFETY: a process command is this struct.
        let process_cmd = unsafe { command.cast::<Process>().read_unaligned() };
        let job = OpusJob {
            conn: handle as usize,
            stream_idx: stream,
            stream: stream_arc,
            id,
            command: process_cmd,
            options: connection.options,
            process: connection.process,
            chunk: connection.chunk,
        };
        // Keep submissions ordered under the same lock as their admission counters.
        if opus_pool().send(stream, job).is_ok() {
            state.queued[stream] += 1;
            state.in_flight[stream] += 1;
            state.total_in_flight += 1;
            state.commands = state.commands.wrapping_add(1);
            if !total.is_null() {
                // SAFETY: optional out parameter.
                unsafe { total.write(state.commands) };
            }
            return S_OK;
        }
    }
    // Preserve strict per-stream FIFO order before synchronous control/process commands.
    if state.in_flight[stream] > 0 {
        let start = std::time::Instant::now();
        while state.in_flight[stream] > 0 {
            state = connection.done_cv.wait(state).unwrap_or_else(|e| e.into_inner());
        }
        super::audio::telemetry::OPUS_BLOCKED.record(start.elapsed().as_micros() as u64);
    }
    let mut result = ApuResult {
        id,
        state: 0,
        state_data: 0,
        usec: 0,
        error: S_OK,
        frames: 0,
        output_length: 0,
        output: std::ptr::null_mut(),
        pitch: 1.0,
        input_length: 0,
        input: std::ptr::null(),
    };
    let state_ref = &mut *state;
    let slot = &mut state_ref.streams[stream];
    match id.kind {
        ACTIVATE => {
            // SAFETY: an activate command is this struct.
            let activate = unsafe { command.cast::<Activate>().read_unaligned() };
            let (channels, start_pitch) = (activate.channels, activate.start_pitch);
            tracing::debug!(stream, channels, process = connection.process, "audio stream activated");
            result.error = if slot.is_some() {
                ALREADY_ACTIVE
            } else {
                match Stream::new(connection.process, channels, start_pitch) {
                    Some(s) => {
                        *slot = Some(Arc::new(Mutex::new(s)));
                        S_OK
                    }
                    None => {
                        tracing::warn!(stream, channels, process = connection.process, "audio decoder: a stream of these channels is not taken");
                        E_INVALIDARG
                    }
                }
            };
        }
        DEACTIVATE => {
            *slot = None;
            #[cfg(feature = "diagnostics")]
            opus_log(handle, stream, None);
        }
        RESET => {
            if let Some(s) = slot {
                s.lock().unwrap_or_else(|e| e.into_inner()).reset(id.options & RESET_DECODER != 0);
            }
        }
        NOTIFY => {}
        PROCESS => {
            // SAFETY: a process command is this struct.
            let command = unsafe { command.cast::<Process>().read_unaligned() };
            match slot {
                Some(s) => {
                    let mut s = s.lock().unwrap_or_else(|e| e.into_inner());
                    match &mut *s {
                        Stream { decoder: Some(d), converter: None, pcm } => {
                            process(d, pcm, connection.options, &command, &mut result);
                        }
                        s => s.convert(connection.options, connection.chunk, &command, &mut result),
                    }
                }
                None => result.error = INVALID_STREAM,
            }
            #[cfg(feature = "diagnostics")]
            opus_log(handle, stream, Some(result.frames));
        }
        _ => return INVALID_COMMAND,
    }
    report(&id, connection.process, &result);
    state.queued[stream] += 1;
    state.commands = state.commands.wrapping_add(1);
    state.results.push_back(result);
    if !total.is_null() {
        // SAFETY: optional out parameter.
        unsafe { total.write(state.commands) };
    }
    if id.options & SIGNAL != 0 && !connection.event.is_null() {
        // SAFETY: our event.
        unsafe { SetEvent(connection.event) };
    }
    S_OK
}

/// The first commands of each outcome are logged (CodeFloe #243: music silent while voices and
/// effects play, with nothing in the log): the first packet decoded, and the first 16 refused
/// with what they were.
fn report(id: &CommandId, process: u32, result: &ApuResult) {
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
    static DECODED: AtomicBool = AtomicBool::new(false);
    static REFUSED: AtomicU32 = AtomicU32::new(0);
    let (kind, stream, error) = (id.kind, id.stream, result.error);
    let (frames, bytes, input) = (result.frames, result.input_length, result.input);
    if error == S_OK {
        if kind == PROCESS && frames > 0 && !DECODED.swap(true, Ordering::Relaxed) {
            tracing::info!(process, frames, bytes, "audio decoder: first packet decoded");
        }
        return;
    }
    if REFUSED.fetch_add(1, Ordering::Relaxed) >= 16 {
        return;
    }
    let head: Vec<u8> = if input.is_null() || bytes == 0 {
        Vec::new()
    } else {
        // SAFETY: the title's input in its connection memory, as decoded above.
        unsafe { std::slice::from_raw_parts(input, (bytes as usize).min(8)) }.to_vec()
    };
    tracing::warn!(
        kind,
        stream,
        process,
        error = format_args!("{error:#x}"),
        bytes,
        head = format_args!("{head:02x?}"),
        "audio decoder: command refused (the first 16 are logged)"
    );
}

/// An active stream: its Opus decoder (decoding kinds), its converter
/// (converting kinds), and a reusable PCM scratch buffer (avoids a 46 KiB
/// heap allocation + zeroing on every packet).
struct Stream {
    decoder: Option<OpusDecoder>,
    converter: Option<Converter>,
    pcm: Vec<f32>,
}

impl Stream {
    fn new(process: u32, channels: u32, start_pitch: f32) -> Option<Stream> {
        if !(1..=2).contains(&channels) {
            return None;
        }
        let channels = channels as usize;
        let decoder = match process {
            CONVERT_PCM => None,
            _ => Some(OpusDecoder::new(48_000, channels).ok()?),
        };
        let pcm = if decoder.is_some() { vec![0f32; MAX_FRAMES * channels] } else { Vec::new() };
        let converter = (process != DECODE_OPUS).then(|| Converter::new(channels, start_pitch));
        Some(Stream { decoder, converter, pcm })
    }

    /// Back to as activated: the decoder and the converter, or with
    /// `XApuCommandOptions::Decoder` the decoder only.
    fn reset(&mut self, decoder_only: bool) {
        if let Some(d) = &mut self.decoder {
            let _ = d.reset_state();
        }
        if let Some(c) = &mut self.converter
            && !decoder_only
        {
            c.reset();
        }
    }

    /// One command of a converting kind: its frames (an Opus packet decoded,
    /// from `first_frame` on and at most `frame_count`, or the title's float
    /// PCM) go into the converter, and a whole output of converted frames
    /// comes out once there is one (all there is, with `Flush`).
    fn convert(&mut self, options: u32, chunk: usize, command: &Process, result: &mut ApuResult) {
        let Some(converter) = &mut self.converter else {
            result.error = INVALID_STREAM;
            return;
        };
        let channels = converter.channels;
        let (input, input_length) = (command.input, command.input_length);
        let (output, output_length) = (command.output, command.output_length);
        (result.input, result.input_length, result.output) = (input, input_length, output);
        if output.is_null() || (input_length > 0 && input.is_null()) {
            result.error = E_INVALIDARG;
            return;
        }
        if input_length > 0 {
            // SAFETY: the title's input in its connection memory.
            let bytes = unsafe { std::slice::from_raw_parts(input, input_length as usize) };
            match &mut self.decoder {
                Some(decoder) => {
                    let Some(kept) = decode_into_scratch(
                        decoder,
                        bytes,
                        &mut self.pcm,
                        command.first_frame,
                        command.frame_count as usize,
                    ) else {
                        result.error = BAD_PACKET;
                        return;
                    };
                    converter.input.extend_from_slice(kept);
                }
                None => {
                    let chunks = bytes.as_chunks::<4>().0;
                    let count = chunks.len() / channels;
                    converter.input.reserve(count * channels);
                    if options & DEINTERLEAVED_INPUT != 0 && channels == 2 {
                        for i in 0..count {
                            converter.input.push(f32::from_le_bytes(chunks[i]));
                            converter.input.push(f32::from_le_bytes(chunks[count + i]));
                        }
                    } else {
                        converter.input.extend(chunks[..count * channels].iter().map(|b| f32::from_le_bytes(*b)));
                    }
                }
            }
        }
        let total_input_frames = converter.input_frames();
        let used = converter.run(command.target_pitch, command.pitch_ramp);
        let used_here = used.min(total_input_frames);

        let deinterleaved = options & DEINTERLEAVED_OUTPUT != 0 && channels == 2;
        let ready = converter.output.len() / channels;
        let flush = command.id.options & FLUSH != 0;
        let mut give = if ready >= chunk { chunk } else if flush { ready } else { 0 };
        // Room: a deinterleaved output has its second channel at `chunk`.
        let room = output_length as usize / 4;
        give = give.min(if deinterleaved { room.saturating_sub(chunk).min(chunk) } else { room / channels });
        // SAFETY: inside the title's output buffer of `output_length` bytes
        // (checked against `room` above), written as bytes: it need not be
        // aligned.
        let write = |at: usize, v: f32| unsafe { output.add(at * 4).cast::<[u8; 4]>().write_unaligned(v.to_le_bytes()) };
        let samples = give * channels;
        let values = converter.output.range(..samples).enumerate();
        if deinterleaved {
            values.for_each(|(i, &v)| write(i / 2 + (i % 2) * chunk, v));
        } else {
            values.for_each(|(i, &v)| write(i, v));
        }
        converter.output.drain(..samples);
        let left = converter.output.len() / channels;
        result.frames = give as u32;
        result.output_length = match (give, deinterleaved) {
            (0, _) => 0,
            (_, true) => ((chunk + give) * 4) as u32,
            _ => (give * channels * 4) as u32,
        };
        result.pitch = converter.pitch;
        result.state = (u32::from(give > 0) * OUTPUT_READY)
            | if left >= chunk { MORE_OUTPUT_AVAILABLE } else { NEED_MORE_INPUT };
        // As u16s: converted frames kept, input frames converted by this
        // command, an internal value, input frames kept unconverted.
        let kept = converter.input_frames() as u64;
        result.state_data = (left as u64).min(0xffff) | (used_here as u64).min(0xffff) << 16 | kept.min(0xffff) << 48;
    }
}

/// `XApuStateOptions`.
const OUTPUT_READY: u32 = 1;
const NEED_MORE_INPUT: u32 = 2;
const MORE_OUTPUT_AVAILABLE: u32 = 4;

/// The pitches the converter takes (1/8 to 8/1).
const PITCHES: std::ops::RangeInclusive<f32> = 0.125..=8.0;

/// A stream's sample-rate converter: `pitch` input frames per output frame,
/// read between neighbouring input frames (linear), the pitch moving toward
/// each command's target by its ramp rate per output frame.
struct Converter {
    channels: usize,
    start_pitch: f32,
    pitch: f32,
    /// Input frames not used up yet (interleaved, starting at `input_head`),
    /// and where in them the next output frame is read.
    input: Vec<f32>,
    input_head: usize,
    pos: f64,
    /// Converted frames not given out yet (interleaved).
    output: VecDeque<f32>,
}

impl Converter {
    fn new(channels: usize, start_pitch: f32) -> Converter {
        let start_pitch = if start_pitch.is_finite() { start_pitch.clamp(*PITCHES.start(), *PITCHES.end()) } else { 1.0 };
        Converter {
            channels,
            start_pitch,
            pitch: start_pitch,
            input: Vec::new(),
            input_head: 0,
            pos: 0.0,
            output: VecDeque::new(),
        }
    }

    fn reset(&mut self) {
        self.pitch = self.start_pitch;
        self.input.clear();
        self.input_head = 0;
        self.pos = 0.0;
        self.output.clear();
    }

    fn input_frames(&self) -> usize {
        (self.input.len() - self.input_head) / self.channels
    }

    /// Converts as far as the input reaches (an output frame needs the
    /// input frame after its position); the input frames used up.
    // shortcut: linear interpolation, not the hardware's filter.
    fn run(&mut self, target: f32, ramp: f32) -> usize {
        let channels = self.channels;
        let active = &self.input[self.input_head..];
        let frames = active.len() / channels;
        let target = if target.is_finite() { target.clamp(*PITCHES.start(), *PITCHES.end()) } else { self.pitch };
        let ramp = ramp.abs();
        while (self.pos as usize) + 1 < frames {
            let i = self.pos as usize;
            let t = (self.pos - i as f64) as f32;
            for c in 0..channels {
                let (a, b) = (active[i * channels + c], active[(i + 1) * channels + c]);
                self.output.push_back(a + (b - a) * t);
            }
            self.pos += f64::from(self.pitch);
            // No ramp: straight to the target.
            self.pitch = if ramp == 0.0 {
                target
            } else if self.pitch < target {
                (self.pitch + ramp).min(target)
            } else {
                (self.pitch - ramp).max(target)
            };
        }
        let used = (self.pos as usize).min(frames);
        self.input_head += used * channels;
        self.pos -= used as f64;
        self.compact_input();
        used
    }

    /// Reclaims consumed prefix without shifting on every command: clears
    /// immediately when empty, or compacts once at least half of `input` has
    /// been consumed.
    fn compact_input(&mut self) {
        if self.input_head == 0 {
            return;
        }
        let remaining = self.input.len() - self.input_head;
        if remaining == 0 {
            self.input.clear();
            self.input_head = 0;
        } else if self.input_head * 2 >= self.input.len() {
            self.input.copy_within(self.input_head.., 0);
            self.input.truncate(remaining);
            self.input_head = 0;
        }
    }
}

/// `LARP_VOICE_LOG=<ms>`: every `ms`, a line per active stream with the
/// frames decoded for it since it was activated (`None`: deactivated).
#[cfg(feature = "diagnostics")]
fn opus_log(connection: *const Connection, stream: usize, frames: Option<u32>) {
    use std::collections::BTreeMap;
    use std::time::Instant;
    type Log = (Option<Instant>, BTreeMap<(usize, usize), u64>);
    static LOG: Mutex<Log> = Mutex::new((None, BTreeMap::new()));
    let Some(ms) = super::audio::voice_log_ms() else {
        return;
    };
    let mut log = LOG.lock().unwrap_or_else(|e| e.into_inner());
    let key = (connection as usize, stream);
    let Some(frames) = frames else {
        log.1.remove(&key);
        return;
    };
    *log.1.entry(key).or_default() += u64::from(frames);
    if log.0.is_some_and(|t| t.elapsed().as_millis() < ms) {
        return;
    }
    log.0 = Some(Instant::now());
    for (&(connection, stream), &frames) in &log.1 {
        tracing::info!(
            connection = format_args!("{connection:#x}"),
            stream,
            frames,
            "Opus stream position"
        );
    }
}

/// Decodes one Opus packet into `pcm`, returning the requested frame slice
/// (`first_frame..`, at most `max_frames` frames), or `None` on a bad packet.
fn decode_into_scratch<'a>(
    decoder: &mut OpusDecoder,
    packet: &[u8],
    pcm: &'a mut Vec<f32>,
    first_frame: u32,
    max_frames: usize,
) -> Option<&'a [f32]> {
    let channels = decoder.channels();
    let needed = MAX_FRAMES * channels;
    if pcm.len() < needed {
        pcm.resize(needed, 0.0);
    }
    let decoded = decoder.decode(packet, MAX_FRAMES, &mut pcm[..needed]).ok()?;
    let first = (first_frame as usize).min(decoded);
    let count = (decoded - first).min(max_frames);
    Some(&pcm[first * channels..(first + count) * channels])
}

/// Decodes one packet into the command's output buffer, keeping the frames
/// from `first_frame` on, at most `frame_count` of them.
fn process(
    decoder: &mut OpusDecoder,
    pcm: &mut Vec<f32>,
    options: u32,
    command: &Process,
    result: &mut ApuResult,
) {
    let channels = decoder.channels();
    let (input, input_length) = (command.input, command.input_length);
    let (output, output_length) = (command.output, command.output_length);
    result.input = input;
    result.input_length = input_length;
    result.output = output;
    if input.is_null() || output.is_null() || input_length == 0 {
        result.error = E_INVALIDARG;
        return;
    }
    // SAFETY: the title's packet in its connection memory.
    let packet = unsafe { std::slice::from_raw_parts(input, input_length as usize) };
    let max_frames = (command.frame_count as usize).min(output_length as usize / (4 * channels));
    let Some(kept) = decode_into_scratch(decoder, packet, pcm, command.first_frame, max_frames) else {
        result.error = BAD_PACKET;
        return;
    };
    let frames = kept.len() / channels;
    let bytes = kept.len() * 4;
    if bytes > 0 {
        // SAFETY: `output` is non-null and holds at least `bytes <= output_length` bytes;
        // writing raw bytes avoids requiring 4-byte alignment on the title's `*mut u8`.
        let out = unsafe { std::slice::from_raw_parts_mut(output, bytes) };
        if options & DEINTERLEAVED_OUTPUT != 0 && channels == 2 {
            let (left, right) = out.split_at_mut(frames * 4);
            let (left, _) = left.as_chunks_mut::<4>();
            let (right, _) = right.as_chunks_mut::<4>();
            for (i, frame) in kept.as_chunks::<2>().0.iter().enumerate() {
                left[i] = frame[0].to_le_bytes();
                right[i] = frame[1].to_le_bytes();
            }
        } else {
            for (dst, &sample) in out.as_chunks_mut::<4>().0.iter_mut().zip(kept) {
                *dst = sample.to_le_bytes();
            }
        }
    }
    result.frames = frames as u32;
    result.output_length = bytes as u32;
}

pub extern "system" fn XApuDequeueResult(handle: *mut Connection, out: *mut ApuResult) -> HRESULT {
    if handle.is_null() || out.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: a connection from `XApuConnect`.
    let mut state = lock(unsafe { &*handle });
    let Some(result) = state.results.pop_front() else {
        if state.total_in_flight != 0 {
            super::audio::telemetry::OPUS_PENDING.hit();
        }
        return PENDING_RESULTS;
    };
    let stream = result.id.stream as usize;
    state.queued[stream] -= 1;
    state.dequeued = state.dequeued.wrapping_add(1);
    // SAFETY: the title passes room for one result.
    unsafe { out.write_unaligned(result) };
    S_OK
}

pub extern "system" fn XApuGetResultCount(handle: *mut Connection, total: *mut u32) -> u32 {
    if handle.is_null() {
        return 0;
    }
    // SAFETY: a connection from `XApuConnect`.
    let state = lock(unsafe { &*handle });
    if !total.is_null() {
        // SAFETY: optional out parameter.
        unsafe { total.write(state.dequeued) };
    }
    state.results.len() as u32
}

pub(crate) fn module() -> HleModule {
    HleModule {
        name: "apu",
        dlls: &["xapu.dll"],
        exports: vec![
            hle_export!(XApuConnect),
            hle_export!(XApuDisconnect),
            hle_export!(XApuEnqueueCommand),
            hle_export!(XApuDequeueResult),
            hle_export!(XApuGetResultCount),
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opus_pure::{Application, OpusEncoder};

    fn id(kind: u32, stream: u32) -> CommandId {
        CommandId {
            kind,
            stream,
            sequence: 7,
            options: 0,
            context: 0x1234,
        }
    }

    #[test]
    fn the_converter_follows_its_pitch() {
        // Pitch 1: the input as it is (behind by the one frame it needs).
        let mut c = Converter::new(1, 1.0);
        c.input.extend((0..100).map(|i| i as f32));
        assert_eq!(c.run(1.0, 0.0), 99);
        assert_eq!(c.output.iter().copied().collect::<Vec<_>>(), (0..99).map(|i| i as f32).collect::<Vec<_>>());
        // Pitch 2: every other frame; half as many.
        let mut c = Converter::new(2, 2.0);
        c.input.extend((0..200).flat_map(|i| [i as f32, -(i as f32)]));
        c.run(2.0, 0.0);
        assert_eq!(c.output.len() / 2, 100);
        assert_eq!((c.output[2], c.output[3]), (2.0, -2.0));
        // Pitch 0.5: between frames, twice as many.
        let mut c = Converter::new(1, 0.5);
        c.input.extend([0.0, 1.0, 2.0]);
        c.run(0.5, 0.0);
        assert_eq!(c.output.iter().copied().collect::<Vec<_>>(), [0.0, 0.5, 1.0, 1.5]);
        // A ramp moves the pitch by its rate per output frame, up to the target.
        let mut c = Converter::new(1, 1.0);
        c.input.extend(std::iter::repeat_n(0.0, 50));
        c.run(1.5, 0.01);
        assert!((c.pitch - 1.4).abs() < 0.02 || c.pitch == 1.5, "{}", c.pitch);
        c.input.extend(std::iter::repeat_n(0.0, 500));
        c.run(1.5, 0.01);
        assert_eq!(c.pitch, 1.5);
        // Pitches outside 1/8 to 8 are taken to the nearest.
        assert_eq!(Converter::new(1, 20.0).pitch, 8.0);
    }

    fn connect(process: u32, chunk: u32, options: u32) -> (*mut Connection, *mut u8) {
        let input = ConnectInput { process, streams: 2, commands_per_stream: 4, memory: 0x4_0000, frames_per_output: chunk, options };
        let mut output = ConnectOutput { memory: std::ptr::null_mut(), result_event: std::ptr::null_mut() };
        let mut handle = std::ptr::null_mut();
        assert_eq!(XApuConnect(&input, &mut output, &mut handle), S_OK);
        (handle, output.memory.cast())
    }

    fn run(handle: *mut Connection, command: *const CommandId) -> ApuResult {
        assert_eq!(XApuEnqueueCommand(handle, command, std::ptr::null_mut()), S_OK);
        let mut result = std::mem::MaybeUninit::<ApuResult>::zeroed();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        loop {
            let hr = XApuDequeueResult(handle, result.as_mut_ptr());
            if hr == S_OK {
                break;
            }
            assert_eq!(hr, PENDING_RESULTS);
            assert!(std::time::Instant::now() < deadline, "async Opus result timed out");
            std::thread::yield_now();
        }
        // SAFETY: written above.
        unsafe { result.assume_init() }
    }

    fn activate(stream: u32, channels: u32, pitch: f32) -> Activate {
        Activate {
            id: id(ACTIVATE, stream),
            channels,
            init_length: 0,
            init: std::ptr::null(),
            start_pitch: pitch,
            processing_length: 0,
            processing: std::ptr::null_mut(),
        }
    }

    /// Float PCM converted at pitch 1 comes out in whole outputs of the
    /// connection's size, the rest kept; `Flush` gives out what there is.
    #[test]
    fn pcm_converts_in_whole_outputs() {
        // A converting kind needs an output size; decoding alone has none.
        let bad = ConnectInput { process: CONVERT_PCM, streams: 1, commands_per_stream: 1, memory: 0x1000, frames_per_output: 300, options: 0 };
        let mut out = ConnectOutput { memory: std::ptr::null_mut(), result_event: std::ptr::null_mut() };
        let mut h = std::ptr::null_mut();
        assert_eq!(XApuConnect(&bad, &mut out, &mut h), E_INVALIDARG);

        for deinterleaved in [false, true] {
            let options = if deinterleaved { DEINTERLEAVED_OUTPUT } else { 0 };
            let (handle, base) = connect(CONVERT_PCM, 256, options);
            let start = activate(0, 2, 1.0);
            let error = run(handle, (&raw const start).cast()).error;
            assert_eq!(error, S_OK);
            // 200 stereo frames: left counts up, right down.
            let frames = 200usize;
            let samples: Vec<f32> = (0..frames).flat_map(|i| [i as f32, -(i as f32)]).collect();
            // SAFETY: inside the connection memory.
            unsafe { std::ptr::copy_nonoverlapping(samples.as_ptr().cast::<u8>(), base, samples.len() * 4) };
            let mut command = Process {
                id: id(PROCESS, 0),
                pitch_ramp: 0.0,
                target_pitch: 1.0,
                first_frame: 0,
                frame_count: frames as u32,
                input_length: (samples.len() * 4) as u32,
                input: base,
                output_length: 256 * 2 * 4,
                output: base.wrapping_add(0x1_0000),
            };
            // 199 converted: less than an output, kept.
            let first = run(handle, (&raw const command).cast());
            let (error, given, state, data) = (first.error, first.frames, first.state, first.state_data);
            assert_eq!((error, given, state & NEED_MORE_INPUT), (S_OK, 0, NEED_MORE_INPUT));
            assert_eq!(data & 0xffff, 199, "converted and kept");
            // 399 converted: one output of 256 frames, 143 kept.
            let second = run(handle, (&raw const command).cast());
            let (given, state, data) = (second.frames, second.state, second.state_data);
            assert_eq!((given, state & OUTPUT_READY), (256, OUTPUT_READY));
            assert_eq!(data & 0xffff, 143);
            let frame = |i: usize| {
                // SAFETY: the preceding command initialized the output. Borrow
                // only between commands so the next writer owns the buffer.
                let pcm = unsafe { std::slice::from_raw_parts(base.wrapping_add(0x1_0000).cast::<f32>(), 512) };
                if deinterleaved { (pcm[i], pcm[256 + i]) } else { (pcm[2 * i], pcm[2 * i + 1]) }
            };
            for i in [0, 1, 199, 200, 255] {
                assert_eq!(frame(i), ((i % 200) as f32, -((i % 200) as f32)), "frame {i}");
            }
            // Flush: the 143 kept (and what this command adds) at once.
            command.id.options = FLUSH;
            command.input_length = 0;
            let flushed = run(handle, (&raw const command).cast());
            let (given, bytes) = (flushed.frames, flushed.output_length);
            assert_eq!((given, bytes), (143, 4 * if deinterleaved { 256 + 143 } else { 2 * 143 }));
            assert_eq!(frame(0), (56.0, -56.0));
            assert_eq!(frame(142), (198.0, -198.0));
            assert_eq!(XApuDisconnect(handle), S_OK);
        }
    }

    /// Opus decoded and converted at pitch 2: half the frames, in outputs.
    #[test]
    fn decoded_opus_converts_at_its_pitch() {
        let tone: Vec<f32> = (0..960).map(|i| (i as f32 * 440.0 * std::f32::consts::TAU / 48_000.0).sin() * 0.5).collect();
        let mut encoder = OpusEncoder::new(48_000, 1, Application::Audio).unwrap();
        let mut packet = [0u8; 1500];
        let n = encoder.encode(&tone, 960, &mut packet).unwrap();
        let (handle, base) = connect(DECODE_CONVERT_OPUS, 480, 0);
        let start = activate(1, 1, 2.0);
        let error = run(handle, (&raw const start).cast()).error;
        assert_eq!(error, S_OK);
        // SAFETY: inside the connection memory.
        unsafe { std::ptr::copy_nonoverlapping(packet.as_ptr(), base, n) };
        let command = Process {
            id: id(PROCESS, 1),
            pitch_ramp: 0.0,
            target_pitch: 2.0,
            first_frame: 0,
            frame_count: u32::MAX,
            input_length: n as u32,
            input: base,
            output_length: 480 * 4,
            output: base.wrapping_add(0x1_0000),
        };
        // 960 frames at pitch 2: 480 out, one whole output.
        let result = run(handle, (&raw const command).cast());
        let (error, frames, pitch) = (result.error, result.frames, result.pitch);
        assert_eq!((error, frames, pitch), (S_OK, 480, 2.0));
        assert_eq!(XApuDisconnect(handle), S_OK);
    }

    #[test]
    fn decodes_opus_as_the_title_drives_it() {
        assert_eq!(size_of::<ApuResult>(), 0x50);
        // 256 mono/stereo streams, two commands each, as the title connects.
        let input = ConnectInput {
            process: DECODE_OPUS,
            streams: 256,
            commands_per_stream: 2,
            memory: 0x10_4000,
            frames_per_output: 0,
            options: 1,
        };
        let mut output = ConnectOutput {
            memory: std::ptr::null_mut(),
            result_event: std::ptr::null_mut(),
        };
        let mut handle = std::ptr::null_mut();
        assert_eq!(XApuConnect(&input, &mut output, &mut handle), S_OK);
        let base = output.memory.cast::<u8>();

        let activate = Activate {
            id: id(ACTIVATE, 3),
            channels: 2,
            init_length: 0,
            init: std::ptr::null(),
            start_pitch: 1.0,
            processing_length: 0,
            processing: std::ptr::null_mut(),
        };
        assert_eq!(
            XApuEnqueueCommand(handle, (&raw const activate).cast(), std::ptr::null_mut()),
            S_OK
        );

        // A 20 ms stereo packet of a 440 Hz tone.
        let tone: Vec<f32> = (0..960 * 2)
            .map(|i| ((i / 2) as f32 * 440.0 * std::f32::consts::TAU / 48_000.0).sin() * 0.5)
            .collect();
        let mut encoder = OpusEncoder::new(48_000, 2, Application::Audio).unwrap();
        let mut packet = [0u8; 1500];
        let n = encoder.encode(&tone, 960, &mut packet).unwrap();
        // SAFETY: inside the connection memory.
        unsafe { std::ptr::copy_nonoverlapping(packet.as_ptr(), base, n) };
        let process = Process {
            id: id(PROCESS, 3),
            pitch_ramp: 0.0,
            target_pitch: 1.0,
            first_frame: 0,
            frame_count: 960,
            input_length: n as u32,
            input: base,
            output_length: 0xf00 * 2,
            output: base.wrapping_add(0x14000),
        };
        let mut total = 0;
        assert_eq!(
            XApuEnqueueCommand(handle, (&raw const process).cast(), &mut total),
            S_OK
        );
        assert_eq!(total, 2);
        // Two results queued for stream 3: its queue is full.
        assert_eq!(
            XApuEnqueueCommand(handle, (&raw const process).cast(), &mut total),
            QUEUE_FULL
        );
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while XApuGetResultCount(handle, std::ptr::null_mut()) < 2 {
            assert!(std::time::Instant::now() < deadline, "timed out waiting for async APU results");
            std::thread::yield_now();
        }
        assert_eq!(XApuGetResultCount(handle, std::ptr::null_mut()), 2);

        let mut result = std::mem::MaybeUninit::<ApuResult>::zeroed();
        assert_eq!(XApuDequeueResult(handle, result.as_mut_ptr()), S_OK);
        // SAFETY: written above.
        let first = unsafe { result.assume_init() };
        let (kind, error, context) = (first.id.kind, first.error, first.id.context);
        assert_eq!((kind, error, context), (ACTIVATE, S_OK, 0x1234));
        assert_eq!(XApuDequeueResult(handle, result.as_mut_ptr()), S_OK);
        // SAFETY: written above.
        let decoded = unsafe { result.assume_init() };
        let (kind, error, frames, length) = (
            decoded.id.kind,
            decoded.error,
            decoded.frames,
            decoded.output_length,
        );
        assert_eq!((kind, error, frames, length), (PROCESS, S_OK, 960, 960 * 8));
        // SAFETY: the decoder wrote 960 stereo frames there.
        let pcm =
            unsafe { std::slice::from_raw_parts(base.wrapping_add(0x14000).cast::<f32>(), 1920) };
        let energy: f32 = pcm.iter().map(|s| s * s).sum::<f32>() / 1920.0;
        assert!(energy > 0.01, "decoded a tone, energy {energy}");
        assert_eq!(
            XApuDequeueResult(handle, result.as_mut_ptr()),
            PENDING_RESULTS
        );
        let mut dequeued = 0;
        assert_eq!(XApuGetResultCount(handle, &mut dequeued), 0);
        assert_eq!(dequeued, 2);

        // A process on a stream that was never activated fails in its result.
        let mut stray = process;
        stray.id.stream = 4;
        assert_eq!(
            XApuEnqueueCommand(handle, (&raw const stray).cast(), &mut total),
            S_OK
        );
        assert_eq!(XApuDequeueResult(handle, result.as_mut_ptr()), S_OK);
        // SAFETY: written above.
        let error = unsafe { result.assume_init() }.error;
        assert_eq!(error, INVALID_STREAM);
        assert_eq!(XApuDisconnect(handle), S_OK);
    }

    #[test]
    fn decodes_into_unaligned_output_interleaved_and_deinterleaved() {
        let tone: Vec<f32> = (0..960 * 2)
            .map(|i| {
                let phase = (i / 2) as f32 * std::f32::consts::TAU / 48_000.0;
                if i % 2 == 0 {
                    (phase * 440.0).sin() * 0.5
                } else {
                    (phase * 880.0).sin() * 0.25
                }
            })
            .collect();
        let mut encoder = OpusEncoder::new(48_000, 2, Application::Audio).unwrap();
        let mut packet = [0u8; 1500];
        let n = encoder.encode(&tone, 960, &mut packet).unwrap();

        for (options, deinterleaved) in [(0u32, false), (DEINTERLEAVED_OUTPUT, true)] {
            let input = ConnectInput {
                process: DECODE_OPUS,
                streams: 4,
                commands_per_stream: 4,
                memory: 0x4_0000,
                frames_per_output: 0,
                options,
            };
            let mut output = ConnectOutput {
                memory: std::ptr::null_mut(),
                result_event: std::ptr::null_mut(),
            };
            let mut handle = std::ptr::null_mut();
            assert_eq!(XApuConnect(&input, &mut output, &mut handle), S_OK);
            let base = output.memory.cast::<u8>();

            // Invalid channel counts fail cleanly without activating the stream.
            for bad_channels in [0u32, 3, u32::MAX] {
                let bad = Activate {
                    id: id(ACTIVATE, 0),
                    channels: bad_channels,
                    init_length: 0,
                    init: std::ptr::null(),
                    start_pitch: 1.0,
                    processing_length: 0,
                    processing: std::ptr::null_mut(),
                };
                assert_eq!(
                    XApuEnqueueCommand(handle, (&raw const bad).cast(), std::ptr::null_mut()),
                    S_OK
                );
                let mut res = std::mem::MaybeUninit::<ApuResult>::zeroed();
                assert_eq!(XApuDequeueResult(handle, res.as_mut_ptr()), S_OK);
                // SAFETY: written by `XApuDequeueResult`.
                let err = unsafe { res.assume_init() }.error;
                assert_eq!(err, E_INVALIDARG, "channels={bad_channels}");
            }

            // Activate two identical stereo decoders so aligned and unaligned outputs match bit-for-bit.
            for stream in [0u32, 1] {
                let activate = Activate {
                    id: id(ACTIVATE, stream),
                    channels: 2,
                    init_length: 0,
                    init: std::ptr::null(),
                    start_pitch: 1.0,
                    processing_length: 0,
                    processing: std::ptr::null_mut(),
                };
                assert_eq!(
                    XApuEnqueueCommand(handle, (&raw const activate).cast(), std::ptr::null_mut()),
                    S_OK
                );
                let mut res = std::mem::MaybeUninit::<ApuResult>::zeroed();
                assert_eq!(XApuDequeueResult(handle, res.as_mut_ptr()), S_OK);
                // SAFETY: written by `XApuDequeueResult`.
                let err = unsafe { res.assume_init() }.error;
                assert_eq!(err, S_OK);
            }

            // SAFETY: inside the connection memory.
            unsafe { std::ptr::copy_nonoverlapping(packet.as_ptr(), base, n) };
            let aligned_out = base.wrapping_add(0x10000);
            let unaligned_out = base.wrapping_add(0x20001); // 1 mod 4: misaligned for f32

            for (stream, out_ptr, frame_count) in [
                (0u32, aligned_out, 960u32),
                (1u32, unaligned_out, 960u32),
                (1u32, base.wrapping_add(0x30003), 0u32), // zero frames at misaligned ptr
            ] {
                let proc_cmd = Process {
                    id: id(PROCESS, stream),
                    pitch_ramp: 0.0,
                    target_pitch: 1.0,
                    first_frame: 0,
                    frame_count,
                    input_length: n as u32,
                    input: base,
                    output_length: 960 * 8,
                    output: out_ptr,
                };
                let decoded = run(handle, (&raw const proc_cmd).cast());
                let (err, frames, len) = (decoded.error, decoded.frames, decoded.output_length);
                assert_eq!((err, frames, len), (S_OK, frame_count, frame_count * 8));
            }

            // SAFETY: both output regions are inside connection memory and hold 960 * 8 bytes.
            let (aligned_bytes, unaligned_bytes) = unsafe {
                (
                    std::slice::from_raw_parts(aligned_out, 960 * 8),
                    std::slice::from_raw_parts(unaligned_out, 960 * 8),
                )
            };
            assert_eq!(
                unaligned_bytes, aligned_bytes,
                "unaligned output must match aligned output (deinterleaved={deinterleaved})"
            );
            let samples: Vec<f32> = unaligned_bytes
                .as_chunks::<4>()
                .0
                .iter()
                .map(|c| f32::from_le_bytes(*c))
                .collect();
            let energy: f32 = samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32;
            assert!(
                energy > 0.01,
                "expected decoded tone (deinterleaved={deinterleaved}), energy={energy}"
            );
            assert_eq!(XApuDisconnect(handle), S_OK);
        }
    }

    #[test]
    fn converter_compacts_input_lazily_and_reuses_capacity() {
        let mut conv = Converter::new(2, 1.0);
        for f in 0..8 {
            conv.input.push(f as f32);
            conv.input.push(-(f as f32));
        }
        let cap_before = conv.input.capacity();
        // Advance halfway: input_head < len / 2 until consumed >= len / 2.
        let used = conv.run(1.0, 0.0);
        assert_eq!(used, 7);
        assert_eq!(conv.input_head, 0, ">= half consumed should trigger compaction");
        assert_eq!(conv.input_frames(), 1);
        assert_eq!(&conv.input, &[7.0, -7.0]);
        assert_eq!(conv.input.capacity(), cap_before);

        // Append lots so remaining keeps input_head < half, then check output consistency.
        for f in 8..20 {
            conv.input.push(f as f32);
            conv.input.push(-(f as f32));
        }
        conv.input_head = 0;
        // Consume only 2 of 13 frames by temporarily checking compact_input threshold directly.
        conv.input_head = 4; // 4 < 26 / 2
        conv.compact_input();
        assert_eq!(conv.input_head, 4, "prefix under half stays unshifted");
        assert_eq!(conv.input_frames(), 11);

        conv.reset();
        assert_eq!(conv.input_head, 0);
        assert_eq!(conv.input_frames(), 0);
        assert!(conv.output.is_empty());
    }

    #[test]
    fn decode_into_scratch_reuses_buffer_without_shrinking() {
        let tone: Vec<f32> = (0..960)
            .map(|i| (i as f32 * 440.0 * std::f32::consts::TAU / 48_000.0).sin() * 0.5)
            .collect();
        let mut encoder = OpusEncoder::new(48_000, 1, Application::Audio).unwrap();
        let mut packet = [0u8; 1500];
        let n = encoder.encode(&tone, 960, &mut packet).unwrap();

        let mut decoder = OpusDecoder::new(48_000, 1).unwrap();
        let mut scratch = Vec::new();
        let first_len = decode_into_scratch(&mut decoder, &packet[..n], &mut scratch, 0, 960)
            .expect("first decode")
            .len();
        assert_eq!(first_len, 960);
        let cap = scratch.capacity();
        let ptr = scratch.as_ptr();
        assert!(cap >= MAX_FRAMES);

        let second = decode_into_scratch(&mut decoder, &packet[..n], &mut scratch, 10, 100)
            .expect("second decode");
        assert_eq!(second.len(), 100);
        assert_eq!(scratch.capacity(), cap);
        assert_eq!(scratch.as_ptr(), ptr, "scratch buffer should be reused in place");
    }

    fn encode_opus_sequence(channels: usize, count: usize, freq_offset: f32) -> Vec<Vec<u8>> {
        let mut encoder = OpusEncoder::new(48_000, channels, Application::Audio).unwrap();
        let mut out = Vec::with_capacity(count);
        let mut buf = [0u8; 1500];
        let frames = 960usize;
        for p in 0..count {
            let mut pcm = Vec::with_capacity(frames * channels);
            for i in 0..frames {
                let sample_idx = (p * frames + i) as f32;
                let t = sample_idx * std::f32::consts::TAU / 48_000.0;
                let freq = 220.0 + freq_offset + (p as f32) * 35.0;
                let left = (t * freq).sin() * 0.45 + (t * (freq * 1.5)).cos() * 0.2;
                pcm.push(left);
                if channels == 2 {
                    let right = (t * (freq * 1.25)).cos() * 0.4 - (t * (freq * 0.5)).sin() * 0.25;
                    pcm.push(right);
                }
            }
            let n = encoder.encode(&pcm, frames, &mut buf).unwrap();
            out.push(buf[..n].to_vec());
        }
        out
    }

    fn assert_pcm_bit_exact(got: &[f32], expected: &[f32], label: &str) {
        assert_eq!(got.len(), expected.len(), "{label}: sample count mismatch");
        for (i, (&a, &b)) in got.iter().zip(expected.iter()).enumerate() {
            assert_eq!(
                a.to_bits(),
                b.to_bits(),
                "{label} sample {i}: got {a} ({:#010x}) != expected {b} ({:#010x})",
                a.to_bits(),
                b.to_bits()
            );
        }
    }

    #[test]
    fn opus_cache_mb_env_parsing_and_clamping() {
        assert_eq!(parse_opus_cache_mb(None), 128);
        assert_eq!(parse_opus_cache_mb(Some("")), 128);
        assert_eq!(parse_opus_cache_mb(Some("invalid")), 128);
        assert_eq!(parse_opus_cache_mb(Some("0")), 4);
        assert_eq!(parse_opus_cache_mb(Some("3")), 4);
        assert_eq!(parse_opus_cache_mb(Some("4")), 4);
        assert_eq!(parse_opus_cache_mb(Some(" 64 ")), 64);
        assert_eq!(parse_opus_cache_mb(Some("1024")), 1024);
        assert_eq!(parse_opus_cache_mb(Some("4096")), 1024);
    }

    #[test]
    fn opus_cache_repeated_sequence_bit_exact_across_max_skip() {
        let channels = 2usize;
        let packets = encode_opus_sequence(channels, 14, 0.0);
        let cache = Mutex::new(OpusPcmCache::new(16 * 1024 * 1024));

        let mut cached = OpusDecoder::new(48_000, channels).unwrap();
        let mut uncached = OpusDecoder::new(48_000, channels).unwrap();
        let mut pcm_c = vec![0.0f32; MAX_FRAMES * channels];
        let mut pcm_u = vec![0.0f32; MAX_FRAMES * channels];

        // Pass 1: cold cache warms all 14 packets and matches uncached bit-for-bit.
        for (idx, pkt) in packets.iter().enumerate() {
            let fc = cached.decode_with_cache(pkt, MAX_FRAMES, &mut pcm_c, &cache).unwrap();
            let fu = uncached.decode_uncached(pkt, MAX_FRAMES, &mut pcm_u).unwrap();
            assert_eq!(fc, fu, "pass 1 packet {idx} frame count");
            assert_pcm_bit_exact(
                &pcm_c[..fc * channels],
                &pcm_u[..fu * channels],
                &format!("pass 1 packet {idx}"),
            );
        }
        assert_eq!(cached.inner.live_decodes, 14);
        assert_eq!(cached.inner.replayed_packets, 0);
        {
            let guard = cache.lock().unwrap();
            assert_eq!(guard.entries.len(), 14);
            assert_eq!(guard.misses, 14);
            assert_eq!(guard.hits, 0);
        }

        // Pass 2: fresh decoders hit packets 0..8, hit MAX_SKIP at packet 8 (replaying 8),
        // then hit packets 9..14 with 100% bit-exact parity.
        let mut cached2 = OpusDecoder::new(48_000, channels).unwrap();
        let mut uncached2 = OpusDecoder::new(48_000, channels).unwrap();
        for (idx, pkt) in packets.iter().enumerate() {
            let fc = cached2.decode_with_cache(pkt, MAX_FRAMES, &mut pcm_c, &cache).unwrap();
            let fu = uncached2.decode_uncached(pkt, MAX_FRAMES, &mut pcm_u).unwrap();
            assert_eq!(fc, fu, "pass 2 packet {idx} frame count");
            assert_pcm_bit_exact(
                &pcm_c[..fc * channels],
                &pcm_u[..fu * channels],
                &format!("pass 2 packet {idx}"),
            );
            if idx < OPUS_CACHE_MAX_SKIP {
                assert_eq!(cached2.inner.live_decodes, 0, "packet {idx} should hit cache");
                assert_eq!(cached2.inner.skipped_packets.len(), idx + 1);
            } else if idx == OPUS_CACHE_MAX_SKIP {
                assert_eq!(cached2.inner.replayed_packets, OPUS_CACHE_MAX_SKIP as u64);
                assert_eq!(cached2.inner.live_decodes, 1);
                assert!(cached2.inner.skipped_packets.is_empty());
            } else {
                assert_eq!(cached2.inner.live_decodes, 1, "packet {idx} should hit cache after MAX_SKIP replay");
                assert_eq!(cached2.inner.skipped_packets.len(), idx - OPUS_CACHE_MAX_SKIP);
            }
        }
        let guard = cache.lock().unwrap();
        assert_eq!(guard.hits, 13);
        assert_eq!(guard.entries.len(), 14, "MAX_SKIP refresh should not duplicate entries");
    }

    #[test]
    fn opus_cache_mid_stream_divergence_replays_skipped_bit_exact() {
        let channels = 2usize;
        let seq_a = encode_opus_sequence(channels, 7, 0.0);
        let seq_b = encode_opus_sequence(channels, 7, 310.0);
        let cache = Mutex::new(OpusPcmCache::new(16 * 1024 * 1024));

        let mut pcm_c = vec![0.0f32; MAX_FRAMES * channels];
        let mut pcm_u = vec![0.0f32; MAX_FRAMES * channels];

        // Warm cache with seq_a.
        let mut warmer = OpusDecoder::new(48_000, channels).unwrap();
        for pkt in &seq_a {
            warmer.decode_with_cache(pkt, MAX_FRAMES, &mut pcm_c, &cache).unwrap();
        }

        // Hit 0..4 from seq_a, then diverge on packets 4..7 from seq_b.
        let mut cached = OpusDecoder::new(48_000, channels).unwrap();
        let mut uncached = OpusDecoder::new(48_000, channels).unwrap();
        for idx in 0..4 {
            let fc = cached.decode_with_cache(&seq_a[idx], MAX_FRAMES, &mut pcm_c, &cache).unwrap();
            let fu = uncached.decode_uncached(&seq_a[idx], MAX_FRAMES, &mut pcm_u).unwrap();
            assert_pcm_bit_exact(
                &pcm_c[..fc * channels],
                &pcm_u[..fu * channels],
                &format!("shared prefix packet {idx}"),
            );
        }
        assert_eq!(cached.inner.live_decodes, 0);
        assert_eq!(cached.inner.skipped_packets.len(), 4);

        for idx in 4..7 {
            let fc = cached.decode_with_cache(&seq_b[idx], MAX_FRAMES, &mut pcm_c, &cache).unwrap();
            let fu = uncached.decode_uncached(&seq_b[idx], MAX_FRAMES, &mut pcm_u).unwrap();
            assert_eq!(fc, fu, "diverged packet {idx} frame count");
            assert_pcm_bit_exact(
                &pcm_c[..fc * channels],
                &pcm_u[..fu * channels],
                &format!("diverged packet {idx}"),
            );
        }
        assert_eq!(cached.inner.replayed_packets, 4, "divergence must replay exactly 4 skipped packets");
        assert_eq!(cached.inner.live_decodes, 3);
        assert!(cached.inner.skipped_packets.is_empty());
    }

    #[test]
    fn opus_cache_reset_clears_skipped_and_restarts_cleanly() {
        let channels = 1usize;
        let packets = encode_opus_sequence(channels, 6, 40.0);
        let cache = Mutex::new(OpusPcmCache::new(8 * 1024 * 1024));
        let mut pcm_c = vec![0.0f32; MAX_FRAMES * channels];
        let mut pcm_u = vec![0.0f32; MAX_FRAMES * channels];

        let mut warmer = OpusDecoder::new(48_000, channels).unwrap();
        for pkt in &packets {
            warmer.decode_with_cache(pkt, MAX_FRAMES, &mut pcm_c, &cache).unwrap();
        }

        let mut cached = OpusDecoder::new(48_000, channels).unwrap();
        let mut uncached = OpusDecoder::new(48_000, channels).unwrap();
        for pkt in &packets[..4] {
            cached.decode_with_cache(pkt, MAX_FRAMES, &mut pcm_c, &cache).unwrap();
            uncached.decode_uncached(pkt, MAX_FRAMES, &mut pcm_u).unwrap();
        }
        assert_eq!(cached.inner.skipped_packets.len(), 4);
        assert_eq!(cached.inner.live_decodes, 0);

        // Reset clears skipped packets immediately without replaying.
        cached.reset_state().unwrap();
        uncached.reset_state().unwrap();
        assert!(cached.inner.skipped_packets.is_empty());
        assert_eq!(cached.inner.replayed_packets, 0);
        assert_eq!(cached.inner.live_decodes, 0);
        assert_eq!(cached.inner.chain_hash, Some(OPUS_CHAIN_SEED));

        for (idx, pkt) in packets.iter().enumerate() {
            let fc = cached.decode_with_cache(pkt, MAX_FRAMES, &mut pcm_c, &cache).unwrap();
            let fu = uncached.decode_uncached(pkt, MAX_FRAMES, &mut pcm_u).unwrap();
            assert_pcm_bit_exact(
                &pcm_c[..fc * channels],
                &pcm_u[..fu * channels],
                &format!("post-reset packet {idx}"),
            );
        }
        assert_eq!(cached.inner.live_decodes, 0, "post-reset sequence should hit cache");
        assert_eq!(cached.inner.replayed_packets, 0);
    }

    #[test]
    fn opus_cache_plc_and_errors_never_cached_and_flush_replay() {
        let channels = 1usize;
        let packets = encode_opus_sequence(channels, 6, 85.0);
        let cache = Mutex::new(OpusPcmCache::new(8 * 1024 * 1024));
        let mut pcm_c = vec![0.0f32; MAX_FRAMES * channels];
        let mut pcm_u = vec![0.0f32; MAX_FRAMES * channels];

        let mut warmer = OpusDecoder::new(48_000, channels).unwrap();
        for pkt in &packets {
            warmer.decode_with_cache(pkt, MAX_FRAMES, &mut pcm_c, &cache).unwrap();
        }
        let cached_count_before = cache.lock().unwrap().entries.len();
        assert_eq!(cached_count_before, 6);

        let mut cached = OpusDecoder::new(48_000, channels).unwrap();
        let mut uncached = OpusDecoder::new(48_000, channels).unwrap();
        for pkt in &packets[..3] {
            cached.decode_with_cache(pkt, MAX_FRAMES, &mut pcm_c, &cache).unwrap();
            uncached.decode_uncached(pkt, MAX_FRAMES, &mut pcm_u).unwrap();
        }
        assert_eq!(cached.inner.skipped_packets.len(), 3);
        assert_eq!(cached.inner.live_decodes, 0);

        // Empty PLC packet must flush the 3 skipped packets, decode live, and never cache.
        let fc = cached.decode_with_cache(&[], 960, &mut pcm_c, &cache).unwrap();
        let fu = uncached.decode_uncached(&[], 960, &mut pcm_u).unwrap();
        assert_eq!(fc, fu);
        assert_pcm_bit_exact(&pcm_c[..fc * channels], &pcm_u[..fu * channels], "PLC packet");
        assert_eq!(cached.inner.replayed_packets, 3);
        assert_eq!(cached.inner.live_decodes, 1);
        assert!(cached.inner.skipped_packets.is_empty());
        assert_eq!(cached.inner.chain_hash, None);
        assert_eq!(cache.lock().unwrap().entries.len(), cached_count_before);

        // Packets following PLC decode live so they never collide with non-PLC chains.
        for (idx, pkt) in packets[3..].iter().enumerate() {
            let fc = cached.decode_with_cache(pkt, MAX_FRAMES, &mut pcm_c, &cache).unwrap();
            let fu = uncached.decode_uncached(pkt, MAX_FRAMES, &mut pcm_u).unwrap();
            assert_pcm_bit_exact(
                &pcm_c[..fc * channels],
                &pcm_u[..fu * channels],
                &format!("post-PLC packet {idx}"),
            );
        }
        assert_eq!(cache.lock().unwrap().entries.len(), cached_count_before);

        // Reset restores caching, and a malformed packet returns Err without caching.
        cached.reset_state().unwrap();
        assert_eq!(cached.inner.chain_hash, Some(OPUS_CHAIN_SEED));
        let bad_packet = [0x03u8, 0x00u8]; // RFC 6716 code 3 with 0 frames => invalid packet
        assert!(cached.decode_with_cache(&bad_packet, MAX_FRAMES, &mut pcm_c, &cache).is_err());
        assert_eq!(cached.inner.chain_hash, None);
        assert_eq!(cache.lock().unwrap().entries.len(), cached_count_before);
    }

    #[test]
    fn opus_cache_evicts_oldest_within_memory_cap() {
        let channels = 1usize;
        let packets = encode_opus_sequence(channels, 6, 150.0);
        // Each 960-frame mono entry is ~3840 B PCM + packet bytes (~3900 B total).
        // A 10_000 B cap fits 2 entries at a time and forces FIFO eviction on entries 2..6.
        let cap_bytes = 10_000usize;
        let cache = Mutex::new(OpusPcmCache::new(cap_bytes));
        let mut decoder = OpusDecoder::new(48_000, channels).unwrap();
        let mut pcm = vec![0.0f32; MAX_FRAMES * channels];

        for pkt in &packets {
            let frames = decoder.decode_with_cache(pkt, MAX_FRAMES, &mut pcm, &cache).unwrap();
            assert_eq!(frames, 960);
            let guard = cache.lock().unwrap();
            assert!(
                guard.total_bytes <= cap_bytes,
                "cache exceeded cap: {} > {cap_bytes}",
                guard.total_bytes
            );
            assert_eq!(guard.entries.len(), guard.fifo.len());
            let accounted: usize = guard.entries.values().map(|e| e.payload_bytes).sum();
            assert_eq!(accounted, guard.total_bytes);
        }

        let guard = cache.lock().unwrap();
        assert!(guard.evictions >= 4, "expected FIFO evictions, got {}", guard.evictions);
        assert!(guard.entries.len() <= 2);
        // Packet 0 (oldest, prev_chain_hash == OPUS_CHAIN_SEED) must have been evicted.
        let oldest_lookup = OpusCacheLookup {
            sample_rate: 48_000,
            channels,
            prev_chain_hash: OPUS_CHAIN_SEED,
            packet: &packets[0],
        };
        assert!(!guard.entries.contains_key(&oldest_lookup as &dyn OpusCacheKeyView));
        drop(guard);

        // Oversized entry relative to cap is cleanly skipped without panicking.
        let tiny_cache = Mutex::new(OpusPcmCache::new(64));
        let mut decoder2 = OpusDecoder::new(48_000, channels).unwrap();
        assert_eq!(
            decoder2
                .decode_with_cache(&packets[0], MAX_FRAMES, &mut pcm, &tiny_cache)
                .unwrap(),
            960
        );
        let tiny_guard = tiny_cache.lock().unwrap();
        assert_eq!(tiny_guard.total_bytes, 0);
        assert!(tiny_guard.entries.is_empty());
    }
}

/// Sizes and offsets as the console lays them out.
#[cfg(test)]
mod abi {
    use super::*;

    #[test]
    fn layouts_match_the_console() {
        assert_layout!(ConnectInput, 24, {
            process: 0, streams: 4, commands_per_stream: 8, memory: 12, frames_per_output: 16, options: 20,
        });
        assert_layout!(ConnectOutput, 16, { memory: 0, result_event: 8 });
        assert_layout!(CommandId, 24, { kind: 0, stream: 4, sequence: 8, options: 12, context: 16 });
        assert_layout!(Activate, 56, {
            id: 0, channels: 24, init_length: 28, init: 32, start_pitch: 40, processing_length: 44,
            processing: 48,
        });
        assert_layout!(Process, 64, {
            id: 0, pitch_ramp: 24, target_pitch: 28, first_frame: 32, frame_count: 36,
            input_length: 40, input: 44, output_length: 52, output: 56,
        });
        assert_layout!(ApuResult, 80, {
            id: 0, state: 24, state_data: 28, usec: 36, error: 44, frames: 48, output_length: 52,
            output: 56, pitch: 64, input_length: 68, input: 72,
        });
    }
}

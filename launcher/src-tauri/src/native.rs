//! The native version: the game as a Windows program of its own, which `DukkanGamesEngine.exe` makes
//! in the folder `native` beside itself and starts (`apps/larp/src/native.rs`). `DukkanGamesEngine.exe`
//! may exit while that program goes on, so the launcher looks for the program itself.
//!
//! The program is found by where it lies, not by its name alone: it is called `native\tequila.exe`.

use std::{
    fs, io,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use anyhow::{Result, bail, ensure};
use serde::Serialize;

use crate::config::Config;

pub const FOLDER: &str = "native";
/// The game's program, as `DukkanGamesEngine.exe` names it.
pub const PROGRAM: &str = "tequila.exe";
const MAKER: &str = "tequila-native.exe";
const LIBRARY: &str = "tequila_native.dll";
/// What a release brings, from the folder of `DukkanGamesEngine.exe`, with `/`.
pub const SHIPPED: [&str; 3] = [
    "native/tequila_native.dll",
    "native/tequila-native.exe",
    "native/D3D12/D3D12Core.dll",
];

const PACK: &str = "render.pack";
/// What the pack step could not make: names of shaders, nothing of the game itself.
pub const MISSING_LIST: &str = "render.pack.missing.txt";
/// What a native start makes from the game's files. All of it is made again when it is missing.
const MADE: [&str; 7] = [
    PACK,
    "render.pack.from",
    MISSING_LIST,
    "render.pipelines",
    "render.pipelines.from",
    PROGRAM,
    "prepared.txt",
];
/// Where the pack step keeps what it has so far.
const WORK: &str = "making";
/// Held open by the process that goes on making pipelines behind the last game, and the file
/// that asks it to stop (`apps/larp/src/native/prepare.rs`).
const LATER_LOCK: &str = "preparing.lock";
const LATER_STOP: &str = "preparing.stop";
const DONE_FILE: &str = "prepared.txt";
/// Per-pipeline crash-skip list written by `tequila v0.8.1` (`broken.rs`); tolerated cleanly.
pub const BROKEN_LIST: &str = "broken.txt";

/// The room the steps ask for on their disks before they begin (`making.rs`, `prepare.rs`), the one for the programs at
/// every start, and what each wants left over beside it (`SPARE` in `apps/larp/src/native.rs`).
pub const PACK_ROOM: u64 = 3 << 30;
pub const PIPELINE_ROOM: u64 = 3 << 30;
pub const PROGRAMS_ROOM: u64 = 512 << 20;
pub const SPARE: u64 = 4 << 30;

/// The build of the game the native program is made from: the BLAKE3 of its executable (`native/`'s `title::BUILD`).
pub const BUILD: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";

/// What `DukkanGamesEngine.exe` says before the reason native failed to start.
pub const NOT_USED: &str = "native: failed:";
/// So long the game may take to end by itself once its `DukkanGamesEngine.exe` is gone: one second for the engine, eight for the
/// saves (`native/`'s `system::ending`), and some to spare. It is ended only after that.
pub const ENDS_WITHIN: Duration = Duration::from_secs(12);

pub const RUNNING: &str = "DukkanGames Port is still running. Close it first.";

/// The native log's name goes by that of `DukkanGamesEngine.exe`'s own (`<name>-native.log`).
pub const START_LOG: &str = "dukkan.log";

#[allow(dead_code)]
pub fn chosen(_config: &Config) -> bool {
    true
}

/// The folder of the native version beside `exe` (`DukkanGamesEngine.exe`).
pub fn folder(exe: &Path) -> Option<PathBuf> {
    exe.parent().filter(|dir| dir.is_absolute()).map(|dir| dir.join(FOLDER))
}

/// Whether `path` is the game's program of a native folder: `native\tequila.exe` with its maker or library beside it.
fn is_program(path: &Path) -> bool {
    let named = |part: Option<&std::ffi::OsStr>, want: &str| {
        part.and_then(|p| p.to_str()).is_some_and(|p| p.eq_ignore_ascii_case(want))
    };
    let Some(dir) = path.parent() else { return false };
    named(path.file_name(), PROGRAM)
        && named(dir.file_name(), FOLDER)
        && (dir.join(MAKER).is_file() || dir.join(LIBRARY).is_file())
}

/// Whether a program of ours (`native/`'s `system::program`) was made from this build of the game: its section
/// `.pcdata` begins with a mark and the BLAKE3 of the original.
fn is_made_from(program: &Path, build: &str) -> bool {
    use std::io::{Read, Seek, SeekFrom};
    let read = |at: u64, bytes: &mut [u8]| -> io::Result<()> {
        let mut file = fs::File::open(program)?;
        file.seek(SeekFrom::Start(at))?;
        file.read_exact(bytes)
    };
    let hash = || -> Option<String> {
        let mut start = [0; 0x40];
        read(0, &mut start).ok()?;
        let pe = u64::from(u32::from_le_bytes(start[0x3c..].try_into().ok()?));
        let mut header = [0; 24];
        read(pe, &mut header).ok()?;
        if !start.starts_with(b"MZ") || !header.starts_with(b"PE\0\0") {
            return None;
        }
        let word = |at: usize| u16::from_le_bytes([header[at], header[at + 1]]);
        let mut sections = vec![0; usize::from(word(6)) * 40];
        read(pe + 24 + u64::from(word(20)), &mut sections).ok()?;
        let ours = sections.chunks(40).find(|section| section.starts_with(b".pcdata\0"))?;
        let mut kept = [0; 40];
        read(u64::from(u32::from_le_bytes(ours[20..24].try_into().ok()?)), &mut kept).ok()?;
        kept.starts_with(b"HUSTLER2").then(|| kept[8..].iter().map(|byte| format!("{byte:02x}")).collect())
    };
    hash().is_some_and(|hash| hash == build)
}

/// Whether the process is a native game of the build the launcher's offsets are for.
pub fn is_of_known_build(pid: u32) -> bool {
    sys::program(pid).is_some_and(|program| is_made_from(&program, BUILD))
}

/// What `DukkanGamesEngine.exe` was started as, from its command line, when it only prepares something for the native version.
fn is_helper(command_line: &str) -> bool {
    let rest = match command_line.trim_start().strip_prefix('"') {
        Some(quoted) => quoted.split_once('"').map_or("", |(_, rest)| rest),
        None => command_line.trim_start().split_once(char::is_whitespace).map_or("", |(_, rest)| rest),
    };
    rest.trim_start().trim_start_matches('"').starts_with("native-")
}

/// A value the native game's menu keeps in `settings.ini` that the launcher has no row for.
fn kept(config: &Config, key: &str) -> Option<String> {
    let text = fs::read_to_string(config.paths.data_dir.join("7952987A").join("settings.ini")).ok()?;
    text.lines().rev().find_map(|line| {
        let (name, value) = line.split_once('=')?;
        (name.trim() == key).then(|| value.trim().to_owned())
    })
}

/// The variables a native start needs beside those every launch sets, and a log.
pub fn environment(config: &Config, logs: &Path, inherited_log: Option<PathBuf>) -> Vec<(&'static str, String)> {
    let launch = &config.launch;
    let mut set = vec![("LARP_CONSOLE", launch.console.clone())];
    for (name, value) in [
        ("LARP_STREAM_BUDGET_MB", launch.stream_budget),
        ("LARP_CARD_BUDGET_MB", launch.card_budget),
    ] {
        if let Some(value) = value {
            set.push((name, value.to_string()));
        }
    }
    if launch.skip_intro && kept(config, "skip_intro").is_none_or(|v| !v.eq_ignore_ascii_case("all")) {
        set.push(("LARP_SKIP_INTRO", "on".into()));
    }
    if !config.paths.cache_dir.as_os_str().is_empty() {
        let mapped = crate::config::map_cache_dir_for_engine(
            &config.paths.cache_dir,
            crate::config::ENGINE_NATIVE,
        );
        set.push(("LARP_CACHE_DIR", mapped.to_string_lossy().into_owned()));
    }
    let ram = crate::config::host_ram();
    if ram > 0 && ram <= (17 << 30) {
        set.push(("LARP_PC_PREPARE_MEM_GUARD", "1".into()));
    }
    if inherited_log.is_none() {
        set.push(("LARP_LOG_FILE", logs.join(START_LOG).to_string_lossy().into_owned()));
    }
    set
}

/// Validates live Native prerequisites and `<cache-native>` disk headroom before starting Native prep.
pub fn check_prepare_prerequisites(config: &Config) -> Result<crate::hardware::NativeRebarStatus> {
    if crate::process::classic_prep_running() {
        bail!("Classic shader preparation is already running.");
    }
    let probe = crate::hardware::native_rebar_status();
    if probe.status != "ready" || probe.transient_failure {
        bail!(
            "Native engine is not ready (status: {}, reason: {}).",
            probe.status,
            probe.reason
        );
    }
    let cache = crate::config::map_cache_dir_for_engine(
        &config.paths.cache_dir,
        crate::config::ENGINE_NATIVE,
    );
    if let Some(free_bytes) = free(&cache) {
        ensure!(
            free_bytes >= crate::shader_prep::NATIVE_CACHE_MIN_FREE_BYTES,
            "Not enough free disk space in {} for Native shader cache ({} bytes free, need at least {}).",
            cache.display(),
            free_bytes,
            crate::shader_prep::NATIVE_CACHE_MIN_FREE_BYTES
        );
    }
    Ok(probe)
}

/// Builds Native shader-preparation child environment entries from a live ReBAR probe.
pub fn prepare_environment(
    config: &Config,
    probe: &crate::hardware::NativeRebarStatus,
) -> Vec<(&'static str, String)> {
    let mapped = crate::config::map_cache_dir_for_engine(
        &config.paths.cache_dir,
        crate::config::ENGINE_NATIVE,
    );
    let mut env = vec![("LARP_CACHE_DIR", mapped.to_string_lossy().into_owned())];
    if let Some(luid) = probe
        .adapter_luid
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        env.push(("LARP_PC_ADAPTER_LUID", luid.to_owned()));
    }
    let ram = crate::config::host_ram();
    if ram > 0 && ram <= (17 << 30) {
        env.push(("LARP_PC_PREPARE_MEM_GUARD", "1".into()));
    }
    env
}

/// Returns `true` for tolerated `broken.txt` / crash-skipping stdout lines emitted by `tequila v0.8.1` (`broken.rs`).
pub fn is_tolerated_broken_line(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    lower.contains("broken.txt")
        || (lower.contains("broken") && lower.contains("skip"))
        || lower.contains("skipping broken pipeline")
}

/// The native program's log for a start whose own log is `start_log`.
pub fn log_beside(start_log: &Path) -> PathBuf {
    let stem = start_log.file_stem().unwrap_or_default().to_string_lossy();
    start_log.with_file_name(format!("{stem}-native.log"))
}

/// The native logs beside `log`, newest first.
pub fn logs(log: &Path) -> Vec<PathBuf> {
    let (Some(dir), Some(stem)) = (log.parent(), log.file_stem().and_then(|s| s.to_str())) else { return Vec::new() };
    let mut found: Vec<_> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| {
            entry
                .file_name()
                .to_str()
                .and_then(|name| name.strip_suffix(".log")?.strip_prefix(stem))
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('-'))
        })
        .filter_map(|entry| {
            let about = entry.metadata().ok()?;
            Some((about.is_file().then(|| about.modified().ok())??, entry.path()))
        })
        .collect();
    found.sort_by(|a, b| b.cmp(a));
    found.into_iter().map(|(_, path)| path).collect()
}

/// The log a running native game writes: the newest that is one of a game's.
pub fn current_log(log: &Path) -> PathBuf {
    let again = format!("{}-again", log.file_stem().unwrap_or_default().to_string_lossy());
    logs(log)
        .into_iter()
        .find(|path| path == log || path.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with(&again)))
        .unwrap_or_else(|| log.to_owned())
}

/// Before a start: the last log is kept once under another name, so nothing old is taken for the new game's.
pub fn put_logs_away(log: &Path) {
    let stem = log.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let previous = log.with_file_name(format!("{stem}-previous.log"));
    let again = format!("{stem}-again");
    let last = current_log(log);
    if last.is_file() {
        let _ = fs::rename(&last, &previous);
    }
    for path in logs(log) {
        if path == log || path.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with(&again)) {
            let _ = fs::remove_file(path);
        }
    }
}

/// What the launcher shows of the native engine state.
#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct State {
    pub folder: PathBuf,
    /// Files of a release that are not there.
    pub missing: Vec<&'static str>,
    pub running: bool,
    /// Whether the pack is made.
    pub made: bool,
    /// Whether Stage 2 pipelines are marked ready.
    pub ready: bool,
    /// High-level prep stage: `"idle"`, `"stage1"`, `"stage2"`, or `"ready"`.
    pub stage: &'static str,
    /// Locked false in v1.0 so Stage 2 cannot be bypassed before completion.
    pub allow_stage2_play_now: bool,
    /// True if either disk lacks space for remaining native prep.
    pub lacks_room: bool,
    /// Bytes of what native starts made in the folder, and of the pipelines in the cache.
    pub made_bytes: u64,
    pub pipeline_bytes: u64,
    /// Free bytes, and those still to come, on the folder's and the cache's disk.
    pub free_bytes: Option<u64>,
    pub needed_bytes: u64,
    pub cache_free_bytes: Option<u64>,
    pub cache_needed_bytes: u64,
}

impl State {
    /// The free and the needed bytes of a disk that lacks the room for what is still to be made.
    pub fn lacks_room(&self) -> Option<(u64, u64)> {
        [(self.free_bytes, self.needed_bytes), (self.cache_free_bytes, self.cache_needed_bytes)]
            .into_iter()
            .find_map(|(free, needed)| free.filter(|&free| free < needed).map(|free| (free, needed)))
    }
}

pub fn pipelines(cache: &Path) -> PathBuf {
    config_cache(cache).join("pipelines").join("pc")
}

fn config_cache(cache: &Path) -> PathBuf {
    crate::config::resolve_native_cache_dir(cache)
}

/// (Links are not followed: what they lead to is not ours.)
fn size(path: &Path) -> u64 {
    let Ok(about) = fs::symlink_metadata(path) else { return 0 };
    if about.is_dir() {
        fs::read_dir(path).into_iter().flatten().flatten().map(|entry| size(&entry.path())).sum()
    } else {
        about.len()
    }
}

/// What a start made in `folder`, whether there or not.
fn made(folder: &Path) -> Vec<PathBuf> {
    let part = |name: &str| MADE.iter().any(|made| name.starts_with(&format!("{made}."))) && name.ends_with(".part");
    let mut all: Vec<_> = MADE.iter().map(|name| folder.join(name)).collect();
    all.push(folder.join(WORK));
    all.extend(
        fs::read_dir(folder)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|entry| entry.file_name().to_str().is_some_and(part))
            .map(|entry| entry.path()),
    );
    all
}

fn stage2_completed(folder: &Path, cache_pc: &Path) -> bool {
    let prepared_ok = fs::metadata(folder.join(DONE_FILE))
        .is_ok_and(|m| m.is_file() && m.len() > 0);
    let ready_bin_ok = fs::read_dir(cache_pc)
        .into_iter()
        .flatten()
        .flatten()
        .any(|entry| {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            name.starts_with("ready-")
                && name.ends_with(".bin")
                && entry.metadata().is_ok_and(|m| m.is_file() && m.len() > 0)
        });
    let list_ok = fs::metadata(cache_pc.join("pipelines.list"))
        .is_ok_and(|m| m.is_file() && m.len() > 0);
    (prepared_ok || ready_bin_ok) && list_ok
}

pub fn is_ready(config: &Config) -> bool {
    let Ok(st) = state(config) else {
        return false;
    };
    st.missing.is_empty() && st.made && st.ready
}

pub fn state(config: &Config) -> Result<State> {
    let Some(folder) = folder(&config.paths.larp_exe) else {
        bail!("Select the DukkanGames Port engine executable (DukkanGamesEngine.exe)")
    };
    let cache = config_cache(&config.paths.cache_dir);
    let root = &folder.parent().unwrap_or(&folder).to_owned();
    let is_made = folder.join(PACK).is_file() && folder.join(PROGRAM).is_file();
    let cache_pc = pipelines(&cache);
    let pipeline_bytes = if cache.is_absolute() { size(&cache_pc) } else { 0 };
    let completed = is_made && stage2_completed(&folder, &cache_pc);
    let stage = if !is_made {
        "stage1"
    } else if !completed {
        "stage2"
    } else {
        "ready"
    };
    let mut state = State {
        missing: SHIPPED.into_iter().filter(|name| !root.join(name).is_file()).collect(),
        running: running(),
        made: is_made,
        ready: completed,
        stage,
        allow_stage2_play_now: false,
        lacks_room: false,
        made_bytes: made(&folder).iter().map(|path| size(path)).sum(),
        pipeline_bytes,
        free_bytes: free(root),
        needed_bytes: SPARE + if is_made { PROGRAMS_ROOM } else { PACK_ROOM },
        cache_free_bytes: free(&cache),
        cache_needed_bytes: if completed {
            0
        } else {
            SPARE + PIPELINE_ROOM.saturating_sub(pipeline_bytes)
        },
        folder,
    };
    // One disk for both has to hold both, and keeps its room to spare once.
    if root.components().next() == cache.components().next() {
        let both = state.needed_bytes + state.cache_needed_bytes.saturating_sub(SPARE);
        (state.needed_bytes, state.cache_needed_bytes) = (both, both);
    }
    state.lacks_room = state.lacks_room().is_some();
    Ok(state)
}

/// Deletes what native starts made. The files of the release, saves and settings stay. Returns the bytes freed.
pub fn clean(config: &Config) -> Result<u64> {
    clean_unless(config, running())
}

fn clean_unless(config: &Config, running: bool) -> Result<u64> {
    let Some(folder) = folder(&config.paths.larp_exe) else {
        bail!("Select the DukkanGames Port engine executable (DukkanGamesEngine.exe)")
    };
    ensure!(!running, RUNNING);
    stop_later(&folder)?;
    let mut paths = made(&folder);
    if config.paths.cache_dir.is_absolute() {
        paths.push(pipelines(&config.paths.cache_dir));
    }
    let mut freed = 0;
    for path in paths {
        let Ok(about) = fs::symlink_metadata(&path) else { continue };
        let bytes = size(&path);
        let gone = if about.is_dir() { fs::remove_dir_all(&path) } else { fs::remove_file(&path) };
        if let Err(error) = gone {
            bail!("Deleting {}: {error}", path.display());
        }
        freed += bytes;
    }
    Ok(freed)
}

/// Has the process that makes pipelines behind the last game stop, and waits for it: it holds `native\tequila.exe` and the
/// files of the folder.
pub fn stop_later(folder: &Path) -> Result<()> {
    let (lock, stop) = (folder.join(LATER_LOCK), folder.join(LATER_STOP));
    if !in_use(&lock) {
        return Ok(());
    }
    fs::write(&stop, b"")?;
    let began = Instant::now();
    while in_use(&lock) {
        if began.elapsed() > Duration::from_secs(30) {
            let _ = fs::remove_file(&stop);
            bail!("Pipelines are still being made in the background. Try again in a moment.");
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    let _ = fs::remove_file(&stop);
    Ok(())
}

/// Checks whether the `<dataDir>/7952987A/playing` lock file is currently held by a running game
/// (matching `alone.rs`: `ERROR_SHARING_VIOLATION` (32) or `ERROR_ACCESS_DENIED` (5)).
pub fn check_playing_lock(data_dir: &Path) -> Result<()> {
    ensure!(!any_engine_running(), RUNNING);
    let playing_path = data_dir.join("7952987A").join("playing");
    if !playing_path.exists() {
        return Ok(());
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const ACCESS_DENIED: i32 = 5;
        const SHARING_VIOLATION: i32 = 32;
        if let Err(err) = fs::File::options().write(true).share_mode(0).open(&playing_path)
            && matches!(err.raw_os_error(), Some(SHARING_VIOLATION | ACCESS_DENIED))
        {
            bail!(RUNNING);
        }
    }
    Ok(())
}

/// Whether another process has `path` open for itself alone.
fn in_use(path: &Path) -> bool {
    const SHARING_VIOLATION: i32 = 32;
    const ACCESS_DENIED: i32 = 5;
    fs::File::open(path).is_err_and(|e: io::Error| {
        cfg!(windows) && matches!(e.raw_os_error(), Some(SHARING_VIOLATION | ACCESS_DENIED))
    })
}

pub use sys::{Game, classic_running, free, game, helpers_of, is_helper_process, is_native_process, running};

pub fn any_engine_running() -> bool {
    running() || classic_running()
}

#[cfg(windows)]
mod sys {
    use std::{
        ffi::c_void,
        io,
        os::windows::{
            ffi::{OsStrExt, OsStringExt},
            io::{AsRawHandle, FromRawHandle, OwnedHandle},
            process::ExitStatusExt,
        },
        path::{Path, PathBuf},
        process::ExitStatus,
    };

    use super::{PROGRAM, is_helper, is_program};

    const SNAPSHOT_PROCESSES: u32 = 2;
    const TERMINATE: u32 = 0x0001;
    const QUERY_LIMITED: u32 = 0x1000;
    const SYNCHRONIZE: u32 = 0x0010_0000;
    const WAIT_OBJECT_0: u32 = 0;
    const COMMAND_LINE: u32 = 60;

    #[repr(C)]
    struct Entry {
        size: u32,
        usage: u32,
        pid: u32,
        heap: usize,
        module: u32,
        threads: u32,
        parent: u32,
        priority: i32,
        flags: u32,
        name: [u16; 260],
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> isize;
        fn Process32FirstW(snap: isize, entry: *mut Entry) -> i32;
        fn Process32NextW(snap: isize, entry: *mut Entry) -> i32;
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> isize;
        fn QueryFullProcessImageNameW(process: *mut c_void, flags: u32, name: *mut u16, size: *mut u32) -> i32;
        fn TerminateProcess(process: *mut c_void, code: u32) -> i32;
        fn GetExitCodeProcess(process: *mut c_void, code: *mut u32) -> i32;
        fn WaitForSingleObject(handle: *mut c_void, milliseconds: u32) -> u32;
        fn GetDiskFreeSpaceExW(folder: *const u16, available: *mut u64, total: *mut u64, free: *mut u64) -> i32;
    }

    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn NtQueryInformationProcess(process: *mut c_void, class: u32, to: *mut c_void, size: u32, used: *mut u32) -> i32;
    }

    fn processes() -> Vec<(u32, u32)> {
        unsafe {
            let snap = CreateToolhelp32Snapshot(SNAPSHOT_PROCESSES, 0);
            if snap == 0 || snap == -1 {
                return Vec::new();
            }
            let _owned = OwnedHandle::from_raw_handle(snap as *mut c_void);
            let mut entry: Entry = std::mem::zeroed();
            entry.size = size_of::<Entry>() as u32;
            let mut found = Vec::new();
            let mut more = Process32FirstW(snap, &mut entry);
            while more != 0 {
                let len = entry.name.iter().position(|&c| c == 0).unwrap_or(entry.name.len());
                if String::from_utf16_lossy(&entry.name[..len]).eq_ignore_ascii_case(PROGRAM) {
                    found.push((entry.pid, entry.parent));
                }
                more = Process32NextW(snap, &mut entry);
            }
            found
        }
    }

    fn open(pid: u32, access: u32) -> Option<OwnedHandle> {
        unsafe {
            let handle = OpenProcess(access, 0, pid);
            (handle != 0).then(|| OwnedHandle::from_raw_handle(handle as *mut c_void))
        }
    }

    fn image(process: &OwnedHandle) -> Option<PathBuf> {
        let mut name = vec![0u16; 32768];
        let mut len = name.len() as u32;
        let known = unsafe { QueryFullProcessImageNameW(process.as_raw_handle(), 0, name.as_mut_ptr(), &mut len) };
        (known != 0).then(|| std::ffi::OsString::from_wide(&name[..len as usize]).into())
    }

    fn command_line(process: &OwnedHandle) -> Option<String> {
        let mut room = vec![0u64; 9 << 10];
        let bytes = size_of_val(&room[..]);
        let mut used = 0;
        let status = unsafe {
            NtQueryInformationProcess(process.as_raw_handle(), COMMAND_LINE, room.as_mut_ptr().cast(), bytes as u32, &mut used)
        };
        if status < 0 {
            return None;
        }
        let len = (room[0] & 0xffff) as usize;
        let start = (room[1] as usize).checked_sub(room.as_ptr() as usize)?;
        if start.checked_add(len)? > bytes || start % 2 != 0 {
            return None;
        }
        let text = unsafe { std::slice::from_raw_parts(room.as_ptr().cast::<u8>().add(start).cast::<u16>(), len / 2) };
        Some(String::from_utf16_lossy(text))
    }

    pub fn program(pid: u32) -> Option<PathBuf> {
        open(pid, QUERY_LIMITED).and_then(|p| image(&p))
    }

    pub fn is_native_process(pid: u32) -> bool {
        program(pid).is_some_and(|path| is_program(&path))
    }

    pub fn is_helper_process(pid: u32) -> bool {
        open(pid, QUERY_LIMITED).and_then(|p| command_line(&p)).is_some_and(|line| is_helper(&line))
    }

    pub struct Game {
        pub pid: u32,
        process: OwnedHandle,
    }

    impl Game {
        pub fn ended(&self) -> io::Result<Option<ExitStatus>> {
            unsafe {
                if WaitForSingleObject(self.process.as_raw_handle(), 0) != WAIT_OBJECT_0 {
                    return Ok(None);
                }
                let mut code = 0;
                if GetExitCodeProcess(self.process.as_raw_handle(), &mut code) == 0 {
                    return Err(io::Error::last_os_error());
                }
                Ok(Some(ExitStatus::from_raw(code)))
            }
        }

        pub fn stop(&self) -> io::Result<()> {
            if self.ended()?.is_some() {
                return Ok(());
            }
            if unsafe { TerminateProcess(self.process.as_raw_handle(), 1) } == 0 && self.ended()?.is_none() {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        }
    }

    pub fn game(of: Option<&Path>) -> Option<Game> {
        processes().into_iter().find_map(|(pid, parent)| {
            let process = open(pid, QUERY_LIMITED | SYNCHRONIZE | TERMINATE)?;
            let path = image(&process)?;
            let ours = is_program(&path) && of.is_none_or(|folder| same(path.parent(), folder));
            (ours && !is_helper_process(parent)).then_some(Game { pid, process })
        })
    }

    fn same(dir: Option<&Path>, folder: &Path) -> bool {
        let whole = |path: &Path| path.canonicalize().unwrap_or_else(|_| path.to_owned());
        dir.is_some_and(|dir| whole(dir) == whole(folder))
    }

    #[cfg(test)]
    std::thread_local! {
        static ALLOW_TEST_GAME: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }

    #[cfg(test)]
    pub(super) fn set_allow_test_game(allow: bool) {
        ALLOW_TEST_GAME.with(|c| c.set(allow));
    }

    #[cfg(test)]
    fn is_in_temp_dir(pid: u32) -> bool {
        let Some(path) = program(pid) else {
            return false;
        };
        let canon_path = path.canonicalize().unwrap_or(path);
        let temp = std::env::temp_dir();
        let canon_temp = temp.canonicalize().unwrap_or(temp);
        canon_path.starts_with(&canon_temp)
    }

    pub fn running() -> bool {
        #[cfg(test)]
        let allow_temp = ALLOW_TEST_GAME.with(|c| c.get());
        processes().into_iter().any(|(pid, parent)| {
            #[cfg(test)]
            if !allow_temp && is_in_temp_dir(pid) {
                return false;
            }
            is_native_process(pid) && !is_helper_process(parent)
        })
    }

    pub fn classic_running() -> bool {
        #[cfg(test)]
        let allow_temp = ALLOW_TEST_GAME.with(|c| c.get());
        unsafe {
            let snap = CreateToolhelp32Snapshot(SNAPSHOT_PROCESSES, 0);
            if snap == 0 || snap == -1 {
                return false;
            }
            let _owned = OwnedHandle::from_raw_handle(snap as *mut c_void);
            let mut entry: Entry = std::mem::zeroed();
            entry.size = size_of::<Entry>() as u32;
            let mut more = Process32FirstW(snap, &mut entry);
            while more != 0 {
                let len = entry.name.iter().position(|&c| c == 0).unwrap_or(entry.name.len());
                if String::from_utf16_lossy(&entry.name[..len])
                    .eq_ignore_ascii_case(crate::updater::CLASSIC_ENGINE_NAME)
                {
                    #[cfg(test)]
                    if !allow_temp && is_in_temp_dir(entry.pid) {
                        more = Process32NextW(snap, &mut entry);
                        continue;
                    }
                    return true;
                }
                more = Process32NextW(snap, &mut entry);
            }
            false
        }
    }

    pub fn helpers_of(pid: u32) -> Vec<Game> {
        let all = processes();
        let mut family = vec![pid];
        while let Some(&(next, _)) = all.iter().find(|(p, parent)| family.contains(parent) && !family.contains(p)) {
            family.push(next);
        }
        let is_game = |pid: u32| {
            is_native_process(pid) && !all.iter().any(|&(p, parent)| p == pid && is_helper_process(parent))
        };
        family[1..]
            .iter()
            .filter(|&&pid| !is_game(pid))
            .filter_map(|&pid| Some(Game { pid, process: open(pid, QUERY_LIMITED | SYNCHRONIZE | TERMINATE)? }))
            .collect()
    }

    pub fn free(folder: &Path) -> Option<u64> {
        let there = folder.ancestors().find(|dir| dir.is_dir())?;
        let wide: Vec<u16> = there.as_os_str().encode_wide().chain([0]).collect();
        let mut bytes = 0;
        let known = unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut bytes, std::ptr::null_mut(), std::ptr::null_mut()) };
        (known != 0).then_some(bytes)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn processes_are_read_as_they_were_started() {
            let own = open(std::process::id(), QUERY_LIMITED).unwrap();
            assert_eq!(image(&own).unwrap().canonicalize().unwrap(), std::env::current_exe().unwrap().canonicalize().unwrap());
            let line = command_line(&own).unwrap();
            assert!(line.to_ascii_lowercase().contains("dukkangames"), "{line}");
            assert!(!is_helper_process(std::process::id()) && !is_native_process(std::process::id()));
        }

        #[test]
        fn a_process_is_followed_to_its_exit_code_and_stopped() {
            let run = |args: &[&str]| {
                let child = crate::process::command("cmd.exe").args(args).stdin(std::process::Stdio::piped()).spawn().unwrap();
                let game = Game { pid: child.id(), process: open(child.id(), QUERY_LIMITED | SYNCHRONIZE | TERMINATE).unwrap() };
                (child, game)
            };
            let (mut child, game) = run(&["/c", "exit 7"]);
            child.wait().unwrap();
            assert_eq!(game.ended().unwrap().unwrap().code(), Some(7));
            game.stop().unwrap();
            let (mut child, game) = run(&["/k"]);
            assert!(game.ended().unwrap().is_none());
            game.stop().unwrap();
            child.wait().unwrap();
            assert!(game.ended().unwrap().is_some());
        }

        #[test]
        fn free_room_is_that_of_the_nearest_folder() {
            let temp = tempfile::tempdir().unwrap();
            assert!(free(&temp.path().join("not/there")).unwrap() > 0);
        }
    }
}

#[cfg(not(windows))]
mod sys {
    use std::{
        io,
        path::{Path, PathBuf},
        process::ExitStatus,
    };

    pub struct Game {
        pub pid: u32,
    }

    impl Game {
        pub fn ended(&self) -> io::Result<Option<ExitStatus>> {
            Ok(None)
        }

        pub fn stop(&self) -> io::Result<()> {
            Ok(())
        }
    }

    pub fn program(_pid: u32) -> Option<PathBuf> {
        None
    }

    pub fn is_native_process(_pid: u32) -> bool {
        false
    }

    pub fn is_helper_process(_pid: u32) -> bool {
        false
    }

    pub fn game(_of: Option<&Path>) -> Option<Game> {
        None
    }

    pub fn running() -> bool {
        false
    }

    pub fn classic_running() -> bool {
        false
    }

    pub fn helpers_of(_pid: u32) -> Vec<Game> {
        Vec::new()
    }

    pub fn free(_folder: &Path) -> Option<u64> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn installed() -> (tempfile::TempDir, Config) {
        let temp = tempfile::tempdir().unwrap();
        for name in SHIPPED {
            let path = temp.path().join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, b"shipped").unwrap();
        }
        let mut config = Config::default();
        config.paths.larp_exe = temp.path().join("DukkanGamesEngine.exe");
        config.paths.cache_dir = temp.path().join("cache-v06");
        (temp, config)
    }

    #[test]
    fn the_program_is_known_by_its_place() {
        let (temp, _config) = installed();
        assert!(is_program(&temp.path().join("native").join("tequila.exe")));
        assert!(is_program(&temp.path().join("Native").join("Tequila.exe")) || !cfg!(windows));
        assert!(!is_program(&temp.path().join("DukkanGamesEngine.exe")));
        assert!(!is_program(&temp.path().join("native").join("tequila-native.exe")));
        let other = tempfile::tempdir().unwrap();
        fs::create_dir(other.path().join("native")).unwrap();
        assert!(!is_program(&other.path().join("native").join("tequila.exe")));
    }

    #[test]
    fn helpers_are_told_from_games_by_their_first_argument() {
        for line in [
            r#""C:\My Games\DukkanGamesEngine.exe" native-later a b"#,
            r"C:\Games\DukkanGamesEngine.exe native-prepare x",
            r#""C:\Games\DukkanGamesEngine.exe"  "native-make" "D:\native game\x.exe""#,
        ] {
            assert!(is_helper(line), "{line}");
        }
        for line in [
            r#""C:\Games\DukkanGamesEngine.exe" run "C:\native-games\game_scarlett_master.exe" --execute"#,
            r"C:\native-x\DukkanGamesEngine.exe",
            r#""C:\native-x\DukkanGamesEngine.exe""#,
            "",
        ] {
            assert!(!is_helper(line), "{line}");
        }
    }

    #[test]
    fn partial_pipeline_cache_still_reserves_remaining_room_until_completed() {
        let (temp, config) = installed();
        let native = temp.path().join("native");
        fs::write(native.join(PACK), b"pack").unwrap();
        fs::write(native.join(PROGRAM), b"prog").unwrap();
        let cache_pc = pipelines(&config.paths.cache_dir);
        fs::create_dir_all(&cache_pc).unwrap();
        // Partial cache without prepared.txt or ready-*.bin must NOT report 0 cache_needed_bytes.
        fs::write(cache_pc.join("created.bin"), vec![0u8; 1024 * 1024]).unwrap();
        let partial = state(&config).unwrap();
        assert!(!partial.ready);
        assert_eq!(partial.stage, "stage2");
        assert!(!partial.allow_stage2_play_now);
        assert!(partial.cache_needed_bytes > SPARE);

        // Once prepared.txt (or ready-*.bin) + pipelines.list exist, cache_needed_bytes drops to 0.
        fs::write(native.join(DONE_FILE), b"done").unwrap();
        fs::write(cache_pc.join("pipelines.list"), b"list").unwrap();
        let done = state(&config).unwrap();
        assert!(done.ready);
        assert_eq!(done.stage, "ready");
        // On same drive as root, cache_needed_bytes equals root.needed_bytes + 0 = SPARE + PROGRAMS_ROOM.
        assert_eq!(done.cache_needed_bytes, SPARE + PROGRAMS_ROOM);
    }

    #[cfg(windows)]
    #[test]
    fn check_playing_lock_catches_sharing_violation_and_access_denied() {
        use std::os::windows::fs::OpenOptionsExt;
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("7952987A");
        fs::create_dir_all(&dir).unwrap();
        let lock = dir.join("playing");
        check_playing_lock(temp.path()).unwrap();
        let held = fs::File::options().write(true).create(true).truncate(true).share_mode(0).open(&lock).unwrap();
        assert!(check_playing_lock(temp.path()).is_err());
        drop(held);
        check_playing_lock(temp.path()).unwrap();
    }

    fn cleaning_leaves_the_release_and_everything_else() {
        let (temp, config) = installed();
        let native = temp.path().join("native");
        for name in MADE {
            fs::write(native.join(name), b"0123456789").unwrap();
        }
        fs::write(native.join("render.pack.77.part"), b"half").unwrap();
        fs::write(native.join("of-the-player.txt"), b"keep").unwrap();
        fs::create_dir_all(native.join("making/render.pack-1-b9")).unwrap();
        fs::write(native.join("making/render.pack-1-b9/0"), b"0123").unwrap();
        let cache = temp.path().join("cache-native/pipelines");
        fs::create_dir_all(cache.join("pc")).unwrap();
        fs::write(cache.join("pc/created.bin"), b"pipe").unwrap();
        fs::write(cache.join("pc/pipelines.list"), b"list").unwrap();
        fs::write(cache.join("classic.bin"), b"keep").unwrap();

        let before = state(&config).unwrap();
        assert!(before.missing.is_empty() && before.made && before.ready);
        assert_eq!((before.made_bytes, before.pipeline_bytes), (78, 8));
        assert_eq!(before.needed_bytes, SPARE + PROGRAMS_ROOM);
        assert_eq!(clean_unless(&config, false).unwrap(), 86);
        for name in SHIPPED {
            assert!(temp.path().join(name).is_file(), "{name}");
        }
        assert!(native.join("of-the-player.txt").is_file() && cache.join("classic.bin").is_file());
        assert_eq!(fs::read_dir(&native).unwrap().count(), 4);

        let after = state(&config).unwrap();
        assert!(!after.made && after.made_bytes == 0 && after.pipeline_bytes == 0);
        assert_eq!(after.needed_bytes, PACK_ROOM + PIPELINE_ROOM + SPARE);
        let small = State { free_bytes: Some(9), needed_bytes: 5, cache_free_bytes: Some(1), cache_needed_bytes: 2, ..State::default() };
        assert_eq!(small.lacks_room(), Some((1, 2)));
        assert_eq!(State { cache_free_bytes: Some(2), ..small }.lacks_room(), None);
        fs::remove_file(native.join("tequila_native.dll")).unwrap();
        assert_eq!(state(&config).unwrap().missing, ["native/tequila_native.dll"]);
        assert_eq!(clean_unless(&config, false).unwrap(), 0);
    }

    #[test]
    fn the_program_says_which_build_it_was_made_from() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("tequila.exe");
        let mut file = vec![0u8; 0x400];
        file[..2].copy_from_slice(b"MZ");
        file[0x3c] = 0x80;
        file[0x80..0x84].copy_from_slice(b"PE\0\0");
        (file[0x86], file[0x94]) = (2, 0xf0);
        let sections = 0x80 + 24 + 0xf0;
        file[sections..sections + 6].copy_from_slice(b".text\0");
        file[sections + 40..sections + 48].copy_from_slice(b".pcdata\0");
        file[sections + 60..sections + 64].copy_from_slice(&0x300u32.to_le_bytes());
        file[0x300..0x308].copy_from_slice(b"HUSTLER2");
        for (i, byte) in file[0x308..0x328].iter_mut().enumerate() {
            *byte = u8::from_str_radix(&BUILD[i * 2..i * 2 + 2], 16).unwrap();
        }
        fs::write(&path, &file).unwrap();
        assert!(is_made_from(&path, BUILD));
        file[0x327] ^= 1;
        fs::write(&path, &file).unwrap();
        assert!(!is_made_from(&path, BUILD), "another build");
        fs::write(&path, &file[..0x310]).unwrap();
        assert!(!is_made_from(&path, BUILD), "cut short");
        assert!(!is_made_from(&std::env::current_exe().unwrap(), BUILD) && !is_made_from(&temp.path().join("none"), BUILD));
    }

    /// The names and numbers `DukkanGamesEngine.exe` and the native program have, where this checkout has their sources.
    #[test]
    fn what_the_starter_says_is_what_the_launcher_expects() {
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let has = |file: &str, texts: &[&str]| {
            let Ok(source) = fs::read_to_string(repo.join(file)) else { return };
            for text in texts {
                assert!(source.contains(text), "{file}: {text}");
            }
        };
        has("apps/larp/src/native.rs", &[NOT_USED, &format!("\"{BUILD}\""), "SPARE: u64 = 4 << 30", "PROGRAMS: u64 = 512 << 20"]);
        has("apps/larp/src/native/making.rs", &["file: \"render.pack\"", "room: 3 << 30"]);
        has("apps/larp/src/native/prepare.rs", &["ROOM: u64 = 3 << 30", LATER_LOCK, LATER_STOP]);
        has("native/crates/tequila-pc/src/system/program.rs", &["*b\"HUSTLER2\"", "b\".pcdata\\0\"", LIBRARY]);
        has("native/crates/tequila-pc/src/system/ending.rs", &["ASIDE: Duration = Duration::from_secs(1)", "SAVES: Duration = Duration::from_secs(8)"]);
    }

    #[test]
    fn a_native_start_is_given_arguments_and_log() {
        let mut config = Config::default();
        config.launch.console = "series-x".into();
        config.launch.card_budget = Some(6000);
        let logs = tempfile::tempdir().unwrap();
        config.paths.data_dir = logs.path().into();
        let skips = |config: &Config| environment(config, logs.path(), None).iter().any(|(name, _)| *name == "LARP_SKIP_INTRO");
        assert!(skips(&config));
        fs::create_dir(logs.path().join("7952987A")).unwrap();
        fs::write(logs.path().join("7952987A/settings.ini"), "skip_intro = all\n").unwrap();
        assert!(!skips(&config));
        fs::write(logs.path().join("7952987A/settings.ini"), "skip_intro = off\n").unwrap();
        assert!(skips(&config));
        config.launch.skip_intro = false;
        assert!(!skips(&config));
        let set = environment(&config, logs.path(), None);
        assert!(set.contains(&("LARP_CONSOLE", "series-x".into())));
        assert!(set.contains(&("LARP_CARD_BUDGET_MB", "6000".into())));
        assert!(!set.iter().any(|(name, _)| *name == "LARP_STREAM_BUDGET_MB"));
        assert!(set.iter().any(|(name, to)| *name == "LARP_LOG_FILE" && Path::new(to).is_absolute()));
        let set = environment(&config, logs.path(), Some("D:/x.log".into()));
        assert!(!set.iter().any(|(name, _)| *name == "LARP_LOG_FILE"));
    }

    #[test]
    fn old_native_logs_are_not_taken_for_the_new_games() {
        let temp = tempfile::tempdir().unwrap();
        let log = log_beside(&temp.path().join(START_LOG));
        assert_eq!(log.file_name().unwrap(), "dukkan-native.log");
        for (name, text) in [("dukkan-native.log", "one"), ("dukkan-native-pipelines.log", "p"), ("dukkan.log", "t"), ("launcher.log", "l")] {
            fs::write(temp.path().join(name), text).unwrap();
        }
        let again = temp.path().join("dukkan-native-again2.log");
        fs::write(&again, "two").unwrap();
        let later = std::time::SystemTime::now() + Duration::from_secs(5);
        fs::File::options().write(true).open(&again).unwrap().set_modified(later).unwrap();
        assert_eq!(current_log(&log), again);
        assert_eq!(logs(&log).len(), 3);
        put_logs_away(&log);
        assert!(!log.exists() && !again.exists());
        assert_eq!(fs::read_to_string(temp.path().join("dukkan-native-previous.log")).unwrap(), "two");
        assert_eq!(current_log(&log), log);
        assert!(temp.path().join("dukkan-native-pipelines.log").is_file() && temp.path().join("launcher.log").is_file());
    }

    #[cfg(windows)]
    #[test]
    fn a_running_game_is_found_kept_from_cleaning_and_followed_to_its_end() {
        struct TestGameGuard;
        impl Drop for TestGameGuard {
            fn drop(&mut self) {
                sys::set_allow_test_game(false);
            }
        }
        let _guard = TestGameGuard;
        sys::set_allow_test_game(true);

        let (temp, config) = installed();
        let native = temp.path().join("native");
        fs::write(native.join(PACK), b"0123456789").unwrap();
        let shell = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32/cmd.exe");
        fs::copy(&shell, native.join(PROGRAM)).unwrap();
        let start = |at: &Path, args: &[&str]| {
            crate::process::command(at).args(args).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::null()).spawn().unwrap()
        };
        assert!(game(Some(&native)).is_none());
        let real = running();
        let mut child = start(&native.join(PROGRAM), &["/k"]);
        let found = game(Some(&native)).unwrap();
        assert_eq!(found.pid, child.id());
        assert!(running() && state(&config).unwrap().running);
        assert!(game(Some(&temp.path().join("other"))).is_none());
        assert_eq!(clean(&config).unwrap_err().to_string(), RUNNING);
        assert!(native.join(PACK).is_file());
        if !real {
            assert_eq!(crate::game_state::sample(None, None).unwrap().pid, child.id());
        }
        assert!(!crate::game_state::runs_classic(child.id()));
        assert!(!is_of_known_build(child.id()));
        assert!(!helpers_of(std::process::id()).iter().any(|helper| helper.pid == child.id()));
        found.stop().unwrap();
        child.wait().unwrap();
        assert!(found.ended().unwrap().is_some());
        assert!(game(Some(&native)).is_none());

        let starter = temp.path().join("DukkanGamesEngine.exe");
        fs::copy(&shell, &starter).unwrap();
        let program = native.join(PROGRAM);
        let mut helper = {
            use std::os::windows::process::CommandExt;
            let mut command = crate::process::command(&starter);
            command.raw_arg(format!(r#"native-later /d /k ""{}" /k""#, program.display()));
            command.stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::null()).spawn().unwrap()
        };
        let began = Instant::now();
        while helpers_of(helper.id()).is_empty() && began.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(50));
        }
        let family = helpers_of(helper.id());
        assert_eq!(family.len(), 1);
        assert!(is_native_process(family[0].pid) && is_helper_process(helper.id()));
        assert!(game(Some(&native)).is_none() && (real || !running()));
        assert!(crate::game_state::sample(None, None).is_none_or(|s| s.pid != helper.id() && s.pid != family[0].pid));
        for process in &family {
            process.stop().unwrap();
        }
        helper.kill().unwrap();
        helper.wait().unwrap();

        let began = Instant::now();
        while clean_unless(&config, false).is_err() && began.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(!native.join(PACK).exists() && !native.join(PROGRAM).exists());
        cleaning_leaves_the_release_and_everything_else();
    }

    #[cfg(windows)]
    #[test]
    fn work_behind_the_last_game_is_asked_to_stop() {
        use std::os::windows::fs::OpenOptionsExt;
        let temp = tempfile::tempdir().unwrap();
        stop_later(temp.path()).unwrap();
        let held = fs::File::options().write(true).create(true).truncate(true).share_mode(0).open(temp.path().join(LATER_LOCK)).unwrap();
        let stop = temp.path().join(LATER_STOP);
        let asked = stop.clone();
        let other = std::thread::spawn(move || {
            while !asked.exists() {
                std::thread::sleep(Duration::from_millis(10));
            }
            drop(held);
        });
        stop_later(temp.path()).unwrap();
        other.join().unwrap();
        assert!(!stop.exists());
    }
}

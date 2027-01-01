use std::{
    collections::{BTreeMap, VecDeque},
    fs::{self, File, OpenOptions},
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Emitter, Manager};

use crate::{
    config::{self, Config, ENGINE_NATIVE, GAME_EXE, PlayStationInput},
    foreground, native,
    settings::{self, DEFAULT, SETTINGS, Values},
};

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    Play,
    Shaders,
    Profile,
}

impl Kind {
    fn label(self) -> &'static str {
        match self {
            Self::Play => "Play",
            Self::Shaders => "Prepare Game Files",
            Self::Profile => "NVIDIA Shader Profile",
        }
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Status {
    kind: Kind,
    active: bool,
    code: Option<&'static str>,
    message: String,
    done: Option<u64>,
    total: Option<u64>,
    failed: bool,
    shader_verified: Option<bool>,
}

/// Progress emitted by the native preparation steps (`apps/larp/src/native/window.rs` and
/// `native/crates/tequila-pc/src/panels/waiting.rs`) when embedded in the launcher.
pub const NATIVE_EMBED_ENV: &str = "TEQUILA_NATIVE_EMBED_DIR";

/// Locked false in v1.0 so Stage 2 cannot be bypassed before completion.
pub const ALLOW_STAGE2_PLAY_NOW: bool = false;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct NativeProgress {
    pub phase: String,
    pub title: String,
    pub about: String,
    pub step_line: String,
    pub count_line: String,
    pub doing_line: String,
    pub percent: u64,
    pub indeterminate: bool,
    pub can_play_now: bool,
    pub play_label: String,
    pub play_about: String,
    pub begins: bool,
    pub hastens: bool,
}

const PLAY_PACE: Duration = Duration::from_millis(500);
const JOB_PACE: Duration = Duration::from_millis(60);
const HELD_LINES: usize = 8000;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const ABOVE_NORMAL_PRIORITY_CLASS: u32 = 0x0000_8000;

#[derive(Serialize, Clone)]
pub struct Line {
    pub source: &'static str,
    pub text: String,
    pub at: u64,
}

impl Line {
    fn new(source: &'static str, text: impl Into<String>) -> Self {
        let at = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_millis() as u64);
        Self {
            source,
            text: text.into(),
            at,
        }
    }
}

#[derive(Default)]
struct Held(VecDeque<Line>);

impl Held {
    fn add(&mut self, lines: Vec<Line>) {
        self.0.extend(lines);
        let over = self.0.len().saturating_sub(HELD_LINES);
        self.0.drain(..over);
    }

    fn take(&mut self) -> Vec<Line> {
        std::mem::take(&mut self.0).into()
    }
}

#[derive(Default)]
struct Active {
    kind: Option<Kind>,
    child: Option<Child>,
    native: Option<native::Game>,
    embed_dir: Option<PathBuf>,
    cancelled: bool,
    stopped: Option<Instant>,
}

#[derive(Clone, Default)]
pub struct Runner {
    active: Arc<Mutex<Active>>,
    recent_logs: Arc<Mutex<Vec<Line>>>,
    last_env: Arc<Mutex<Vec<(String, String)>>>,
}

impl Runner {
    pub fn recent_logs(&self) -> Vec<Line> {
        self.recent_logs
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }
}

fn creation_flags_for(kind: Kind) -> u32 {
    match kind {
        Kind::Play => CREATE_NO_WINDOW | ABOVE_NORMAL_PRIORITY_CLASS,
        Kind::Shaders | Kind::Profile => CREATE_NO_WINDOW,
    }
}

pub fn command(path: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut command = Command::new(path);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

fn ps_single_quote(text: &str) -> String {
    // PowerShell also ends a '...' string at the typographic quotes, which are
    // legal in Windows folder names. Doubling any of them keeps it literal.
    let mut quoted = String::with_capacity(text.len() + 2);
    quoted.push('\'');
    for c in text.chars() {
        if matches!(c, '\'' | '\u{2018}' | '\u{2019}' | '\u{201a}' | '\u{201b}') {
            quoted.push(c);
        }
        quoted.push(c);
    }
    quoted.push('\'');
    quoted
}

pub(crate) fn encode_ps_utf16le_base64(script: &str) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut bytes = Vec::with_capacity(script.len() * 2);
    for unit in script.encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0];
        let b1 = *chunk.get(1).unwrap_or(&0);
        let b2 = *chunk.get(2).unwrap_or(&0);
        let n = ((b0 as u32) << 16) | ((b1 as u32) << 8) | (b2 as u32);
        out.push(TABLE[((n >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3F) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((n >> 6) & 0x3F) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(n & 0x3F) as usize] as char
        } else {
            '='
        });
    }
    out
}

fn clear_embed_files(dir: &Path) {
    let _ = fs::remove_file(dir.join("state.json"));
    let _ = fs::remove_file(dir.join("state.tmp"));
    let _ = fs::remove_file(dir.join("action.txt"));
    let _ = fs::remove_file(dir.join("action.tmp"));
}

fn write_embed_action(dir: &Path, action: &str) -> Result<()> {
    fs::create_dir_all(dir)?;
    let tmp = dir.join("action.tmp");
    let dst = dir.join("action.txt");
    fs::write(&tmp, action)?;
    if fs::rename(&tmp, &dst).is_err() {
        fs::write(&dst, action)?;
        let _ = fs::remove_file(&tmp);
    }
    Ok(())
}

fn read_embed_progress(dir: &Path) -> Option<NativeProgress> {
    fs::read_to_string(dir.join("state.json"))
        .ok()
        .and_then(|raw| serde_json::from_str::<NativeProgress>(&raw).ok())
        .map(|mut p| {
            // Classic door 3 + Stage 2 lock: never surface Play Now while Stage 1 or ALLOW_STAGE2_PLAY_NOW == false.
            if p.phase != "waiting" || !ALLOW_STAGE2_PLAY_NOW {
                p.can_play_now = false;
            }
            p
        })
}

fn watch_native_embed(app: AppHandle, dir: PathBuf, stop: Arc<AtomicBool>) {
    let mut last: Option<NativeProgress> = None;
    let mut seen_any = false;
    while !stop.load(Ordering::Relaxed) {
        let current = read_embed_progress(&dir);
        if current.is_some() {
            seen_any = true;
        }
        if current != last {
            let _ = app.emit("native-progress", current.clone());
            last = current;
        }
        let pace = if last.is_some() {
            Duration::from_millis(150)
        } else if seen_any {
            Duration::from_millis(1000)
        } else {
            Duration::from_millis(200)
        };
        thread::sleep(pace);
    }
}

#[cfg(any(windows, test))]
fn caller_dxcache(var: impl Fn(&str) -> Option<std::ffi::OsString>) -> Option<PathBuf> {
    if var("LARP_CACHE_DIR").is_some() {
        return None;
    }
    let local = PathBuf::from(var("LOCALAPPDATA").filter(|v| !v.is_empty())?);
    Some(local.join("larp").join("dxcache"))
}

pub(crate) fn nvprofile_elevated_ps_script_with(
    exe: &Path,
    root: &Path,
    dxcache: Option<&Path>,
) -> String {
    let target = root.join(native::FOLDER).join(native::PROGRAM);
    let classic_exe = root.join(crate::updater::CLASSIC_ENGINE_NAME);
    if classic_exe.is_file() {
        let mut invoke = format!(
            "& {} 'nv-profile' '--mb' '2048' '--exe' {}",
            ps_single_quote(&exe.to_string_lossy()),
            ps_single_quote(&target.to_string_lossy()),
        );
        if let Some(dir) = dxcache {
            invoke.push_str(&format!(
                " '--dxcache-dir' {}",
                ps_single_quote(&dir.to_string_lossy())
            ));
        }
        invoke.push_str("; if ($LASTEXITCODE -ne 0 -and $LASTEXITCODE -ne 3) { exit $LASTEXITCODE }");
        let classic_invoke = format!(
            "& {} 'nvprofile'; if ($LASTEXITCODE -ne 0 -and $LASTEXITCODE -ne 3) {{ exit $LASTEXITCODE }}",
            ps_single_quote(&classic_exe.to_string_lossy()),
        );
        let inner = format!("$ErrorActionPreference = 'Stop'; {invoke}; {classic_invoke}");
        let inner_encoded = encode_ps_utf16le_base64(&inner);
        return format!(
            "$ErrorActionPreference = 'Stop'; try {{ $p = Start-Process -FilePath 'powershell.exe' -ArgumentList @('-NoProfile','-NonInteractive','-WindowStyle','Hidden','-EncodedCommand',{}) -WorkingDirectory {} -Verb RunAs -WindowStyle Hidden -Wait -PassThru -ErrorAction Stop; if ($null -eq $p) {{ exit 1 }}; exit $p.ExitCode }} catch {{ exit 1 }}",
            ps_single_quote(&inner_encoded),
            ps_single_quote(&root.to_string_lossy()),
        );
    }
    // Start-Process joins ArgumentList with spaces. Preserve literal double quotes
    // for the child's argv as well as quoting the string for PowerShell itself.
    let extra = dxcache.map_or_else(String::new, |path| {
        format!(
            ",'--dxcache-dir',{}",
            ps_single_quote(&format!("\"{}\"", path.display()))
        )
    });
    format!(
        "$ErrorActionPreference = 'Stop'; try {{ $p = Start-Process -FilePath {} -ArgumentList @('nv-profile','--mb','2048','--exe',{}{extra}) -WorkingDirectory {} -Verb RunAs -WindowStyle Hidden -Wait -PassThru -ErrorAction Stop; if ($null -eq $p) {{ exit 1 }}; exit $p.ExitCode }} catch {{ exit 1 }}",
        ps_single_quote(&exe.to_string_lossy()),
        ps_single_quote(&format!("\"{}\"", target.to_string_lossy())),
        ps_single_quote(&root.to_string_lossy()),
    )
}

#[cfg(test)]
pub(crate) fn nvprofile_elevated_ps_script(exe: &Path, root: &Path) -> String {
    nvprofile_elevated_ps_script_with(exe, root, None)
}

#[cfg(windows)]
pub(crate) fn run_nvprofile_elevated(exe: &Path, root: &Path) -> bool {
    let _ = crate::updater::materialize_classic_engine(root);
    let dxcache = caller_dxcache(|name| std::env::var_os(name));
    if let Some(dir) = &dxcache {
        // Create it before UAC so a different administrator cannot become its owner.
        if !dir.is_absolute() {
            eprintln!(
                "launcher: expected an absolute NVIDIA DXCache directory, got {}",
                dir.display()
            );
            return false;
        }
        if let Err(error) = fs::create_dir_all(dir) {
            eprintln!(
                "launcher: could not create NVIDIA DXCache directory {}: {error}",
                dir.display()
            );
            return false;
        }
    }
    let script = nvprofile_elevated_ps_script_with(exe, root, dxcache.as_deref());
    let encoded = encode_ps_utf16le_base64(&script);
    command("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-WindowStyle",
            "Hidden",
            "-EncodedCommand",
            &encoded,
        ])
        .status()
        .is_ok_and(|s| s.success() || s.code() == Some(3))
}

#[cfg(not(windows))]
pub(crate) fn run_nvprofile_elevated(_exe: &Path, _root: &Path) -> bool {
    false
}

/// Applies Windows Developer Mode and/or NVIDIA `nv-profile --mb 2048` in a single UAC elevation.
/// Creates `<LOCALAPPDATA>\larp\dxcache` before UAC so an elevated administrator never owns it.
#[cfg(windows)]
pub(crate) fn run_enable_native_prereqs_elevated(
    exe: Option<&Path>,
    root: Option<&Path>,
    enable_dev_mode: bool,
) -> bool {
    if !enable_dev_mode && (exe.is_none() || root.is_none()) {
        return true;
    }
    let mut parts: Vec<String> = Vec::new();
    if enable_dev_mode {
        parts.push(
            "& \"$env:SystemRoot\\System32\\reg.exe\" add \"HKLM\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\AppModelUnlock\" /v AllowDevelopmentWithoutDevLicense /t REG_DWORD /d 1 /f | Out-Null; if ($LASTEXITCODE -ne 0) { throw \"Failed to enable Developer Mode (exit $LASTEXITCODE)\" }"
                .to_owned(),
        );
    }
    if let (Some(exe), Some(root)) = (exe, root) {
        let dxcache = caller_dxcache(|name| std::env::var_os(name));
        if let Some(dir) = &dxcache {
            if !dir.is_absolute() {
                eprintln!(
                    "launcher: expected an absolute NVIDIA DXCache directory, got {}",
                    dir.display()
                );
                return false;
            }
            if let Err(error) = fs::create_dir_all(dir) {
                eprintln!(
                    "launcher: could not create NVIDIA DXCache directory {}: {error}",
                    dir.display()
                );
                return false;
            }
        }
        let target = root.join(native::FOLDER).join(native::PROGRAM);
        let mut invoke = format!(
            "& {} 'nv-profile' '--mb' '2048' '--exe' {}",
            ps_single_quote(&exe.to_string_lossy()),
            ps_single_quote(&target.to_string_lossy()),
        );
        if let Some(dir) = &dxcache {
            invoke.push_str(&format!(
                " '--dxcache-dir' {}",
                ps_single_quote(&dir.to_string_lossy())
            ));
        }
        invoke.push_str("; if ($LASTEXITCODE -ne 0 -and $LASTEXITCODE -ne 3) { exit $LASTEXITCODE }");
        parts.push(invoke);
        let classic_exe = crate::updater::materialize_classic_engine(root)
            .ok()
            .flatten()
            .unwrap_or_else(|| root.join(crate::updater::CLASSIC_ENGINE_NAME));
        if classic_exe.is_file() {
            parts.push(format!(
                "& {} 'nvprofile'; if ($LASTEXITCODE -ne 0 -and $LASTEXITCODE -ne 3) {{ exit $LASTEXITCODE }}",
                ps_single_quote(&classic_exe.to_string_lossy()),
            ));
        }
    }
    let inner = format!("$ErrorActionPreference = 'Stop'; {}", parts.join("; "));
    let inner_encoded = encode_ps_utf16le_base64(&inner);
    let script = format!(
        "$ErrorActionPreference = 'Stop'; try {{ $p = Start-Process -FilePath 'powershell.exe' -ArgumentList @('-NoProfile','-NonInteractive','-WindowStyle','Hidden','-EncodedCommand',{}) -Verb RunAs -WindowStyle Hidden -Wait -PassThru -ErrorAction Stop; if ($null -eq $p) {{ exit 1 }}; exit $p.ExitCode }} catch {{ exit 1 }}",
        ps_single_quote(&inner_encoded),
    );
    let encoded = encode_ps_utf16le_base64(&script);
    command("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-WindowStyle",
            "Hidden",
            "-EncodedCommand",
            &encoded,
        ])
        .status()
        .is_ok_and(|s| s.success() || s.code() == Some(3))
}

#[cfg(not(windows))]
pub(crate) fn run_enable_native_prereqs_elevated(
    _exe: Option<&Path>,
    _root: Option<&Path>,
    _enable_dev_mode: bool,
) -> bool {
    false
}

/// Pre-registers or verifies the NVIDIA 2048 MiB shader-heap and rBAR profile via the
/// single-UAC setup coordinator (`pcsetup::run_single_uac_setup`). Attempts at most once per
/// launcher session so users who decline UAC are never nagged repeatedly.
fn ensure_nvprofile(
    config: &Config,
    native_exe: &Path,
    root: &Path,
    active_engine: &str,
    output: &mut Output,
) {
    static NVPROFILE_UAC_ATTEMPTED: AtomicBool = AtomicBool::new(false);

    let hw = crate::hardware::detect_gpu_driver();
    let is_nvidia = hw.vendor == 0x10de || hw.gpu.to_ascii_lowercase().contains("nvidia");
    if !is_nvidia {
        return;
    }
    let needs_apply = if active_engine == "classic" {
        let classic_exe = crate::updater::materialize_classic_engine(root)
            .ok()
            .flatten()
            .unwrap_or_else(|| root.join(crate::updater::CLASSIC_ENGINE_NAME));
        if !classic_exe.is_file() {
            return;
        }
        match crate::pcsetup::query_classic_nvprofile_status(&classic_exe, root) {
            Some(Some(mb)) => mb != 2048,
            Some(None) => true,
            None => return,
        }
    } else {
        if !native_exe.is_file() {
            return;
        }
        let st = match crate::pcsetup::query_nvprofile_status(native_exe, root) {
            Some(st) => st,
            None => return,
        };
        let needs_heap = st.heap_mb.is_none_or(|mb| mb != 2048);
        let needs_rbar = !st.rbar_enabled;
        needs_heap || needs_rbar
    };
    if needs_apply && !NVPROFILE_UAC_ATTEMPTED.swap(true, Ordering::Relaxed) {
        output.set_status(
            Some("nvprofile_uac"),
            "Applying recommended Windows & NVIDIA setup (single UAC prompt)…",
        );
        output.note("Recommended Windows & NVIDIA setup needs one-time administrator approval.");
        match crate::pcsetup::run_single_uac_setup(config, root, false) {
            Ok(outcome) if outcome.applied => {
                output.note("Windows & NVIDIA setup applied.");
            }
            Ok(outcome) if outcome.declined => {
                output.note("Skipped administrator setup (elevation declined); continuing launch.");
            }
            Ok(_) => {}
            Err(err) => {
                output.note(format!(
                    "Skipped administrator setup ({err:#}); continuing launch."
                ));
            }
        }
    }
}

pub fn runtime_dir(exe: &Path) -> Result<PathBuf> {
    config::validate_path("larpExe", exe)?;
    Ok(exe
        .parent()
        .context("The DukkanGames Port engine needs a parent directory")?
        .to_owned())
}

fn file_sha256(path: &Path) -> Result<[u8; 32]> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 16 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finalize().into())
}

fn merge_jf_native_bindings_ini(
    existing: &str,
    source: &crate::bindings::Bindings,
    overwrite_existing: bool,
) -> String {
    let mut normalized = source.clone();
    normalized.enabled = true;
    let rendered = crate::bindings::format_ini(&normalized);
    let mut updates: Vec<(String, String)> = Vec::new();
    for line in rendered.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with(';') || trimmed.starts_with('[') {
            continue;
        }
        if let Some((k, v)) = trimmed.split_once('=') {
            let key = k.trim().to_owned();
            let mut val = v.trim().to_owned();
            if key.is_empty() {
                continue;
            }
            // JF PC Native Controls v1.5.3 does not recognize Vodka's Walk / WalkScale keys
            // and logs startup warnings if present in native-input/bindings.ini.
            if key.eq_ignore_ascii_case("Walk") || key.eq_ignore_ascii_case("WalkScale") {
                continue;
            }
            // JF uses Alt for INPUT_SHOW_SWITCH_CHARACTER and Mouse1 for MouseSteer (plus
            // automatic MousePointing for minigames). Leaving Vodka's stock RightStickMouse = Alt
            // hijacks 1:1 camera look into a virtual Xbox Right Stick when Alt is held.
            if key.eq_ignore_ascii_case("RightStickMouse") && val.eq_ignore_ascii_case("Alt") {
                val = "none".to_owned();
            }
            updates.push((key, val));
        }
    }

    let newline = if existing.contains("\r\n") || existing.is_empty() {
        "\r\n"
    } else {
        "\n"
    };

    let mut seen = std::collections::HashSet::new();
    let mut lines: Vec<String> = Vec::new();
    let mut in_foreign_section = false;
    for line in existing.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            in_foreign_section = true;
            lines.push(line.to_owned());
            continue;
        }
        if !in_foreign_section
            && let Some((k, existing_val)) = line.split_once('=')
        {
            let trimmed_k = k.trim();
            if trimmed_k.eq_ignore_ascii_case("Walk") || trimmed_k.eq_ignore_ascii_case("WalkScale") {
                continue;
            }
            if let Some((canon, val)) = updates
                .iter()
                .find(|(uk, _)| uk.eq_ignore_ascii_case(trimmed_k))
            {
                let key_lower = trimmed_k.to_ascii_lowercase();
                if seen.insert(key_lower) {
                    let migrate_alt_conflict = canon.eq_ignore_ascii_case("RightStickMouse")
                        && existing_val.trim().eq_ignore_ascii_case("Alt")
                        && val.eq_ignore_ascii_case("none");
                    if overwrite_existing || canon.eq_ignore_ascii_case("Enabled") || migrate_alt_conflict {
                        lines.push(format!("{canon} = {val}"));
                    } else {
                        lines.push(line.to_owned());
                    }
                }
                continue;
            }
        }
        lines.push(line.to_owned());
    }
    let missing: Vec<String> = updates
        .iter()
        .filter(|(k, _)| seen.insert(k.to_ascii_lowercase()))
        .map(|(k, v)| format!("{k} = {v}"))
        .collect();
    if !missing.is_empty() {
        let insert_at = lines
            .iter()
            .position(|l| {
                let t = l.trim();
                t.starts_with('[') && t.ends_with(']')
            })
            .unwrap_or(lines.len());
        lines.splice(insert_at..insert_at, missing);
    }
    let mut updated = lines.join(newline);
    updated.push_str(newline);
    updated
}

pub(crate) fn sync_jf_native_controls(
    root: &Path,
    user_bindings: Option<&crate::bindings::Bindings>,
) -> Result<PathBuf> {
    sync_jf_native_controls_with_mode(root, user_bindings, true)
}

/// Resets JF PC Native Controls back to DukkanGames Port defaults (`bindings.ini`,
/// `native-bindings.ini`, and `native-input.ini` with `MenuKey = F5`).
pub(crate) fn reset_jf_native_controls(
    root: &Path,
    user_bindings: Option<&crate::bindings::Bindings>,
) -> Result<PathBuf> {
    let preset_dir = root.join("presets").join("native-controls");
    let user_dir = root.join("native-controls").join("native-input");
    fs::create_dir_all(&user_dir).context("Creating native-controls/native-input directory")?;

    let default_ini = preset_dir.join("native-input.default.ini");
    let user_ini = user_dir.join("native-input.ini");
    if default_ini.is_file() {
        fs::copy(&default_ini, &user_ini).context("Resetting native-input.ini")?;
    } else {
        fs::write(&user_ini, "MenuKey = F5\r\n").context("Resetting default native-input.ini")?;
    }

    let default_nb = preset_dir.join("native-bindings.default.ini");
    let user_nb = user_dir.join("native-bindings.ini");
    if default_nb.is_file() {
        fs::copy(&default_nb, &user_nb).context("Resetting native-bindings.ini")?;
    }

    sync_jf_native_controls_with_mode(root, user_bindings, true)
}

pub(crate) fn sync_jf_native_controls_with_mode(
    root: &Path,
    user_bindings: Option<&crate::bindings::Bindings>,
    overwrite_existing: bool,
) -> Result<PathBuf> {
    let preset_dir = root.join("presets").join("native-controls");
    let src_dll = preset_dir.join("native_input.dll");
    ensure!(
        src_dll.is_file(),
        "missing preset DLL {}",
        src_dll.display()
    );
    let nc_dir = root.join("native-controls");
    let user_dir = nc_dir.join("native-input");
    fs::create_dir_all(&user_dir).context("Creating native-controls/native-input directory")?;

    let dst_dll = nc_dir.join("native_input.dll");
    let needs_copy = if dst_dll.is_file() {
        let src_hash = file_sha256(&src_dll).context("Hashing preset native_input.dll")?;
        let dst_hash = file_sha256(&dst_dll).ok();
        dst_hash != Some(src_hash)
    } else {
        true
    };
    if needs_copy {
        fs::copy(&src_dll, &dst_dll).context("Syncing native_input.dll")?;
    }

    let user_ini = user_dir.join("native-input.ini");
    if !user_ini.is_file() {
        let default_ini = preset_dir.join("native-input.default.ini");
        if default_ini.is_file() {
            fs::copy(&default_ini, &user_ini).context("Seeding native-input.ini")?;
        } else {
            fs::write(&user_ini, "MenuKey = F5\r\n").context("Seeding default native-input.ini")?;
        }
    } else {
        migrate_stock_native_input_menu_key(&user_ini)
            .context("Migrating stock native-input.ini MenuKey")?;
    }

    let bindings_path = user_dir.join("bindings.ini");
    let existing = fs::read_to_string(&bindings_path).unwrap_or_default();
    let default_bindings;
    let source = match user_bindings {
        Some(b) => b,
        None => {
            default_bindings = crate::bindings::Bindings::default();
            &default_bindings
        }
    };
    let updated = merge_jf_native_bindings_ini(&existing, source, overwrite_existing);
    fs::write(&bindings_path, updated).context("Syncing native-input bindings.ini")?;

    let native_bindings_path = user_dir.join("native-bindings.ini");
    if !native_bindings_path.is_file() {
        let default_nb = preset_dir.join("native-bindings.default.ini");
        if default_nb.is_file() {
            fs::copy(&default_nb, &native_bindings_path)
                .context("Seeding native-bindings.ini")?;
        }
    } else {
        migrate_stock_native_bindings_aircraft_axes(&native_bindings_path)
            .context("Migrating stock native-bindings.ini aircraft axes")?;
    }

    let disabled_path = nc_dir.join("tequila-disabled-bindings.ini");
    let prompts_env = resolve_jf_native_prompts_env(user_bindings);
    fs::write(
        &disabled_path,
        format!("Enabled = 0\r\nPrompts = {prompts_env}\r\n"),
    )
    .context("Writing tequila-disabled-bindings.ini")?;

    Ok(dst_dll)
}

/// Upgrades unmodified stock JF PC Native Controls aircraft pitch/roll `Axis` lines
/// (`Numpad5, Numpad8` / `Numpad6, Numpad4`, which require NumLock ON and fail on
/// top-row digits, NumLock-OFF numpads, and TKL/laptop keyboards) to also accept
/// arrow keys (`Down, Up` / `Right, Left`) as secondary keys. Any user-customized
/// pitch/roll binding is left untouched.
fn migrate_stock_native_bindings_aircraft_axes(path: &Path) -> Result<()> {
    const PITCH_KEYS: &[&str] = &[
        "Axis INPUT_VEH_FLY_PITCH_UD",
        "Axis INPUT_VEH_FLY_PITCH_UP_ONLY",
        "Axis INPUT_VEH_FLY_PITCH_DOWN_ONLY",
        "Axis INPUT_VEH_PLANE_PITCH_UD",
        "Axis INPUT_VEH_PLANE_PITCH_UP_ONLY",
        "Axis INPUT_VEH_PLANE_PITCH_DOWN_ONLY",
    ];
    const ROLL_KEYS: &[&str] = &[
        "Axis INPUT_VEH_FLY_ROLL_LR",
        "Axis INPUT_VEH_FLY_ROLL_LEFT_ONLY",
        "Axis INPUT_VEH_FLY_ROLL_RIGHT_ONLY",
        "Axis INPUT_VEH_PLANE_ROLL_LR",
        "Axis INPUT_VEH_PLANE_ROLL_LEFT_ONLY",
        "Axis INPUT_VEH_PLANE_ROLL_RIGHT_ONLY",
    ];
    let raw = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(_) => return Ok(()),
    };
    let nl = if raw.contains("\r\n") { "\r\n" } else { "\n" };
    let mut changed = false;
    let mut lines: Vec<String> = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if !trimmed.starts_with('#')
            && !trimmed.starts_with(';')
            && let Some((k, v)) = trimmed.split_once('=')
        {
            let key = k.trim();
            let val = v.trim();
            if PITCH_KEYS.iter().any(|p| p.eq_ignore_ascii_case(key))
                && val.eq_ignore_ascii_case("Numpad5, Numpad8")
            {
                lines.push(format!("{key} = Numpad5, Numpad8, Down, Up"));
                changed = true;
                continue;
            }
            if ROLL_KEYS.iter().any(|r| r.eq_ignore_ascii_case(key))
                && val.eq_ignore_ascii_case("Numpad6, Numpad4")
            {
                lines.push(format!("{key} = Numpad6, Numpad4, Right, Left"));
                changed = true;
                continue;
            }
        }
        lines.push(line.to_owned());
    }
    if changed {
        let mut out = lines.join(nl);
        if raw.ends_with('\n') {
            out.push_str(nl);
        }
        fs::write(path, out)?;
    }
    Ok(())
}

/// Migrates an unmodified stock `native_input.dll`-generated `native-input.ini`
/// (`MenuKey = F2`) to DukkanGames Port's non-colliding `MenuKey = F5`, leaving
/// any user-customized or Dukkan-seeded `native-input.ini` untouched.
fn migrate_stock_native_input_menu_key(user_ini: &Path) -> Result<()> {
    let raw = match fs::read_to_string(user_ini) {
        Ok(text) => text,
        Err(_) => return Ok(()),
    };
    const STOCK_HEADER: &str = "# Native keyboard and mouse: the mod's own options.";
    if !raw.contains(STOCK_HEADER) {
        return Ok(());
    }
    let nl = if raw.contains("\r\n") { "\r\n" } else { "\n" };
    let mut changed = false;
    let mut lines: Vec<String> = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if !trimmed.starts_with('#') && !trimmed.starts_with(';')
            && let Some((k, v)) = trimmed.split_once('=')
            && k.trim().eq_ignore_ascii_case("MenuKey")
            && v.trim().eq_ignore_ascii_case("F2")
        {
            lines.push("MenuKey = F5".to_owned());
            changed = true;
            continue;
        }
        lines.push(line.to_owned());
    }
    if changed {
        let mut out = lines.join(nl);
        if raw.ends_with('\n') {
            out.push_str(nl);
        }
        fs::write(user_ini, out)?;
    }
    Ok(())
}

fn resolve_runtime_dir(root: &Path, game_dir: &Path, subdir: &str, marker: &str) -> Option<PathBuf> {
    [root.join(subdir), game_dir.join("bin").join(subdir)]
        .into_iter()
        .find(|dir| dir.join(marker).is_file())
}

fn streamline_dir(root: &Path, game_dir: &Path) -> Option<PathBuf> {
    resolve_runtime_dir(root, game_dir, "streamline", "sl.interposer.dll")
}

/// The player's own unlocker, or the one installed beside the launcher (`mfg/MFGUnlocker.dll`).
fn find_mfg_unlocker(
    root: &Path,
    game_dir: &Path,
    launch: &config::LaunchOptions,
) -> Result<Option<PathBuf>> {
    if !launch.mfg_unlocker.as_os_str().is_empty() {
        config::validate_path("mfgUnlocker", &launch.mfg_unlocker)?;
        return Ok(Some(launch.mfg_unlocker.clone()));
    }
    Ok([
        root.join("mfg").join("MFGUnlocker.dll"),
        game_dir.join("bin").join("mfg").join("MFGUnlocker.dll"),
    ]
    .into_iter()
    .find(|file| file.is_file()))
}

fn resolve_jf_native_prompts_env(bindings: Option<&crate::bindings::Bindings>) -> &'static str {
    let raw = bindings
        .map(|b| b.prompts.trim().to_ascii_lowercase())
        .unwrap_or_default();
    match raw.as_str() {
        "keys" | "keycaps" | "keyboard" | "kb" => "keys",
        "playstation" | "ps" | "dualsense" => "playstation",
        "xbox" => "xbox",
        _ => "auto",
    }
}

fn resolve_mfg_unlocker(
    root: &Path,
    game_dir: &Path,
    launch: &config::LaunchOptions,
    streamline_present: bool,
    fg_enabled: bool,
    mfg_gen_eligible: bool,
    gpu_tier: Option<crate::pcsetup::GpuTier>,
) -> Result<Option<PathBuf>> {
    if matches!(gpu_tier, Some(crate::pcsetup::GpuTier::Rtx50))
        || launch.dlss_int8 != "off"
        || !fg_enabled
        || !mfg_gen_eligible
        || !launch.use_mfg_unlocker
        || !streamline_present
    {
        return Ok(None);
    }
    find_mfg_unlocker(root, game_dir, launch)
}

#[derive(Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MfgStatus {
    pub found: bool,
    pub path: Option<PathBuf>,
    pub streamline: bool,
}

pub fn mfg_status(config: &Config) -> MfgStatus {
    let Ok(root) = runtime_dir(&config.paths.larp_exe) else {
        return MfgStatus::default();
    };
    let game_dir = &config.paths.game_dir;
    let path = find_mfg_unlocker(&root, game_dir, &config.launch).unwrap_or_default();
    MfgStatus {
        found: path.is_some(),
        path,
        streamline: streamline_dir(&root, game_dir).is_some(),
    }
}

const MFG_UI_INI: &str = "RTX40MFG-UI.ini";

fn mfg_menu_marked_seen(text: &str) -> Option<String> {
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    let mut section = String::new();
    let mut overlay_end = None;
    for (i, line) in lines.iter_mut().enumerate() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            section = trimmed.to_ascii_lowercase();
            continue;
        }
        if section == "[overlay]" {
            overlay_end = Some(i + 1);
            if let Some((key, value)) = trimmed.split_once('=')
                && key.trim().eq_ignore_ascii_case("FirstLaunchMenuShown")
            {
                if value.trim() == "1" {
                    return None;
                }
                *line = "FirstLaunchMenuShown=1".to_owned();
                return Some(lines.join("\r\n") + "\r\n");
            }
        }
    }
    match overlay_end.or_else(|| {
        lines
            .iter()
            .position(|l| l.trim().eq_ignore_ascii_case("[overlay]"))
            .map(|i| i + 1)
    }) {
        Some(at) => lines.insert(at, "FirstLaunchMenuShown=1".to_owned()),
        None => {
            if lines.last().is_some_and(|l| !l.trim().is_empty()) {
                lines.push(String::new());
            }
            lines.push("[Overlay]".to_owned());
            lines.push("FirstLaunchMenuShown=1".to_owned());
        }
    }
    Some(lines.join("\r\n") + "\r\n")
}

fn overlay_theme_env(theme: &config::Theme) -> String {
    let mut parts = Vec::with_capacity(16 + theme.colors.len());
    parts.push(theme.preset.clone());
    if theme.preset == "dukkan" {
        for (key, value) in [
            ("bg", "#050811"),
            ("bg-elevated", "#0b1020"),
            ("surface", "#111a33"),
            ("surface-hover", "#182447"),
            ("border", "#1e2e57"),
            ("border-strong", "#334d8c"),
            ("fg", "#f4f6fb"),
            ("fg-muted", "#a8b4d0"),
            ("fg-subtle", "#6c7a9c"),
            ("accent", "#f5b731"),
            ("accent-fg", "#050811"),
            ("ok", "#34d399"),
            ("warn", "#fbbf24"),
            ("danger", "#f87171"),
        ] {
            if !theme.colors.contains_key(key) {
                parts.push(format!("{key}={value}"));
            }
        }
    }
    for (key, value) in &theme.colors {
        parts.push(format!("{key}={value}"));
    }
    parts.join(";")
}

const UNMANAGED_DRED: &str = "LARP_D3D12_DRED";
const UNMANAGED_DUALSENSE: &str = "LARP_DUALSENSE";
const UNMANAGED_DS_SDL: &str = "LARP_DS_SDL";

fn apply_unmanaged_user_launch_env(child: &mut Command, config: &Config) {
    let launch = &config.launch;
    if launch.gpu_crash_diagnostics {
        child.env(UNMANAGED_DRED, "1");
    }
    match launch.ds_input {
        PlayStationInput::Auto => {}
        PlayStationInput::Native => {
            child
                .env(UNMANAGED_DUALSENSE, "native")
                .env(UNMANAGED_DS_SDL, "0");
        }
        PlayStationInput::Sdl => {
            child
                .env(UNMANAGED_DUALSENSE, "auto")
                .env(UNMANAGED_DS_SDL, "1");
        }
    }
}

/// The `LARP_*` variables `prepare_command` sets (or leaves unset on purpose) from the
/// launcher's settings. `LARP_NO_MODS` is intentionally UNMANAGED so user overrides pass through.
const MANAGED_LARP_ENV_KEYS: &[&str] = &[
    "LARP_ENGINE",
    "LARP_PROFILE",
    "LARP_PC_RENDER_PREPARE",
    "LARP_LOG",
    "LARP_GAME_DIR",
    "LARP_CACHE_DIR",
    "LARP_SHADER_REPLACE",
    "LARP_DATA_DIR",
    "LARP_MODS_DIR",
    "LARP_ARABIC_MODE",
    "LARP_ARABIC_FONT",
    "LARP_ARABIC_DIR",
    "LARP_DLSS_PATH",
    "LARP_FSR_PATH",
    "LARP_XESS_PATH",
    "LARP_DITTOSR_PATH",
    "LARP_STREAMLINE_DIR",
    "LARP_MNK",
    "LARP_MNK_BINDINGS",
    "LARP_NATIVE_CONTROLS",
    "LARP_PROMPTS",
    "LARP_OVERLAY_THEME",
    "LARP_OVERLAY_LEGACY",
    "LARP_XESS_FG",
    "LARP_FG_BACKEND",
    "LARP_FRAME_GENERATOR",
    "LARP_MFG_UNLOCKER",
    "LARP_FG_CAMERA",
    "LARP_DLSS_PRESET",
    "LARP_DLSS_INT8",
    "LARP_DLSS_INT8_DIR",
    "LARP_OWNED",
    "LARP_RT",
    "LARP_SUBRENDER_WORKERS",
    "LARP_LAZY_PIPELINES",
    "LARP_LAZY_DRAWN_REPLAY",
    "LARP_CUT_PSO_PRELOAD",
    "LARP_WARM_SIBLINGS",
    "LARP_SUBMIT_AHEAD",
    "LARP_COPY_SLAB_BINS",
    "LARP_RT_COMPACT_MOST",
    "LARP_RT_FAST_TRACE",
    "LARP_SEND_AS_PREPARED",
    "LARP_PERF_OVERLAY",
    "LARP_HIDE_PIPELINE_BANNER",
    "LARP_ACHIEVEMENTS",
    "LARP_ACHIEVEMENT_SIZE",
    "LARP_ACHIEVEMENT_PLACE",
    "LARP_ACHIEVEMENT_VOLUME",
    "LARP_LANGUAGE",
    "LARP_GAME_LANGUAGE",
    "LARP_ULTRAWIDE",
    "LARP_NO_TEARING",
    "LARP_VSYNC",
    "LARP_XESS_ALLOW_TEARING",
    "LARP_ASYNC_COMPUTE",
    "LARP_WEATHER_FIX",
    "LARP_RAIN_FIX",
    "LARP_DS_TRIGGERS",
    "LARP_DS_HAPTICS",
    "LARP_HAPTICS_GAIN_DB",
    "LARP_HAPTICS_LOG",
    "LARP_DS_SPEAKER",
    "LARP_DS_SPEAKER_GAIN_DB",
    "LARP_DS_POLICE_RADIO",
    "LARP_DS_PS5_FEEL",
    "LARP_DS_TRIGGER_STRENGTH",
    "LARP_DS_LIGHTBAR",
    "LARP_XBOX_LED",
    "LARP_MIP_BIAS",
    "LARP_KEPT_MIPS_MB",
    "LARP_TEXTURE_POLICY",
    "LARP_QUAD_PREWARM",
    "LARP_DSTORAGE_CACHE_GB",
    "LARP_CORES",
    "LARP_CVV",
    "LARP_KEEP_GRAPHICS_PIPELINES",
    "LARP_HOST_RAM_FLOOR_MB",
    "LARP_DISPLAY_MODE",
    "LARP_HDR",
    "LARP_HDR_MAX_NITS",
    "LARP_HDR_PEAK_NITS",
    "LARP_HDR_PAPER_WHITE",
    "LARP_FRAME_WARP",
    "LARP_FRAME_WARP_BACKEND",
    "LARP_FRAME_WARP_MAX_DEG",
    "LARP_VIGNETTE",
    "LARP_PANEL_SCALE",
    "LARP_NO_ADVISOR",
    "LARP_RR_RAW",
    "LARP_RR_RAW_TITLE",
    "LARP_PC_ADAPTER_LUID",
    "LARP_PC_PREPARE_MEM_GUARD",
    "LARP_RT_FAR_OBJECTS",
    "LARP_STEADY_INDIRECT_LIGHT",
    "LARP_SHADOW_FIX",
    "LARP_YELLOW_FILTER",
    "LARP_TRUEKEYS",
    "TEQUILA_HOMESTEAD_START",
];

static CLASSIC_PREP_RUNNING: AtomicBool = AtomicBool::new(false);

pub fn classic_prep_running() -> bool {
    CLASSIC_PREP_RUNNING.load(Ordering::Acquire)
}

struct ClassicPrepGuard;

impl Drop for ClassicPrepGuard {
    fn drop(&mut self) {
        CLASSIC_PREP_RUNNING.store(false, Ordering::Release);
    }
}

const CLASSIC_REMOVED_NATIVE_ENV_KEYS: &[&str] = &[
    "LARP_ENGINE",
    "LARP_PC_RENDER_PREPARE",
    "TEQUILA_NATIVE_EMBED_DIR",
    "LARP_ARABIC_DIR",
    "LARP_ARABIC_MODE",
    "LARP_ARABIC_FONT",
    "LARP_PC_PREPARE_MEM_GUARD",
    "LARP_STEADY_INDIRECT_LIGHT",
    "LARP_RT_FAR_OBJECTS",
    "LARP_FG_BACKEND",
    "LARP_RR_RAW_TITLE",
    "LARP_HDR_PEAK_NITS",
    "LARP_FG_CAMERA",
    "LARP_NO_ADVISOR",
    "LARP_ACHIEVEMENTS",
    "LARP_DS_POLICE_RADIO",
    "LARP_DS_PS5_FEEL",
    "LARP_XBOX_LED",
    "LARP_TEXTURE_POLICY",
    "LARP_CVV",
    "LARP_DITTOSR_PATH",
    "LARP_OVERLAY_LEGACY",
    "LARP_LANGUAGE",
    "TEQUILA_HOMESTEAD_START",
    "LARP_TRUEKEYS",
    "LARP_SHADOW_FIX",
    "LARP_YELLOW_FILTER",
];

fn resolve_engine_switch_data_dir(configured_data_dir: &Path, root: &Path) -> PathBuf {
    if configured_data_dir.as_os_str().is_empty() {
        root.join("data")
    } else {
        configured_data_dir.to_path_buf()
    }
}

fn snapshot_saves_before_engine_switch_with<B, V>(
    prev_engine: Option<&str>,
    next_engine: &str,
    configured_data_dir: &Path,
    root: &Path,
    backup_fn: B,
    vault_fn: V,
) -> bool
where
    B: FnOnce(&str, &Path),
    V: FnOnce(&Path),
{
    let Some(prev) = prev_engine.filter(|p| !p.eq_ignore_ascii_case(next_engine)) else {
        return false;
    };
    let data_dir = resolve_engine_switch_data_dir(configured_data_dir, root);
    let label = format!("engine-switch-{prev}-to-{next_engine}");
    backup_fn(&label, &data_dir);
    vault_fn(&data_dir);
    true
}

fn snapshot_saves_before_engine_switch(
    prev_engine: Option<&str>,
    next_engine: &str,
    configured_data_dir: &Path,
    root: &Path,
) -> bool {
    snapshot_saves_before_engine_switch_with(
        prev_engine,
        next_engine,
        configured_data_dir,
        root,
        |label, data_dir| {
            let _ = crate::pcsetup::backup_saves_before_update(label, &[data_dir.to_path_buf()]);
        },
        |data_dir| {
            let _ = crate::pcsetup::sync_saves_to_vault(data_dir);
        },
    )
}

/// Ensures Classic launches always set `perf_alerts = "off"` so Vodka's top-of-screen
/// `"VRAM nearly full"` advisor notice never appears while F9 and F10 menus remain intact.
fn prepare_launch_settings_changes(active_engine: &str, changes: &Values) -> Values {
    let mut launch_changes = changes.clone();
    if active_engine.eq_ignore_ascii_case("classic") {
        launch_changes.insert("perf_alerts".into(), "off".into());
    }
    launch_changes
}

pub fn configure_classic_env(
    cmd: &mut Command,
    install_dir: &Path,
    classic_cache: &Path,
    adapter_luid: Option<&str>,
) {
    configure_classic_env_full(cmd, install_dir, Path::new(""), classic_cache, adapter_luid, &Values::new());
}

pub fn configure_classic_env_full(
    cmd: &mut Command,
    install_dir: &Path,
    game_dir: &Path,
    classic_cache: &Path,
    adapter_luid: Option<&str>,
    saved_settings: &Values,
) {
    for key in CLASSIC_REMOVED_NATIVE_ENV_KEYS {
        cmd.env_remove(key);
    }
    // Remove over-tuned Classic flags that regressed frame pacing; proven v0.8.4 warm-cache
    // smoothness keeps LARP_LAZY_PIPELINES=0 and lets Vodka pick its native worker count.
    for key in [
        "LARP_LAZY_DRAWN_REPLAY",
        "LARP_CUT_PSO_PRELOAD",
        "LARP_WARM_SIBLINGS",
        "LARP_SUBMIT_AHEAD",
        "LARP_COPY_SLAB_BINS",
        "LARP_RT_COMPACT_MOST",
        "LARP_RT_FAST_TRACE",
        "LARP_SEND_AS_PREPARED",
    ] {
        cmd.env_remove(key);
    }
    cmd.env("LARP_CACHE_DIR", classic_cache)
        .env("LARP_LAZY_PIPELINES", "0");

    // Preserve explicit numeric 5..=8 worker overrides; otherwise unset so Vodka picks its
    // native optimal count (6 on 16T, 5 on 6-8T) without "auto" warnings.
    let existing_workers = cmd
        .get_envs()
        .find(|(k, _)| k.eq_ignore_ascii_case("LARP_SUBRENDER_WORKERS"))
        .and_then(|(_, v)| v)
        .and_then(|v| v.to_str())
        .and_then(|s| s.trim().parse::<u8>().ok())
        .filter(|n| (5..=8).contains(n));
    match existing_workers {
        Some(n) => {
            cmd.env("LARP_SUBRENDER_WORKERS", n.to_string());
        }
        None => {
            cmd.env_remove("LARP_SUBRENDER_WORKERS");
        }
    }
    let title_async_on = saved_settings
        .get("async_compute_enabled")
        .is_some_and(|v| v.eq_ignore_ascii_case("on"));
    if existing_workers != Some(5) || !title_async_on {
        cmd.env("LARP_ASYNC_COMPUTE", "0");
    }

    let dlss_dir = resolve_runtime_dir(install_dir, game_dir, "dlss", "nvngx_dlss.dll")
        .unwrap_or_else(|| install_dir.join("dlss"));
    if dlss_dir.exists() {
        cmd.env("LARP_DLSS_PATH", dlss_dir);
    }
    let dof_enabled = saved_settings
        .get("depth_of_field")
        .is_none_or(|v| !v.eq_ignore_ascii_case("off"));
    cmd.env("LARP_DEPTH_OF_FIELD", if dof_enabled { "1" } else { "0" });
    let classic_shaders = install_dir
        .join("presets")
        .join("classic-engine")
        .join("shader-replace");
    if classic_shaders.is_dir() {
        cmd.env("LARP_SHADER_REPLACE", classic_shaders);
    } else {
        let fallback_shaders = install_dir.join("shader-replace");
        if fallback_shaders.is_dir() {
            cmd.env("LARP_SHADER_REPLACE", fallback_shaders);
        }
    }
    if let Some(luid) = adapter_luid.map(str::trim).filter(|s| !s.is_empty()) {
        cmd.env("LARP_PC_ADAPTER_LUID", luid);
    }
    let rr_raw = saved_settings.get("ray_reconstruction").map(String::as_str) == Some("on")
        && saved_settings.get("beer_rr").map(String::as_str) == Some("on");
    cmd.env("LARP_RR_RAW", if rr_raw { "1" } else { "0" });
}

fn rebuild_command_for_exe(source: &Command, exe: &Path, root: &Path, kind: Kind) -> Command {
    let mut rebuilt = command(exe);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        rebuilt.creation_flags(creation_flags_for(kind));
    }
    rebuilt
        .current_dir(root)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (key, value) in source.get_envs() {
        match value {
            Some(v) => {
                rebuilt.env(key, v);
            }
            None => {
                rebuilt.env_remove(key);
            }
        }
    }
    rebuilt.args(source.get_args());
    rebuilt
}

fn avail_ram_bytes() -> u64 {
    #[cfg(windows)]
    {
        use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
        let mut memory = MEMORYSTATUSEX {
            dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        if unsafe { GlobalMemoryStatusEx(&mut memory) }.is_ok() {
            return memory.ullAvailPhys;
        }
    }
    config::host_ram()
}

fn unix_timestamp_utc() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format!("{secs}")
}

fn strip_ansi(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\x1b' {
            if chars.peek() == Some(&'[') {
                chars.next();
                while let Some(c) = chars.next() {
                    if c.is_ascii_alphabetic() {
                        break;
                    }
                }
            }
            continue;
        }
        out.push(ch);
    }
    out
}

fn is_tracing_log_line(clean: &str) -> bool {
    let s = clean.trim_start();
    // ISO-8601 timestamp prefix emitted by tracing_subscriber (e.g. 2026-12-30T18:06:50.124423Z)
    let bytes = s.as_bytes();
    if bytes.len() >= 20
        && bytes[0..4].iter().all(|b| b.is_ascii_digit())
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && bytes[10] == b'T'
    {
        return true;
    }
    s.starts_with("INFO ")
        || s.starts_with("WARN ")
        || s.starts_with("ERROR ")
        || s.starts_with("DEBUG ")
        || s.starts_with("TRACE ")
}

fn parse_classic_prep_progress(line: &str) -> Option<(u64, u64)> {
    let clean = strip_ansi(line);
    let trimmed = clean.trim();
    if is_tracing_log_line(trimmed) {
        return None;
    }
    let body = trimmed
        .strip_prefix("PROGRESS ")
        .or_else(|| trimmed.strip_prefix("prepared "))?;
    for token in body.split(|c: char| !c.is_ascii_digit() && c != '/') {
        if let Some((left, right)) = token.split_once('/')
            && !left.is_empty()
            && !right.is_empty()
            && let (Ok(done), Ok(total)) = (left.parse::<u64>(), right.parse::<u64>())
            && total > 0
            && done <= total
        {
            return Some((done, total));
        }
    }
    None
}

fn format_classic_prep_stage(clean: &str) -> Option<&'static str> {
    let trimmed = clean.trim();
    if trimmed.is_empty() || is_tracing_log_line(trimmed) {
        return None;
    }
    if trimmed.starts_with("containers") {
        return Some("Scanning game shader containers...");
    }
    if trimmed.starts_with("cache_dir") {
        return Some("Opening shader cache...");
    }
    if trimmed.starts_with("timing") {
        return Some("Finalizing shader cache...");
    }
    None
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ClassicPrepProgress {
    phase: &'static str,
    line: String,
    message: String,
    done: Option<u64>,
    total: Option<u64>,
    percent: Option<f64>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ClassicPrepDone {
    ok: bool,
    pipelines: u64,
    error: Option<String>,
    cancelled: bool,
}

pub fn start_classic_shader_prep(app: AppHandle, runner: &Runner, config: &Config) -> Result<()> {
    let mut active = runner.lock_active();
    ensure!(
        active.kind.is_none() && !native::any_engine_running() && !classic_prep_running(),
        "Another operation or shader preparation is already running"
    );
    native::check_playing_lock(&config.paths.data_dir)?;
    let probe = crate::hardware::native_rebar_status();
    let install_dir = runtime_dir(&config.paths.larp_exe)?;
    let _ = fs::remove_file(install_dir.join("shader-prep-receipt-classic.json.part"));
    let classic_exe = crate::updater::materialize_classic_engine(&install_dir)?.ok_or_else(|| {
        anyhow::anyhow!(
            "Failed to materialize {} in {}",
            crate::updater::CLASSIC_ENGINE_NAME,
            install_dir.display()
        )
    })?;
    let classic_cache =
        config::map_cache_dir_for_engine(&config.paths.cache_dir, "classic");
    fs::create_dir_all(&classic_cache).context("Creating the Classic shader cache directory")?;
    if let Some(free_bytes) = native::free(&classic_cache) {
        ensure!(
            free_bytes >= crate::shader_prep::CLASSIC_CACHE_MIN_FREE_BYTES,
            "Not enough free disk space in {} for Classic shader cache ({} bytes free, need at least {}).",
            classic_cache.display(),
            free_bytes,
            crate::shader_prep::CLASSIC_CACHE_MIN_FREE_BYTES
        );
    }
    let total_ram = config::host_ram();
    let avail_ram = avail_ram_bytes();
    let logical_cores = thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);
    let jobs = crate::shader_prep::recommended_classic_prep_jobs(
        total_ram,
        avail_ram,
        logical_cores,
    );

    CLASSIC_PREP_RUNNING
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .map_err(|_| anyhow::anyhow!("Classic shader preparation is already running"))?;

    let mut cmd = command(&classic_exe);
    cmd.current_dir(&install_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .args([
            "prepare-shaders",
            "--console",
            &config.launch.console,
            "--pipelines",
            "--jobs",
            &jobs.to_string(),
        ])
        .env("LARP_CACHE_DIR", &classic_cache)
        .env("LARP_DATA_DIR", &config.paths.data_dir)
        .env("LARP_GAME_DIR", &config.paths.game_dir)
        .env("NO_COLOR", "1");
    let classic_async_on = if config.paths.data_dir.is_absolute() {
        crate::settings::load(&config.paths.data_dir)
            .ok()
            .and_then(|s| s.get("async_compute_enabled").cloned())
            .is_some_and(|v| v.eq_ignore_ascii_case("on"))
    } else {
        false
    };
    if !classic_async_on {
        cmd.env("LARP_ASYNC_COMPUTE", "0");
    }
    let dlss_dir = resolve_runtime_dir(&install_dir, &config.paths.game_dir, "dlss", "nvngx_dlss.dll")
        .unwrap_or_else(|| install_dir.join("dlss"));
    if dlss_dir.exists() {
        cmd.env("LARP_DLSS_PATH", dlss_dir);
    }
    let classic_shaders = install_dir
        .join("presets")
        .join("classic-engine")
        .join("shader-replace");
    if classic_shaders.is_dir() {
        cmd.env("LARP_SHADER_REPLACE", classic_shaders);
    } else {
        let fallback_shaders = install_dir.join("shader-replace");
        if fallback_shaders.is_dir() {
            cmd.env("LARP_SHADER_REPLACE", fallback_shaders);
        }
    }
    if let Some(luid) = probe
        .adapter_luid
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        cmd.env("LARP_PC_ADAPTER_LUID", luid);
    }

    let engine_build_id = crate::updater::installed_build_id(&classic_exe)
        .or_else(|| crate::updater::installed_build_id(&config.paths.larp_exe))
        .unwrap_or_default();
    let gpu = probe.gpu_name.clone().unwrap_or_default();
    let driver_version = probe.driver_version.clone().unwrap_or_default();
    let console = config.launch.console.clone();
    let logs = app
        .state::<crate::Launcher>()
        .base
        .join("logs");
    let _ = fs::create_dir_all(&logs);
    let mut log_file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(logs.join("launcher.log"))
        .ok();
    runner
        .recent_logs
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clear();

    *active = Active {
        kind: Some(Kind::Shaders),
        child: None,
        native: None,
        embed_dir: None,
        cancelled: false,
        stopped: None,
    };
    drop(active);

    let _ = app.emit(
        "process-status",
        Status {
            kind: Kind::Shaders,
            active: true,
            code: Some("starting"),
            message: "Preparing Classic shaders…".into(),
            done: None,
            total: None,
            failed: false,
            shader_verified: None,
        },
    );

    let runner = runner.clone();
    thread::Builder::new()
        .name("classic-shader-prep".into())
        .spawn(move || {
            let _guard = ClassicPrepGuard;
            let mut pipelines = 0u64;
            let mut cancelled = false;
            let run_result: Result<()> = (|| {
                let mut child = cmd
                    .spawn()
                    .with_context(|| format!("Starting {}", classic_exe.display()))?;
                let stdout = child.stdout.take();
                let stderr = child.stderr.take();
                {
                    let mut active = runner.lock_active();
                    if active.cancelled {
                        let _ = child.kill();
                        let _ = child.wait();
                        cancelled = true;
                        return Ok(());
                    }
                    active.child = Some(child);
                }
                let (tx, rx) = mpsc::channel::<Line>();
                let out_handle = stdout.map(|stdout| {
                    let tx = tx.clone();
                    thread::spawn(move || read_lines(stdout, "stdout", tx))
                });
                let err_handle = stderr.map(|stderr| {
                    let tx = tx.clone();
                    thread::spawn(move || read_lines(stderr, "stderr", tx))
                });
                drop(tx);
                for line in rx {
                    let clean_text = strip_ansi(&line.text);
                    let clean_line = Line {
                        source: line.source,
                        text: clean_text.clone(),
                        at: line.at,
                    };
                    if let Some(f) = log_file.as_mut() {
                        let _ = writeln!(f, "[{}] {}", clean_line.source, clean_line.text);
                    }
                    {
                        let mut recent = runner
                            .recent_logs
                            .lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner());
                        recent.push(clean_line.clone());
                        if recent.len() > 160 {
                            let drop_count = recent.len() - 160;
                            recent.drain(..drop_count);
                        }
                    }
                    if let Some((done, total)) = parse_classic_prep_progress(&clean_text) {
                        pipelines = pipelines.max(total.max(done));
                        let stage_msg = if clean_text.trim().starts_with("prepared ") {
                            format!("Prepared {done} / {total} shaders")
                        } else {
                            format!("Compiling shaders ({done} / {total})")
                        };
                        let _ = app.emit(
                            "classic-prep-progress",
                            ClassicPrepProgress {
                                phase: "compiling",
                                line: stage_msg.clone(),
                                message: stage_msg,
                                done: Some(done),
                                total: Some(total),
                                percent: Some((done as f64 / total as f64) * 100.0),
                            },
                        );
                    } else if let Some(stage_msg) = format_classic_prep_stage(&clean_text) {
                        let _ = app.emit(
                            "classic-prep-progress",
                            ClassicPrepProgress {
                                phase: "scanning",
                                line: stage_msg.to_owned(),
                                message: stage_msg.to_owned(),
                                done: None,
                                total: None,
                                percent: None,
                            },
                        );
                    }
                    let _ = app.emit("process-log", vec![clean_line]);
                }
                if let Some(handle) = out_handle {
                    let _ = handle.join();
                }
                if let Some(handle) = err_handle {
                    let _ = handle.join();
                }
                let maybe_child = runner.lock_active().child.take();
                let status = if let Some(mut c) = maybe_child {
                    c.wait().context("Waiting for Classic shader preparation")?
                } else {
                    cancelled = runner.lock_active().cancelled;
                    return Ok(());
                };
                cancelled = runner.lock_active().cancelled;
                if cancelled {
                    return Ok(());
                }
                ensure!(
                    status.success(),
                    "Classic shader preparation failed with exit code {}",
                    status
                        .code()
                        .map_or_else(|| "unknown".into(), |c| c.to_string())
                );
                let receipt = crate::shader_prep::ClassicShaderPrepReceipt {
                    schema: 1,
                    status: "complete".into(),
                    engine_build_id,
                    gpu,
                    driver_version,
                    console,
                    pipelines,
                    created_utc: unix_timestamp_utc(),
                };
                crate::shader_prep::write_classic_receipt_atomic(&install_dir, &receipt)?;
                Ok(())
            })();
            {
                let mut active = runner.lock_active();
                if active.cancelled {
                    cancelled = true;
                }
                *active = Active::default();
            }
            let (ok, error, code, message, failed) = if cancelled {
                (false, None, Some("canceled"), "Operation canceled".into(), false)
            } else {
                match run_result {
                    Ok(()) => (true, None, Some("finished"), "Classic shader preparation finished".into(), false),
                    Err(error) => {
                        let msg = format!("{error:#}");
                        (false, Some(msg.clone()), Some("failed"), msg, true)
                    }
                }
            };
            let _ = app.emit(
                "process-status",
                Status {
                    kind: Kind::Shaders,
                    active: false,
                    code,
                    message,
                    done: None,
                    total: None,
                    failed,
                    shader_verified: None,
                },
            );
            let _ = app.emit(
                "classic-prep-done",
                ClassicPrepDone {
                    ok,
                    pipelines,
                    error,
                    cancelled,
                },
            );
        })
        .context("Spawning Classic shader preparation thread")?;

    Ok(())
}

fn is_managed_larp_env(upper_name: &str) -> bool {
    MANAGED_LARP_ENV_KEYS.contains(&upper_name)
        || SETTINGS
            .iter()
            .filter_map(|def| def.env)
            .any(|key| key.eq_ignore_ascii_case(upper_name))
}

fn configure_for_vendor(
    config: &mut Config,
    kind: Kind,
    vendor_id: Option<u32>,
    gpu_tier: crate::pcsetup::GpuTier,
) -> Result<bool> {
    let nvidia = vendor_id == Some(0x10de);
    ensure!(
        kind != Kind::Profile || nvidia,
        "NVIDIA profile requires an NVIDIA GPU."
    );
    if vendor_id.is_some() && !nvidia {
        config.launch.use_mfg_unlocker = false;
        config.launch.dlss_int8 = "off".into();
        config.launch.dlss_preset = DEFAULT.into();
    } else if gpu_tier == crate::pcsetup::GpuTier::Rtx50 {
        // RTX 50 supports hardware 4x Multi-Frame Generation natively; never inject MFGUnlocker.
        config.launch.use_mfg_unlocker = false;
    }
    Ok(nvidia)
}

fn prepare_command(config: &Config, root: &Path, kind: Kind) -> Result<Command> {
    #[cfg(not(test))]
    let gpu_tier = {
        let info = crate::hardware::detect_gpu_driver();
        (!info.gpu.is_empty()).then(|| crate::pcsetup::classify_gpu_tier(&info.gpu))
    };
    #[cfg(test)]
    let gpu_tier = None;
    prepare_command_with_tier(config, root, kind, gpu_tier)
}

fn prepare_command_with_tier(
    config: &Config,
    root: &Path,
    kind: Kind,
    gpu_tier: Option<crate::pcsetup::GpuTier>,
) -> Result<Command> {
    ensure!(
        kind != Kind::Shaders,
        "Classic shader preparation is disabled in v1.0 Native-only mode"
    );
    let paths = &config.paths;
    config::validate_runner_target(&paths.larp_exe)?;
    if let Some(reason) = crate::cpu::incompatibility(&paths.larp_exe) {
        anyhow::bail!(reason);
    }
    let mut child = command(&paths.larp_exe);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        child.creation_flags(creation_flags_for(kind));
    }
    child.current_dir(root);
    child
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    // Clear only the launcher's own managed `LARP_*` keys (preserving LARP_NO_MODS etc.).
    for (key, _) in std::env::vars_os() {
        let name = key.to_string_lossy().to_ascii_uppercase();
        if is_managed_larp_env(&name) {
            child.env_remove(key);
        }
    }
    child.env("LARP_LOG", "info").env("NO_COLOR", "1");
    if kind == Kind::Profile {
        return Ok(child);
    }

    let saved_settings = if paths.data_dir.is_absolute() {
        crate::settings::load(&paths.data_dir).unwrap_or_default()
    } else {
        Values::new()
    };
    if let Some(ui_lang) = resolve_effective_ui_language(config, root, &saved_settings) {
        child.env("LARP_LANGUAGE", ui_lang);
    }

    config::validate_path("gameDir", &paths.game_dir)?;
    config::validate_path("cacheDir", &paths.cache_dir)?;
    config::validate_path("modsDir", &paths.mods_dir)?;

    let resolved_cache = config::resolve_native_cache_dir(&paths.cache_dir);
    fs::create_dir_all(&resolved_cache).context("Creating the shader cache directory")?;
    child
        .env("LARP_GAME_DIR", &paths.game_dir)
        .env("LARP_CACHE_DIR", &resolved_cache)
        .env("LARP_ENGINE", ENGINE_NATIVE);

    // P0-8: Native-only mode skips shader-replace/ directory requirement.
    if let Some(dir) = crate::pcsetup::resolve_shader_replace_dir(config, root) {
        let audit = crate::pcsetup::audit_shader_replace(&dir);
        if audit.dxil_files > 0 && config.launch.shader_replace_mode != "native" {
            child.env("LARP_SHADER_REPLACE", dir);
        } else {
            child.env("LARP_SHADER_REPLACE", "0");
        }
    } else {
        child.env("LARP_SHADER_REPLACE", "0");
    }

    // P0-7: Clear LARP_PROFILE so save-profiles/<id>/ is the single source of truth.
    child.env_remove("LARP_PROFILE");

    // Stage 2 lock: prevent Play Now bypass in tequila-pc/src/panels/waiting.rs.
    child.env("LARP_PC_RENDER_PREPARE", if ALLOW_STAGE2_PLAY_NOW { "1" } else { "0" });

    let launch = &config.launch;
    let saved_bindings = !paths.bindings.as_os_str().is_empty()
        && paths
            .bindings
            .try_exists()
            .context("Checking the key bindings file (Settings -> Keybinds)")?;
    if saved_bindings {
        config::validate_path("bindings", &paths.bindings)?;
    }
    let data = config::data_dir(&paths.data_dir)?;
    child.env("LARP_DATA_DIR", data);

    let resolved_user_bindings_path =
        crate::bindings::resolve_path_with_data(&paths.bindings, &paths.game_dir, &paths.data_dir, root);
    let loaded_user_bindings = crate::bindings::load(&resolved_user_bindings_path, true)
        .ok()
        .map(|payload| payload.bindings);
    let jf_bindings_path = root.join("native-controls").join("native-input").join("bindings.ini");
    let overwrite_from_user_bindings = match (
        fs::metadata(&resolved_user_bindings_path).and_then(|m| m.modified()).ok(),
        fs::metadata(&jf_bindings_path).and_then(|m| m.modified()).ok(),
    ) {
        (_, None) => true,
        (Some(user_mtime), Some(jf_mtime)) => user_mtime > jf_mtime,
        (None, Some(_)) => false,
    };
    let jf_native_active = launch.keyboard_mouse
        && match sync_jf_native_controls_with_mode(
            root,
            loaded_user_bindings.as_ref(),
            overwrite_from_user_bindings,
        ) {
            Ok(dll_path) => {
                let prompts_env = resolve_jf_native_prompts_env(loaded_user_bindings.as_ref());
                child
                    .env("LARP_NATIVE_CONTROLS", dll_path)
                    .env("LARP_MNK", "0")
                    .env("LARP_PROMPTS", prompts_env)
                    .env(
                        "LARP_MNK_BINDINGS",
                        root.join("native-controls")
                            .join("tequila-disabled-bindings.ini"),
                    );
                true
            }
            Err(err) => {
                eprintln!(
                    "launcher: JF native controls unavailable ({err}); falling back to classic bindings.ini"
                );
                false
            }
        };
    if !jf_native_active {
        let bindings_file = if saved_bindings {
            Some(paths.bindings.clone())
        } else {
            crate::bindings::write_resolved(
                Path::new(""),
                &paths.game_dir,
                &paths.data_dir,
                root,
                None,
                |file| {
                    if !file.is_file()
                        && let Err(err) = crate::bindings::create_defaults(file)
                        && !file.is_file()
                    {
                        return Err(err);
                    }
                    Ok(file.to_owned())
                },
            )
            .ok()
        }
        .or_else(|| Some(root.join("bindings.ini")));
        if let Some(bindings) = bindings_file {
            child.env("LARP_MNK_BINDINGS", bindings);
        }
    }
    child.env("LARP_OVERLAY_THEME", overlay_theme_env(&config.theme));

    // P0-4: Forward LARP_MODS_DIR + Native Arabic env vars (arabic_data/v1).
    let custom_mods = (!paths.mods_dir.as_os_str().is_empty())
        .then_some(paths.mods_dir.as_path());
    if let Some(mods_dir) = custom_mods.filter(|d| d.is_dir()) {
        child.env("LARP_MODS_DIR", mods_dir);
    }
    let active_mods_dir = crate::arabic_mod::resolve_mods_dir(Some(root), custom_mods)
        .unwrap_or_else(|| root.join("mods"));
    let ar_mode = crate::arabic_mod::normalize_mode(&config.arabic_mode);
    let ar_font = crate::arabic_mod::normalize_font(&config.arabic_font);
    if kind == Kind::Play && active_mods_dir.is_dir() {
        crate::arabic_mod::sync_mod_locales_for_mode(
            &active_mods_dir,
            ar_mode != crate::arabic_mod::MODE_OFF,
        );
    }
    child
        .env("LARP_ARABIC_MODE", &ar_mode)
        .env("LARP_ARABIC_FONT", &ar_font)
        .env("LARP_ARABIC_DIR", active_mods_dir.join("arabic_data").join("v1"));

    let dlss_dir = resolve_runtime_dir(root, &paths.game_dir, "dlss", "nvngx_dlss.dll")
        .unwrap_or_else(|| root.join("dlss"));
    let fsr_dir = resolve_runtime_dir(
        root,
        &paths.game_dir,
        "fsr",
        "amd_fidelityfx_loader_dx12.dll",
    )
    .unwrap_or_else(|| root.join("fsr"));
    let xess_dir = resolve_runtime_dir(root, &paths.game_dir, "xess", "libxess.dll")
        .or_else(|| resolve_runtime_dir(root, &paths.game_dir, "xess", "libxess_fg.dll"))
        .unwrap_or_else(|| root.join("xess"));
    let streamline_dir = streamline_dir(root, &paths.game_dir);
    child
        .env("LARP_DLSS_PATH", dlss_dir)
        .env("LARP_FSR_PATH", fsr_dir)
        .env("LARP_XESS_PATH", &xess_dir);
    if let Some(dittosr_dir) = crate::runtimes::detect_local_dittosr(root) {
        child.env("LARP_DITTOSR_PATH", dittosr_dir);
    }
    if let Some(ref dir) = streamline_dir {
        child.env("LARP_STREAMLINE_DIR", dir);
    }

    let fg_setting = saved_settings
        .get("frame_generation")
        .map(String::as_str)
        .unwrap_or(DEFAULT);
    let fg_enabled = !matches!(fg_setting, "off" | "default");
    let chosen_generator = saved_settings
        .get("frame_generator")
        .map(String::as_str)
        .filter(|v| *v != DEFAULT)
        .or_else(|| {
            (launch.frame_generator != "auto" && launch.frame_generator != DEFAULT)
                .then_some(launch.frame_generator.as_str())
        });
    let mfg_gen_eligible = chosen_generator.is_none_or(|g| g == "dlss");
    if let Some(fg_backend) = chosen_generator {
        if fg_backend == "xess" {
            child.env("LARP_FRAME_GENERATOR", "xess");
            let mult = match fg_setting {
                "2x" | "3x" | "4x" | "5x" | "6x" => Some("2"),
                _ => None,
            };
            if let Some(mult) = mult {
                child.env("LARP_XESS_FG", mult);
            }
        } else {
            child.env("LARP_FRAME_GENERATOR", fg_backend);
            if fg_backend == "dlss" && streamline_dir.is_some() {
                child.env("LARP_FG_BACKEND", "streamline");
            }
        }
    }
    // Native MFG contract: LARP_MFG_UNLOCKER=<path>, only when frame_generation != off/default,
    // generator is DLSS or Auto, use_mfg_unlocker is enabled, and GPU is not RTX 50 (native MFG).
    if let Some(mfg) = resolve_mfg_unlocker(
        root,
        &paths.game_dir,
        launch,
        streamline_dir.is_some(),
        fg_enabled,
        mfg_gen_eligible,
        gpu_tier,
    )? {
        child.env("LARP_MFG_UNLOCKER", mfg);
        let ini = root.join(MFG_UI_INI);
        if ini.is_file() {
            let text = fs::read_to_string(&ini).unwrap_or_default();
            if let Some(seen) = mfg_menu_marked_seen(&text) {
                let _ = fs::write(&ini, seen);
            }
        }
    }

    if launch.resolution != DEFAULT {
        let resolution = SETTINGS
            .iter()
            .find(|def| def.key == "resolution")
            .context("Missing resolution setting definition")?;
        let env_key = resolution
            .env
            .context("Missing environment variable for resolution setting")?;
        child.env(env_key, &launch.resolution);
    }
    if launch.dlss_preset != DEFAULT {
        child.env("LARP_DLSS_PRESET", &launch.dlss_preset);
    }
    if launch.dlss_int8 != "off" {
        let dir = resolve_runtime_dir(root, &paths.game_dir, "dlss-int8", "dlssg_sm86.dll")
            .unwrap_or_else(|| root.join("dlss-int8"));
        child
            .env("LARP_DLSS_INT8", &launch.dlss_int8)
            .env("LARP_DLSS_INT8_DIR", dir);
    }
    if launch.fg_camera == config::FG_CAMERA_PROJECTION {
        child.env("LARP_FG_CAMERA", &launch.fg_camera);
    }
    let owned = [
        (launch.ultimate_edition, "9PN4LLBR8RCH"),
        (launch.vice_city_pack, "9PLVSSH8849X"),
    ]
    .into_iter()
    .filter_map(|(owned, id)| owned.then_some(id))
    .collect::<Vec<_>>();
    if !owned.is_empty() {
        child.env("LARP_OWNED", owned.join(","));
    }

    child.env("LARP_RT", "hardware");
    if launch.ultrawide {
        child.env("LARP_ULTRAWIDE", "1");
    }
    apply_unmanaged_user_launch_env(&mut child, config);

    let (workers, async_compute) =
        match crate::cpu_profile::resolve(&launch.cpu_profile, &crate::cpu_profile::detect()) {
            Some(values) => (values.workers, values.async_compute),
            None => (launch.subrender_workers, launch.async_compute),
        };
    child.env(
        "LARP_SUBRENDER_WORKERS",
        match workers {
            0 => "auto".to_owned(),
            n => n.to_string(),
        },
    );
    // Actively enforce workers > 5 => LARP_ASYNC_COMPUTE=0 (context slot constraint 1 + 2n <= 12).
    if !async_compute || workers > 5 {
        child.env("LARP_ASYNC_COMPUTE", "0");
    }
    child
        .env(
            "LARP_LAZY_PIPELINES",
            if launch.lazy_pipelines { "1" } else { "0" },
        )
        .env(
            "LARP_PERF_OVERLAY",
            if launch.perf_overlay { "1" } else { "0" },
        );
    if launch.hide_pipeline_banner {
        child.env("LARP_HIDE_PIPELINE_BANNER", "1");
    }
    // Trophies & pause entries disabled unconditionally.
    if !launch.game_language.is_empty() && launch.game_language != "auto" {
        child.env("LARP_GAME_LANGUAGE", &launch.game_language);
    }
    if !launch.keyboard_mouse {
        child.env("LARP_MNK", "0");
    }
    if !launch.allow_tearing {
        child.env("LARP_NO_TEARING", "1");
    }
    if launch.vsync {
        child.env("LARP_VSYNC", "1");
    }
    child.env("LARP_WEATHER_FIX", if launch.weather_fix { "1" } else { "0" });
    if launch.rain_fix {
        child.env("LARP_RAIN_FIX", "1");
    } else {
        child.env_remove("LARP_RAIN_FIX");
    }

    // DualSense & Xbox controller options.
    if !launch.ds_triggers {
        child.env("LARP_DS_TRIGGERS", "0");
    }
    if !launch.ds_haptics {
        child.env("LARP_DS_HAPTICS", "0");
    }
    child.env("LARP_DS_SPEAKER", if launch.ds_speaker { "1" } else { "0" });
    if !launch.ds_police_radio {
        child.env("LARP_DS_POLICE_RADIO", "0");
    }
    if matches!(launch.ds_ps5_feel.as_str(), "on" | "off") {
        child.env("LARP_DS_PS5_FEEL", &launch.ds_ps5_feel);
    }
    if let Some(gain) = launch.ds_haptics_gain_db {
        child.env("LARP_HAPTICS_GAIN_DB", gain.clamp(-24, 24).to_string());
    }
    if let Some(gain) = launch.ds_speaker_gain_db {
        child.env("LARP_DS_SPEAKER_GAIN_DB", gain.clamp(-24, 24).to_string());
    }
    if launch.ds_haptics_log {
        child.env("LARP_HAPTICS_LOG", "1");
    }
    if matches!(
        launch.ds_trigger_strength.as_str(),
        "strong" | "medium" | "weak" | "off"
    ) {
        child.env("LARP_DS_TRIGGER_STRENGTH", &launch.ds_trigger_strength);
    }
    if launch.ds_lightbar != "dynamic" && !launch.ds_lightbar.is_empty() {
        child.env("LARP_DS_LIGHTBAR", &launch.ds_lightbar);
    }
    if launch.xbox_led != "auto" && !launch.xbox_led.is_empty() {
        child.env("LARP_XBOX_LED", &launch.xbox_led);
    }

    child.env("LARP_MIP_BIAS", launch.mip_bias_value());
    if let Some(mb) = launch.kept_mips_mb {
        child.env("LARP_KEPT_MIPS_MB", mb.to_string());
    }
    if let Some(policy) = &launch.texture_policy {
        child.env("LARP_TEXTURE_POLICY", policy);
    }
    child.env(
        "LARP_QUAD_PREWARM",
        if launch.quad_prewarm { "1" } else { "0" },
    );
    if let Some(cap) = launch.dstorage_cache_gb {
        child.env("LARP_DSTORAGE_CACHE_GB", cap.to_string());
    }
    if !launch.cpu_cores_policy.is_empty() && launch.cpu_cores_policy != "fast" {
        child.env("LARP_CORES", &launch.cpu_cores_policy);
    }
    if launch.nvapi_cvv {
        child.env("LARP_CVV", "1");
    }
    if launch.memory_mode == "low_ram" {
        child
            .env("LARP_KEEP_GRAPHICS_PIPELINES", "0")
            .env("LARP_HOST_RAM_FLOOR_MB", "512");
    }
    if launch.overlay_legacy {
        child.env("LARP_OVERLAY_LEGACY", "1");
    }

    let display_mode = match saved_settings.get("display_mode").map(String::as_str) {
        Some("windowed") => "windowed",
        _ => "borderless",
    };
    child.env("LARP_DISPLAY_MODE", display_mode);
    if saved_settings.get("hdr").map(String::as_str) == Some("on") {
        child.env("LARP_HDR", "1");
    }
    if let Some(peak) = saved_settings.get("hdr_peak_brightness") {
        child.env("LARP_HDR_MAX_NITS", peak);
        if !saved_settings.contains_key("hdr_peak_nits") {
            child.env("LARP_HDR_PEAK_NITS", peak);
        }
    }
    if let Some(paper) = saved_settings.get("hdr_paper_white") {
        child.env("LARP_HDR_PAPER_WHITE", paper);
    }
    if saved_settings.get("frame_warp").map(String::as_str) == Some("on") {
        child
            .env("LARP_FRAME_WARP", "1")
            .env("LARP_FRAME_WARP_BACKEND", "ngx");
    }
    if let Some(deg) = saved_settings.get("frame_warp_reach") {
        child.env("LARP_FRAME_WARP_MAX_DEG", deg);
    }
    if let Some(vig) = saved_settings.get("vignette") {
        child.env("LARP_VIGNETTE", if vig == "off" { "0" } else { "1" });
    }
    if let Some(scale) = saved_settings.get("panel_scale")
        && let Ok(pct) = scale.trim_end_matches('%').parse::<u32>()
    {
        child.env("LARP_PANEL_SCALE", pct.clamp(50, 150).to_string());
    }
    if saved_settings.get("perf_alerts").map(String::as_str) == Some("off") {
        child.env("LARP_NO_ADVISOR", "1");
    }
    if saved_settings.get("ray_reconstruction").map(String::as_str) == Some("on")
        && let Some(beer) = saved_settings.get("beer_rr")
    {
        child.env("LARP_RR_RAW_TITLE", if beer == "on" { "beer" } else { "0" });
    } else {
        child.env("LARP_RR_RAW_TITLE", "0");
    }

    child
        .arg("run")
        .arg(paths.game_dir.join(GAME_EXE))
        .arg("--execute")
        .args(["--console", &launch.console]);
    for (flag, value) in [
        ("--stream-budget", launch.stream_budget),
        ("--card-budget", launch.card_budget),
    ] {
        if let Some(value) = value {
            child.arg(flag).arg(value.to_string());
        }
    }
    child.arg("--");
    if launch.skip_intro {
        child.arg("-skipToIIS");
    }
    Ok(child)
}

fn read_lines(stream: impl Read, source: &'static str, output: mpsc::Sender<Line>) {
    let mut reader = BufReader::new(stream);
    let mut bytes = Vec::new();
    loop {
        bytes.clear();
        match reader.read_until(b'\n', &mut bytes) {
            Ok(0) => break,
            Ok(_) => {
                let text = String::from_utf8_lossy(&bytes)
                    .trim_end_matches(['\n', '\r'])
                    .to_owned();
                if output.send(Line::new(source, text)).is_err() {
                    break;
                }
            }
            Err(error) => {
                let _ = output.send(Line {
                    source,
                    text: format!("Reading process output: {error}"),
                    at: SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .map_or(0, |since| since.as_millis() as u64),
                });
                break;
            }
        }
    }
}

struct RunReport {
    exit: ExitStatus,
    panic: Option<String>,
    fault: Vec<String>,
    removal_reason: Option<u32>,
    lost: bool,
    cannot: Option<String>,
    not_used_why: Option<String>,
}

#[derive(Default)]
struct Findings {
    panic: Option<String>,
    fault: Vec<String>,
    removal_reason: Option<u32>,
    lost: bool,
    cannot: Option<String>,
    not_used_why: Option<String>,
}

impl Findings {
    fn read(&mut self, text: &str) {
        let lower = text.to_ascii_lowercase();
        if self.removal_reason.is_none() && lower.contains("dxgi_removal_reason=") {
            self.removal_reason = host_removal_reason(&lower);
        }
        if self.panic.is_none()
            && let Some(at) = lower.find("panicked at ")
        {
            self.panic = Some(text[at..].trim().to_owned());
        }
        if (self.fault.is_empty() && lower.contains("larp: unhandled exception"))
            || (!self.fault.is_empty()
                && self.fault.len() < 4
                && lower.trim_start().starts_with("title said:"))
        {
            self.fault.push(text.trim().trim_start_matches("larp: ").to_owned());
        }
        if let Some(why) = text
            .trim()
            .strip_prefix("engine")
            .and_then(|rest| rest.trim_start().strip_prefix(native::NOT_USED))
        {
            self.not_used_why = Some(why.trim().to_owned());
        }
    }

    fn read_native(&mut self, text: &str) {
        self.read(text);
        self.lost |= text.contains("host GPU device removed");
        if let Some((_, why)) = text.split_once("the game cannot start: ") {
            self.cannot = Some(why.trim().to_owned());
        }
    }

    fn report(self, exit: ExitStatus) -> RunReport {
        RunReport {
            exit,
            panic: self.panic,
            fault: self.fault,
            removal_reason: self.removal_reason,
            lost: self.lost,
            cannot: self.cannot,
            not_used_why: self.not_used_why,
        }
    }
}

struct Tail {
    first: PathBuf,
    path: PathBuf,
    at: u64,
    rest: Vec<u8>,
}

impl Tail {
    fn of(first: &Path) -> Self {
        Self {
            first: first.to_owned(),
            path: first.to_owned(),
            at: 0,
            rest: Vec::new(),
        }
    }

    fn lines(&mut self) -> Vec<Line> {
        let mut lines = self.more();
        if lines.is_empty() {
            let now = native::current_log(&self.first);
            if now != self.path {
                (self.path, self.at, self.rest) = (now, 0, Vec::new());
                lines = self.more();
            }
        }
        lines
    }

    fn more(&mut self) -> Vec<Line> {
        use std::io::{Seek, SeekFrom};
        let mut new = Vec::new();
        let read = File::open(&self.path).and_then(|mut file| {
            file.seek(SeekFrom::Start(self.at))?;
            file.take(1 << 20).read_to_end(&mut new)
        });
        self.at += read.unwrap_or(0) as u64;
        self.rest.extend(new);
        let Some(end) = self.rest.iter().rposition(|&b| b == b'\n') else {
            return Vec::new();
        };
        let whole: Vec<u8> = self.rest.drain(..=end).collect();
        String::from_utf8_lossy(&whole)
            .lines()
            .map(|text| Line::new("stdout", text.trim_end()))
            .collect()
    }
}

struct Follow {
    folder: PathBuf,
    tail: Tail,
    findings: Findings,
    looked: Option<Instant>,
    why: Option<String>,
    ended: Option<ExitStatus>,
}

impl Follow {
    fn of(config: &Config, first: &Command) -> Option<Self> {
        let folder = native::folder(&config.paths.larp_exe)?;
        let log = first
            .get_envs()
            .find(|(key, _)| *key == "LARP_LOG_FILE")
            .and_then(|(_, value)| value.map(Into::into))
            .or_else(|| std::env::var_os("LARP_LOG_FILE"))?;
        let log = native::log_beside(Path::new(&log));
        Some(Self {
            folder,
            tail: Tail::of(&log),
            findings: Findings::default(),
            looked: None,
            why: None,
            ended: None,
        })
    }

    fn read_starter(&mut self, line: &str) {
        if let Some(why) = line
            .trim()
            .strip_prefix("engine")
            .and_then(|rest| rest.trim_start().strip_prefix(native::NOT_USED))
        {
            self.why = Some(why.trim().to_owned());
        }
    }

    /// Classic door 2: never fall back to Classic; surface actionable error + retry / v0.8.4 rollback hint.
    fn failure_message(&self) -> String {
        let base = "DukkanGames Port v1.0 failed to start the Native engine.";
        let hint = "Retry Play, verify your game dump (v1.0.2.1), or switch back via Previous Version (v0.8.4).";
        match &self.why {
            Some(why) => format!("{base} Reason: {why}. {hint}"),
            None => format!("{base} {hint}"),
        }
    }

    fn read(&mut self) -> Vec<Line> {
        let lines = self.tail.lines();
        for line in &lines {
            self.findings.read_native(&line.text);
        }
        lines
    }
}

struct Output {
    app: AppHandle,
    log: File,
    status: Status,
    playing: bool,
    held: Held,
    recent_logs: Arc<Mutex<Vec<Line>>>,
}

impl Output {
    fn emit(&self) {
        let _ = self.app.emit("process-status", &self.status);
    }

    fn set_status(&mut self, code: Option<&'static str>, message: impl Into<String>) {
        self.status.code = code;
        self.status.message = message.into();
        self.emit();
    }

    fn message(&mut self, message: impl Into<String>) {
        self.status.message = message.into();
        self.emit();
    }

    fn game_runs(&mut self, message: &str) {
        self.playing = true;
        self.status.code = Some("running");
        self.message(message);
    }

    fn lines(&mut self, lines: Vec<Line>) {
        for line in &lines {
            let _ = writeln!(self.log, "[{}] {}", line.source, line.text);
        }
        {
            let mut recent = self
                .recent_logs
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            recent.extend(lines.iter().cloned());
            if recent.len() > 160 {
                let drop_count = recent.len() - 160;
                recent.drain(..drop_count);
            }
        }
        self.held.add(lines);
        self.show();
    }

    fn show(&mut self) {
        if !self.held.0.is_empty() && (!self.playing || foreground::is_ours()) {
            let _ = self.app.emit("process-log", self.held.take());
        }
    }

    fn note(&mut self, text: impl Into<String>) {
        self.lines(vec![Line::new("launcher", text)]);
    }
}

impl Runner {
    fn lock_active(&self) -> std::sync::MutexGuard<'_, Active> {
        self.active
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn kind(&self) -> Option<Kind> {
        self.lock_active().kind
    }

    pub fn busy(&self) -> bool {
        self.kind().is_some()
    }

    pub fn stop(&self) -> Result<()> {
        let mut active = self.lock_active();
        if active.kind.is_some() {
            active.cancelled = true;
            active.stopped.get_or_insert_with(Instant::now);
            if let Some(dir) = &active.embed_dir {
                let _ = write_embed_action(dir, "quit");
            }
            if let Some(child) = active.child.as_mut()
                && child.try_wait()?.is_none()
            {
                let helpers = native::helpers_of(child.id());
                child.kill().context("Stopping DukkanGamesEngine.exe")?;
                for helper in helpers {
                    let _ = helper.stop();
                }
            }
        }
        Ok(())
    }

    /// Door 3 & A6: Reject "play" whenever ALLOW_STAGE2_PLAY_NOW == false, during Stage 1, or outside Kind::Play.
    pub fn native_progress_action(&self, action: &str) -> Result<()> {
        ensure!(
            matches!(action, "play" | "quit"),
            "Unknown native preparation action"
        );
        let mut active = self.lock_active();
        let dir = active
            .embed_dir
            .clone()
            .context("No native preparation is active")?;
        if action == "play" {
            ensure!(
                active.kind == Some(Kind::Play),
                "Only Play can skip preparation"
            );
            let current = read_embed_progress(&dir);
            let in_stage1 = current
                .as_ref()
                .is_none_or(|p| p.phase != "waiting" || !p.can_play_now);
            ensure!(
                ALLOW_STAGE2_PLAY_NOW && !in_stage1,
                "Play unlocks automatically once the one-time game preparation finishes."
            );
        }
        write_embed_action(&dir, action)?;
        if action == "quit" {
            active.cancelled = true;
        }
        Ok(())
    }

    pub fn last_launch_env(&self) -> Vec<(String, String)> {
        self.last_env.lock().unwrap().clone()
    }

    pub fn start(
        &self,
        app: AppHandle,
        base: &Path,
        config: Config,
        kind: Kind,
        changes: Values,
    ) -> Result<()> {
        self.start_with_engine(app, base, config, kind, changes, None)
    }

    pub fn start_with_engine(
        &self,
        app: AppHandle,
        base: &Path,
        config: Config,
        kind: Kind,
        changes: Values,
        force_engine: Option<&str>,
    ) -> Result<()> {
        let mut active = self.lock_active();
        ensure!(active.kind.is_none(), "An operation is already running");
        ensure!(!native::any_engine_running(), native::RUNNING);
        ensure!(
            !classic_prep_running(),
            "Classic shader preparation is already running"
        );
        ensure!(
            kind != Kind::Shaders,
            "Classic shader preparation is disabled in v1.0 Native-only mode"
        );
        config.validate()?;
        let gpu_info = crate::hardware::detect_gpu_driver();
        let vendor = (gpu_info.vendor != 0).then_some(gpu_info.vendor);
        let gpu_tier = crate::pcsetup::classify_gpu_tier(&gpu_info.gpu);
        let mut config = config;
        let nvidia = configure_for_vendor(&mut config, kind, vendor, gpu_tier)?;
        let root = runtime_dir(&config.paths.larp_exe)?;

        let mut active_engine = "native".to_owned();
        let mut probe_for_play: Option<crate::hardware::NativeRebarStatus> = None;
        let mut launch_changes = changes.clone();
        let mut arabic_stage_warning: Option<String> = None;
        if kind == Kind::Play {
            native::check_playing_lock(&config.paths.data_dir)?;
            let probe = crate::hardware::native_rebar_status();
            let requested = force_engine.unwrap_or(&config.launch.engine);
            let mut resolved = crate::hardware::resolve_active_engine(requested, &probe);
            if force_engine == Some("native") {
                ensure!(
                    probe.is_eligible(),
                    "REBAR_REQUIRED|{}|{}",
                    probe.status,
                    probe.reason
                );
            }
            if force_engine.is_none()
                && resolved.requested == "auto"
                && resolved.active == "native"
                && !native::state(&config).map(|s| s.ready).unwrap_or(false)
            {
                let classic_cache =
                    config::map_cache_dir_for_engine(&config.paths.cache_dir, "classic");
                if crate::shader_prep::read_classic_receipt(&root).is_some()
                    && crate::shader_prep::classic_cache_has_files(&classic_cache)
                {
                    resolved.active = "classic".to_owned();
                }
            }
            snapshot_saves_before_engine_switch(
                config.last_active_engine.as_deref(),
                &resolved.active,
                &config.paths.data_dir,
                &root,
            );
            if config.last_active_engine.as_deref() != Some(resolved.active.as_str()) {
                config.last_active_engine = Some(resolved.active.clone());
                let _ = config.save(base);
            }
            let custom_mods = (!config.paths.mods_dir.as_os_str().is_empty())
                .then_some(config.paths.mods_dir.as_path());
            let active_mods_dir = crate::arabic_mod::resolve_mods_dir(Some(&root), custom_mods)
                .unwrap_or_else(|| root.join("mods"));
            if active_mods_dir.is_dir() {
                if let Err(err) = crate::arabic_mod::stage_for_engine(
                    &active_mods_dir,
                    &resolved.active,
                    &config.arabic_mode,
                    &config.arabic_font,
                ) {
                    let msg = format!(
                        "Arabic localization staging warning ({}): {err:#}",
                        resolved.active
                    );
                    eprintln!("{msg}");
                    arabic_stage_warning = Some(msg);
                }
            }
            active_engine = resolved.active;
            probe_for_play = Some(probe);
            launch_changes = prepare_launch_settings_changes(&active_engine, &changes);
            let _ = settings::save(&config.paths.data_dir, &launch_changes)?;
        }

        let mut first = prepare_command_with_tier(&config, &root, kind, Some(gpu_tier))?;
        let logs = base.join("logs");
        fs::create_dir_all(&logs)?;
        let mut details = false;
        let mut embed_dir: Option<PathBuf> = None;
        if kind == Kind::Play {
            let off = std::env::var("LARP_GPU_CRASH_DETAILS").is_ok_and(|v| v.trim() == "0");
            let chosen = std::env::var_os("LARP_D3D12_DRED").is_some()
                || first.get_envs().any(|(key, _)| key == "LARP_D3D12_DRED");
            let lost = DEVICE_LOST.swap(false, Ordering::Relaxed);
            details = crash_details(&mut first, lost, off, chosen);

            let adapter_luid = probe_for_play
                .as_ref()
                .and_then(|p| p.adapter_luid.as_deref());
            if active_engine == "classic" {
                let classic_exe =
                    crate::updater::materialize_classic_engine(&root)?.ok_or_else(|| {
                        anyhow::anyhow!(
                            "Failed to materialize {} in {}",
                            crate::updater::CLASSIC_ENGINE_NAME,
                            root.display()
                        )
                    })?;
                let classic_cache =
                    config::map_cache_dir_for_engine(&config.paths.cache_dir, "classic");
                fs::create_dir_all(&classic_cache)
                    .context("Creating the Classic shader cache directory")?;
                first = rebuild_command_for_exe(&first, &classic_exe, &root, kind);
                let merged_settings =
                    settings::load(&config.paths.data_dir).unwrap_or_else(|_| launch_changes.clone());
                configure_classic_env_full(
                    &mut first,
                    &root,
                    &config.paths.game_dir,
                    &classic_cache,
                    adapter_luid,
                    &merged_settings,
                );
                first.env(
                    "LARP_XESS_ALLOW_TEARING",
                    if config.launch.allow_tearing { "1" } else { "0" },
                );
                if details {
                    first.env("LARP_D3D12_DRED", "faults");
                }
            } else {
                if !native::state(&config).map(|s| s.ready).unwrap_or(false) {
                    native::check_prepare_prerequisites(&config)?;
                }
                let native_cache =
                    config::map_cache_dir_for_engine(&config.paths.cache_dir, "native");
                fs::create_dir_all(&native_cache)
                    .context("Creating the Native shader cache directory")?;
                let inherited = std::env::var_os("LARP_LOG_FILE")
                    .filter(|v| !v.is_empty())
                    .map(PathBuf::from);
                first.envs(native::environment(&config, &logs, inherited));
                first.env("LARP_CACHE_DIR", &native_cache);
                if let Some(luid) = adapter_luid.map(str::trim).filter(|s| !s.is_empty()) {
                    first.env("LARP_PC_ADAPTER_LUID", luid);
                }
                let ram = config::host_ram();
                if ram > 0 && ram <= (17 << 30) {
                    first.env("LARP_PC_PREPARE_MEM_GUARD", "1");
                }
                let dir = logs.join("native-embed");
                let _ = fs::create_dir_all(&dir);
                clear_embed_files(&dir);
                first.env(NATIVE_EMBED_ENV, &dir);
                embed_dir = Some(dir);
                if details {
                    first.env("LARP_D3D12_DRED", "faults");
                }
            }

            *self.last_env.lock().unwrap() = first
                .get_envs()
                .filter_map(|(key, value)| {
                    let key = key.to_string_lossy().into_owned();
                    let value = value?.to_string_lossy().into_owned();
                    key.to_ascii_uppercase()
                        .starts_with("LARP_")
                        .then_some((key, value))
                })
                .collect();
        }
        let log = OpenOptions::new()
            .create(true)
            .append(true)
            .open(logs.join("launcher.log"))?;
        self.recent_logs
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clear();
        let mut output = Output {
            app,
            log,
            status: Status {
                kind,
                active: true,
                code: Some("starting"),
                message: String::new(),
                done: None,
                total: None,
                failed: false,
                shader_verified: None,
            },
            playing: false,
            held: Held::default(),
            recent_logs: self.recent_logs.clone(),
        };
        *active = Active {
            kind: Some(kind),
            child: None,
            native: None,
            embed_dir: embed_dir.clone(),
            cancelled: false,
            stopped: None,
        };
        drop(active);
        let embed_stop = Arc::new(AtomicBool::new(false));
        let embed_watcher = embed_dir.clone().map(|dir| {
            let stop = Arc::clone(&embed_stop);
            let app = output.app.clone();
            thread::Builder::new()
                .name("native-embed-watch".into())
                .spawn(move || watch_native_embed(app, dir, stop))
                .ok()
        });
        let runner = self.clone();
        output.set_status(Some("starting"), format!("Starting {}", kind.label()));
        thread::spawn(move || {
            let launched_exe = PathBuf::from(first.get_program());
            output.note(format!(
                "{} • {}",
                kind.label(),
                launched_exe.display()
            ));
            if kind == Kind::Play
                && let Some(warning) = larp_no_mods_warning(&config, &root)
            {
                output.note(warning);
            }
            if let Some(warning) = arabic_stage_warning {
                output.note(warning);
            }
            if details {
                output.note("The last run lost the graphics device: this start logs what the card was doing (LARP_GPU_CRASH_DETAILS=0 turns this off).");
            }
            let result = runner.run(first, &config, &root, nvidia, &active_engine, &mut output);
            embed_stop.store(true, Ordering::Relaxed);
            if let Some(Some(handle)) = embed_watcher {
                let _ = handle.join();
            }
            if let Some(dir) = &embed_dir {
                clear_embed_files(dir);
            }
            let _ = output
                .app
                .emit("native-progress", Option::<NativeProgress>::None);
            output.playing = false;
            if kind == Kind::Play
                && let Ok(report) = &result
                && (report.lost || lost_device(report.removal_reason, report.exit.code()))
            {
                DEVICE_LOST.store(true, Ordering::Relaxed);
            }
            if kind == Kind::Play
                && config.launch.auto_minimize
                && let Some(window) = output.app.get_webview_window("main")
            {
                let _ = window.unminimize();
                let _ = window.set_focus();
            }
            let mut active = runner.lock_active();
            output.status.active = false;
            let (code, message) = if active.cancelled {
                if kind == Kind::Play {
                    (Some("stopped"), "Game stopped".into())
                } else {
                    (Some("canceled"), "Operation canceled".into())
                }
            } else {
                match result {
                    Ok(report)
                        if kind == Kind::Profile
                            && report.exit.success()
                            && crate::pcsetup::query_nvprofile_heap_mb(&config.paths.larp_exe, &root)
                                == Some(Some(2048)) =>
                    {
                        (Some("finished"), format!("{} finished", kind.label()))
                    }
                    Ok(report) if report.exit.success() => {
                        (Some("finished"), format!("{} finished", kind.label()))
                    }
                    Ok(report) if kind == Kind::Profile && report.exit.code() == Some(3) => (
                        Some("finished"),
                        "NVIDIA shader profile needs no changes".into(),
                    ),
                    Ok(report) => {
                        output.status.failed = true;
                        if kind == Kind::Profile && report.exit.code() == Some(2) {
                            (
                                Some("nvprofile_admin_required"),
                                "NVIDIA shader profile requires administrator rights".into(),
                            )
                        } else {
                            (
                                Some("failed"),
                                diagnose_exit(kind, &report, &root, &config.paths.data_dir),
                            )
                        }
                    }
                    Err(error) => {
                        output.status.failed = true;
                        (Some("failed"), format!("{error:#}"))
                    }
                }
            };
            output.status.code = code;
            output.status.message = message.clone();
            output.note(&message);
            output.emit();
            output
                .app
                .state::<crate::Launcher>()
                .discord
                .set_process_state(None, None);
            *active = Active::default();
        });
        Ok(())
    }

    fn run(
        &self,
        mut first: Command,
        config: &Config,
        root: &Path,
        nvidia: bool,
        active_engine: &str,
        output: &mut Output,
    ) -> Result<RunReport> {
        let kind = output.status.kind;
        let follow = (kind == Kind::Play && active_engine == "native")
            .then(|| Follow::of(config, &first))
            .flatten();
        if let Some(follow) = &follow {
            native::put_logs_away(&follow.tail.first);
        }
        let target_exe = PathBuf::from(first.get_program());
        match kind {
            Kind::Play => {
                let bindings = &config.paths.bindings;
                if !bindings.as_os_str().is_empty() && !bindings.exists() {
                    output.note(format!(
                        "Saved key bindings file {} is missing. Using default bindings location.",
                        bindings.display()
                    ));
                }
                if nvidia {
                    ensure_nvprofile(config, &config.paths.larp_exe, root, active_engine, output);
                }
            }
            Kind::Profile => {
                let nv_target = root.join(native::FOLDER).join(native::PROGRAM);
                first.args([
                    "nv-profile",
                    "--mb",
                    "2048",
                    "--exe",
                    &nv_target.to_string_lossy(),
                ]);
            }
            Kind::Shaders => {
                anyhow::bail!("Classic shader preparation is disabled in v1.0 Native-only mode");
            }
        };
        let report = self.execute(first, follow, output, kind == Kind::Play && config.launch.auto_minimize)?;
        if kind == Kind::Profile
            && !report.exit.success()
            && !self.lock_active().cancelled
        {
            output.set_status(
                Some("nvprofile_uac"),
                "Applying NVIDIA shader profile (UAC prompt)…",
            );
            if run_nvprofile_elevated(&target_exe, root) {
                let mut recheck = prepare_command(config, root, kind)?;
                let nv_target = root.join(native::FOLDER).join(native::PROGRAM);
                recheck.args(["nv-profile", "--mb", "2048", "--exe", &nv_target.to_string_lossy()]);
                return self.execute(recheck, None, output, false);
            }
        }
        Ok(report)
    }

    fn look(&self, follow: &mut Follow, _starter: u32, output: &mut Output) {
        if follow
            .looked
            .is_some_and(|at| at.elapsed() < Duration::from_secs(1))
        {
            return;
        }
        follow.looked = Some(Instant::now());
        let mut active = self.lock_active();
        if let Some(game) = &active.native {
            let Ok(Some(ended)) = game.ended() else {
                return;
            };
            follow.ended = Some(ended);
            active.native = None;
        }
        let pid = match native::game(Some(&follow.folder)) {
            Some(game) => {
                let pid = game.pid;
                active.native = Some(game);
                if follow.ended.take().is_some() {
                    follow.findings = Findings::default();
                }
                if active.cancelled {
                    return;
                }
                pid
            }
            None => return,
        };
        drop(active);
        output
            .app
            .state::<crate::Launcher>()
            .discord
            .set_process_state(Some(Kind::Play), Some(pid));
        output.game_runs("Game running");
    }

    fn follow(
        &self,
        mut follow: Follow,
        starter: u32,
        exit: ExitStatus,
        output: &mut Output,
    ) -> Result<Option<RunReport>> {
        let mut last = follow.ended.map(|_| exit);
        loop {
            follow.looked = None;
            while follow.ended.is_some() {
                let lines = follow.read();
                if lines.is_empty() {
                    break;
                }
                output.lines(lines);
            }
            if self.lock_active().native.is_none() {
                self.look(&mut follow, starter, output);
            }
            loop {
                let ended = {
                    let active = self.lock_active();
                    let Some(game) = &active.native else {
                        return Ok(last.map(|last| follow.findings.report(last)));
                    };
                    let ended = game.ended().context("Watching the native game")?;
                    if ended.is_none()
                        && active
                            .stopped
                            .is_some_and(|at| at.elapsed() > native::ENDS_WITHIN)
                    {
                        output.note("The native game did not end by itself and was stopped.");
                        game.stop().context("Stopping the native game")?;
                    }
                    ended
                };
                if let Some(ended) = ended {
                    (last, follow.ended) = (Some(ended), Some(ended));
                    break;
                }
                output.lines(follow.read());
                thread::sleep(PLAY_PACE);
            }
            self.lock_active().native = None;
        }
    }

    fn execute(
        &self,
        mut command: Command,
        mut follow: Option<Follow>,
        output: &mut Output,
        minimize: bool,
    ) -> Result<RunReport> {
        let mut active = self.lock_active();
        ensure!(!active.cancelled, "Operation canceled");
        let mut child = command.spawn().context("Starting DukkanGamesEngine.exe")?;
        if minimize
            && let Some(window) = output.app.get_webview_window("main")
        {
            let _ = window.minimize();
        }
        let child_pid = child.id();
        let stdout = child.stdout.take().context("Missing engine stdout pipe")?;
        let stderr = child.stderr.take().context("Missing engine stderr pipe")?;
        active.child = Some(child);
        drop(active);

        output
            .app
            .state::<crate::Launcher>()
            .discord
            .set_process_state(Some(output.status.kind), Some(child_pid));

        if follow.is_some() {
            output.set_status(Some("running"), "Starting DukkanGames Port");
        } else if output.status.kind == Kind::Play {
            output.game_runs("Game running");
        } else if output.status.kind == Kind::Profile {
            output.set_status(Some("nvprofile_running"), "Applying NVIDIA shader profile");
        }
        let (send, receive) = mpsc::channel();
        let error_send = send.clone();
        thread::spawn(move || read_lines(stdout, "stdout", send));
        thread::spawn(move || read_lines(stderr, "stderr", error_send));
        let mut findings = Findings::default();
        let mut exit = None;
        let mut disconnected = false;
        let mut exited_at = None;
        let play = output.status.kind == Kind::Play;
        let (pace, most) = if play {
            (PLAY_PACE, 4096)
        } else {
            (JOB_PACE, 256)
        };
        while exit.is_none() || !disconnected {
            let mut lines = Vec::new();
            match receive.recv_timeout(pace) {
                Ok(line) => {
                    lines.push(line);
                    if play {
                        thread::sleep(pace);
                    }
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => disconnected = true,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
            for _ in 1..most {
                match receive.try_recv() {
                    Ok(line) => lines.push(line),
                    Err(mpsc::TryRecvError::Disconnected) => {
                        disconnected = true;
                        break;
                    }
                    Err(mpsc::TryRecvError::Empty) => break,
                }
            }
            for line in &lines {
                findings.read(&line.text);
                if let Some(follow) = &mut follow {
                    follow.read_starter(&line.text);
                }
            }
            if !lines.is_empty() {
                output.lines(lines);
            }
            if let Some(follow) = &mut follow
                && exit.is_none()
            {
                self.look(follow, child_pid, output);
                output.lines(follow.read());
            }
            if exit.is_none() {
                exit = self
                    .lock_active()
                    .child
                    .as_mut()
                    .context("Active child missing while waiting for exit")?
                    .try_wait()?;
                if exit.is_some() {
                    exited_at = Some(Instant::now());
                }
            }
            if exited_at.is_some_and(|time| time.elapsed() > Duration::from_secs(1)) {
                break;
            }
            if disconnected && exit.is_none() {
                thread::sleep(pace);
            }
        }
        self.lock_active().child = None;
        let exit = exit.context("Engine process status unavailable after exit wait")?;
        if let Some(follow) = follow {
            let failure_msg = follow.failure_message();
            if let Some(report) = self.follow(follow, child_pid, exit, output)? {
                return Ok(report);
            }
            if !exit.success() {
                // Starter exited non-zero without spawning native game.
                let mut report = findings.report(exit);
                if report.cannot.is_none() {
                    report.cannot = Some(failure_msg);
                }
                return Ok(report);
            }
        }
        Ok(findings.report(exit))
    }
}

static DEVICE_LOST: AtomicBool = AtomicBool::new(false);

fn lost_device(removal: Option<u32>, exit: Option<i32>) -> bool {
    removal.is_some() || matches!(exit.map(|v| v as u32), Some(0x887A_0005..=0x887A_0007))
}

fn crash_details(child: &mut Command, lost: bool, off: bool, chosen: bool) -> bool {
    let on = lost && !off && !chosen;
    if on {
        child.env("LARP_D3D12_DRED", "hw");
    }
    on
}

fn host_removal_reason(line: &str) -> Option<u32> {
    let (_, tail) = line.split_once("; dxgi_removal_reason=0x")?;
    let digits = tail.split(|c: char| !c.is_ascii_hexdigit()).next()?;
    if digits.len() != 8 {
        return None;
    }
    u32::from_str_radix(digits, 16)
        .ok()
        .filter(|v| *v >= 0x8000_0000)
}

fn removal_message(reason: u32, exit: Option<i32>) -> String {
    let name = match reason {
        0x887A_0005 => "DXGI_ERROR_DEVICE_REMOVED",
        0x887A_0006 => "DXGI_ERROR_DEVICE_HUNG",
        0x887A_0007 => "DXGI_ERROR_DEVICE_RESET",
        _ => "D3D12 device removed",
    };
    let wrapper = exit
        .map(|v| v as u32)
        .filter(|v| *v != reason)
        .map(|v| format!(" (process exit 0x{v:08X})"))
        .unwrap_or_default();
    format!(
        "{name} 0x{reason:08X}{wrapper}. Please keep the latest log from Console -> Open Logs Folder. Include the error, GPU, driver version, Frame Generation setting and scene in your report. Redact personal paths."
    )
}

fn read_recent_crash_tail(root: &Path, data_dir: &Path) -> String {
    let mut candidates = Vec::new();
    if !data_dir.as_os_str().is_empty() {
        candidates.push(data_dir.join("7952987A").join("crashes.log"));
    }
    if let Ok(default_dir) = config::data_dir(root) {
        candidates.push(default_dir.join("7952987A").join("crashes.log"));
    }
    let Some(path) = candidates.into_iter().find(|p| p.is_file()) else {
        return String::new();
    };
    let Ok(meta) = fs::metadata(&path) else {
        return String::new();
    };
    if let Ok(modified) = meta.modified()
        && modified.elapsed().is_ok_and(|age| age > Duration::from_secs(120))
    {
        return String::new();
    }
    let Ok(text) = fs::read_to_string(&path) else {
        return String::new();
    };
    let lines: Vec<&str> = text.lines().collect();
    let start = lines.len().saturating_sub(24);
    lines[start..].join("\n")
}

fn diagnose_exit(kind: Kind, report: &RunReport, root: &Path, data_dir: &Path) -> String {
    if let Some(reason) = report.removal_reason {
        return removal_message(reason, report.exit.code());
    }
    if report.lost {
        return "The graphics card stopped answering while DukkanGames Port ran. Keep the latest log from Console -> Open Logs Folder. Include the GPU, driver version, Frame Generation setting and scene in your report. Redact personal paths.".into();
    }
    if let Some(why) = &report.not_used_why {
        return format!(
            "DukkanGames Port v1.0 failed to start the Native engine. Reason: {why}. Retry Play, verify your game dump (v1.0.2.1), or switch back via Previous Version (v0.8.4)."
        );
    }
    if let Some(why) = &report.cannot {
        return format!(
            "DukkanGames Port cannot start: {why}. Retry Play, verify your game dump (v1.0.2.1), or switch back via Previous Version (v0.8.4)."
        );
    }
    if let Some(panic) = &report.panic {
        return diagnose_panic(kind, report.exit.code(), panic);
    }
    let mut tail = read_recent_crash_tail(root, data_dir);
    for line in &report.fault {
        tail.push('\n');
        tail.push_str(line);
    }
    diagnose_exit_code(kind, report.exit.code(), &tail)
}

fn diagnose_panic(kind: Kind, code: Option<i32>, panic: &str) -> String {
    let code = code
        .map(|raw| format!(" ({:#010x})", raw as u32))
        .unwrap_or_default();
    let mut at: String = panic.chars().take(160).collect();
    if at.len() < panic.len() {
        at.push('…');
    }
    format!(
        "{} stopped on an internal DukkanGames Port error{code}: {at}. Update DukkanGames Port to the latest version; if it still happens, contact Dukkan Support with your logs (Console -> Open Logs Folder).",
        kind.label()
    )
}

fn trapped_import(line: &str) -> Option<&str> {
    let import = line
        .strip_prefix("larp: unimplemented import ")?
        .strip_suffix(" called")?;
    let (dll, symbol) = import.split_once('!')?;
    (!dll.is_empty()
        && !symbol.is_empty()
        && import.len() <= 240
        && import.bytes().all(|b| b.is_ascii_graphic())
        && !symbol.contains('!'))
    .then_some(import)
}

fn loader_failure_header(tail: &str) -> Option<&str> {
    let mut lines = tail.lines();
    let header = lines.next()?;
    lines
        .all(|line| line.trim_start().starts_with("title said:"))
        .then_some(header)
}

fn removal_reason(header: &str) -> Option<&'static str> {
    let failure = header.strip_prefix("larp: host GPU failure: ")?;
    let mut fields = failure.split("; ").skip(1).take_while(|field| {
        !field.starts_with("debug layer:") && !field.starts_with("no debug layer messages")
    });
    let reason = fields.find_map(|field| field.strip_prefix("device removed: "))?;
    if fields.next().is_some() {
        return None;
    }
    let (description, code) = reason.rsplit_once(" (0x")?;
    if description.trim().is_empty() || description.contains("0x") || description.contains("0X") {
        return None;
    }
    match code {
        "887A0001)" => Some("DXGI_ERROR_INVALID_CALL (0x887A0001)"),
        "887A0006)" => Some("DXGI_ERROR_DEVICE_HUNG (0x887A0006)"),
        "887A0007)" => Some("DXGI_ERROR_DEVICE_RESET (0x887A0007)"),
        _ => None,
    }
}

fn last_unhandled(lower: &str) -> Option<(u32, Option<(&str, u64)>)> {
    let header = lower.lines().rev().find_map(|line| {
        let line = line.trim();
        line.strip_prefix("larp: ")
            .unwrap_or(line)
            .strip_prefix("unhandled exception ")
    })?;
    let (reported, location) = header.split_once(" at ")?;
    let code = u32::from_str_radix(reported.strip_prefix("0x")?, 16).ok()?;
    let site = location.split_whitespace().next().and_then(|token| {
        let (module, offset) = token.rsplit_once("+0x")?;
        if token.len() > 120
            || module.is_empty()
            || !offset.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return None;
        }
        Some((module, u64::from_str_radix(offset, 16).ok()?))
    });
    Some((code, site))
}

fn fault_site(lower: &str, code: u32) -> Option<(&str, u64)> {
    match last_unhandled(lower)? {
        (reported, site) if reported == code => site,
        _ => None,
    }
}

fn primary_exception(exit: u32, lower: &str) -> Option<(u32, Option<(&str, u64)>)> {
    if exit != 0xC000_0409 {
        return None;
    }
    last_unhandled(lower).filter(|&(code, _)| code != exit)
}

fn diagnose_exit_code(kind: Kind, code: Option<i32>, crash_tail: &str) -> String {
    let Some(raw) = code else {
        return format!("{} ended unexpectedly", kind.label());
    };
    let hex = raw as u32;
    if matches!(hex, 0x887A_0005..=0x887A_0007) {
        return removal_message(hex, code);
    }
    if kind == Kind::Play
        && hex == 0xC000_0409
        && let Some(import) = loader_failure_header(crash_tail).and_then(trapped_import)
    {
        return format!(
            "DukkanGames Port could not resolve the import {import} (0xC0000409). See launcher.log for details."
        );
    }
    if kind == Kind::Play
        && hex == 0x887A_0005
        && let Some(reason) = loader_failure_header(crash_tail).and_then(removal_reason)
    {
        return format!("GPU failure (0x887A0005). {reason}.");
    }
    let lower = crash_tail.to_ascii_lowercase();
    if lower.contains("os error 1455")
        || lower.contains("paging file is too small")
        || lower.contains("llvm error: out of memory")
    {
        return "Windows ran out of virtual memory / pagefile (os error 1455): Your Windows commit limit was exhausted. Set Windows pagefile to System Managed in PC Setup (with 20+ GB free on your Windows drive), close heavy background apps, and restart Windows.".into();
    }
    match hex {
        0xC000_001D => {
            let location = fault_site(&lower, hex)
                .map(|(name, offset)| format!(" at {name}+0x{offset:x}"))
                .unwrap_or_default();
            format!(
                "{} stopped on an illegal instruction (0xC000001D){location}. Include your CPU model and launcher.log when contacting Dukkan Support (Console -> Open Logs Folder).",
                kind.label()
            )
        }
        0xC000_0005 => {
            if lower.contains("+0x2215c35") || lower.contains("+0x23cf683") {
                "30-Second Hang Watchdog (0xC0000005): A game frame or shader/pipeline compile stalled for over 30s. Click Play again — compiled shaders are already saved. If it happens mid-game, close heavy background apps and check crashes.log.".into()
            } else if lower.contains("amdxc64.dll") {
                "Crash (0xC0000005 in AMD shader compiler): Update your AMD Radeon driver, delete the cache folder, and try a lower preset.".into()
            } else if lower.contains("nvwgf2umx.dll")
                || lower.contains("sl.interposer")
                || lower.contains("mfgunlocker")
            {
                "Crash (0xC0000005 in NVIDIA / Frame Gen driver): Try turning off Built-in MFG-Unlocker or Frame Generation, and update your NVIDIA driver.".into()
            } else if lower.contains("larp-image-") {
                "Crash (0xC0000005 inside game code): Check that your Windows pagefile is System Managed (at least 2x RAM) and verify your game .rpf files are not corrupted.".into()
            } else {
                "Crash (0xC0000005 access violation): Try disabling Built-in MFG-Unlocker in Settings -> Upscaling, ensure Windows pagefile is System Managed, and check crashes.log in Open Logs Folder.".into()
            }
        }
        0x887A_0001 => {
            "DXGI Invalid Call (0x887A0001): Swap-chain or D3D12 resource mismatch. Disable third-party overlays (RTSS/Afterburner), check Borderless vs Windowed mode, and update your GPU driver.".into()
        }
        0xC000_0409 => {
            if let Some((primary, _)) = primary_exception(hex, &lower) {
                return diagnose_exit_code(kind, Some(primary as i32), crash_tail);
            }
            "Out of VRAM / Pagefile or Integrated GPU selected (0xC0000409): Set DukkanGamesEngine.exe to High Performance GPU in Windows Graphics Settings, choose a lower VRAM preset, and ensure Windows Virtual Memory (pagefile) is System Managed.".into()
        }
        0x8000_0003 => {
            if lower.contains("+0x3e42541") {
                "Game Assertion (0x80000003): Missing data\\ttdb\\graphics\\ttdb_graphics.ttpf in your game folder. Re-verify your game dump.".into()
            } else if lower.contains("+0x2237178") || lower.contains("+0x2237320") {
                "Game Assertion (0x80000003): Missing or corrupted appdata0.rpf. Ensure game_scarlett_master.exe is in the same folder as your .rpf files.".into()
            } else if lower.contains("+0x2219650") {
                "Game Assertion (0x80000003): Series S does not support Native/DLAA upscaler mode. Set Upscaler Mode to Quality or Performance.".into()
            } else if lower.contains("+0x1ce6e13") || lower.contains("+0x29defb1") {
                "Game Assertion (0x80000003): Corrupted or truncated .rpf archive in your game folder. Re-copy your game files.".into()
            } else if lower.contains("+0x56abfa5") {
                "Game Assertion (0x80000003): No graphics memory was left for a ray tracing structure. Close other programs that use the graphics card, or lower Texture Quality or the output resolution.".into()
            } else if lower.contains("+0x2215c35") || lower.contains("+0x23cf683") {
                "30-Second Hang Watchdog (0x80000003): First-time shader/pipeline compile took over 30s. Simply click Play again — compiled shaders are already saved!".into()
            } else if lower.contains("+0x2279daa") {
                "Streaming-Pause VRAM Deadlock (0x80000003 at +0x2279daa): The game ran out of VRAM budget while streaming assets. Lower Texture Detail or select a lower VRAM preset in Home, and close background GPU apps.".into()
            } else if let Some((_, offset)) = fault_site(&lower, hex) {
                format!(
                    "Game Assertion / Breakpoint (0x80000003 at +0x{offset:x}): Check data\\7952987A\\crashes.log for details, or verify your game files."
                )
            } else {
                "Game Assertion / Breakpoint (0x80000003): Check data\\7952987A\\crashes.log for the +0x offset, or verify your game files.".into()
            }
        }
        0xE06D_7363 => diagnose_cpp_exception(kind, crash_tail),
        78 => {
            "Unsupported GPU (exit 78): Your graphics card does not support DirectX 12 Hardware Ray Tracing (DXR), which this title requires (RTX 20-series / RX 6000-series or newer).".into()
        }
        _ => format!("{} ended with exit code {raw} ({hex:#010x})", kind.label()),
    }
}

fn diagnose_cpp_exception(kind: Kind, crash_tail: &str) -> String {
    let lower = crash_tail.to_ascii_lowercase();
    let thrown = crash_tail
        .lines()
        .find(|l| l.contains("0xe06d7363") || l.contains("0xE06D7363"))
        .and_then(|l| l.split_once("(C++ "))
        .map(|(_, rest)| rest.trim_end_matches(')').trim_end_matches(" thrown").to_owned());
    let said = crash_tail
        .lines()
        .filter_map(|l| l.trim().strip_prefix("title said:"))
        .map(str::trim)
        .find(|l| !l.is_empty());
    let mut message = format!(
        "{} stopped on an error the game or a graphics component did not handle (0xE06D7363)",
        kind.label()
    );
    if let Some(said) = said {
        let said: String = said.chars().take(140).collect();
        message.push_str(&format!(": the game said \"{said}\""));
    } else if let Some(thrown) = thrown {
        message.push_str(&format!(" ({thrown})"));
    }
    message.push_str(". ");
    let hint = if lower.contains("887a0001") {
        "DXGI_ERROR_INVALID_CALL (0x887A0001): close external overlays (RTSS/Afterburner), check Window Mode, and update your GPU driver."
    } else if lower.contains("887a0005") || lower.contains("887a0006") || lower.contains("887a0007") {
        "The GPU driver reset: run Apply NVIDIA Profile in Settings -> Folders, use a lower VRAM preset on 8 GB cards, and close browsers and overlays."
    } else if lower.contains("d3d12 xdxr error") || lower.contains("887e0003") {
        "D3D12 / Agility SDK initialization failed: open Runtimes -> verify Direct3D 12 Agility SDK, set DukkanGamesEngine.exe to High Performance NVIDIA GPU in Windows Graphics Settings, and close overlays (RivaTuner/MSI Afterburner)."
    } else if lower.contains("8007000e") || lower.contains("bad_alloc") || lower.contains("out of memory") {
        "Windows ran out of memory: set your pagefile to System Managed and close other heavy apps."
    } else if lower.contains("sl.") || lower.contains("mfgunlocker") || lower.contains("nvngx") {
        "It came from DLSS / Frame Generation: turn off Built-in MFG-Unlocker or Frame Generation and update your NVIDIA driver."
    } else {
        "Update your GPU driver, try with Frame Generation and Built-in MFG-Unlocker off, and click Play again. If it keeps happening, contact Dukkan Support with your logs (Console -> Open Logs Folder)."
    };
    message.push_str(hint);
    message
}

fn larp_no_mods_warning(config: &Config, root: &Path) -> Option<&'static str> {
    larp_no_mods_warning_for(config, root, larp_modman::env_off())
}

fn larp_no_mods_warning_for(config: &Config, root: &Path, env_off: bool) -> Option<&'static str> {
    if !env_off {
        return None;
    }
    let custom_mods = (!config.paths.mods_dir.as_os_str().is_empty())
        .then_some(config.paths.mods_dir.as_path());
    let mods_dir = crate::arabic_mod::resolve_mods_dir(Some(root), custom_mods)
        .unwrap_or_else(|| root.join("mods"));
    let has_user_mods = larp_modman::mod_files(&mods_dir).is_ok_and(|mods| !mods.is_empty());
    if config.arabic_mode != crate::arabic_mod::MODE_OFF || has_user_mods {
        Some(
            "Warning: LARP_NO_MODS=1 is set in the environment; Arabic subtitles and mods are disabled for this launch.",
        )
    } else {
        None
    }
}

fn resolve_effective_ui_language(
    config: &Config,
    root: &Path,
    saved_settings: &Values,
) -> Option<String> {
    let explicit_override = saved_settings
        .get("language")
        .map(String::as_str)
        .is_some_and(|v| {
            let t = v.trim();
            !t.is_empty()
                && !t.eq_ignore_ascii_case("default")
                && !t.eq_ignore_ascii_case("auto")
        });
    if explicit_override {
        return None;
    }
    if !larp_modman::env_off() {
        let custom_mods = (!config.paths.mods_dir.as_os_str().is_empty())
            .then_some(config.paths.mods_dir.as_path());
        let mut candidate_roots: Vec<PathBuf> = Vec::new();
        if let Some(custom) = custom_mods {
            candidate_roots.push(custom.parent().unwrap_or(root).to_path_buf());
        } else {
            candidate_roots.push(root.to_path_buf());
            if let Some(local) = std::env::var_os("LOCALAPPDATA")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
            {
                candidate_roots.push(local.join("DukkanGames").join("Port"));
            }
        }
        let arabic_active = candidate_roots.iter().any(|r| {
            let mods_dir = crate::arabic_mod::resolve_mods_dir(Some(r), custom_mods);
            let status = crate::arabic_mod::inspect_in_dir(mods_dir.as_deref(), &config.arabic_font);
            status.active_mode != crate::arabic_mod::MODE_OFF
                || mods_dir.as_deref().is_some_and(|dir| {
                    !larp_modman::active_arabic_mods(dir)
                        .unwrap_or_default()
                        .is_empty()
                })
        });
        if arabic_active || crate::arabic_mod::normalize_mode(&config.arabic_mode) != crate::arabic_mod::MODE_OFF {
            return Some("ar".to_owned());
        }
    }
    crate::dukkan_config::saved_language_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;

    fn prepare_command_literal_keys() -> Vec<String> {
        let source = include_str!("process.rs");
        let start = source
            .find("fn prepare_command_with_tier(")
            .expect("prepare_command_with_tier in process.rs");
        let mut keys = Vec::new();
        let mut closed = false;
        for line in source[start..].lines() {
            if line.trim_end() == "}" {
                closed = true;
                break;
            }
            let mut rest = line;
            while let Some(at) = rest.find("\"LARP_") {
                let tail = &rest[at + 1..];
                let end = tail.find('"').expect("closing quote");
                keys.push(tail[..end].to_owned());
                rest = &tail[end + 1..];
            }
        }
        assert!(closed, "end of prepare_command");
        keys
    }

    #[test]
    fn every_key_prepare_command_sets_is_managed() {
        let literals = prepare_command_literal_keys();
        for key in ["LARP_LOG", "LARP_GAME_DIR", "LARP_RT", "LARP_NO_TEARING", "LARP_ENGINE"] {
            assert!(literals.iter().any(|k| k == key), "{key} not found in prepare_command");
        }
        for key in &literals {
            assert!(is_managed_larp_env(key), "{key} is set by prepare_command but not managed");
        }
        for def in SETTINGS {
            if let Some(key) = def.env {
                assert!(is_managed_larp_env(&key.to_ascii_uppercase()), "SETTINGS env key {key} not managed");
            }
        }
        assert!(!is_managed_larp_env("LARP_NO_MODS"));
        // Tequila v1.0.0 exposes RenoDX.4 HDR controls (reno4_rows.rs) directly in SETTINGS.
        assert!(is_managed_larp_env("LARP_HDR_FLARE"));
        assert!(is_managed_larp_env("LARP_HDR_EXPOSURE"));
    }

    #[test]
    fn hdr_env_emits_native_keys_without_classic_flare_or_exposure() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        fs::write(root.join(GAME_EXE), b"exe").unwrap();
        let config = Config {
            paths: config::Paths {
                game_dir: root.to_owned(),
                larp_exe: root.join("DukkanGamesEngine.exe"),
                data_dir: root.join("data"),
                cache_dir: root.join("cache-v06"),
                ..Default::default()
            },
            ..Default::default()
        };
        crate::settings::save(
            &config.paths.data_dir,
            &Values::from([
                ("hdr".into(), "on".into()),
                ("hdr_peak_brightness".into(), "1200".into()),
                ("hdr_paper_white".into(), "203".into()),
                ("hdr_black_level".into(), "10".into()),
                ("hdr_brightness".into(), "80".into()),
            ]),
        )
        .unwrap();
        let cmd = prepare_command(&config, root, Kind::Play).unwrap();
        let vars: BTreeMap<String, String> = cmd
            .get_envs()
            .filter_map(|(k, v)| Some((k.to_string_lossy().into_owned(), v?.to_string_lossy().into_owned())))
            .collect();
        assert_eq!(vars.get("LARP_HDR").map(String::as_str), Some("1"));
        assert_eq!(vars.get("LARP_HDR_MAX_NITS").map(String::as_str), Some("1200"));
        assert_eq!(vars.get("LARP_HDR_PEAK_NITS").map(String::as_str), Some("1200"));
        assert_eq!(vars.get("LARP_HDR_PAPER_WHITE").map(String::as_str), Some("203"));
        assert!(!vars.contains_key("LARP_HDR_FLARE"));
        assert!(!vars.contains_key("LARP_HDR_EXPOSURE"));
    }

    #[test]
    fn workers_above_five_actively_forces_async_compute_off() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        fs::write(root.join(GAME_EXE), b"exe").unwrap();
        let mut config = Config {
            paths: config::Paths {
                game_dir: root.to_owned(),
                larp_exe: root.join("DukkanGamesEngine.exe"),
                data_dir: root.join("data"),
                cache_dir: root.join("cache-v06"),
                ..Default::default()
            },
            ..Default::default()
        };
        config.launch.cpu_profile = "custom".into();
        config.launch.subrender_workers = 8;
        config.launch.async_compute = true;
        let cmd = prepare_command(&config, root, Kind::Play).unwrap();
        let vars: std::collections::HashMap<_, _> = cmd.get_envs().collect();
        assert_eq!(vars.get(OsStr::new("LARP_ASYNC_COMPUTE")).copied().flatten(), Some(OsStr::new("0")));
    }

    #[test]
    fn prepare_command_always_sets_native_stage2_locks_and_arabic_and_clears_profile() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("port");
        let game = temp.path().join("game");
        let mods = temp.path().join("custom-mods");
        fs::create_dir_all(&root).unwrap();
        fs::create_dir_all(&game).unwrap();
        fs::create_dir_all(&mods).unwrap();
        fs::write(root.join("DukkanGamesEngine.exe"), b"MZ").unwrap();
        fs::write(game.join(GAME_EXE), b"exe").unwrap();

        let mut config = Config {
            paths: config::Paths {
                game_dir: game,
                larp_exe: root.join("DukkanGamesEngine.exe"),
                data_dir: temp.path().join("data"),
                cache_dir: temp.path().join("cache-v06"),
                mods_dir: mods.clone(),
                ..Default::default()
            },
            arabic_mode: "full".into(),
            arabic_font: "thmanyah_sans".into(),
            ..Default::default()
        };
        config.launch.keyboard_mouse = false;
        config.launch.ds_speaker = true;
        config.launch.ds_speaker_gain_db = Some(3);
        config.launch.ds_haptics_gain_db = Some(-4);
        config.launch.ds_police_radio = false;
        config.launch.ds_ps5_feel = "on".into();
        config.launch.ds_haptics_log = true;
        config.launch.xbox_led = "off".into();

        let cmd = prepare_command(&config, &root, Kind::Play).unwrap();
        let vars: BTreeMap<String, String> = cmd
            .get_envs()
            .filter_map(|(k, v)| Some((k.to_string_lossy().into_owned(), v?.to_string_lossy().into_owned())))
            .collect();

        assert_eq!(vars.get("LARP_ENGINE").map(String::as_str), Some("native"));
        assert_eq!(vars.get("LARP_ACHIEVEMENTS"), None);
        assert_eq!(vars.get("LARP_ACHIEVEMENT_SIZE"), None);
        assert_eq!(vars.get("LARP_ACHIEVEMENT_PLACE"), None);
        assert_eq!(vars.get("LARP_ACHIEVEMENT_VOLUME"), None);
        assert_eq!(vars.get("LARP_PC_RENDER_PREPARE").map(String::as_str), Some("0"));
        assert!(!vars.contains_key("LARP_PROFILE"));
        assert_eq!(vars.get("LARP_SHADER_REPLACE").map(String::as_str), Some("0"));
        assert_eq!(vars.get("LARP_MODS_DIR"), Some(&mods.to_string_lossy().into_owned()));
        assert_eq!(vars.get("LARP_ARABIC_MODE").map(String::as_str), Some("full"));
        assert_eq!(vars.get("LARP_ARABIC_FONT").map(String::as_str), Some("thmanyah_sans"));
        assert_eq!(
            vars.get("LARP_ARABIC_DIR"),
            Some(&mods.join("arabic_data").join("v1").to_string_lossy().into_owned())
        );
        assert_eq!(vars.get("LARP_MNK").map(String::as_str), Some("0"));
        assert_eq!(vars.get("LARP_DS_SPEAKER").map(String::as_str), Some("1"));
        assert_eq!(vars.get("LARP_DS_SPEAKER_GAIN_DB").map(String::as_str), Some("3"));
        assert_eq!(vars.get("LARP_HAPTICS_GAIN_DB").map(String::as_str), Some("-4"));
        assert_eq!(vars.get("LARP_DS_POLICE_RADIO").map(String::as_str), Some("0"));
        assert_eq!(vars.get("LARP_DS_PS5_FEEL").map(String::as_str), Some("on"));
        assert_eq!(vars.get("LARP_HAPTICS_LOG").map(String::as_str), Some("1"));
        assert_eq!(vars.get("LARP_XBOX_LED").map(String::as_str), Some("off"));
        assert!(vars.contains_key("LARP_MNK_BINDINGS"));
    }

    #[test]
    fn play_with_8gb_and_12gb_vram_cards_forward_native_mfg_path_only_when_enabled() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("port");
        let game = temp.path().join("game");
        let streamline = root.join("streamline");
        let mfg = temp.path().join("custom").join("MFGUnlocker.dll");
        fs::create_dir_all(&root).unwrap();
        fs::create_dir_all(&game).unwrap();
        fs::create_dir_all(&streamline).unwrap();
        fs::create_dir_all(mfg.parent().unwrap()).unwrap();
        fs::write(root.join("DukkanGamesEngine.exe"), []).unwrap();
        fs::write(game.join(GAME_EXE), b"game").unwrap();
        fs::write(streamline.join("sl.interposer.dll"), []).unwrap();
        fs::write(&mfg, b"dll").unwrap();

        let mut config = Config {
            paths: config::Paths {
                game_dir: game,
                larp_exe: root.join("DukkanGamesEngine.exe"),
                data_dir: temp.path().join("data"),
                cache_dir: temp.path().join("cache-v06"),
                ..Default::default()
            },
            ..Default::default()
        };
        config.launch.use_mfg_unlocker = true;
        config.launch.mfg_unlocker = mfg.clone();

        // Off/default FG -> never inject LARP_MFG_UNLOCKER
        crate::settings::save(
            &config.paths.data_dir,
            &Values::from([("frame_generation".into(), "off".into())]),
        )
        .unwrap();
        let cmd_off = prepare_command(&config, &root, Kind::Play).unwrap();
        assert!(!cmd_off.get_envs().any(|(k, v)| k == "LARP_MFG_UNLOCKER" && v.is_some()));

        // Enabled FG + use_mfg_unlocker -> LARP_MFG_UNLOCKER=<path>
        crate::settings::save(
            &config.paths.data_dir,
            &Values::from([("frame_generation".into(), "3x".into())]),
        )
        .unwrap();
        let cmd_on = prepare_command(&config, &root, Kind::Play).unwrap();
        let got = cmd_on
            .get_envs()
            .find(|(k, _)| *k == "LARP_MFG_UNLOCKER")
            .and_then(|(_, v)| v)
            .map(|v| v.to_string_lossy().into_owned());
        assert_eq!(got, Some(mfg.to_string_lossy().into_owned()));

        // Non-DLSS generator (e.g. XeSS) -> never inject LARP_MFG_UNLOCKER and clamp XeSS FG to 2x.
        crate::settings::save(
            &config.paths.data_dir,
            &Values::from([
                ("frame_generation".into(), "4x".into()),
                ("frame_generator".into(), "xess".into()),
            ]),
        )
        .unwrap();
        let cmd_xess = prepare_command(&config, &root, Kind::Play).unwrap();
        assert!(!cmd_xess.get_envs().any(|(k, v)| k == "LARP_MFG_UNLOCKER" && v.is_some()));
        assert_eq!(
            cmd_xess
                .get_envs()
                .find(|(k, _)| *k == "LARP_XESS_FG")
                .and_then(|(_, v)| v)
                .map(|v| v.to_string_lossy().into_owned()),
            Some("2".to_owned())
        );

        // RTX 50 must NEVER receive LARP_MFG_UNLOCKER even when use_mfg_unlocker=true & 4x/dlss.
        crate::settings::save(
            &config.paths.data_dir,
            &Values::from([
                ("frame_generation".into(), "4x".into()),
                ("frame_generator".into(), "dlss".into()),
            ]),
        )
        .unwrap();
        let cmd_rtx50 = prepare_command_with_tier(
            &config,
            &root,
            Kind::Play,
            Some(crate::pcsetup::GpuTier::Rtx50),
        )
        .unwrap();
        assert!(!cmd_rtx50.get_envs().any(|(k, v)| k == "LARP_MFG_UNLOCKER" && v.is_some()));

        let mut cfg_50 = config.clone();
        assert!(configure_for_vendor(&mut cfg_50, Kind::Play, Some(0x10de), crate::pcsetup::GpuTier::Rtx50).unwrap());
        assert!(!cfg_50.launch.use_mfg_unlocker);

        // RTX 40 still receives LARP_MFG_UNLOCKER when eligible.
        let cmd_rtx40 = prepare_command_with_tier(
            &config,
            &root,
            Kind::Play,
            Some(crate::pcsetup::GpuTier::Rtx40),
        )
        .unwrap();
        assert_eq!(
            cmd_rtx40
                .get_envs()
                .find(|(k, _)| *k == "LARP_MFG_UNLOCKER")
                .and_then(|(_, v)| v)
                .map(|v| v.to_string_lossy().into_owned()),
            Some(mfg.to_string_lossy().into_owned())
        );

        // frame_generator precedence: saved_settings non-default overrides launch.frame_generator;
        // default/absent saved_settings falls back to launch.frame_generator when non-auto/default.
        config.launch.frame_generator = "fsr".into();
        crate::settings::save(
            &config.paths.data_dir,
            &Values::from([
                ("frame_generation".into(), "2x".into()),
                ("frame_generator".into(), "xess".into()),
            ]),
        )
        .unwrap();
        let cmd_saved_wins = prepare_command_with_tier(&config, &root, Kind::Play, None).unwrap();
        assert_eq!(
            cmd_saved_wins
                .get_envs()
                .find(|(k, _)| *k == "LARP_FRAME_GENERATOR")
                .and_then(|(_, v)| v)
                .map(|v| v.to_string_lossy().into_owned()),
            Some("xess".to_owned())
        );

        crate::settings::save(
            &config.paths.data_dir,
            &Values::from([
                ("frame_generation".into(), "2x".into()),
                ("frame_generator".into(), "default".into()),
            ]),
        )
        .unwrap();
        let cmd_launch_fallback = prepare_command_with_tier(&config, &root, Kind::Play, None).unwrap();
        assert_eq!(
            cmd_launch_fallback
                .get_envs()
                .find(|(k, _)| *k == "LARP_FRAME_GENERATOR")
                .and_then(|(_, v)| v)
                .map(|v| v.to_string_lossy().into_owned()),
            Some("fsr".to_owned())
        );

        config.launch.frame_generator = "auto".into();
        let cmd_auto = prepare_command_with_tier(&config, &root, Kind::Play, None).unwrap();
        assert!(!cmd_auto.get_envs().any(|(k, v)| k == "LARP_FRAME_GENERATOR" && v.is_some()));
    }

    #[test]
    fn classic_shaders_kind_and_stage1_play_action_are_rejected() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        fs::write(root.join(GAME_EXE), b"exe").unwrap();
        let cfg = Config {
            paths: config::Paths {
                game_dir: root.to_owned(),
                larp_exe: root.join("DukkanGamesEngine.exe"),
                data_dir: root.join("data"),
                cache_dir: root.join("cache-v06"),
                ..Default::default()
            },
            ..Default::default()
        };
        assert!(prepare_command(&cfg, root, Kind::Shaders).is_err());

        let runner = Runner::default();
        let embed_dir = root.join("embed");
        fs::create_dir_all(&embed_dir).unwrap();
        fs::write(
            embed_dir.join("state.json"),
            serde_json::to_vec(&NativeProgress {
                phase: "waiting".into(),
                title: "Preparing".into(),
                about: "".into(),
                step_line: "".into(),
                count_line: "".into(),
                doing_line: "".into(),
                percent: 50,
                indeterminate: false,
                can_play_now: true,
                play_label: "".into(),
                play_about: "".into(),
                begins: false,
                hastens: false,
            })
            .unwrap(),
        )
        .unwrap();
        runner.lock_active().kind = Some(Kind::Play);
        runner.lock_active().embed_dir = Some(embed_dir.clone());
        assert!(runner.native_progress_action("play").is_err());

        // A6: Kind::Shaders also rejects "play", and "quit" marks active.cancelled = true.
        runner.lock_active().kind = Some(Kind::Shaders);
        assert!(runner.native_progress_action("play").is_err());
        assert!(runner.native_progress_action("quit").is_ok());
        assert_eq!(fs::read_to_string(embed_dir.join("action.txt")).unwrap(), "quit");
        assert!(runner.lock_active().cancelled);
    }

    #[test]
    fn nvprofile_elevated_script_targets_native_tequila_exe() {
        let script = nvprofile_elevated_ps_script(
            Path::new(r"C:\Port\DukkanGamesEngine.exe"),
            Path::new(r"C:\Port"),
        );
        assert!(script.contains(r"'C:\Port\DukkanGamesEngine.exe'"), "{script}");
        assert!(
            script.contains(r#"@('nv-profile','--mb','2048','--exe','"C:\Port\native\tequila.exe"')"#),
            "{script}"
        );
    }

    #[test]
    fn nvprofile_elevation_quotes_both_shell_and_child_arguments() {
        let root = Path::new(r"C:\User A's games\$test");
        let exe = root.join("DukkanGamesEngine.exe");
        let cache =
            caller_dxcache(|name| (name == "LOCALAPPDATA").then(|| root.as_os_str().to_owned()))
                .unwrap();
        assert_eq!(cache, root.join("larp").join("dxcache"));
        let script = nvprofile_elevated_ps_script_with(&exe, root, Some(&cache));
        assert!(script.contains(&format!("-FilePath {}", ps_single_quote(&exe.to_string_lossy()))));
        assert!(script.contains(&format!(
            "'--exe','\"{}\"'",
            root.join(native::FOLDER)
                .join(native::PROGRAM)
                .display()
                .to_string()
                .replace('\'', "''")
        )));
        assert!(script.contains(&format!(
            "'--dxcache-dir','\"{}\"'",
            cache.display().to_string().replace('\'', "''")
        )));
        assert!(script.contains(
            r"-WorkingDirectory 'C:\User A''s games\$test' -Verb RunAs -WindowStyle Hidden -Wait -PassThru -ErrorAction Stop"
        ));
        assert_eq!(caller_dxcache(|_| Some("override".into())), None);
        assert_eq!(caller_dxcache(|_| None), None);
        assert_eq!(
            caller_dxcache(|name| (name == "LOCALAPPDATA").then(Default::default)),
            None
        );
    }

    #[test]
    fn powershell_quoting_doubles_every_quote_that_ends_a_string() {
        assert_eq!(ps_single_quote("plain $x"), "'plain $x'");
        assert_eq!(
            ps_single_quote("a'b\u{2018}c\u{2019}d\u{201a}e\u{201b}f"),
            "'a''b\u{2018}\u{2018}c\u{2019}\u{2019}d\u{201a}\u{201a}e\u{201b}\u{201b}f'"
        );
    }

    #[cfg(windows)]
    #[test]
    fn nvprofile_arguments_survive_windows_powershell_parsing_without_elevation() {
        for root in [
            "C:\\User A's games\\$test",
            "C:\\O\u{2019}Connor \u{2018}\u{201a}\u{201b}; exit 7 #\\$test",
        ] {
            check_nvprofile_arguments(Path::new(root));
        }
    }

    #[cfg(windows)]
    fn check_nvprofile_arguments(root: &Path) {
        let cache = root.join("larp").join("dxcache");
        let target = root.join(native::FOLDER).join(native::PROGRAM);
        let script =
            nvprofile_elevated_ps_script_with(&root.join("DukkanGamesEngine.exe"), root, Some(&cache));
        // Exercise powershell.exe's real parsing via -EncodedCommand, replacing
        // Start-Process with a local argument check. No UAC prompt or driver changes.
        let probe = r#"function Test-Args {
            param($FilePath, [string[]]$ArgumentList, $WorkingDirectory, $Verb, $WindowStyle, [switch]$Wait, [switch]$PassThru, $ErrorAction)
            if ($ArgumentList.Count -ne 7 -or $ArgumentList[0] -ne 'nv-profile' -or
                $ArgumentList[1] -ne '--mb' -or $ArgumentList[2] -ne '2048' -or
                $ArgumentList[3] -ne '--exe' -or $ArgumentList[4] -cne $env:TEST_TARGET_ARG -or
                $ArgumentList[5] -ne '--dxcache-dir' -or $ArgumentList[6] -cne $env:TEST_CACHE_ARG) { exit 9 }
            return @{ExitCode=0}
        }
        "#;
        let full = format!("{probe}{}", script.replace("Start-Process", "Test-Args"));
        let encoded = encode_ps_utf16le_base64(&full);
        let output = command("powershell.exe")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-WindowStyle",
                "Hidden",
                "-EncodedCommand",
                &encoded,
            ])
            .env("TEST_TARGET_ARG", format!("\"{}\"", target.display()))
            .env("TEST_CACHE_ARG", format!("\"{}\"", cache.display()))
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
    }

    #[test]
    fn configure_classic_env_strips_native_only_vars_and_preserves_dlss_and_luid() {
        let temp = tempfile::tempdir().unwrap();
        let install_dir = temp.path();
        let dlss_dir = install_dir.join("dlss");
        fs::create_dir_all(&dlss_dir).unwrap();
        let classic_cache = install_dir.join("cache-v06");

        let mut cmd = Command::new("DukkanGamesClassic.exe");
        for key in [
            "TEQUILA_NATIVE_EMBED_DIR",
            "LARP_ARABIC_DIR",
            "LARP_ARABIC_MODE",
            "LARP_ARABIC_FONT",
            "LARP_PC_PREPARE_MEM_GUARD",
            "LARP_STEADY_INDIRECT_LIGHT",
            "LARP_RT_FAR_OBJECTS",
        ] {
            cmd.env(key, "should-be-removed");
        }

        configure_classic_env(&mut cmd, install_dir, &classic_cache, Some("000000000001abcd"));

        let envs: BTreeMap<String, Option<String>> = cmd
            .get_envs()
            .map(|(k, v)| {
                (
                    k.to_string_lossy().into_owned(),
                    v.map(|val| val.to_string_lossy().into_owned()),
                )
            })
            .collect();

        for key in [
            "TEQUILA_NATIVE_EMBED_DIR",
            "LARP_ARABIC_DIR",
            "LARP_ARABIC_MODE",
            "LARP_ARABIC_FONT",
            "LARP_PC_PREPARE_MEM_GUARD",
            "LARP_STEADY_INDIRECT_LIGHT",
            "LARP_RT_FAR_OBJECTS",
        ] {
            assert_eq!(envs.get(key), Some(&None), "{key} should be removed");
        }
        assert_eq!(
            envs.get("LARP_CACHE_DIR").and_then(|v| v.as_deref()),
            Some(classic_cache.to_string_lossy().as_ref())
        );
        assert_eq!(
            envs.get("LARP_LAZY_PIPELINES").and_then(|v| v.as_deref()),
            Some("0")
        );
        for removed in [
            "LARP_LAZY_DRAWN_REPLAY",
            "LARP_CUT_PSO_PRELOAD",
            "LARP_WARM_SIBLINGS",
            "LARP_SUBMIT_AHEAD",
            "LARP_COPY_SLAB_BINS",
            "LARP_RT_COMPACT_MOST",
            "LARP_RT_FAST_TRACE",
            "LARP_SEND_AS_PREPARED",
            "LARP_SUBRENDER_WORKERS",
        ] {
            assert_eq!(envs.get(removed), Some(&None), "{removed} should be removed");
        }
        assert_eq!(
            envs.get("LARP_ASYNC_COMPUTE").and_then(|v| v.as_deref()),
            Some("0")
        );
        assert_eq!(
            envs.get("LARP_DLSS_PATH").and_then(|v| v.as_deref()),
            Some(dlss_dir.to_string_lossy().as_ref())
        );
        assert_eq!(
            envs.get("LARP_PC_ADAPTER_LUID").and_then(|v| v.as_deref()),
            Some("000000000001abcd")
        );
    }

    #[test]
    fn configure_classic_env_removes_auto_workers_preserves_fg_and_numeric_workers() {
        let temp = tempfile::tempdir().unwrap();
        let install_dir = temp.path();
        let classic_cache = install_dir.join("cache-classic");

        let mut cmd = Command::new("DukkanGamesClassic.exe");
        cmd.env("LARP_SUBRENDER_WORKERS", "auto")
            .env("LARP_STREAMLINE_DIR", "C:\\Port\\streamline")
            .env("LARP_MFG_UNLOCKER", "C:\\Port\\mfg\\MFGUnlocker.dll")
            .env("LARP_FRAME_GENERATOR", "xess")
            .env("LARP_XESS_FG", "2");
        let saved = Values::from([
            ("depth_of_field".into(), "off".into()),
            ("async_compute_enabled".into(), "off".into()),
        ]);
        configure_classic_env_full(&mut cmd, install_dir, Path::new(""), &classic_cache, None, &saved);
        let envs: BTreeMap<String, Option<String>> = cmd
            .get_envs()
            .map(|(k, v)| (k.to_string_lossy().into_owned(), v.map(|val| val.to_string_lossy().into_owned())))
            .collect();
        assert_eq!(envs.get("LARP_SUBRENDER_WORKERS"), Some(&None));
        assert_eq!(envs.get("LARP_DEPTH_OF_FIELD").and_then(|v| v.as_deref()), Some("0"));
        assert_eq!(envs.get("LARP_ASYNC_COMPUTE").and_then(|v| v.as_deref()), Some("0"));
        assert_eq!(envs.get("LARP_STREAMLINE_DIR").and_then(|v| v.as_deref()), Some("C:\\Port\\streamline"));
        assert_eq!(envs.get("LARP_MFG_UNLOCKER").and_then(|v| v.as_deref()), Some("C:\\Port\\mfg\\MFGUnlocker.dll"));
        assert_eq!(envs.get("LARP_FRAME_GENERATOR").and_then(|v| v.as_deref()), Some("xess"));
        assert_eq!(envs.get("LARP_XESS_FG").and_then(|v| v.as_deref()), Some("2"));

        // Explicit valid worker count (6) is preserved
        let mut cmd2 = Command::new("DukkanGamesClassic.exe");
        cmd2.env("LARP_SUBRENDER_WORKERS", "6");
        configure_classic_env_full(&mut cmd2, install_dir, Path::new(""), &classic_cache, None, &saved);
        let envs2: BTreeMap<String, Option<String>> = cmd2
            .get_envs()
            .map(|(k, v)| (k.to_string_lossy().into_owned(), v.map(|val| val.to_string_lossy().into_owned())))
            .collect();
        assert_eq!(envs2.get("LARP_SUBRENDER_WORKERS").and_then(|v| v.as_deref()), Some("6"));
    }

    #[test]
    fn configure_classic_env_omits_empty_luid_and_missing_dlss_dir() {
        let temp = tempfile::tempdir().unwrap();
        let install_dir = temp.path();
        let classic_cache = install_dir.join("cache-v06");

        let mut cmd = Command::new("DukkanGamesClassic.exe");
        configure_classic_env(&mut cmd, install_dir, &classic_cache, Some("   "));

        let envs: BTreeMap<String, Option<String>> = cmd
            .get_envs()
            .map(|(k, v)| {
                (
                    k.to_string_lossy().into_owned(),
                    v.map(|val| val.to_string_lossy().into_owned()),
                )
            })
            .collect();

        assert!(!envs.contains_key("LARP_DLSS_PATH"));
        assert!(!envs.contains_key("LARP_PC_ADAPTER_LUID"));
    }

    #[test]
    fn nvprofile_elevated_script_includes_both_engines_when_classic_exists() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let exe = root.join("DukkanGamesEngine.exe");
        let classic = root.join(crate::updater::CLASSIC_ENGINE_NAME);
        fs::write(&classic, b"MZ-classic").unwrap();
        let script = nvprofile_elevated_ps_script(&exe, root);
        assert!(script.contains("-EncodedCommand"), "{script}");
        assert!(script.contains("-FilePath 'powershell.exe'"), "{script}");
        assert!(script.contains("-Verb RunAs"), "{script}");
    }

    #[test]
    fn engine_switch_snapshots_saves_to_backup_zip_and_vault_with_empty_data_dir_fallback() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("Port");
        let fallback_data = root.join("data");
        let save_file = fallback_data
            .join("7952987A")
            .join("saves")
            .join("0000000000000001")
            .join("000000007952987a")
            .join("slot0")
            .join("save.dat");
        fs::create_dir_all(save_file.parent().unwrap()).unwrap();
        fs::write(&save_file, b"story-progress-v1").unwrap();

        let mirror_dir = temp.path().join("mirror-backups");
        let vault_dir = temp.path().join("SavesVault").join("latest");

        // Same engine or first launch (None) must NOT trigger a snapshot
        assert!(!snapshot_saves_before_engine_switch_with(
            None,
            "classic",
            Path::new(""),
            &root,
            |_, _| panic!("unexpected backup on first launch"),
            |_| panic!("unexpected vault sync on first launch"),
        ));
        assert!(!snapshot_saves_before_engine_switch_with(
            Some("Native"),
            "native",
            &fallback_data,
            &root,
            |_, _| panic!("unexpected backup on same engine"),
            |_| panic!("unexpected vault sync on same engine"),
        ));

        // Switching native -> classic with EMPTY configured data_dir must fall back to root/data,
        // create both local + mirror zip backups AND sync saves into SavesVault/latest.
        let mut seen_label = String::new();
        let mut seen_data_dir = PathBuf::new();
        let switched = snapshot_saves_before_engine_switch_with(
            Some("native"),
            "classic",
            Path::new(""),
            &root,
            |label, data_dir| {
                seen_label = label.to_owned();
                seen_data_dir = data_dir.to_path_buf();
                let created = crate::pcsetup::backup_saves_before_update_with_mirror(
                    label,
                    &[data_dir.to_path_buf()],
                    Some(&mirror_dir),
                )
                .unwrap();
                assert_eq!(created.len(), 2, "expected local + mirror zip backups");
            },
            |data_dir| {
                let copied = crate::pcsetup::sync_saves_to_vault_with(data_dir, Some(&vault_dir))
                    .unwrap();
                assert!(copied >= 1, "expected save file synced to SavesVault");
            },
        );
        assert!(switched);
        assert_eq!(seen_label, "engine-switch-native-to-classic");
        assert_eq!(seen_data_dir, fallback_data);

        let vaulted_save = vault_dir
            .join("7952987A")
            .join("saves")
            .join("0000000000000001")
            .join("000000007952987a")
            .join("slot0")
            .join("save.dat");
        assert_eq!(fs::read(&vaulted_save).unwrap(), b"story-progress-v1");
        assert!(
            fs::read_dir(&mirror_dir)
                .unwrap()
                .flatten()
                .any(|e| e.file_name().to_string_lossy().contains("engine-switch-native-to-classic")),
            "expected mirror zip named with engine-switch-native-to-classic"
        );

        // Switching classic -> native with explicit custom data_dir uses that custom path
        let custom_data = temp.path().join("CustomData");
        let custom_save = custom_data
            .join("7952987A")
            .join("saves")
            .join("0000000000000001")
            .join("000000007952987a")
            .join("slot1")
            .join("save.dat");
        fs::create_dir_all(custom_save.parent().unwrap()).unwrap();
        fs::write(&custom_save, b"story-progress-slot1").unwrap();

        let switched_back = snapshot_saves_before_engine_switch_with(
            Some("classic"),
            "native",
            &custom_data,
            &root,
            |label, data_dir| {
                assert_eq!(label, "engine-switch-classic-to-native");
                assert_eq!(data_dir, custom_data.as_path());
                let created = crate::pcsetup::backup_saves_before_update_with_mirror(
                    label,
                    &[data_dir.to_path_buf()],
                    Some(&mirror_dir),
                )
                .unwrap();
                assert_eq!(created.len(), 2);
            },
            |data_dir| {
                let copied = crate::pcsetup::sync_saves_to_vault_with(data_dir, Some(&vault_dir))
                    .unwrap();
                assert!(copied >= 1);
            },
        );
        assert!(switched_back);
        let vaulted_slot1 = vault_dir
            .join("7952987A")
            .join("saves")
            .join("0000000000000001")
            .join("000000007952987a")
            .join("slot1")
            .join("save.dat");
        assert_eq!(fs::read(&vaulted_slot1).unwrap(), b"story-progress-slot1");
    }

    #[test]
    fn sync_jf_native_controls_merges_bindings_and_preserves_jf_only_keys() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let preset_dir = root.join("presets").join("native-controls");
        fs::create_dir_all(&preset_dir).unwrap();
        fs::write(preset_dir.join("native_input.dll"), b"fake-dll").unwrap();

        let user_dir = root.join("native-controls").join("native-input");
        fs::create_dir_all(&user_dir).unwrap();
        fs::write(
            user_dir.join("bindings.ini"),
            "; user comment\r\nEnabled = 0\r\nMouseSteer = Mouse1\r\nPrompts = xbox\r\nAimSensitivity = 0.002\r\n",
        )
        .unwrap();

        let mut custom = crate::bindings::Bindings::default();
        custom.enabled = false;
        custom.prompts = "playstation".into();
        custom.aim_sensitivity = 0.0042;
        custom
            .keys
            .insert("Sprint".into(), vec!["Shift".into()]);

        let dll_path = sync_jf_native_controls(root, Some(&custom)).unwrap();
        assert_eq!(dll_path, root.join("native-controls").join("native_input.dll"));

        let user_ini = fs::read_to_string(user_dir.join("native-input.ini")).unwrap();
        assert!(user_ini.contains("MenuKey = F5"));

        let synced = fs::read_to_string(user_dir.join("bindings.ini")).unwrap();
        assert!(synced.contains("; user comment"));
        assert!(synced.contains("Enabled = 1"));
        assert!(!synced.contains("Enabled = 0"));
        assert!(synced.contains("MouseSteer = Mouse1"));
        assert!(synced.contains("Prompts = playstation"));
        assert!(synced.contains("AimSensitivity = 0.0042"));
        assert!(synced.contains("Sprint = Shift"));

        let disabled =
            fs::read_to_string(root.join("native-controls").join("tequila-disabled-bindings.ini"))
                .unwrap();
        assert_eq!(disabled, "Enabled = 0\r\nPrompts = playstation\r\n");
    }

    #[test]
    fn resolve_jf_native_prompts_env_respects_user_choice() {
        let mut b = crate::bindings::Bindings::default();
        assert_eq!(resolve_jf_native_prompts_env(None), "auto");
        assert_eq!(resolve_jf_native_prompts_env(Some(&b)), "auto");
        b.prompts = "keys".into();
        assert_eq!(resolve_jf_native_prompts_env(Some(&b)), "keys");
        b.prompts = "PlayStation".into();
        assert_eq!(resolve_jf_native_prompts_env(Some(&b)), "playstation");
        b.prompts = "xbox".into();
        assert_eq!(resolve_jf_native_prompts_env(Some(&b)), "xbox");
        b.prompts = "unknown".into();
        assert_eq!(resolve_jf_native_prompts_env(Some(&b)), "auto");
    }

    #[test]
    fn resolve_mfg_unlocker_skips_rtx50_and_dlss_int8() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let game = root.join("game");
        let mfg_dir = root.join("mfg");
        fs::create_dir_all(&game).unwrap();
        fs::create_dir_all(&mfg_dir).unwrap();
        fs::write(mfg_dir.join("MFGUnlocker.dll"), b"fake").unwrap();

        let mut launch = config::LaunchOptions::default();
        launch.use_mfg_unlocker = true;
        launch.dlss_int8 = "off".into();
        let found = resolve_mfg_unlocker(
            root,
            &game,
            &launch,
            true,
            true,
            true,
            Some(crate::pcsetup::GpuTier::Rtx40),
        )
        .unwrap();
        assert!(found.is_some());

        // RTX 50 must never load MFGUnlocker.dll
        let rtx50 = resolve_mfg_unlocker(
            root,
            &game,
            &launch,
            true,
            true,
            true,
            Some(crate::pcsetup::GpuTier::Rtx50),
        )
        .unwrap();
        assert!(rtx50.is_none());

        // DLSS INT8 (dlssg_sm86.dll) must never co-load with MFGUnlocker.dll
        launch.dlss_int8 = "l-int8".into();
        let int8 = resolve_mfg_unlocker(
            root,
            &game,
            &launch,
            true,
            true,
            true,
            Some(crate::pcsetup::GpuTier::Rtx2030),
        )
        .unwrap();
        assert!(int8.is_none());
    }

    #[test]
    fn sync_jf_native_controls_migrates_stock_f2_to_f5_without_clobbering_custom_keys() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let preset_dir = root.join("presets").join("native-controls");
        fs::create_dir_all(&preset_dir).unwrap();
        fs::write(preset_dir.join("native_input.dll"), b"fake-dll").unwrap();
        fs::write(
            preset_dir.join("native-input.default.ini"),
            "# JF PC Native Controls (DukkanGames Port built-in default)\r\nMenuKey = F5\r\n",
        )
        .unwrap();

        let user_dir = root.join("native-controls").join("native-input");
        fs::create_dir_all(&user_dir).unwrap();
        let ini_path = user_dir.join("native-input.ini");

        // 1. Stock native_input.dll auto-generated F2 migrates cleanly to F5 while preserving other lines.
        fs::write(
            &ini_path,
            "# Native keyboard and mouse: the mod's own options.\r\nMenuKey = F2\r\nLanguage = auto\r\nPhoneOnly = 0\r\nLog = 1\r\n",
        )
        .unwrap();
        sync_jf_native_controls(root, None).unwrap();
        let migrated = fs::read_to_string(&ini_path).unwrap();
        assert!(migrated.contains("MenuKey = F5"), "{migrated}");
        assert!(!migrated.contains("MenuKey = F2"), "{migrated}");
        assert!(migrated.contains("Log = 1"), "{migrated}");

        // 2. Stock template with a user-customized key (F6) is preserved untouched.
        fs::write(
            &ini_path,
            "# Native keyboard and mouse: the mod's own options.\r\nMenuKey = F6\r\nLanguage = auto\r\n",
        )
        .unwrap();
        sync_jf_native_controls(root, None).unwrap();
        let custom_stock = fs::read_to_string(&ini_path).unwrap();
        assert!(custom_stock.contains("MenuKey = F6"), "{custom_stock}");

        // 3. Dukkan-seeded file intentionally edited back to F2 by the user is preserved untouched.
        fs::write(
            &ini_path,
            "# JF PC Native Controls (DukkanGames Port built-in default)\r\nMenuKey = F2\r\n",
        )
        .unwrap();
        sync_jf_native_controls(root, None).unwrap();
        let custom_dukkan = fs::read_to_string(&ini_path).unwrap();
        assert!(custom_dukkan.contains("MenuKey = F2"), "{custom_dukkan}");
    }

    #[test]
    fn sync_jf_native_controls_clears_alt_right_stick_conflict_strips_walk_and_upgrades_aircraft_axes() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let preset_dir = root.join("presets").join("native-controls");
        fs::create_dir_all(&preset_dir).unwrap();
        fs::write(preset_dir.join("native_input.dll"), b"fake-dll").unwrap();
        fs::write(
            preset_dir.join("native-bindings.default.ini"),
            "Axis INPUT_VEH_FLY_PITCH_UD = Numpad5, Numpad8, Down, Up\r\n",
        )
        .unwrap();

        let user_dir = root.join("native-controls").join("native-input");
        fs::create_dir_all(&user_dir).unwrap();
        // Existing v1.0 bindings.ini with Vodka Walk/WalkScale + conflicting RightStickMouse = Alt
        fs::write(
            user_dir.join("bindings.ini"),
            "Enabled = 1\r\nWalk = none\r\nWalkScale = 0.4\r\nRightStickMouse = Alt\r\nMousePlane = camera\r\n",
        )
        .unwrap();

        // 1. Fresh native-bindings.ini is seeded from preset, Walk/WalkScale stripped, RightStickMouse=Alt -> none
        sync_jf_native_controls_with_mode(root, None, false).unwrap();
        let synced = fs::read_to_string(user_dir.join("bindings.ini")).unwrap();
        assert!(!synced.contains("Walk ="), "{synced}");
        assert!(!synced.contains("WalkScale ="), "{synced}");
        assert!(synced.contains("RightStickMouse = none"), "{synced}");
        assert!(!synced.contains("RightStickMouse = Alt"), "{synced}");
        assert!(synced.contains("MousePlane = camera"), "{synced}");

        let seeded_nb = fs::read_to_string(user_dir.join("native-bindings.ini")).unwrap();
        assert!(seeded_nb.contains("Axis INPUT_VEH_FLY_PITCH_UD = Numpad5, Numpad8, Down, Up"));

        // 2. Existing stock native-bindings.ini upgrades unmodified Numpad-only aircraft axes,
        //    while preserving any custom aircraft line untouched.
        let nb_path = user_dir.join("native-bindings.ini");
        fs::write(
            &nb_path,
            "Axis INPUT_VEH_FLY_PITCH_UD = Numpad5, Numpad8\r\n\
             Axis INPUT_VEH_PLANE_PITCH_UD = Numpad5, Numpad8\r\n\
             Axis INPUT_VEH_FLY_ROLL_LR = Numpad6, Numpad4\r\n\
             Axis INPUT_VEH_PLANE_ROLL_LR = L, J\r\n",
        )
        .unwrap();
        sync_jf_native_controls_with_mode(root, None, false).unwrap();
        let migrated_nb = fs::read_to_string(&nb_path).unwrap();
        assert!(
            migrated_nb.contains("Axis INPUT_VEH_FLY_PITCH_UD = Numpad5, Numpad8, Down, Up"),
            "{migrated_nb}"
        );
        assert!(
            migrated_nb.contains("Axis INPUT_VEH_PLANE_PITCH_UD = Numpad5, Numpad8, Down, Up"),
            "{migrated_nb}"
        );
        assert!(
            migrated_nb.contains("Axis INPUT_VEH_FLY_ROLL_LR = Numpad6, Numpad4, Right, Left"),
            "{migrated_nb}"
        );
        assert!(
            migrated_nb.contains("Axis INPUT_VEH_PLANE_ROLL_LR = L, J"),
            "{migrated_nb}"
        );

        // 3. Explicit non-Alt RightStickMouse custom key is preserved.
        let mut custom = crate::bindings::Bindings::default();
        custom
            .keys
            .insert("RightStickMouse".into(), vec!["P".into()]);
        sync_jf_native_controls_with_mode(root, Some(&custom), true).unwrap();
        let custom_synced = fs::read_to_string(user_dir.join("bindings.ini")).unwrap();
        assert!(custom_synced.contains("RightStickMouse = P"), "{custom_synced}");

        // 4. reset_jf_native_controls restores native-bindings.ini and native-input.ini to defaults.
        fs::write(preset_dir.join("native-input.default.ini"), "MenuKey = F5\r\n").unwrap();
        fs::write(user_dir.join("native-input.ini"), "MenuKey = F8\r\n").unwrap();
        fs::write(&nb_path, "Axis INPUT_VEH_FLY_PITCH_UD = K, I\r\n").unwrap();
        reset_jf_native_controls(root, None).unwrap();
        let reset_ini = fs::read_to_string(user_dir.join("native-input.ini")).unwrap();
        let reset_nb = fs::read_to_string(&nb_path).unwrap();
        assert!(reset_ini.contains("MenuKey = F5"), "{reset_ini}");
        assert!(
            reset_nb.contains("Axis INPUT_VEH_FLY_PITCH_UD = Numpad5, Numpad8, Down, Up"),
            "{reset_nb}"
        );
    }

    #[test]
    fn configure_classic_env_full_uses_clean_v084_env_and_injects_perf_alerts_off_only_for_classic() {
        let dir = tempfile::tempdir().unwrap();
        let mut cmd = Command::new("DukkanGamesClassic.exe");
        for stale in [
            "LARP_LAZY_DRAWN_REPLAY",
            "LARP_CUT_PSO_PRELOAD",
            "LARP_WARM_SIBLINGS",
            "LARP_SUBMIT_AHEAD",
            "LARP_COPY_SLAB_BINS",
            "LARP_RT_COMPACT_MOST",
            "LARP_RT_FAST_TRACE",
            "LARP_SEND_AS_PREPARED",
        ] {
            cmd.env(stale, "1");
        }
        configure_classic_env_full(
            &mut cmd,
            dir.path(),
            dir.path(),
            &dir.path().join("cache-classic"),
            None,
            &Values::new(),
        );
        let envs: std::collections::BTreeMap<String, Option<String>> = cmd
            .get_envs()
            .map(|(k, v)| (k.to_string_lossy().into_owned(), v.map(|val| val.to_string_lossy().into_owned())))
            .collect();
        assert_eq!(envs.get("LARP_LAZY_PIPELINES").and_then(|v| v.as_deref()), Some("0"));
        assert_eq!(envs.get("LARP_ASYNC_COMPUTE").and_then(|v| v.as_deref()), Some("0"));
        for key in [
            "LARP_LAZY_DRAWN_REPLAY",
            "LARP_CUT_PSO_PRELOAD",
            "LARP_WARM_SIBLINGS",
            "LARP_SUBMIT_AHEAD",
            "LARP_COPY_SLAB_BINS",
            "LARP_RT_COMPACT_MOST",
            "LARP_RT_FAST_TRACE",
            "LARP_SEND_AS_PREPARED",
        ] {
            assert_eq!(envs.get(key), Some(&None), "{key} must be removed on Classic");
            assert!(
                MANAGED_LARP_ENV_KEYS.contains(&key),
                "{key} must be in MANAGED_LARP_ENV_KEYS so Native clears it cleanly"
            );
        }

        let base = Values::from([("frame_rate".into(), "30".into())]);
        let classic_changes = prepare_launch_settings_changes("classic", &base);
        assert_eq!(classic_changes.get("perf_alerts").map(String::as_str), Some("off"));
        assert_eq!(classic_changes.get("frame_rate").map(String::as_str), Some("30"));

        let native_changes = prepare_launch_settings_changes("native", &base);
        assert!(!native_changes.contains_key("perf_alerts"));
    }

    #[test]
    fn strip_ansi_and_classic_prep_parsers_filter_escape_codes_and_tracing_lines() {
        assert_eq!(strip_ansi("\x1b[2m2026-12-30T18:06:50Z\x1b[0m \x1b[32mINFO\x1b[0m ok"), "2026-12-30T18:06:50Z INFO ok");
        assert!(is_tracing_log_line("2026-12-30T18:06:50.124423Z INFO starting"));
        assert!(is_tracing_log_line("WARN shader missing"));
        assert!(!is_tracing_log_line("PROGRESS 12/100"));
        assert_eq!(parse_classic_prep_progress("\x1b[36mPROGRESS 45/120\x1b[0m"), Some((45, 120)));
        assert_eq!(parse_classic_prep_progress("prepared 10/20 shaders"), Some((10, 20)));
        assert_eq!(parse_classic_prep_progress("\x1b[2m2026-12-30T18:06:50Z\x1b[0m PROGRESS 1/2"), None);
    }
}

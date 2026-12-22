//! Exports the two data symbols the D3D12 loader reads to pick the Agility
//! SDK's runtime (`src/agility.rs`), and compiles the replacement shaders.
//!
//! The replacement shaders (`shaders/replace/`, its `README.md`) are loaded
//! by the layer from `target/shader-replace/`, compiled. They are compiled
//! here so that no build of the program leaves them out or behind their
//! sources: each `<16 hex>.<stage>.hlsl` into `<16 hex>.<stage>.dxil` when
//! that is missing or older than the source or than any include (`*.hlsli`,
//! `*.h` under `shaders/`); and a `.views` or `.interface` file beside a
//! source is copied beside the output. A file that fails, or is misnamed,
//! fails the build.
//!
//! The compiler is dxc: the one `DXC` names, else on a Windows host the
//! newest of the Windows Kits, else `dxc` on the path. Flags: `-O3` (dxc's
//! default, stated); validation on, which also writes the container's hash
//! (native D3D12 refuses a container without one outside developer mode);
//! `-Qstrip_reflect` drops the reflection part, which no runtime reads;
//! `-Qstrip_debug` defensively ensures no debug container section is emitted
//! (without `-Zi`/`-Zs`, current SDK 10.0.26100 emits none, keeping `.dxil`
//! outputs byte-for-byte identical).
//!
//! The script runs again when anything under `shaders/` changes, and when
//! the output folder does: a compiled file taken out of it (to see a fault
//! go with a replacement) is put back by the next build. A build that
//! wrote into that folder is therefore followed by one more run of the
//! script, which writes nothing.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::SystemTime;

#[path = "src/replace_build_flags.rs"]
mod replace_build_flags;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/replace_build_flags.rs");
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg-bins=/EXPORT:D3D12SDKVersion,DATA");
        println!("cargo:rustc-link-arg-bins=/EXPORT:D3D12SDKPath,DATA");
        // A `winmm.dll` proxy beside the program is loaded by `mods::load_early`,
        // not while Windows starts the process: mods that read the host's
        // name then see `LARP_HOST_NAME` (`src/host_name.rs`).
        println!("cargo:rustc-link-arg-bins=/DELAYLOAD:winmm.dll");
        // Choose the XInput module before its first call so a third-party XInput proxy
        // does not bootstrap a plugin host from DllMain before title startup.
        println!("cargo:rustc-link-arg-bins=/DELAYLOAD:xinput1_4.dll");
        // Windows reads `D3D12SDKVersion` when `d3d12.dll` is loaded: on
        // its first use, after `agility::choose` set it in `main`.
        println!("cargo:rustc-link-arg-bins=/DELAYLOAD:d3d12.dll");
        println!("cargo:rustc-link-arg-bins=delayimp.lib");
    }
    replacements();
    windows_resources();
    source_commit();
    build_id();
    shader_abi();
}

/// Compiles `resources/engine.rc` (embedded `IDI_ICON1` fallback icon and
/// `VS_VERSION_INFO` metadata) via Windows SDK `rc.exe` on MSVC Windows targets.
fn windows_resources() {
    println!("cargo:rerun-if-changed=resources/engine.rc");
    println!("cargo:rerun-if-changed=resources/game-icon.ico");
    println!("cargo:rerun-if-env-changed=RC");
    println!("cargo:rerun-if-env-changed=WindowsSdkDir");
    println!("cargo:rerun-if-env-changed=WindowsSDKVersion");

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("msvc") {
        return;
    }

    let manifest_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let rc_file = manifest_dir.join("resources").join("engine.rc");
    let ico_file = manifest_dir.join("resources").join("game-icon.ico");
    assert!(rc_file.is_file(), "missing Windows resource script: {}", rc_file.display());
    assert!(ico_file.is_file(), "missing engine icon: {}", ico_file.display());

    let rc_exe = find_rc_exe().unwrap_or_else(|| {
        panic!("MSVC Windows build requires rc.exe (set RC or WindowsSdkDir, or install Windows 10/11 SDK)")
    });

    let out_dir = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));
    let res_file = out_dir.join("engine.res");
    let output = Command::new(&rc_exe)
        .arg("/nologo")
        .arg("/fo")
        .arg(&res_file)
        .arg(&rc_file)
        .output()
        .unwrap_or_else(|e| panic!("failed to invoke rc.exe ({}): {e}", rc_exe.display()));
    assert!(
        output.status.success(),
        "rc.exe ({}) failed on {}:\nstdout: {}\nstderr: {}",
        rc_exe.display(),
        rc_file.display(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(res_file.is_file(), "rc.exe did not produce {}", res_file.display());
    println!("cargo:rustc-link-arg-bin=DukkanGamesEngine={}", res_file.display());
}

fn find_rc_exe() -> Option<PathBuf> {
    if let Ok(target) = std::env::var("TARGET") {
        let underscored = target.replace('-', "_");
        for key in [format!("RC_{target}"), format!("RC_{underscored}")] {
            println!("cargo:rerun-if-env-changed={key}");
            if let Some(val) = std::env::var_os(&key).filter(|v| !v.is_empty()) {
                return Some(PathBuf::from(val));
            }
        }
    }
    if let Some(val) = std::env::var_os("RC").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(val));
    }

    let arch_dir = match std::env::var("HOST").unwrap_or_default().as_str() {
        h if h.starts_with("aarch64") => "arm64",
        h if h.starts_with("x86_64") => "x64",
        _ => "x86",
    };

    if let Some(sdk_dir) = std::env::var_os("WindowsSdkDir").filter(|v| !v.is_empty()) {
        let sdk_bin = PathBuf::from(sdk_dir).join("bin");
        if let Some(sdk_ver) = std::env::var_os("WindowsSDKVersion").filter(|v| !v.is_empty()) {
            let ver = sdk_ver.to_string_lossy();
            let ver = ver.trim_end_matches(['\\', '/']);
            let candidate = sdk_bin.join(ver).join(arch_dir).join("rc.exe");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
        if let Some(found) = newest_sdk_tool(&sdk_bin, arch_dir, "rc.exe") {
            return Some(found);
        }
        let direct = sdk_bin.join(arch_dir).join("rc.exe");
        if direct.is_file() {
            return Some(direct);
        }
    }

    let kits_10 = Path::new(r"C:\Program Files (x86)\Windows Kits\10\bin");
    if let Some(found) = newest_sdk_tool(kits_10, arch_dir, "rc.exe") {
        return Some(found);
    }

    if let Some(pf86) = std::env::var_os("ProgramFiles(x86)").filter(|v| !v.is_empty()) {
        for kit in ["10", "11"] {
            let kits = PathBuf::from(&pf86).join("Windows Kits").join(kit).join("bin");
            if let Some(found) = newest_sdk_tool(&kits, arch_dir, "rc.exe") {
                return Some(found);
            }
        }
    }

    Command::new("rc.exe")
        .arg("/?")
        .output()
        .is_ok()
        .then(|| PathBuf::from("rc.exe"))
}

fn newest_sdk_tool(kits_bin: &Path, arch_dir: &str, tool: &str) -> Option<PathBuf> {
    let mut found: Vec<PathBuf> = std::fs::read_dir(kits_bin)
        .into_iter()
        .flatten()
        .flatten()
        .map(|version| version.path().join(arch_dir).join(tool))
        .filter(|exe| exe.is_file())
        .collect();
    found.sort();
    found.pop()
}

/// Embeds `DUKKAN_PORT_BUILD_ID` (set by `scripts/build-release.ps1` to the commit
/// and a per-build nonce; `dev` otherwise) as `BUILD_ID` in `main.rs`. The
/// release script looks for that exact text in the executable it packages,
/// so it cannot ship an executable left over from an earlier build.
fn build_id() {
    println!("cargo:rerun-if-env-changed=DUKKAN_PORT_BUILD_ID");
    let id = std::env::var("DUKKAN_PORT_BUILD_ID").ok().filter(|v| !v.is_empty());
    println!("cargo:rustc-env=DUKKAN_PORT_BUILD_ID={}", id.as_deref().unwrap_or("dev"));
}

/// Emits `DUKKAN_SHADER_ABI`, a pure-Rust FIPS 180-4 SHA-256 over sorted
/// relative POSIX paths and CRLF-normalized contents of the shader translator
/// and cache pipeline sources.
fn shader_abi() {
    const ROOTS: &[&str] = &[
        "crates/larp-shader/src",
        "crates/larp-gpu/src/pipeline",
        "crates/larp-gpu/src/pipeline.rs",
        "crates/larp-gpu/src/shader_cache.rs",
        "apps/larp/src/shader_cert.rs",
        "crates/larp-pipeline/src",
        "shaders/replace",
    ];

    fn collect(dir: &Path, rel_prefix: &str, out: &mut Vec<(String, PathBuf)>) {
        println!("cargo:rerun-if-changed={}", dir.display());
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        let mut children: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        children.sort();
        for path in children {
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let rel = format!("{rel_prefix}/{name}");
            if path.is_dir() {
                collect(&path, &rel, out);
            } else if path.is_file() {
                println!("cargo:rerun-if-changed={}", path.display());
                out.push((rel, path));
            }
        }
    }

    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..");
    let mut files: Vec<(String, PathBuf)> = Vec::new();
    for root in ROOTS {
        let full = repo.join(root);
        if full.is_dir() {
            collect(&full, root, &mut files);
        } else if full.is_file() {
            println!("cargo:rerun-if-changed={}", full.display());
            files.push(((*root).to_owned(), full));
        }
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));

    let mut hasher = Sha256::new();
    for (rel, path) in files {
        let raw = std::fs::read(&path).unwrap_or_else(|e| panic!("shader_abi read {}: {e}", path.display()));
        let mut norm = Vec::with_capacity(raw.len());
        let mut i = 0;
        while i < raw.len() {
            if raw[i] == b'\r' && raw.get(i + 1) == Some(&b'\n') {
                norm.push(b'\n');
                i += 2;
            } else {
                norm.push(raw[i]);
                i += 1;
            }
        }
        hasher.update(rel.as_bytes());
        hasher.update(b"\0");
        hasher.update(&(norm.len() as u64).to_le_bytes());
        hasher.update(&norm);
        hasher.update(b"\0");
    }
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{byte:02x}");
    }
    println!("cargo:rustc-env=DUKKAN_SHADER_ABI={hex}");
}

struct Sha256 {
    state: [u32; 8],
    buf: [u8; 64],
    buf_len: usize,
    total_len: u64,
}

impl Sha256 {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
        0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
        0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
        0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
        0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
        0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
        0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
    ];

    fn new() -> Self {
        Self {
            state: [
                0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a,
                0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
            ],
            buf: [0; 64],
            buf_len: 0,
            total_len: 0,
        }
    }

    fn update(&mut self, mut data: &[u8]) {
        self.total_len = self.total_len.wrapping_add(data.len() as u64);
        while !data.is_empty() {
            let take = (64 - self.buf_len).min(data.len());
            self.buf[self.buf_len..self.buf_len + take].copy_from_slice(&data[..take]);
            self.buf_len += take;
            data = &data[take..];
            if self.buf_len == 64 {
                let block = self.buf;
                self.compress(&block);
                self.buf_len = 0;
            }
        }
    }

    fn finalize(mut self) -> [u8; 32] {
        let bits = self.total_len.wrapping_mul(8);
        self.buf[self.buf_len] = 0x80;
        self.buf_len += 1;
        if self.buf_len > 56 {
            self.buf[self.buf_len..].fill(0);
            let block = self.buf;
            self.compress(&block);
            self.buf_len = 0;
        }
        self.buf[self.buf_len..56].fill(0);
        self.buf[56..64].copy_from_slice(&bits.to_be_bytes());
        let block = self.buf;
        self.compress(&block);
        let mut out = [0u8; 32];
        for (i, word) in self.state.iter().enumerate() {
            out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
        }
        out
    }

    fn compress(&mut self, block: &[u8; 64]) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([block[i * 4], block[i * 4 + 1], block[i * 4 + 2], block[i * 4 + 3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = self.state;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = h.wrapping_add(s1).wrapping_add(ch).wrapping_add(Self::K[i]).wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        self.state[0] = self.state[0].wrapping_add(a);
        self.state[1] = self.state[1].wrapping_add(b);
        self.state[2] = self.state[2].wrapping_add(c);
        self.state[3] = self.state[3].wrapping_add(d);
        self.state[4] = self.state[4].wrapping_add(e);
        self.state[5] = self.state[5].wrapping_add(f);
        self.state[6] = self.state[6].wrapping_add(g);
        self.state[7] = self.state[7].wrapping_add(h);
    }
}

fn source_commit() {
    let git = |args: &[&str]| {
        Command::new("git")
            .args(args)
            .output()
            .ok()
            .filter(|o| o.status.success())
            .and_then(|o| String::from_utf8(o.stdout).ok())
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
    };
    let branch = git(&["symbolic-ref", "-q", "HEAD"]);
    for name in ["HEAD", "packed-refs"].into_iter().chain(branch.as_deref()) {
        if let Some(path) = git(&["rev-parse", "--git-path", name]).filter(|p| Path::new(p).exists()) {
            println!("cargo:rerun-if-changed={path}");
        }
    }
    let commit = git(&["rev-parse", "HEAD"]).unwrap_or_else(|| "unknown".to_owned());
    println!("cargo:rustc-env=LARP_SOURCE_COMMIT={commit}");
}

/// A replacement's stage names and dxc's target profiles.
const STAGES: [(&str, &str); 4] = [("compute", "cs_6_6"), ("pixel", "ps_6_6"), ("vertex", "vs_6_6"), ("mesh", "ms_6_6")];

/// The target profile of a file named `<16 hex>.<stage>` (without its
/// extension); `None` for any other name.
fn profile(name: &str) -> Option<&'static str> {
    let (hash, stage) = name.split_once('.')?;
    // `<hash>.<stage>.hdr`: native HDR tone mapping replacement (`larp_gpu::tonemap`).
    let stage = stage.strip_suffix(".hdr").or_else(|| stage.strip_suffix(".vignette")).unwrap_or(stage);
    if hash.len() != 16 || !hash.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
        return None;
    }
    STAGES.iter().find(|(s, _)| *s == stage).map(|(_, p)| *p)
}

fn modified(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// The newest include under `dir`, by modification time.
fn newest_include(dir: &Path, newest: &mut Option<SystemTime>) {
    let in_renodx = dir.components().any(|c| c.as_os_str() == "renodx");
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            newest_include(&path, newest);
        } else if matches!(path.extension().and_then(|e| e.to_str()), Some("hlsli" | "h"))
            || (in_renodx && path.extension().and_then(|e| e.to_str()) == Some("hlsl"))
        {
            *newest = (*newest).max(modified(&path));
        }
    }
}

fn dxc() -> PathBuf {
    if let Some(named) = std::env::var_os("DXC").filter(|d| !d.is_empty()) {
        return named.into();
    }
    #[cfg(windows)]
    {
        let kits = Path::new(r"C:\Program Files (x86)\Windows Kits\10\bin");
        let mut found: Vec<PathBuf> = std::fs::read_dir(kits)
            .into_iter()
            .flatten()
            .flatten()
            .map(|version| version.path().join("x64").join("dxc.exe"))
            .filter(|exe| exe.is_file())
            .collect();
        found.sort();
        if let Some(newest) = found.pop() {
            return newest;
        }
    }
    "dxc".into()
}

/// One file compiled; written beside the output and renamed, so a reader
/// never sees half a file, and on failure the old output stays.
fn compile(
    dxc: &Path,
    from: &Path,
    to: &Path,
    profile: &str,
    heap_size: Option<u32>,
    opt_flag: &str,
    extra: &[&str],
    ieee_strict: bool,
) -> Result<(), String> {
    let part = to.with_extension("dxil.part");
    let mut command = Command::new(dxc);
    // `-Gis` (IEEE strictness) prevents dxc `-O3` from attaching LLVM `fast`
    // (`nnan ninf nsz`) flags to float ops in replacement shaders, preserving
    // console `v_mul_legacy_f32` (`0 * Inf/NaN -> 0`) and signed-zero guards.
    // Skipped for shaders using `min16*` types because DXIL validation forbids
    // `!dx.precise` on minprecision instructions.
    command.args([
        "-nologo",
        "-T",
        profile,
        "-E",
        "main",
        "-HV",
        "2021",
        opt_flag,
        "-Qstrip_reflect",
        "-Qstrip_debug",
    ]);
    if ieee_strict {
        command.arg("-Gis");
    }
    command.args(extra);
    // RenoDX shader library (`shaders/replace/renodx/`) requires native 16-bit types.
    if !extra.contains(&"-enable-16bit-types")
        && std::fs::read_to_string(from).is_ok_and(|s| s.contains("#include \"renodx/"))
    {
        command.arg("-enable-16bit-types");
    }
    if std::env::var_os("CARGO_FEATURE_DIAGNOSTICS").is_none() {
        command.arg("-DLARP_DISABLE_RT_POSITION_TELEMETRY");
    }
    if let Some(size) = heap_size {
        // No -validator-version pin: dxc 1.8 (the current Windows SDK) rejects
        // 1.9, and the DXIL it emits is what every existing replacement uses.
        command.arg(format!("-DLARP_VIEW_HEAP_SIZE={size}u"));
    }
    let run = command
        .arg(from)
        .arg("-Fo")
        .arg(&part)
        .output()
        .map_err(|e| format!("dxc ({}) did not start: {e}; name the compiler in DXC", dxc.display()))?;
    if !run.status.success() {
        return Err(format!("{}:\n{}", from.display(), String::from_utf8_lossy(&run.stderr)));
    }
    std::fs::rename(&part, to).map_err(|e| format!("{}: {e}", to.display()))
}

fn dxc_6_10(base: &Path) -> Option<PathBuf> {
    if let Some(named) = std::env::var_os("DXC_6_10").filter(|d| !d.is_empty()) {
        return Some(named.into());
    }
    let out = Command::new(base).arg("--version").output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    for line in text.lines().chain(stderr.lines()) {
        if let Some(rest) = line.split("dxcompiler.dll:").nth(1) {
            let ver = rest.trim().split_whitespace().next().unwrap_or("");
            let mut parts = ver.split('.');
            if let (Some(maj), Some(min)) = (
                parts.next().and_then(|s| s.parse::<u32>().ok()),
                parts.next().and_then(|s| s.parse::<u32>().ok()),
            ) && (maj > 1 || (maj == 1 && min >= 10))
            {
                return Some(base.to_path_buf());
            }
        }
    }
    None
}

fn parallel_jobs() -> usize {
    if let Ok(val) = std::env::var("LARP_DXC_JOBS")
        && let Ok(n) = val.trim().parse::<usize>()
    {
        return n.clamp(1, 16);
    }
    std::thread::available_parallelism().map_or(2, |n| n.get().min(4))
}

fn replacements() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..");
    let shaders = repo.join("shaders");
    let sources = std::env::var_os("LARP_SHADERS_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| shaders.join("replace"));
    let out = repo.join("target").join("shader-replace");
    println!("cargo:rerun-if-changed={}", sources.display());
    println!("cargo:rerun-if-env-changed=LARP_SHADERS_DIR");
    println!("cargo:rerun-if-env-changed=DXC");
    println!("cargo:rerun-if-env-changed=DXC_6_10");
    println!("cargo:rerun-if-env-changed=LARP_DXC_JOBS");
    let Ok(entries) = std::fs::read_dir(&sources) else {
        return;
    };
    let mut files: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    files.sort();
    let has_sources = files.iter().any(|path| {
        path.extension()
            .and_then(|e| e.to_str())
            .is_some_and(|kind| matches!(kind, "hlsl" | "views" | "interface"))
    });
    if !has_sources {
        return;
    }
    println!("cargo:rerun-if-changed={}", shaders.display());
    println!("cargo:rerun-if-changed={}", out.display());
    std::fs::create_dir_all(&out).unwrap_or_else(|e| panic!("{}: {e}", out.display()));
    let mut include = None;
    newest_include(&shaders, &mut include);
    let mut failed: Vec<String> = Vec::new();
    let mut jobs: Vec<(&Path, PathBuf, String, Option<u32>, &'static str, &'static [&'static str], bool, bool)> = Vec::new();
    let mut need_6_10 = false;
    for path in &files {
        let (Some(name), Some(kind)) =
            (path.file_stem().and_then(|s| s.to_str()), path.extension().and_then(|e| e.to_str()))
        else {
            continue;
        };
        if !matches!(kind, "hlsl" | "views" | "interface") {
            continue;
        }
        let Some(profile) = profile(name) else {
            failed.push(format!("{}: not named <16 hex digits>.<compute|pixel|vertex|mesh>.{kind}", path.display()));
            continue;
        };
        let from = modified(path);
        if kind != "hlsl" {
            let to = out.join(format!("{name}.{kind}"));
            if modified(&to) < from
                && let Err(e) = std::fs::copy(path, &to)
            {
                failed.push(format!("{}: {e}", to.display()));
            }
            continue;
        }
        let source = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let extra = replace_build_flags::extra_flags(&source);
        let uses_layout = source.lines().any(|line| line.trim() == "#include \"view_heap_layout.hlsli\"");
        let needs_nvidia_od = name == "191ecaed66eea3b1.compute";
        let uses_6_10 = source.contains("CommittedTriangleObjectPositions");
        let ieee_strict = !source.contains("min16") && !source.contains("#include \"renodx/");
        let variants: Vec<(PathBuf, Option<u32>, &str)> = [
            (out.clone(), uses_layout.then_some(1_000_000), "-O3"),
        ]
        .into_iter()
        .chain(uses_layout.then(|| (out.join("heap-2097152"), Some(2_097_152), "-O3")))
        .chain(needs_nvidia_od.then(|| (out.join("nvidia-od"), uses_layout.then_some(1_000_000), "-Od")))
        .chain((needs_nvidia_od && uses_layout).then(|| {
            (out.join("nvidia-od").join("heap-2097152"), Some(2_097_152), "-Od")
        }))
        .collect();
        for (dir, heap_size, opt_flag) in variants {
            std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display()));
            let to = dir.join(format!("{name}.dxil"));
            if modified(&to).is_some_and(|made| Some(made) >= from && Some(made) >= include) {
                continue;
            }
            jobs.push((path.as_path(), to, profile.to_owned(), heap_size, opt_flag, extra, false, ieee_strict));
        }
        if uses_6_10 {
            let profile_6_10 = profile.replace("_6_6", "_6_10");
            let variants_6_10: Vec<(PathBuf, Option<u32>)> = [
                (out.join("6_10"), uses_layout.then_some(1_000_000)),
            ]
            .into_iter()
            .chain(uses_layout.then(|| (out.join("6_10").join("heap-2097152"), Some(2_097_152))))
            .collect();
            for (dir, heap_size) in variants_6_10 {
                let to = dir.join(format!("{name}.dxil"));
                if modified(&to).is_some_and(|made| Some(made) >= from && Some(made) >= include) {
                    continue;
                }
                need_6_10 = true;
                jobs.push((path.as_path(), to, profile_6_10.clone(), heap_size, "-O3", extra, true, ieee_strict));
            }
        }
    }
    if !jobs.is_empty() {
        let compiler = dxc();
        let compiler_6_10 = if need_6_10 { dxc_6_10(&compiler) } else { None };
        let mut active_jobs = Vec::with_capacity(jobs.len());
        for job in jobs {
            if job.6 {
                if compiler_6_10.is_some() {
                    if let Some(parent) = job.1.parent() {
                        std::fs::create_dir_all(parent).unwrap_or_else(|e| panic!("{}: {e}", parent.display()));
                    }
                    active_jobs.push(job);
                } else {
                    let _ = std::fs::remove_file(&job.1);
                    println!(
                        "cargo:warning={}: no shader model 6.10 compile (set DXC_6_10 to dxc 1.10 or newer)",
                        job.0.display()
                    );
                }
            } else {
                active_jobs.push(job);
            }
        }
        // Keep large compute shaders (e.g. >150 KiB such as 191ecaed66eea3b1)
        // serialized so peak compiler RAM never stacks across parallel workers (#249).
        const HEAVY_SHADER_BYTES: u64 = 150 * 1024;
        let (serial_jobs, parallel_jobs_list): (Vec<_>, Vec<_>) = active_jobs
            .into_iter()
            .partition(|(from, _, _, _, _, _, _, _)| std::fs::metadata(from).is_ok_and(|m| m.len() > HEAVY_SHADER_BYTES));
        for (from, to, profile, heap_size, opt_flag, extra, is_6_10, ieee_strict) in serial_jobs {
            let tool = if is_6_10 { compiler_6_10.as_deref().unwrap() } else { &compiler };
            if let Err(e) = compile(tool, from, &to, &profile, heap_size, opt_flag, extra, ieee_strict) {
                failed.push(e);
            }
        }
        if !parallel_jobs_list.is_empty() {
            let workers = parallel_jobs().min(parallel_jobs_list.len());
            let next = AtomicUsize::new(0);
            let compile_failed = Mutex::new(Vec::new());
            std::thread::scope(|scope| {
                for _ in 0..workers {
                    scope.spawn(|| {
                        loop {
                            let index = next.fetch_add(1, Ordering::Relaxed);
                            let Some(&(from, ref to, ref profile, heap_size, opt_flag, extra, is_6_10, ieee_strict)) =
                                parallel_jobs_list.get(index)
                            else {
                                break;
                            };
                            let tool = if is_6_10 { compiler_6_10.as_deref().unwrap() } else { &compiler };
                            if let Err(e) = compile(tool, from, to, profile, heap_size, opt_flag, extra, ieee_strict) {
                                compile_failed.lock().unwrap().push((index, e));
                            }
                        }
                    });
                }
            });
            let mut compile_failed = compile_failed.into_inner().unwrap();
            compile_failed.sort_by_key(|(index, _)| *index);
            failed.extend(compile_failed.into_iter().map(|(_, e)| e));
        }
    }
    assert!(failed.is_empty(), "replacement shaders:\n{}", failed.join("\n"));
}

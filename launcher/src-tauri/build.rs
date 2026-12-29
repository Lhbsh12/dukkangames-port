use std::{env, fs, path::PathBuf};

fn emit_shipped_shaders() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let shaders_dir = manifest_dir.join("../../shaders/replace");
    if shaders_dir.exists() {
        println!("cargo:rerun-if-changed={}", shaders_dir.display());
    }

    let mut names: Vec<String> = Vec::new();
    if let Ok(entries) = fs::read_dir(&shaders_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
                continue;
            };
            let shipped = match ext.to_ascii_lowercase().as_str() {
                "hlsl" => path.with_extension("dxil"),
                "views" | "interface" | "cbvs" | "srvs" | "tsrvs" | "tuavs" => path,
                _ => continue,
            };
            if let Some(name) = shipped.file_name().and_then(|n| n.to_str()) {
                names.push(name.to_ascii_lowercase());
            }
        }
    }
    names.sort();
    names.dedup();

    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    let mut code = String::from("pub(crate) const SHIPPED_SHADERS: &[&str] = &[\n");
    for name in &names {
        code.push_str(&format!("    {name:?},\n"));
    }
    code.push_str("];\n");
    code.push_str("pub(crate) const RELEASE_SHADERS: &[&str] = &[\n");
    for name in &names {
        code.push_str(&format!("    {name:?},\n"));
    }
    code.push_str("];\n");
    fs::write(out_dir.join("shipped_shaders.rs"), code).unwrap();
}

const WINDOWS_MANIFEST: &str = r#"<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <dependency>
    <dependentAssembly>
      <assemblyIdentity
        type="win32"
        name="Microsoft.Windows.Common-Controls"
        version="6.0.0.0"
        processorArchitecture="*"
        publicKeyToken="6595b64144ccf1df"
        language="*"
      />
    </dependentAssembly>
  </dependency>
  <application xmlns="urn:schemas-microsoft-com:asm.v3">
    <windowsSettings>
      <dpiAware xmlns="http://schemas.microsoft.com/SMI/2005/WindowsSettings">true/pm</dpiAware>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2, PerMonitor</dpiAwareness>
    </windowsSettings>
  </application>
</assembly>"#;

fn collect_abi_files(repo_root: &std::path::Path, rel: &str, out: &mut Vec<(String, PathBuf)>) {
    let target = repo_root.join(rel);
    if target.is_file() {
        out.push((rel.replace('\\', "/"), target));
        return;
    }
    if target.is_dir() {
        println!("cargo:rerun-if-changed={}", target.display());
        if let Ok(entries) = fs::read_dir(&target) {
            let mut children: Vec<_> = entries.flatten().map(|e| e.path()).collect();
            children.sort();
            for child in children {
                let child_rel = child
                    .strip_prefix(repo_root)
                    .unwrap_or(&child)
                    .to_string_lossy()
                    .replace('\\', "/");
                if child.is_dir() {
                    collect_abi_files(repo_root, &child_rel, out);
                } else if child.is_file() {
                    out.push((child_rel, child));
                }
            }
        }
    }
}

struct Sha256 {
    state: [u32; 8],
    len: u64,
    buf: [u8; 64],
    pos: usize,
}

impl Sha256 {
    fn new() -> Self {
        Self {
            state: [
                0x6a09_e667, 0xbb67_ae85, 0x3c6e_f372, 0xa54f_f53a,
                0x510e_527f, 0x9b05_688c, 0x1f83_d9ab, 0x5be0_cd19,
            ],
            len: 0,
            buf: [0; 64],
            pos: 0,
        }
    }

    fn compress(&mut self, block: &[u8; 64]) {
        const K: [u32; 64] = [
            0x428a_2f98, 0x7137_4491, 0xb5c0_fbcf, 0xe9b5_dba5, 0x3956_c25b, 0x59f1_11f1, 0x923f_82a4, 0xab1c_5ed5,
            0xd807_aa98, 0x1283_5b01, 0x2431_85be, 0x550c_7dc3, 0x72be_5d74, 0x80de_b1fe, 0x9bdc_06a7, 0xc19b_f174,
            0xe49b_69c1, 0xefbe_4786, 0x0fc1_9dc6, 0x240c_a1cc, 0x2de9_2c6f, 0x4a74_84aa, 0x5cb0_a9dc, 0x76f9_88da,
            0x983e_5152, 0xa831_c66d, 0xb003_27c8, 0xbf59_7fc7, 0xc6e0_0bf3, 0xd5a7_9147, 0x06ca_6351, 0x1429_2967,
            0x27b7_0a85, 0x2e1b_2138, 0x4d2c_6dfc, 0x5338_0d13, 0x650a_7354, 0x766a_0abb, 0x81c2_c92e, 0x9272_2c85,
            0xa2bf_e8a1, 0xa81a_664b, 0xc24b_8b70, 0xc76c_51a3, 0xd192_e819, 0xd699_0624, 0xf40e_3585, 0x106a_a070,
            0x19a4_c116, 0x1e37_6c08, 0x2748_774c, 0x34b0_bcb5, 0x391c_0cb3, 0x4ed8_aa4a, 0x5b9c_ca4f, 0x682e_6ff3,
            0x748f_82ee, 0x78a5_636f, 0x84c8_7814, 0x8cc7_0208, 0x90be_fffa, 0xa450_6ceb, 0xbef9_a3f7, 0xc671_78f2,
        ];
        let mut w = [0u32; 64];
        for (i, chunk) in block.chunks_exact(4).enumerate() {
            w[i] = u32::from_be_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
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
            let temp1 = h.wrapping_add(s1).wrapping_add(ch).wrapping_add(K[i]).wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);
            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        for (slot, delta) in self.state.iter_mut().zip([a, b, c, d, e, f, g, h]) {
            *slot = slot.wrapping_add(delta);
        }
    }

    fn update(&mut self, mut data: &[u8]) {
        self.len = self.len.wrapping_add(data.len() as u64);
        if self.pos > 0 {
            let take = (64 - self.pos).min(data.len());
            self.buf[self.pos..self.pos + take].copy_from_slice(&data[..take]);
            self.pos += take;
            data = &data[take..];
            if self.pos == 64 {
                let block = self.buf;
                self.compress(&block);
                self.pos = 0;
            }
        }
        while data.len() >= 64 {
            let block: [u8; 64] = data[..64].try_into().unwrap();
            self.compress(&block);
            data = &data[64..];
        }
        if !data.is_empty() {
            self.buf[..data.len()].copy_from_slice(data);
            self.pos = data.len();
        }
    }

    fn finalize_hex(mut self) -> String {
        let bit_len = self.len.wrapping_mul(8);
        self.update(&[0x80]);
        if self.pos > 56 {
            let pad = 64 - self.pos;
            self.update(&[0; 64][..pad]);
        }
        let pad = 56 - self.pos;
        if pad > 0 {
            self.update(&[0; 56][..pad]);
        }
        let block = {
            let mut b = [0u8; 64];
            b[..56].copy_from_slice(&self.buf[..56]);
            b[56..].copy_from_slice(&bit_len.to_be_bytes());
            b
        };
        self.compress(&block);
        let mut out = String::with_capacity(64);
        for word in self.state {
            out.push_str(&format!("{word:08x}"));
        }
        out
    }
}

fn emit_shader_abi_sig() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let repo_root = manifest_dir.join("../..");
    let mut files = Vec::new();
    for target in [
        "crates/larp-shader/src",
        "crates/larp-gpu/src/pipeline",
        "crates/larp-gpu/src/pipeline.rs",
        "crates/larp-gpu/src/shader_cache.rs",
        "crates/larp-pipeline/src",
        "shaders/replace",
    ] {
        collect_abi_files(&repo_root, target, &mut files);
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));
    files.dedup_by(|a, b| a.0 == b.0);

    let mut hasher = Sha256::new();
    hasher.update(b"dukkan-shader-abi-v1\0");
    for (rel, path) in files {
        println!("cargo:rerun-if-changed={}", path.display());
        if let Ok(bytes) = fs::read(&path) {
            // Normalize CRLF -> LF on text shader/pipeline sources so local Windows and CI
            // checkouts produce the exact same ABI signature regardless of git autocrlf.
            let mut normalized = Vec::with_capacity(bytes.len());
            for i in 0..bytes.len() {
                if bytes[i] == b'\r' && bytes.get(i + 1) == Some(&b'\n') {
                    continue;
                }
                normalized.push(bytes[i]);
            }
            hasher.update(rel.as_bytes());
            hasher.update(b"\0");
            hasher.update(&(normalized.len() as u64).to_le_bytes());
            hasher.update(&normalized);
        }
    }
    let sig = hasher.finalize_hex();
    println!("cargo:rustc-env=DUKKAN_SHADER_ABI_SIG={sig}");
}

fn limit_imports_to_system32() {
    let target = |key: &str| env::var(key).unwrap_or_default();
    if target("CARGO_CFG_TARGET_OS") == "windows" && target("CARGO_CFG_TARGET_ENV") == "msvc" {
        println!("cargo:rustc-link-arg-bin=DukkanGamesPort=/DEPENDENTLOADFLAG:0x800");
    }
}

fn main() {
    println!("cargo:rerun-if-changed=icons/icon.ico");
    println!("cargo:rerun-if-env-changed=DUKKAN_ALLOW_NON_MSVC");
    println!("cargo:rerun-if-env-changed=DUKKAN_PORT_DISCORD_APP_ID");
    println!("cargo:rerun-if-env-changed=DUKKAN_PORT_DISCORD_CONFIG_URL");

    // Guard against shipping a MinGW/gnullvm release binary: webview2-com-sys only links
    // WebView2LoaderStatic.lib statically under MSVC, falling back to an external
    // WebView2Loader.dll under GNU/gnullvm which fails on customer PCs.
    let profile = env::var("PROFILE").unwrap_or_default();
    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    let allow_non_msvc = env::var("DUKKAN_ALLOW_NON_MSVC").ok().as_deref() == Some("1");
    if profile == "release" && target_os == "windows" && target_env != "msvc" && !allow_non_msvc {
        panic!(
            "Release builds of DukkanGamesPort.exe must target x86_64-pc-windows-msvc \
             so WebView2Loader is statically linked (detected target_env={target_env:?}). \
             Use scripts/build-release.ps1 or --target x86_64-pc-windows-msvc."
        );
    }
    // Release identity checked by scripts/build-release.ps1 (see apps/larp/build.rs).
    println!("cargo:rerun-if-env-changed=DUKKAN_PORT_BUILD_ID");
    let id = env::var("DUKKAN_PORT_BUILD_ID").ok().filter(|v| !v.is_empty());
    println!("cargo:rustc-env=DUKKAN_PORT_BUILD_ID={}", id.as_deref().unwrap_or("dev"));
    println!("cargo:rerun-if-env-changed=DUKKAN_PORT_UPDATE_REPO");
    println!("cargo:rerun-if-env-changed=GITHUB_REPOSITORY");
    println!("cargo:rerun-if-env-changed=DUKKAN_PORT_APP_VERSION");
    let app_version = env::var("DUKKAN_PORT_APP_VERSION")
        .ok()
        .map(|v| v.trim().trim_start_matches(['v', 'V']).to_owned())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.3.0".to_owned()));
    println!("cargo:rustc-env=DUKKAN_PORT_APP_VERSION={app_version}");
    let repo = ["DUKKAN_PORT_UPDATE_REPO", "GITHUB_REPOSITORY"]
        .into_iter()
        .filter_map(|key| env::var(key).ok())
        .find(|v| !v.is_empty())
        .unwrap_or_else(|| "Lhbsh12/dukkangames-port".to_owned());
    if !repo.is_empty() {
        let (owner, project) = repo.split_once('/').expect("Expected GitHub owner/repo");
        for part in [owner, project] {
            assert!(!matches!(part, "" | "." | "..")
                && part.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b)),
                "Invalid DukkanGames Port update repository");
        }
        assert!(!repo.eq_ignore_ascii_case("skuza-oss/vodka"), "Use your DukkanGames Port fork");
    }
    println!("cargo:rustc-env=DUKKAN_PORT_UPDATE_REPO={repo}");
    emit_shipped_shaders();
    emit_shader_abi_sig();
    limit_imports_to_system32();
    let windows = tauri_build::WindowsAttributes::new().app_manifest(WINDOWS_MANIFEST);
    tauri_build::try_build(tauri_build::Attributes::new().windows_attributes(windows))
        .expect("failed to run tauri-build");
}

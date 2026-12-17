use std::{
    cmp::Ordering,
    fs::{self, File},
    io::{Read, Seek, SeekFrom, Write},
    path::{Component, Path, PathBuf},
    time::{Duration, Instant},
};

use anyhow::{Context, Result, anyhow, bail, ensure};
use reqwest::blocking::Client;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Emitter};
use tempfile::NamedTempFile;
use zip::ZipArchive;

use crate::process;

include!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../crates/larp-gpu/src/retired_shaders.rs"
));

pub const REPO: &str = env!("DUKKAN_PORT_UPDATE_REPO");
pub const ASSET_NAME: &str = "dukkangames-port-win64.zip";
const LEGACY_ASSET_NAME: &str = "dukkan-port-win64.zip";
pub const CHECKSUMS_NAME: &str = "SHA256SUMS.txt";
pub const CHECKSUMS_SIG_NAME: &str = "SHA256SUMS.txt.sig";
pub const CURRENT_VERSION: &str = env!("DUKKAN_PORT_APP_VERSION");
pub const UPDATE_PUBLIC_KEY: &[u8; 32] = include_bytes!("../dukkan-update-ed25519.pub");

const MAX_RELEASE_ZIP: u64 = 256 * 1024 * 1024;
const MAX_RELEASE_MEMBER: u64 = 128 * 1024 * 1024;

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    pub current_version: String,
    pub latest_version: String,
    pub update_available: bool,
    pub release_name: String,
    pub release_url: String,
    pub notes: String,
    pub asset_url: Option<String>,
    pub asset_size: Option<u64>,
    pub checksums_url: Option<String>,
    pub checksums_sig_url: Option<String>,
    pub source: String,
    pub space_check: Option<crate::pcsetup::SpacePreflight>,
    #[serde(skip)]
    signed_digest: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateProgress {
    pub stage: String,
    pub message: String,
    pub bytes: u64,
    pub total: Option<u64>,
}

#[derive(Deserialize)]
struct GitHubRelease {
    tag_name: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    html_url: String,
    #[serde(default)]
    assets: Vec<GitHubAsset>,
}

#[derive(Deserialize)]
struct GitHubAsset {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    size: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct SemVer {
    major: u64,
    minor: u64,
    patch: u64,
    dukkan_rev: u64,
    pre: String,
}

fn cmp_pre_part(a: &str, b: &str) -> Ordering {
    match (a.parse::<u64>(), b.parse::<u64>()) {
        (Ok(na), Ok(nb)) => na.cmp(&nb),
        (Ok(_), Err(_)) => Ordering::Less,
        (Err(_), Ok(_)) => Ordering::Greater,
        (Err(_), Err(_)) => a.cmp(b),
    }
}

fn cmp_prerelease(a: &str, b: &str) -> Ordering {
    let mut ia = a.split('.');
    let mut ib = b.split('.');
    loop {
        match (ia.next(), ib.next()) {
            (Some(pa), Some(pb)) => {
                let ord = cmp_pre_part(pa, pb);
                if ord != Ordering::Equal {
                    return ord;
                }
            }
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (None, None) => return Ordering::Equal,
        }
    }
}

impl Ord for SemVer {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.major, self.minor, self.patch)
            .cmp(&(other.major, other.minor, other.patch))
            .then_with(|| match (self.pre.is_empty(), other.pre.is_empty()) {
                (true, true) => self.dukkan_rev.cmp(&other.dukkan_rev),
                (true, false) => Ordering::Greater,
                (false, true) => Ordering::Less,
                (false, false) => cmp_prerelease(&self.pre, &other.pre),
            })
    }
}

impl PartialOrd for SemVer {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

fn parse_semver(raw: &str) -> Option<SemVer> {
    let trimmed = raw.trim();
    let stripped = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed);
    let (core, suffix) = match stripped.split_once(['-', '_']) {
        Some((c, p)) => (c, p),
        None => (stripped, ""),
    };
    let mut parts = core.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next().unwrap_or("0").parse().ok()?;
    let patch = parts.next().unwrap_or("0").parse().ok()?;
    if parts.next().is_some() {
        return None;
    }

    let (dukkan_rev, pre) = if let Some(rest) = suffix
        .strip_prefix("dukkangames.")
        .or_else(|| suffix.strip_prefix("dukkan."))
    {
        let rev: u64 = rest.parse().ok()?;
        (rev, String::new())
    } else {
        (0, suffix.to_owned())
    };

    Some(SemVer {
        major,
        minor,
        patch,
        dukkan_rev,
        pre,
    })
}

pub fn is_newer(current: &str, latest: &str) -> bool {
    match (parse_semver(current), parse_semver(latest)) {
        (Some(cur), Some(lat)) => lat > cur,
        _ => false,
    }
}

/// Returns true when `version` is from the v0.8+ generation (major/minor >= 0.8).
pub fn is_new_generation(version: &str) -> bool {
    parse_semver(version).is_some_and(|v| (v.major, v.minor) >= (0, 8))
}

/// Computes disk-space requirements for updating DukkanGames Port from `base`.
pub fn check_space_for_update(
    base: &Path,
    asset_size: Option<u64>,
    require_new_cache_headroom: bool,
) -> crate::pcsetup::SpacePreflight {
    let has_saves = collect_save_backup_candidates(base, &[])
        .iter()
        .any(|d| crate::pcsetup::has_saved_game_data(d));
    let mirror_dir = std::env::var_os("LOCALAPPDATA")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .map(|p| p.join("DukkanGames").join("Port").join("save-backups"));
    check_space_for_update_with_mirror_and_saves(
        base,
        asset_size,
        require_new_cache_headroom,
        has_saves,
        mirror_dir,
    )
}

fn check_space_for_update_with_mirror_and_saves(
    base: &Path,
    asset_size: Option<u64>,
    require_new_cache_headroom: bool,
    has_saves: bool,
    mirror_dir: Option<PathBuf>,
) -> crate::pcsetup::SpacePreflight {
    const GIB: u64 = 1024 * 1024 * 1024;
    const NEW_CACHE_TARGET_BYTES: u64 = 4_831_838_208;
    const NEW_CACHE_MIN_HEADROOM: u64 = 1_610_612_736;
    const SAVE_BACKUP_MIRROR_BYTES: u64 = 256 * 1024 * 1024;
    const CLASSIC_BACKUP_HEADROOM_BYTES: u64 = 55 * 1024 * 1024;

    let install_required = asset_size
        .unwrap_or(160 * 1024 * 1024)
        .saturating_mul(3)
        .max(GIB)
        .saturating_add(CLASSIC_BACKUP_HEADROOM_BYTES);

    let mut owned_entries: Vec<(PathBuf, u64)> = vec![(base.to_path_buf(), install_required)];

    if require_new_cache_headroom {
        let cache_dir = crate::config::Config::read_saved(base)
            .ok()
            .flatten()
            .map(|cfg| cfg.paths.cache_dir)
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| base.join("cache-v06"));
        let existing = crate::pcsetup::dir_size_bytes_capped(&cache_dir, NEW_CACHE_TARGET_BYTES);
        let cache_required = NEW_CACHE_TARGET_BYTES
            .saturating_sub(existing)
            .max(NEW_CACHE_MIN_HEADROOM);
        owned_entries.push((cache_dir, cache_required));
    }

    if has_saves && let Some(mirror_dir) = mirror_dir {
        owned_entries.push((mirror_dir, SAVE_BACKUP_MIRROR_BYTES));
    }

    let refs: Vec<(&Path, u64)> = owned_entries.iter().map(|(p, b)| (p.as_path(), *b)).collect();
    crate::pcsetup::assess_space_requirements(&refs)
}

fn parse_checksum(contents: &str, filename: &str) -> Option<String> {
    for line in contents.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let hash = parts.next()?;
        let name = parts.next().unwrap_or("").trim_start_matches('*');
        if hash.len() == 64
            && hash.bytes().all(|b| b.is_ascii_hexdigit())
            && (name.eq_ignore_ascii_case(filename)
                || Path::new(name)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.eq_ignore_ascii_case(filename)))
        {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

fn decode_hex(hex_str: &str) -> Result<Vec<u8>> {
    let trimmed = hex_str.trim();
    ensure!(
        !trimmed.is_empty() && trimmed.len().is_multiple_of(2) && trimmed.is_ascii(),
        "Invalid hex encoding"
    );
    (0..trimmed.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&trimmed[i..i + 2], 16).map_err(|e| anyhow!("{e}")))
        .collect()
}

/// Verify an Ed25519 signature over `SHA256SUMS.txt` bytes using the given 32-byte key
/// and bind both repository and release tag to the ZIP digest.
pub fn verified_digest_with_key(
    sums_bytes: &[u8],
    sig_text: &str,
    repo: &str,
    tag: &str,
    public_key: &[u8; 32],
) -> Result<String> {
    use ring::signature::{ED25519, UnparsedPublicKey};

    let sig_bytes = decode_hex(sig_text).context("Decoding SHA256SUMS.txt.sig")?;
    ensure!(sig_bytes.len() == 64, "Ed25519 signature must be 64 bytes");

    UnparsedPublicKey::new(&ED25519, public_key.as_slice())
        .verify(sums_bytes, &sig_bytes)
        .map_err(|_| anyhow!("DukkanGames Port Ed25519 signature verification failed"))?;

    let text = std::str::from_utf8(sums_bytes).context("SHA256SUMS.txt must be valid UTF-8")?;
    let first_line = text.lines().next().unwrap_or("").trim_end_matches('\r');
    let header_ok = first_line
        .strip_prefix("# DukkanGames Port ")
        .or_else(|| first_line.strip_prefix("# Dukkan Port "))
        .and_then(|rest| rest.rsplit_once(' '))
        .is_some_and(|(hdr_repo, hdr_tag)| hdr_repo.eq_ignore_ascii_case(repo) && hdr_tag == tag);
    ensure!(
        header_ok,
        "Release repository or tag does not match signed SHA256SUMS.txt header"
    );

    parse_checksum(text, ASSET_NAME)
        .or_else(|| parse_checksum(text, LEGACY_ASSET_NAME))
        .context("Missing signed dukkangames-port-win64.zip checksum")
}

#[cfg(test)]
pub fn verified_digest_ed25519(
    sums_bytes: &[u8],
    sig_text: &str,
    repo: &str,
    tag: &str,
) -> Result<String> {
    verified_digest_with_key(sums_bytes, sig_text, repo, tag, UPDATE_PUBLIC_KEY)
}

fn signed_checksum(
    client: &Client,
    sums_url: &str,
    sig_url: &str,
    repo: &str,
    tag: &str,
    public_key: &[u8; 32],
) -> Result<String> {
    let sums_resp = client.get(sums_url).send()?.error_for_status()?;
    let mut sums_bytes = Vec::new();
    sums_resp.take(16385).read_to_end(&mut sums_bytes)?;
    ensure!(sums_bytes.len() <= 16384, "Release checksums manifest too large");

    let sig_resp = client.get(sig_url).send()?.error_for_status()?;
    let mut sig_text = String::new();
    sig_resp.take(513).read_to_string(&mut sig_text)?;
    ensure!(sig_text.len() <= 512, "Release signature file too large");

    verified_digest_with_key(&sums_bytes, &sig_text, repo, tag, public_key)
}

fn release_asset(repo: &str, tag: &str, name: &str, url: &str) -> bool {
    !repo.is_empty()
        && !tag.is_empty()
        && tag.bytes().all(|b| b.is_ascii_alphanumeric() || b".-+_".contains(&b))
        && url
            .strip_prefix("https://github.com/")
            .and_then(|path| path.strip_suffix(&format!("/releases/download/{tag}/{name}")))
            .is_some_and(|owner_project| owner_project.eq_ignore_ascii_case(repo))
}

fn http_client(timeout: Duration, allow_local_http: bool) -> Result<Client> {
    Client::builder()
        .redirect(reqwest::redirect::Policy::custom(move |attempt| {
            let url = attempt.url();
            let host = url.host_str();
            let github_https = url.scheme() == "https"
                && matches!(
                    host,
                    Some(
                        "github.com"
                            | "objects.githubusercontent.com"
                            | "release-assets.githubusercontent.com"
                            | "api.github.com"
                    )
                );
            let local_test =
                allow_local_http && url.scheme() == "http" && matches!(host, Some("127.0.0.1" | "localhost"));
            if attempt.previous().len() < 5 && (github_https || local_test) {
                attempt.follow()
            } else {
                attempt.stop()
            }
        }))
        .connect_timeout(Duration::from_secs(15))
        .timeout(timeout)
        .user_agent(format!("DukkanGames-Port-Launcher/{CURRENT_VERSION}"))
        .build()
        .context("Creating HTTP client for updater")
}

fn remove_file_with_retry(path: &Path) {
    for _ in 0..10 {
        match fs::remove_file(path) {
            Ok(()) => return,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return,
            Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied => {
                std::thread::sleep(Duration::from_millis(80));
            }
            Err(_) => return,
        }
    }
}

/// Remove any `.old` / `.new` launcher artifact left behind by a previous self-update.
pub fn cleanup_old_launcher() {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let old = append_suffix(&exe, ".old");
    if old.is_file() {
        remove_file_with_retry(&old);
    }
    let staged = append_suffix(&exe, ".new");
    if staged.is_file() {
        remove_file_with_retry(&staged);
    }
}

fn append_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut os = path.as_os_str().to_os_string();
    os.push(suffix);
    PathBuf::from(os)
}

fn extract_tag_from_release_url(repo: &str, final_url: &str) -> Option<String> {
    let prefix = format!("https://github.com/{repo}/releases/tag/");
    let lower_url = final_url.to_ascii_lowercase();
    let lower_prefix = prefix.to_ascii_lowercase();
    if !lower_url.starts_with(&lower_prefix) {
        return None;
    }
    let rest = final_url.get(prefix.len()..)?;
    let tag = rest.split(['/', '?', '#']).next()?.trim();
    if !tag.is_empty() && tag.bytes().all(|b| b.is_ascii_alphanumeric() || b".-+_".contains(&b)) {
        Some(tag.to_owned())
    } else {
        None
    }
}

fn check_via_web_redirect(repo: &str, current_version: &str, public_key: &[u8; 32]) -> Result<UpdateInfo> {
    let client = http_client(Duration::from_secs(20), false)?;
    let latest_web_url = format!("https://github.com/{repo}/releases/latest");
    let response = client
        .get(&latest_web_url)
        .send()
        .context("Resolving latest DukkanGames Port release tag")?;
    ensure!(
        response.status().is_success(),
        "GitHub releases page returned HTTP {}",
        response.status()
    );
    let final_url = response.url().as_str().to_owned();
    let tag_name = extract_tag_from_release_url(repo, &final_url)
        .context("Could not determine latest DukkanGames Port release tag from redirect")?;
    let latest_version = tag_name.trim().trim_start_matches(['v', 'V']).to_owned();
    let base_dl = format!("https://github.com/{repo}/releases/download/{tag_name}");
    let asset_url = format!("{base_dl}/{ASSET_NAME}");
    let checksums_url = format!("{base_dl}/{CHECKSUMS_NAME}");
    let checksums_sig_url = format!("{base_dl}/{CHECKSUMS_SIG_NAME}");

    let update_available = is_newer(current_version, &latest_version);
    let signed_digest = if update_available {
        Some(signed_checksum(
            &client,
            &checksums_url,
            &checksums_sig_url,
            repo,
            &tag_name,
            public_key,
        )?)
    } else {
        None
    };

    Ok(UpdateInfo {
        signed_digest,
        current_version: current_version.to_owned(),
        latest_version,
        update_available,
        release_name: format!("DukkanGames Port {tag_name}"),
        release_url: final_url,
        notes: String::new(),
        asset_url: Some(asset_url),
        asset_size: None,
        checksums_url: Some(checksums_url),
        checksums_sig_url: Some(checksums_sig_url),
        source: "GitHub".to_owned(),
        space_check: None,
    })
}

/// Only the configured DukkanGames Port fork repository can supply an update.
pub fn check() -> Result<UpdateInfo> {
    ensure!(!REPO.is_empty(), "This build has no DukkanGames Port update repository configured.");
    let url = format!("https://api.github.com/repos/{REPO}/releases/latest");
    match check_release_url(REPO, CURRENT_VERSION, &url, false, UPDATE_PUBLIC_KEY) {
        Ok(info) => Ok(info),
        Err(api_err) => {
            // Fall back to direct GitHub release tag redirect (avoids 60 req/hr CGNAT API rate limits)
            check_via_web_redirect(REPO, CURRENT_VERSION, UPDATE_PUBLIC_KEY).or(Err(api_err))
        }
    }
}

/// Checks for updates and populates `space_check` against the launcher's `base` directory.
pub fn check_for_base(base: &Path) -> Result<UpdateInfo> {
    let mut info = check()?;
    info.space_check = Some(check_space_for_update(
        base,
        info.asset_size,
        is_new_generation(&info.latest_version),
    ));
    Ok(info)
}

pub fn check_release_url(
    repo: &str,
    current_version: &str,
    latest_api_url: &str,
    allow_local_http: bool,
    public_key: &[u8; 32],
) -> Result<UpdateInfo> {
    let client = http_client(Duration::from_secs(20), allow_local_http)?;
    let response = client
        .get(latest_api_url)
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .send()
        .context("Checking GitHub for DukkanGames Port updates")?;
    ensure!(
        response.status().is_success(),
        "GitHub returned HTTP {}",
        response.status()
    );
    let mut body = String::new();
    response.take(2_097_153).read_to_string(&mut body)?;
    ensure!(body.len() <= 2_097_152, "Release metadata too large");
    let release: GitHubRelease =
        serde_json::from_str(&body).with_context(|| "Parsing GitHub release metadata")?;
    let latest_version = release
        .tag_name
        .trim()
        .trim_start_matches(['v', 'V'])
        .to_owned();
    let asset = release
        .assets
        .iter()
        .find(|a| a.name.eq_ignore_ascii_case(ASSET_NAME));
    let checksums = release
        .assets
        .iter()
        .find(|a| a.name.eq_ignore_ascii_case(CHECKSUMS_NAME));
    let checksums_sig = release
        .assets
        .iter()
        .find(|a| a.name.eq_ignore_ascii_case(CHECKSUMS_SIG_NAME));

    let update_available = is_newer(current_version, &latest_version);
    if update_available && !allow_local_http {
        for (file, entry) in [
            (ASSET_NAME, asset),
            (CHECKSUMS_NAME, checksums),
            (CHECKSUMS_SIG_NAME, checksums_sig),
        ] {
            ensure!(
                entry.is_some_and(|a| release_asset(repo, &release.tag_name, file, &a.browser_download_url)),
                "Missing or invalid DukkanGames Port release file {file}"
            );
        }
    }

    let signed_digest = if update_available {
        let sums = checksums.context("Missing SHA256SUMS.txt")?;
        let sig = checksums_sig.context("Missing SHA256SUMS.txt.sig")?;
        Some(signed_checksum(
            &client,
            &sums.browser_download_url,
            &sig.browser_download_url,
            repo,
            &release.tag_name,
            public_key,
        )?)
    } else {
        None
    };

    Ok(UpdateInfo {
        signed_digest,
        current_version: current_version.to_owned(),
        latest_version,
        update_available,
        release_name: release
            .name
            .filter(|n| !n.is_empty())
            .unwrap_or(release.tag_name),
        release_url: if !release
            .html_url
            .starts_with(&format!("https://github.com/{repo}/releases/"))
        {
            format!("https://github.com/{repo}/releases/latest")
        } else {
            release.html_url
        },
        notes: release.body.unwrap_or_default(),
        asset_url: asset.map(|a| a.browser_download_url.clone()),
        asset_size: asset.map(|a| a.size),
        checksums_url: checksums.map(|a| a.browser_download_url.clone()),
        checksums_sig_url: checksums_sig.map(|a| a.browser_download_url.clone()),
        source: "GitHub".to_owned(),
        space_check: None,
    })
}

fn emit_progress(app: &AppHandle, stage: &str, message: impl Into<String>, bytes: u64, total: Option<u64>) {
    let _ = app.emit(
        "update-progress",
        UpdateProgress {
            stage: stage.to_owned(),
            message: message.into(),
            bytes,
            total,
        },
    );
}

fn download_verified_zip(
    app: &AppHandle,
    client: &Client,
    info: &UpdateInfo,
    dir: &Path,
) -> Result<NamedTempFile> {
    let asset_url = info
        .asset_url
        .as_deref()
        .context("Release is missing dukkangames-port-win64.zip")?;

    let expected_hash = info
        .signed_digest
        .as_deref()
        .context("Missing verified Ed25519 digest")?;

    emit_progress(
        app,
        "downloading",
        format!("Downloading DukkanGames Port v{}…", info.latest_version),
        0,
        info.asset_size,
    );
    let mut response = client
        .get(asset_url)
        .send()
        .context("Downloading dukkangames-port-win64.zip")?;
    ensure!(
        response.status().is_success(),
        "Update download returned HTTP {}",
        response.status()
    );
    let total = response.content_length().or(info.asset_size);
    if let Some(len) = total {
        ensure!(len <= MAX_RELEASE_ZIP, "Update archive exceeds size limit");
    }

    let mut temp = NamedTempFile::new_in(dir)
        .or_else(|_| NamedTempFile::new())
        .context("Creating temporary download file")?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    let mut downloaded = 0u64;
    let mut last_emit = Instant::now();
    loop {
        let n = response
            .read(&mut buffer)
            .context("Reading update archive")?;
        if n == 0 {
            break;
        }
        downloaded += n as u64;
        ensure!(
            downloaded <= MAX_RELEASE_ZIP,
            "Update archive exceeded size limit"
        );
        hasher.update(&buffer[..n]);
        temp.write_all(&buffer[..n])
            .context("Writing update archive")?;
        if last_emit.elapsed() >= Duration::from_millis(100) {
            emit_progress(
                app,
                "downloading",
                format!("Downloading DukkanGames Port v{}…", info.latest_version),
                downloaded,
                total,
            );
            last_emit = Instant::now();
        }
    }
    temp.flush().context("Flushing update archive")?;
    temp.as_file_mut().seek(SeekFrom::Start(0))?;

    emit_progress(
        app,
        "verifying",
        "Verifying SHA-256 checksum…",
        downloaded,
        total,
    );
    let actual_hash = format!("{:x}", hasher.finalize());
    ensure!(
        actual_hash.eq_ignore_ascii_case(expected_hash),
        "SHA-256 mismatch for {ASSET_NAME}: expected {expected_hash}, got {actual_hash}"
    );

    Ok(temp)
}

fn update_shader_name(name: &str) -> bool {
    let Some(ext) = crate::pcsetup::shader_extension(name) else {
        return false;
    };
    !ext.is_empty()
        && ext.len() <= 12
        && ext
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        && !matches!(
            ext,
            "bak"
                | "tmp"
                | "old"
                | "new"
                | "exe"
                | "dll"
                | "bat"
                | "cmd"
                | "lnk"
                | "vbs"
                | "scr"
                | "com"
                | "msi"
                | "pif"
                | "reg"
                | "sh"
                | "py"
                | "js"
                | "ps1"
                | "hlsl"
        )
}

/// Returns true for user data, save, config, cache, mod, or runtime paths that an update
/// archive or file transaction must never overwrite, move, or delete.
pub fn is_protected_user_path(rel: &Path) -> bool {
    let mut parts = rel.components();
    let Some(Component::Normal(first)) = parts.next() else {
        return true;
    };
    let top = first.to_string_lossy().to_ascii_lowercase();
    let is_single = parts.next().is_none();
    if matches!(
        top.as_str(),
        "data"
            | "saves"
            | "save-backups"
            | "7952987a"
            | "cache"
            | "cache-v06"
            | "classic-backup"
            | "logs"
            | "mods"
            | "webview"
            | "dlss"
            | "dlss-int8"
            | "fsr"
            | "xess"
            | "mfg"
            | "streamline"
            | "d3d12"
    ) {
        return true;
    }
    is_single
        && matches!(
            top.as_str(),
            "launcher-config.json"
                | "shader-prep-receipt.json"
                | "config.json"
                | "activation-receipt.json"
                | "settings.ini"
                | "bindings.ini"
        )
}

fn ensure_unprotected_target(root: &Path, target: &Path) -> Result<()> {
    let rel = target.strip_prefix(root).unwrap_or(target);
    ensure!(
        !is_protected_user_path(rel),
        "Refusing to modify protected user data or save path: {}",
        target.display()
    );
    Ok(())
}

/// Relative path allowed to be extracted from a DukkanGames Port release archive.
/// Never touches `data/`, `saves/`, `cache/`, runtime DLL folders, `launcher-config.json`, or game files.
fn allowed_release_entry(raw: &str) -> Option<PathBuf> {
    let normalized = raw.replace('\\', "/");
    let trimmed = normalized.trim_start_matches("./");
    if trimmed.is_empty() || trimmed.ends_with('/') || trimmed.contains(':') {
        return None;
    }
    let path = Path::new(trimmed);
    let mut clean = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::Normal(part) if !part.to_string_lossy().ends_with([' ', '.']) => {
                clean.push(part)
            }
            _ => return None,
        }
    }
    if is_protected_user_path(&clean) {
        return None;
    }
    let mut iter = clean.components();
    let first = iter.next()?.as_os_str().to_str()?;
    let second = iter.next();
    match (first, second) {
        (
            "DukkanGamesEngine.exe" | "DukkanGamesPort.exe" | "LICENSE" | "README.md"
            | "CHANGELOG.md",
            None,
        ) => Some(clean),
        ("scripts" | "licenses", Some(_)) => Some(clean),
        ("shader-replace", Some(part)) => {
            let name = part.as_os_str().to_str()?;
            if name == "nvidia-od" {
                let nested = iter.next()?.as_os_str().to_str()?;
                if Path::new(crate::pcsetup::SHADOW_OD).file_name()? != nested {
                    return None;
                }
            } else if !update_shader_name(name) {
                return None;
            }
            iter.next().is_none().then_some(clean)
        }
        _ => None,
    }
}

fn linked_path(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return true;
        }
    }
    meta.is_symlink()
}

fn checked_metadata(path: &Path) -> Result<Option<fs::Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(m) => {
            ensure!(
                !linked_path(&m),
                "Refusing to replace a linked path: {}",
                path.display()
            );
            Ok(Some(m))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

#[cfg(windows)]
fn move_to_vacant(from: &Path, to: &Path) -> Result<()> {
    use windows::{Win32::Storage::FileSystem::MoveFileW, core::HSTRING};
    // SAFETY: both paths are owned nul-terminated UTF-16 buffers for the call duration.
    unsafe {
        MoveFileW(
            &HSTRING::from(from.as_os_str()),
            &HSTRING::from(to.as_os_str()),
        )
    }?;
    Ok(())
}

#[cfg(not(windows))]
fn move_to_vacant(from: &Path, to: &Path) -> Result<()> {
    fs::hard_link(from, to)?;
    fs::remove_file(from)?;
    Ok(())
}

fn stage_update_file(dest: &Path, bytes: &[u8]) -> Result<NamedTempFile> {
    let parent = dest.parent().context("Missing update directory")?;
    let mut file =
        NamedTempFile::new_in(parent).with_context(|| format!("Staging {}", dest.display()))?;
    file.write_all(bytes)
        .and_then(|()| file.flush())
        .and_then(|()| file.as_file().sync_all())
        .with_context(|| format!("Writing {}", dest.display()))?;
    Ok(file)
}

struct Change<'a> {
    dest: PathBuf,
    original: Option<PathBuf>,
    published: Option<&'a [u8]>,
}

impl Change<'_> {
    fn undo(&self) -> Result<()> {
        let restore = || -> Result<()> {
            if let Some(original) = &self.original {
                move_to_vacant(original, &self.dest)?;
            }
            Ok(())
        };
        let Some(expected) = self.published else {
            return restore();
        };
        let Some(meta) = checked_metadata(&self.dest)? else {
            return restore();
        };
        ensure!(
            meta.is_file(),
            "Installed file was replaced with a directory"
        );
        let parent = self.dest.parent().context("Missing update directory")?;
        let holding = tempfile::Builder::new()
            .prefix(".dukkan-undo-")
            .tempdir_in(parent)?;
        let path = holding.path().join("installed");
        move_to_vacant(&self.dest, &path)?;
        let result = (|| -> Result<()> {
            ensure!(
                checked_metadata(&path)?
                    .is_some_and(|m| m.is_file() && m.len() == expected.len() as u64),
                "Installed file changed during update"
            );
            let mut file = File::open(&path)?;
            let mut buf = [0u8; 16384];
            for part in expected.chunks(buf.len()) {
                file.read_exact(&mut buf[..part.len()])?;
                ensure!(
                    &buf[..part.len()] == part,
                    "Installed file changed during update"
                );
            }
            ensure!(
                file.read(&mut buf)? == 0,
                "Installed file grew during update"
            );
            restore()
        })();
        if let Err(error) = result {
            if let Err(back) = move_to_vacant(&path, &self.dest) {
                let _ = holding.keep();
                bail!(
                    "{error:#}. Could not put back {} ({back:#})",
                    path.display()
                );
            }
            return Err(error);
        }
        Ok(())
    }
}

fn retain_launcher(original: &Path, backups: &Path) -> Result<PathBuf> {
    let parent = original.parent().context("Missing launcher directory")?;
    let separate = if Some(parent) == backups.parent() {
        None
    } else {
        Some(
            tempfile::Builder::new()
                .prefix(".dukkan-restore-")
                .tempdir_in(parent)?,
        )
    };
    let folder = separate.as_ref().map_or(backups, |dir| dir.path());
    let recovery = folder.join("launcher.old");
    if move_to_vacant(original, &recovery).is_err() {
        let mut copy = NamedTempFile::new_in(folder)?;
        std::io::copy(&mut File::open(original)?, &mut copy)?;
        copy.as_file().sync_all()?;
        copy.persist_noclobber(&recovery)?;
    }
    if let Some(dir) = separate {
        let _ = dir.keep();
    }
    Ok(recovery)
}

struct Journal<'a> {
    root: PathBuf,
    backups: tempfile::TempDir,
    changed: Vec<Change<'a>>,
    created: Vec<PathBuf>,
}

impl<'a> Journal<'a> {
    fn ensure_parent(&mut self, root: &Path, rel: &Path) -> Result<()> {
        ensure!(
            !is_protected_user_path(rel),
            "Refusing to create directory inside protected user path: {}",
            rel.display()
        );
        let mut dir = root.to_owned();
        for part in rel.parent().context("Missing update path")?.components() {
            dir.push(part);
            if let Some(meta) = checked_metadata(&dir)? {
                ensure!(meta.is_dir(), "Not a directory: {}", dir.display());
            } else {
                fs::create_dir(&dir)?;
                self.created.push(dir.clone());
            }
        }
        Ok(())
    }

    fn save(&mut self, dest: &Path, running: bool) -> Result<Option<PathBuf>> {
        ensure_unprotected_target(&self.root, dest)?;
        let Some(meta) = checked_metadata(dest)? else {
            ensure!(!running, "Running launcher has been moved");
            return Ok(None);
        };
        ensure!(meta.is_file(), "Not a regular file: {}", dest.display());
        let backup = if running {
            let path = append_suffix(dest, ".old");
            ensure!(
                checked_metadata(&path)?.is_none(),
                "A launcher backup already exists at {}. Close all DukkanGames Port windows, wait for the old launcher to exit, then reopen DukkanGames Port and retry.",
                path.display()
            );
            path
        } else {
            self.backups.path().join(self.changed.len().to_string())
        };
        move_to_vacant(dest, &backup).with_context(|| format!("Backing up {}", dest.display()))?;
        Ok(Some(backup))
    }

    fn replace(
        &mut self,
        dest: &Path,
        staging: NamedTempFile,
        bytes: &'a [u8],
        running: bool,
    ) -> Result<()> {
        let original = self.save(dest, running)?;
        let installed = staging.persist_noclobber(dest);
        self.changed.push(Change {
            dest: dest.to_owned(),
            original,
            published: installed.is_ok().then_some(bytes),
        });
        installed.map_err(|e| anyhow!("Installing {}: {}", dest.display(), e.error))?;
        Ok(())
    }

    fn retire(&mut self, dest: &Path) -> Result<()> {
        if let Some(original) = self.save(dest, false)? {
            self.changed.push(Change {
                dest: dest.to_owned(),
                original: Some(original),
                published: None,
            });
        }
        Ok(())
    }

    fn restore(self, cause: anyhow::Error) -> anyhow::Error {
        let mut failures = Vec::new();
        for change in self.changed.into_iter().rev() {
            if let Err(error) = change.undo() {
                let dest = &change.dest;
                let original = match &change.original {
                    Some(path) if *path == append_suffix(dest, ".old") => {
                        match retain_launcher(path, self.backups.path()) {
                            Ok(retained) => retained.display().to_string(),
                            Err(err) => format!(
                                "Could not protect {} from startup cleanup ({err:#}). Copy it before reopening {}",
                                path.display(),
                                dest.display()
                            ),
                        }
                    }
                    Some(path) => path.display().to_string(),
                    None => "new file".to_owned(),
                };
                failures.push(format!("{original} -> {}: {error:#}", dest.display()));
            }
        }
        for dir in self.created.into_iter().rev() {
            let _ = fs::remove_dir(dir);
        }
        if failures.is_empty() {
            return cause;
        }
        anyhow!(
            "{cause:#}. Could not restore all files: {}. Backups retained in {}",
            failures.join(", "),
            self.backups.keep().display()
        )
    }

    fn retire_shaders(
        &mut self,
        root: &Path,
        incoming: &std::collections::HashSet<PathBuf>,
    ) -> Result<()> {
        let existing = root.join("shader-replace");
        if incoming.is_empty() || checked_metadata(&existing)?.is_none() {
            return Ok(());
        }
        let mut obsolete = Vec::new();
        for file in fs::read_dir(&existing)? {
            let file = file?;
            let rel = PathBuf::from(file.file_name());
            let name = rel.to_string_lossy().to_ascii_lowercase();
            if !incoming.contains(Path::new(&name))
                && crate::pcsetup::release_shader_name(&name)
                && (crate::pcsetup::SHIPPED_SHADERS
                    .binary_search(&name.as_str())
                    .is_ok()
                    || name
                        .rsplit_once('.')
                        .is_some_and(|(stem, _)| RETIRED.contains(&stem)))
            {
                obsolete.push(file.path());
            }
        }
        let od = PathBuf::from(crate::pcsetup::SHADOW_OD);
        if !incoming.contains(&od) && existing.join(&od).is_file() {
            obsolete.push(existing.join(&od));
        }
        for path in obsolete {
            self.retire(&path)?;
        }
        Ok(())
    }
}

struct ExtractedArchive {
    entries: Vec<(PathBuf, Vec<u8>)>,
    launcher: Vec<u8>,
    new_shader_files: std::collections::HashSet<PathBuf>,
}

fn read_release_archive(archive_file: File) -> Result<ExtractedArchive> {
    let mut archive = ZipArchive::new(archive_file).context("Opening downloaded ZIP archive")?;
    let mut entries: Vec<(PathBuf, Vec<u8>)> = Vec::new();
    let mut remaining = 512 * 1024 * 1024u64;
    let mut launcher_bytes: Option<Vec<u8>> = None;
    let mut installed_engine_exe = false;

    for i in 0..archive.len() {
        let mut member = archive.by_index(i).context("Reading ZIP entry")?;
        if member.is_dir() {
            continue;
        }
        let Some(rel) = allowed_release_entry(member.name()) else {
            continue;
        };
        ensure!(
            member.size() <= MAX_RELEASE_MEMBER.min(remaining),
            "Archive member {} exceeds size limit",
            rel.display()
        );
        let mut bytes = Vec::with_capacity(member.size().min(MAX_RELEASE_MEMBER) as usize);
        member
            .by_ref()
            .take(MAX_RELEASE_MEMBER + 1)
            .read_to_end(&mut bytes)
            .with_context(|| format!("Extracting {}", rel.display()))?;
        ensure!(
            bytes.len() as u64 <= MAX_RELEASE_MEMBER,
            "Archive member {} exceeded size limit",
            rel.display()
        );
        remaining = remaining
            .checked_sub(bytes.len() as u64)
            .context("DukkanGames Port archive exceeds the unpacked size limit")?;
        if rel == Path::new("DukkanGamesPort.exe") {
            ensure!(launcher_bytes.is_none(), "Duplicate DukkanGames Port launcher");
            launcher_bytes = Some(bytes);
        } else {
            if rel == Path::new("DukkanGamesEngine.exe") {
                ensure!(!installed_engine_exe && !bytes.is_empty(), "Invalid DukkanGames Port core");
                installed_engine_exe = true;
            }
            entries.push((rel, bytes));
        }
    }

    let launcher = launcher_bytes
        .filter(|bytes| !bytes.is_empty())
        .context("DukkanGames Port release is missing the launcher")?;
    ensure!(installed_engine_exe, "DukkanGames Port release is missing the core");

    entries.sort_by_key(|(rel, _)| if rel == Path::new("DukkanGamesEngine.exe") { 0 } else { 1 });

    let mut new_shader_files = std::collections::HashSet::new();
    for (rel, _) in &entries {
        if let Ok(inner) = rel.strip_prefix("shader-replace") {
            let norm = PathBuf::from(inner.to_string_lossy().replace('\\', "/").to_ascii_lowercase());
            new_shader_files.insert(norm);
        }
    }

    Ok(ExtractedArchive {
        entries,
        launcher,
        new_shader_files,
    })
}

fn apply_transactional_update(
    extracted: &ExtractedArchive,
    install_dir: &Path,
    current_exe: Option<&Path>,
    after_replace: impl FnOnce(Option<&Path>) -> Result<()>,
) -> Result<()> {
    let mut journal = Journal {
        root: install_dir.to_owned(),
        backups: tempfile::Builder::new()
            .prefix(".dukkan-restore-")
            .tempdir_in(install_dir)?,
        changed: Vec::new(),
        created: Vec::new(),
    };
    let result = (|| -> Result<()> {
        let mut staged = Vec::with_capacity(extracted.entries.len());
        for (rel, bytes) in &extracted.entries {
            journal.ensure_parent(install_dir, rel)?;
            let dest = install_dir.join(rel);
            staged.push((stage_update_file(&dest, bytes)?, dest, bytes.as_slice()));
        }
        let canonical = install_dir.join("DukkanGamesPort.exe");
        let mut launchers = Vec::new();
        let mut target = current_exe;
        if let Some(current) = current_exe {
            if canonical != current
                && fs::canonicalize(&canonical).ok() != Some(fs::canonicalize(current)?)
            {
                launchers.push((
                    stage_update_file(&canonical, &extracted.launcher)?,
                    canonical.as_path(),
                    extracted.launcher.as_slice(),
                    false,
                ));
            }
            launchers.push((
                stage_update_file(current, &extracted.launcher)?,
                current,
                extracted.launcher.as_slice(),
                true,
            ));
            target = Some(canonical.as_path());
        }
        for (file, dest, bytes) in staged {
            journal.replace(&dest, file, bytes, false)?;
        }
        journal.retire_shaders(install_dir, &extracted.new_shader_files)?;
        for (file, dest, bytes, running) in launchers {
            journal.replace(dest, file, bytes, running)?;
        }
        after_replace(target)?;
        Ok(())
    })();
    if let Err(error) = result {
        return Err(journal.restore(error));
    }
    Ok(())
}

#[cfg(test)]
fn apply_archive(archive_file: File, install_dir: &Path) -> Result<Vec<u8>> {
    let extracted = read_release_archive(archive_file)?;
    apply_transactional_update(&extracted, install_dir, None, |_| Ok(()))?;
    Ok(extracted.launcher)
}

fn collect_save_backup_candidates(install_dir: &Path, extra_data_dirs: &[PathBuf]) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = extra_data_dirs.to_vec();
    if let Ok(Some(cfg)) = crate::config::Config::read_saved(install_dir) {
        if !cfg.paths.data_dir.as_os_str().is_empty() {
            dirs.push(cfg.paths.data_dir);
        }
        if !cfg.paths.game_dir.as_os_str().is_empty() {
            dirs.push(cfg.paths.game_dir.join("data"));
        }
    }
    dirs.push(install_dir.join("data"));
    if let Some(parent) = install_dir.parent() {
        dirs.push(parent.join("Game Files").join("data"));
    }
    if let Some(app_data) = std::env::var_os("APPDATA").map(PathBuf::from) {
        dirs.push(app_data.join("com.dukkangames.port").join("data"));
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) {
        dirs.push(local.join("DukkanGames").join("Port").join("data"));
        dirs.push(local.join("com.dukkangames.port").join("data"));
    }
    dirs
}

fn capture_classic_backup(base: &Path, confirmed_upgrade: bool) -> std::result::Result<(), String> {
    use sha2::Digest as _;

    fn copy_and_hash(
        src: &Path,
        dst: &Path,
        rel_path: &str,
        files: &mut Vec<serde_json::Value>,
    ) -> std::result::Result<(), String> {
        if let Some(parent) = dst.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("Failed to create {}: {e}", parent.display()))?;
        }
        let data = fs::read(src)
            .map_err(|e| format!("Failed to read {}: {e}", src.display()))?;
        let bytes = data.len() as u64;
        let digest = sha2::Sha256::digest(&data);
        let mut sha256 = String::with_capacity(64);
        for b in digest {
            use std::fmt::Write as _;
            let _ = write!(sha256, "{b:02x}");
        }
        fs::write(dst, &data)
            .map_err(|e| format!("Failed to write {}: {e}", dst.display()))?;
        files.push(serde_json::json!({
            "relPath": rel_path,
            "sha256": sha256,
            "bytes": bytes,
        }));
        Ok(())
    }

    fn copy_dir_recursive(
        src_dir: &Path,
        dst_dir: &Path,
        rel_prefix: &str,
        files: &mut Vec<serde_json::Value>,
    ) -> std::result::Result<(), String> {
        let entries = fs::read_dir(src_dir)
            .map_err(|e| format!("Failed to read directory {}: {e}", src_dir.display()))?;
        let mut paths = Vec::new();
        for entry in entries {
            let entry = entry
                .map_err(|e| format!("Failed to read entry in {}: {e}", src_dir.display()))?;
            paths.push(entry.path());
        }
        paths.sort();
        for path in paths {
            let name = path
                .file_name()
                .ok_or_else(|| format!("Invalid path in {}", src_dir.display()))?
                .to_string_lossy();
            let rel_path = format!("{rel_prefix}/{name}");
            let dst = dst_dir.join(name.as_ref());
            if path.is_dir() {
                copy_dir_recursive(&path, &dst, &rel_path, files)?;
            } else if path.is_file() {
                copy_and_hash(&path, &dst, &rel_path, files)?;
            }
        }
        Ok(())
    }

    let backup_dir = base.join("classic-backup");
    let manifest_path = backup_dir.join("manifest.json");
    if manifest_path.exists() {
        return Ok(());
    }
    fs::create_dir_all(&backup_dir)
        .map_err(|e| format!("Failed to create {}: {e}", backup_dir.display()))?;

    let mut files = Vec::new();
    for name in [
        "DukkanGamesEngine.exe",
        "DukkanGamesPort.exe",
        "shader-prep-receipt.json",
        "launcher-config.json",
    ] {
        let src = base.join(name);
        if src.is_file() {
            copy_and_hash(&src, &backup_dir.join(name), name, &mut files)?;
        }
    }

    let shader_src = base.join("shader-replace");
    if shader_src.is_dir() {
        copy_dir_recursive(
            &shader_src,
            &backup_dir.join("shader-replace"),
            "shader-replace",
            &mut files,
        )?;
    }

    let manifest = serde_json::json!({
        "classicVersion": "0.7.5-dukkangames.5",
        "classicTag": "v0.7.5-dukkangames.5",
        "classicExeCaptured": true,
        "confirmedUpgrade": confirmed_upgrade,
        "files": files,
    });
    let bytes = serde_json::to_vec_pretty(&manifest)
        .map_err(|e| format!("Failed to serialize classic backup manifest: {e}"))?;
    fs::write(&manifest_path, bytes)
        .map_err(|e| format!("Failed to write {}: {e}", manifest_path.display()))?;
    Ok(())
}

/// Download, Ed25519 + SHA-256 verify, back up player saves, extract, self-replace, and relaunch.
pub fn install_and_restart_with_data_dirs(
    app: &AppHandle,
    core_exe: &Path,
    extra_data_dirs: &[PathBuf],
    confirmed_upgrade: Option<bool>,
) -> Result<UpdateInfo> {
    let current_exe = std::env::current_exe().context("Locating current launcher executable")?;
    let install_dir = current_exe
        .parent()
        .context("Missing DukkanGames Port install directory")?;
    let info = check_for_base(install_dir)?;
    if !info.update_available {
        bail!("DukkanGames Port v{} is already up to date", info.current_version);
    }
    if let Some(space) = &info.space_check
        && !space.ok
    {
        const GIB_F: f64 = (1024u64 * 1024 * 1024) as f64;
        let details: Vec<String> = space
            .drives
            .iter()
            .filter(|d| d.shortfall_bytes > 0)
            .map(|d| {
                let free_gb = d.free_bytes.unwrap_or(0) as f64 / GIB_F;
                let req_gb = d.required_bytes as f64 / GIB_F;
                let short_gb = d.shortfall_bytes as f64 / GIB_F;
                format!(
                    "{} ({free_gb:.2} GB free, {req_gb:.2} GB required, {short_gb:.2} GB short)",
                    d.drive
                )
            })
            .collect();
        bail!(
            "Not enough free disk space to update to v{}: {}",
            info.latest_version,
            details.join("; ")
        );
    }
    let local_core = install_dir.join("DukkanGamesEngine.exe");
    ensure!(
        current_exe
            .file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case("DukkanGamesPort.exe"))
            && local_core.is_file()
            && (core_exe.as_os_str().is_empty()
                || (core_exe.canonicalize().ok() == local_core.canonicalize().ok()
                    && local_core.exists())),
        "Keep DukkanGamesPort.exe beside DukkanGamesEngine.exe before updating."
    );

    let client = http_client(Duration::from_secs(1800), false)?;
    let temp = download_verified_zip(app, &client, &info, install_dir)?;

    emit_progress(
        app,
        "backing_up_saves",
        "Backing up your game saves before updating…",
        0,
        None,
    );
    let save_candidates = collect_save_backup_candidates(install_dir, extra_data_dirs);
    for dir in &save_candidates {
        if crate::pcsetup::has_saved_game_data(dir) {
            let _ = crate::pcsetup::sync_saves_to_vault(dir);
        }
    }
    crate::pcsetup::backup_saves_before_update(&info.latest_version, &save_candidates)
        .context("Backing up your game saves before updating DukkanGames Port")?;
    if is_new_generation(&info.latest_version) {
        capture_classic_backup(install_dir, confirmed_upgrade.unwrap_or(false))
            .map_err(|e| anyhow::anyhow!(e))?;
        if let Some(appdata_data_dir) = crate::pcsetup::persistent_appdata_data_dir() {
            let portable_data = install_dir.join("data");
            let portable_saves = portable_data.join("7952987A").join("saves");
            if portable_data != appdata_data_dir
                && crate::pcsetup::has_saved_game_data(&portable_data)
                && portable_saves.is_dir()
            {
                let _ = crate::pcsetup::auto_recover_saves_from_vault_with(
                    &appdata_data_dir,
                    &portable_saves,
                );
            }
        }
    }

    emit_progress(
        app,
        "installing",
        format!("Installing DukkanGames Port v{}…", info.latest_version),
        0,
        None,
    );
    let archive_file = temp
        .reopen()
        .context("Reopening downloaded update archive")?;
    let extracted = read_release_archive(archive_file)?;
    drop(temp);
    apply_transactional_update(&extracted, install_dir, Some(&current_exe), |target| {
        emit_progress(
            app,
            "restarting",
            format!("Updated to v{} — restarting DukkanGames Port…", info.latest_version),
            0,
            None,
        );
        let launch_target = target.unwrap_or(&current_exe);
        process::command(launch_target)
            .args(["--wait-ms", "350"])
            .spawn()
            .with_context(|| format!("Relaunching {}", launch_target.display()))?;
        Ok(())
    })?;
    app.exit(0);
    Ok(info)
}

const DEFAULT_GAME_MANIFEST_URL: &str = "https://cdn.dukkangames.com/data/data-manifest.json";

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LocalGameMeta {
    #[serde(default)]
    data_version: String,
    #[serde(default)]
    roots_hash: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RemoteGameManifestSummary {
    #[serde(default)]
    data_version: String,
    #[serde(default)]
    roots_hash: String,
    #[serde(default)]
    min_client_version: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GameUpdateStatus {
    pub update_available: bool,
    pub installed_version: Option<String>,
    pub latest_version: String,
    pub setup_exe_found: bool,
}

pub fn find_setup_executable(game_dir: &Path) -> Option<PathBuf> {
    let local_app = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .map(|p| p.join("DukkanGames").join("Setup").join("DukkanGamesLauncher.exe"));
    let downloads = std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .map(|p| p.join("Downloads").join("DukkanGamesLauncher.exe"));
    let beside_game = game_dir.parent().map(|p| p.join("DukkanGamesLauncher.exe"));
    let beside_port = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().and_then(Path::parent).map(|d| d.join("DukkanGamesLauncher.exe")));

    [beside_port, beside_game, local_app, downloads]
        .into_iter()
        .flatten()
        .find(|p| p.is_file())
}

pub fn compare_game_meta(
    installed_version: Option<&str>,
    installed_roots_hash: Option<&str>,
    latest_version: &str,
    latest_roots_hash: &str,
) -> bool {
    let ver = installed_version.map(str::trim).filter(|s| !s.is_empty());
    let Some(cur_ver) = ver else {
        return false;
    };
    if !latest_version.trim().is_empty() && cur_ver != latest_version.trim() {
        return true;
    }
    let cur_hash = installed_roots_hash.map(str::trim).filter(|s| !s.is_empty());
    let lat_hash = latest_roots_hash.trim();
    matches!((cur_hash, lat_hash.is_empty()), (Some(h), false) if !h.eq_ignore_ascii_case(lat_hash))
}

pub fn check_game_update(game_dir: &Path) -> Result<GameUpdateStatus> {
    let meta_path = game_dir.join(".dukkan-game-meta.json");
    let local_meta: Option<LocalGameMeta> = fs::read(&meta_path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok());

    let client = Client::builder()
        .https_only(true)
        .connect_timeout(Duration::from_secs(6))
        .timeout(Duration::from_secs(10))
        .user_agent(format!("DukkanGames-Port/{CURRENT_VERSION}"))
        .build()
        .context("Creating HTTP client for game manifest check")?;
    let resp = client
        .get(DEFAULT_GAME_MANIFEST_URL)
        .send()
        .context("Checking DukkanGames data manifest")?
        .error_for_status()
        .context("Game manifest endpoint returned error")?;
    let mut raw = String::new();
    resp.take(4 * 1024 * 1024)
        .read_to_string(&mut raw)
        .context("Reading game manifest header")?;
    let remote: RemoteGameManifestSummary =
        serde_json::from_str(&raw).context("Parsing remote game manifest")?;

    let installed_version = local_meta
        .as_ref()
        .map(|m| m.data_version.trim().to_owned())
        .filter(|s| !s.is_empty());
    let installed_roots_hash = local_meta
        .as_ref()
        .map(|m| m.roots_hash.trim().to_owned())
        .filter(|s| !s.is_empty());
    let update_available = compare_game_meta(
        installed_version.as_deref(),
        installed_roots_hash.as_deref(),
        &remote.data_version,
        &remote.roots_hash,
    );
    let _ = remote.min_client_version;

    Ok(GameUpdateStatus {
        update_available,
        installed_version,
        latest_version: remote.data_version,
        setup_exe_found: find_setup_executable(game_dir).is_some(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::rand::SystemRandom;
    use ring::signature::{Ed25519KeyPair, KeyPair};
    use std::net::TcpListener;
    use std::thread;
    use zip::write::SimpleFileOptions;

    #[test]
    fn semver_ordering_handles_dukkan_tags_and_prereleases() {
        assert!(is_newer("0.1.1", "0.1.1-dukkan.1"));
        assert!(is_newer("0.1.1-dukkan.1", "0.1.1-dukkan.2"));
        assert!(is_newer("0.1.1-dukkan.2", "0.1.1-dukkan.10"));
        assert!(is_newer("0.1.1-dukkan.10", "0.1.2-dukkan.1"));
        assert!(is_newer("0.1.1", "0.2.0"));
        assert!(is_newer("0.1.1", "v0.2.0"));
        assert!(is_newer("0.1.1-dukkan.9", "0.2.0-dukkangames.1"));
        assert!(is_newer("0.2.0-dukkangames.1", "0.2.0-dukkangames.2"));
        assert!(is_newer("0.2.0-dukkangames.2", "0.2.0-dukkangames.10"));
        assert!(!is_newer("0.2.0-dukkangames.2", "0.2.0-dukkangames.1"));
        assert!(!is_newer("0.2.0-dukkangames.1", "0.1.1-dukkan.9"));
        assert!(is_newer("0.2.0-beta.1", "0.2.0"));
        assert!(!is_newer("0.1.1-dukkan.2", "0.1.1-dukkan.2"));
        assert!(!is_newer("0.1.1-dukkan.2", "0.1.1-dukkan.1"));
        assert!(!is_newer("0.2.0", "0.1.9"));
        assert!(!is_newer("0.2.0", "0.2.0-rc.1"));
        assert!(!is_newer("0.2.0", "not-a-version"));
    }

    #[test]
    fn parses_sha256sums_lines() {
        let hash = "6d8e088e9e26c112fccf49f4655b974637f537947412da59fe8942ec71a720ae";
        let text = format!("# release sums\n{hash}  dukkangames-port-win64.zip\n");
        assert_eq!(parse_checksum(&text, ASSET_NAME).as_deref(), Some(hash));
        let star = format!("{} *dist/dukkangames-port-win64.zip\n", hash.to_uppercase());
        assert_eq!(parse_checksum(&star, ASSET_NAME).as_deref(), Some(hash));
        assert_eq!(parse_checksum("badhash  dukkangames-port-win64.zip", ASSET_NAME), None);
    }

    #[test]
    fn ed25519_verification_handles_valid_signature_and_rejects_tampering() {
        let rng = SystemRandom::new();
        let pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng).unwrap();
        let key = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap();
        let pub_arr: [u8; 32] = key.public_key().as_ref().try_into().unwrap();
        let hash = "6d8e088e9e26c112fccf49f4655b974637f537947412da59fe8942ec71a720ae";
        let sums = format!(
            "# DukkanGames Port Lhbsh12/dukkangames-port v0.2.0-dukkangames.1\n{hash}  dukkangames-port-win64.zip\n"
        );
        let sig = key.sign(sums.as_bytes());
        let sig_hex: String = sig.as_ref().iter().map(|b| format!("{b:02x}")).collect();

        assert_eq!(
            verified_digest_with_key(
                sums.as_bytes(),
                &sig_hex,
                "Lhbsh12/dukkangames-port",
                "v0.2.0-dukkangames.1",
                &pub_arr
            )
            .unwrap(),
            hash
        );

        assert_eq!(
            verified_digest_with_key(
                sums.as_bytes(),
                &sig_hex,
                "lhbsh12/dukkangames-port",
                "v0.2.0-dukkangames.1",
                &pub_arr
            )
            .unwrap(),
            hash
        );

        // CRLF line endings remain valid when signed verbatim
        let crlf_sums = sums.replace('\n', "\r\n");
        let crlf_sig: String = key
            .sign(crlf_sums.as_bytes())
            .as_ref()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        assert_eq!(
            verified_digest_with_key(
                crlf_sums.as_bytes(),
                &crlf_sig,
                "Lhbsh12/dukkangames-port",
                "v0.2.0-dukkangames.1",
                &pub_arr
            )
            .unwrap(),
            hash
        );

        // Wrong repo or tag must fail
        assert!(
            verified_digest_with_key(sums.as_bytes(), &sig_hex, "other/repo", "v0.2.0-dukkangames.1", &pub_arr).is_err()
        );
        assert!(
            verified_digest_with_key(sums.as_bytes(), &sig_hex, "Lhbsh12/dukkangames-port", "v0.2.0-dukkangames.2", &pub_arr)
                .is_err()
        );
        // Tampered manifest or embedded wrong key must fail
        let tampered = sums.replace(hash, &"0".repeat(64));
        assert!(
            verified_digest_with_key(
                tampered.as_bytes(),
                &sig_hex,
                "Lhbsh12/dukkangames-port",
                "v0.2.0-dukkangames.1",
                &pub_arr
            )
            .is_err()
        );
        assert!(verified_digest_ed25519(sums.as_bytes(), &sig_hex, "Lhbsh12/dukkangames-port", "v0.2.0-dukkangames.1").is_err());

        // Real signed vector produced offline with the Dukkan Port Ed25519 release signing key
        let embedded_sums = format!(
            "# Dukkan Port Lhbsh12/dukkan-port v99.0.0-dukkan.1\n{}  dukkan-port-win64.zip\n",
            "a".repeat(64)
        );
        let embedded_sig = "c78340cdf1f0fa4a9d3b0cf0e6b69f9fce9b902b5d096bddf669f5bf05104159c4e3cbd72642e52c4864c90ed8d16a457f58b3441f98680af4c7f57af26e5100";
        assert_eq!(
            verified_digest_ed25519(
                embedded_sums.as_bytes(),
                embedded_sig,
                "Lhbsh12/dukkan-port",
                "v99.0.0-dukkan.1"
            )
            .unwrap(),
            "a".repeat(64)
        );
    }

    #[test]
    fn loopback_update_feed_check_verifies_ed25519_release_and_blocks_tampered_sig() {
        let rng = SystemRandom::new();
        let pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng).unwrap();
        let key = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap();
        let pub_arr: [u8; 32] = key.public_key().as_ref().try_into().unwrap();
        let hash = "6d8e088e9e26c112fccf49f4655b974637f537947412da59fe8942ec71a720ae";
        let sums = format!(
            "# DukkanGames Port Lhbsh12/dukkangames-port v0.2.0-dukkangames.2\n{hash}  dukkangames-port-win64.zip\n"
        );
        let sig_hex: String = key
            .sign(sums.as_bytes())
            .as_ref()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let base = format!("http://{addr}");
        let release_json = serde_json::json!({
            "tag_name": "v0.2.0-dukkangames.2",
            "name": "DukkanGames Port v0.2.0-dukkangames.2",
            "html_url": "https://github.com/Lhbsh12/dukkangames-port/releases/tag/v0.2.0-dukkangames.2",
            "assets": [
                { "name": "dukkangames-port-win64.zip", "browser_download_url": format!("{base}/win64.zip"), "size": 1234 },
                { "name": "SHA256SUMS.txt", "browser_download_url": format!("{base}/SHA256SUMS.txt"), "size": sums.len() },
                { "name": "SHA256SUMS.txt.sig", "browser_download_url": format!("{base}/SHA256SUMS.txt.sig"), "size": 129 }
            ]
        })
        .to_string();

        let handle = thread::spawn(move || {
            for _ in 0..3 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut buf = [0u8; 2048];
                let n = stream.read(&mut buf).unwrap();
                let req = String::from_utf8_lossy(&buf[..n]);
                let (ctype, body) = if req.starts_with("GET /latest ") {
                    ("application/json", release_json.as_str())
                } else if req.starts_with("GET /SHA256SUMS.txt ") {
                    ("text/plain", sums.as_str())
                } else {
                    ("text/plain", sig_hex.as_str())
                };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                stream.write_all(resp.as_bytes()).unwrap();
            }
        });

        let info = check_release_url(
            "Lhbsh12/dukkangames-port",
            "0.2.0-dukkangames.1",
            &format!("{base}/latest"),
            true,
            &pub_arr,
        )
        .unwrap();
        assert!(info.update_available);
        assert_eq!(info.latest_version, "0.2.0-dukkangames.2");
        assert_eq!(info.signed_digest.as_deref(), Some(hash));
        handle.join().unwrap();
    }

    #[test]
    fn archive_extraction_updates_release_files_and_preserves_user_data() {
        let dir = tempfile::tempdir().unwrap();
        let data_dir = dir.path().join("data");
        fs::create_dir_all(&data_dir).unwrap();
        let save_file = data_dir.join("settings.ini");
        fs::write(&save_file, b"heat_haze=off\n").unwrap();

        let zip_path = dir.path().join("release.zip");
        {
            let f = File::create(&zip_path).unwrap();
            let mut zw = zip::ZipWriter::new(f);
            let opts = SimpleFileOptions::default();
            zw.start_file("DukkanGamesEngine.exe", opts).unwrap();
            zw.write_all(b"NEW-DUKKAN-ENGINE").unwrap();
            zw.start_file("DukkanGamesPort.exe", opts).unwrap();
            zw.write_all(b"NEW-LAUNCHER").unwrap();
            zw.start_file("shader-replace/0123456789abcdef.pixel.dxil", opts)
                .unwrap();
            zw.write_all(b"SHADER").unwrap();
            zw.start_file("../escape.txt", opts).unwrap();
            zw.write_all(b"NOPE").unwrap();
            zw.start_file("data/settings.ini", opts).unwrap();
            zw.write_all(b"OVERWRITE").unwrap();
            zw.finish().unwrap();
        }

        let launcher = apply_archive(File::open(&zip_path).unwrap(), dir.path()).unwrap();
        assert_eq!(launcher.as_slice(), b"NEW-LAUNCHER");
        assert_eq!(fs::read(dir.path().join("DukkanGamesEngine.exe")).unwrap(), b"NEW-DUKKAN-ENGINE");
        assert_eq!(
            fs::read(dir.path().join("shader-replace/0123456789abcdef.pixel.dxil")).unwrap(),
            b"SHADER"
        );
        assert_eq!(fs::read(&save_file).unwrap(), b"heat_haze=off\n");
        assert!(!dir.path().parent().unwrap().join("escape.txt").exists());
    }

    #[test]
    fn pinned_release_requires_dukkan_repository_tag_and_asset() {
        assert_eq!(REPO, "Lhbsh12/dukkangames-port");
        let url = "https://github.com/Lhbsh12/dukkangames-port/releases/download/v0.2.0-dukkangames.1/dukkangames-port-win64.zip";
        assert!(release_asset("Lhbsh12/dukkangames-port", "v0.2.0-dukkangames.1", ASSET_NAME, url));
        assert!(!release_asset("example-org/upstream-port", "v0.2.0-dukkangames.1", ASSET_NAME, url));
        assert!(!release_asset("Lhbsh12/dukkangames-port", "v0.2.0-dukkangames.2", ASSET_NAME, url));
        assert!(!release_asset("Lhbsh12/dukkangames-port", "v0.2.0-dukkangames.1", CHECKSUMS_NAME, url));
        assert!(allowed_release_entry("vodka.exe").is_none());
        assert!(allowed_release_entry("larp.exe").is_none());
        assert!(allowed_release_entry("scripts/.. /settings.ini").is_none());
        assert!(allowed_release_entry("scripts/asset:stream").is_none());
        assert_eq!(
            allowed_release_entry("shader-replace/nvidia-od/191ecaed66eea3b1.compute.dxil"),
            Some(PathBuf::from("shader-replace/nvidia-od/191ecaed66eea3b1.compute.dxil"))
        );
        assert!(allowed_release_entry("shader-replace/nvidia-od/other.compute.dxil").is_none());
        assert!(allowed_release_entry("shader-replace/0123456789abcdef.compute.ps1").is_none());
        assert!(allowed_release_entry("shader-replace/0123456789abcdef.compute.meta::$DATA").is_none());
        assert_eq!(
            allowed_release_entry("shader-replace/0123456789abcdef.compute.cbvs"),
            Some(PathBuf::from("shader-replace/0123456789abcdef.compute.cbvs"))
        );
        assert_eq!(
            extract_tag_from_release_url(
                "Lhbsh12/dukkangames-port",
                "https://github.com/Lhbsh12/dukkangames-port/releases/tag/v0.2.0-dukkangames.4"
            )
            .as_deref(),
            Some("v0.2.0-dukkangames.4")
        );
        assert_eq!(
            extract_tag_from_release_url(
                "Lhbsh12/dukkangames-port",
                "https://github.com/Lhbsh12/dukkangames-port/releases/tag/v0.2.0_dukkangames.5"
            )
            .as_deref(),
            Some("v0.2.0_dukkangames.5")
        );
        assert!(release_asset(
            "Lhbsh12/dukkangames-port",
            "v0.2.0_dukkangames.5",
            ASSET_NAME,
            "https://github.com/Lhbsh12/dukkangames-port/releases/download/v0.2.0_dukkangames.5/dukkangames-port-win64.zip"
        ));
        assert_eq!(
            extract_tag_from_release_url(
                "Lhbsh12/dukkangames-port",
                "https://github.com/other/repo/releases/tag/v1.0.0"
            ),
            None
        );
        assert_eq!(
            extract_tag_from_release_url("Lhbsh12/dukkangames-port", "https://github.com/Lhbsh12/دكّان"),
            None
        );
        assert!(is_newer("0.1.1-dukkan.8", "0.1.1-dukkan.9"));
        assert!(is_newer("0.1.1-dukkan.9", "0.2.0-dukkangames.1"));
        assert!(is_newer("0.1.1_dukkan.4", "0.1.1-dukkan.5"));
        assert!(is_newer("1.0.0-beta.2", "1.0.0-beta.10"));
        assert!(!compare_game_meta(None, None, "2026.12.14", "abc"));
        assert!(!compare_game_meta(Some("2026.12.14"), Some("abc"), "2026.12.14", "ABC"));
        assert!(compare_game_meta(Some("2026.12.13"), Some("abc"), "2026.12.14", "abc"));
        assert!(compare_game_meta(Some("2026.12.14"), Some("abc"), "2026.12.14", "def"));
    }

    #[test]
    fn transactional_update_prunes_retired_shaders_and_rolls_back_on_failure() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let current = root.join("DukkanGamesPort.exe");
        let core = root.join("DukkanGamesEngine.exe");
        let shader_dir = root.join("shader-replace");
        fs::create_dir_all(&shader_dir).unwrap();
        let retired = format!("{}.dxil", RETIRED[0]);
        fs::write(&current, b"old-launcher").unwrap();
        fs::write(&core, b"old-core").unwrap();
        fs::write(shader_dir.join(&retired), b"retired-bytes").unwrap();
        let keep = "0123456789abcdef.pixel.dxil";

        let make_zip = || {
            let p = dir.path().join("u.zip");
            let f = File::create(&p).unwrap();
            let mut zw = zip::ZipWriter::new(f);
            let opts = SimpleFileOptions::default();
            for (name, data) in [
                ("DukkanGamesPort.exe", b"new-launcher".as_slice()),
                ("DukkanGamesEngine.exe", b"new-core".as_slice()),
                ("shader-replace/0123456789abcdef.pixel.dxil", b"new-shader".as_slice()),
                ("shader-replace/nvidia-od/191ecaed66eea3b1.compute.dxil", b"od-guard".as_slice()),
            ] {
                zw.start_file(name, opts).unwrap();
                zw.write_all(data).unwrap();
            }
            zw.finish().unwrap();
            File::open(&p).unwrap()
        };

        let extracted = read_release_archive(make_zip()).unwrap();
        let err = apply_transactional_update(&extracted, root, Some(&current), |_| {
            bail!("simulated restart failure")
        })
        .unwrap_err();
        assert!(err.to_string().contains("simulated restart failure"));
        assert_eq!(fs::read(&core).unwrap(), b"old-core");
        assert_eq!(fs::read(&current).unwrap(), b"old-launcher");
        assert_eq!(fs::read(shader_dir.join(&retired)).unwrap(), b"retired-bytes");
        assert!(!shader_dir.join(keep).exists());

        if append_suffix(&current, ".old").exists() {
            fs::remove_file(append_suffix(&current, ".old")).unwrap();
        }
        apply_transactional_update(&extracted, root, Some(&current), |_| Ok(())).unwrap();
        assert_eq!(fs::read(&core).unwrap(), b"new-core");
        assert_eq!(fs::read(&current).unwrap(), b"new-launcher");
        assert!(!shader_dir.join(&retired).exists());
        assert_eq!(fs::read(shader_dir.join(keep)).unwrap(), b"new-shader");
        assert!(shader_dir.join(crate::pcsetup::SHADOW_OD).is_file());
    }

    #[test]
    fn update_never_overwrites_saves_configs_or_protected_folders_even_on_rollback() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let current = root.join("DukkanGamesPort.exe");
        let core = root.join("DukkanGamesEngine.exe");
        fs::write(&current, b"old-launcher").unwrap();
        fs::write(&core, b"old-core").unwrap();

        let save_file = root
            .join("data")
            .join("7952987A")
            .join("saves")
            .join("0009000000000001")
            .join("SARC0001~slot")
            .join("save.dat");
        fs::create_dir_all(save_file.parent().unwrap()).unwrap();
        fs::write(&save_file, b"precious-player-save").unwrap();
        let cfg_file = root.join("launcher-config.json");
        fs::write(&cfg_file, br#"{"paths":{"dataDir":"custom"}}"#).unwrap();
        let mod_file = root.join("mods").join("GTA6_Arabic_Subs.asi");
        fs::create_dir_all(mod_file.parent().unwrap()).unwrap();
        fs::write(&mod_file, b"arabic-mod").unwrap();
        let dlss_file = root.join("dlss").join("nvngx_dlss.dll");
        fs::create_dir_all(dlss_file.parent().unwrap()).unwrap();
        fs::write(&dlss_file, b"dlss-dll").unwrap();

        for bad in [
            "data/7952987A/saves/0009000000000001/SARC0001~slot/save.dat",
            "DATA/settings.ini",
            "saves/slot1.sav",
            "launcher-config.json",
            "mods/GTA6_Arabic_Subs.asi",
            "dlss/nvngx_dlss.dll",
            "activation-receipt.json",
        ] {
            assert!(allowed_release_entry(bad).is_none(), "Must block protected path {bad}");
        }

        let mirror = dir.path().join("MirrorBackups");
        let created = crate::pcsetup::backup_saves_before_update_with_mirror(
            "0.7.5-dukkangames.2",
            &[root.join("data")],
            Some(&mirror),
        )
        .unwrap();
        assert_eq!(created.len(), 2);

        let zip_path = dir.path().join("update-with-forbidden.zip");
        {
            let f = File::create(&zip_path).unwrap();
            let mut zw = zip::ZipWriter::new(f);
            let opts = SimpleFileOptions::default();
            for (name, data) in [
                ("DukkanGamesPort.exe", b"new-launcher".as_slice()),
                ("DukkanGamesEngine.exe", b"new-core".as_slice()),
                ("data/7952987A/saves/0009000000000001/SARC0001~slot/save.dat", b"WIPED".as_slice()),
                ("launcher-config.json", b"WIPED".as_slice()),
                ("mods/GTA6_Arabic_Subs.asi", b"WIPED".as_slice()),
                ("dlss/nvngx_dlss.dll", b"WIPED".as_slice()),
            ] {
                zw.start_file(name, opts).unwrap();
                zw.write_all(data).unwrap();
            }
            zw.finish().unwrap();
        }

        let extracted = read_release_archive(File::open(&zip_path).unwrap()).unwrap();
        // Simulate failure & rollback first
        assert!(
            apply_transactional_update(&extracted, root, Some(&current), |_| bail!("fail")).is_err()
        );
        assert_eq!(fs::read(&save_file).unwrap(), b"precious-player-save");
        assert_eq!(fs::read(&cfg_file).unwrap(), br#"{"paths":{"dataDir":"custom"}}"#);
        assert_eq!(fs::read(&mod_file).unwrap(), b"arabic-mod");
        assert_eq!(fs::read(&dlss_file).unwrap(), b"dlss-dll");

        if append_suffix(&current, ".old").exists() {
            fs::remove_file(append_suffix(&current, ".old")).unwrap();
        }
        // Now succeed update
        apply_transactional_update(&extracted, root, Some(&current), |_| Ok(())).unwrap();
        assert_eq!(fs::read(&current).unwrap(), b"new-launcher");
        assert_eq!(fs::read(&core).unwrap(), b"new-core");
        assert_eq!(fs::read(&save_file).unwrap(), b"precious-player-save");
        assert_eq!(fs::read(&cfg_file).unwrap(), br#"{"paths":{"dataDir":"custom"}}"#);
        assert_eq!(fs::read(&mod_file).unwrap(), b"arabic-mod");
        assert_eq!(fs::read(&dlss_file).unwrap(), b"dlss-dll");

        // Direct Journal guard also refuses protected user targets
        let mut journal = Journal {
            root: root.to_owned(),
            backups: tempfile::tempdir_in(root).unwrap(),
            changed: Vec::new(),
            created: Vec::new(),
        };
        assert!(journal.save(&save_file, false).is_err());
        assert!(journal.retire(&cfg_file).is_err());
    }

    #[test]
    fn new_generation_and_space_check_behave_as_expected() {
        assert!(is_new_generation("0.8.0"));
        assert!(is_new_generation("v0.8.0-dukkangames.1"));
        assert!(is_new_generation("1.0.0"));
        assert!(!is_new_generation("0.7.5-dukkangames.5"));
        assert!(!is_new_generation("v0.7.5-dukkangames.5"));
        assert!(!is_new_generation("not-a-version"));

        assert!(is_protected_user_path(Path::new("classic-backup/manifest.json")));
        assert!(is_protected_user_path(Path::new("cache-v06/shaders.bin")));

        let dir = tempfile::tempdir().unwrap();
        let temp_mirror = dir.path().join("save-backups");
        let classic = check_space_for_update_with_mirror_and_saves(
            dir.path(),
            Some(100 * 1024 * 1024),
            false,
            false,
            Some(temp_mirror.clone()),
        );
        assert!(!classic.drives.is_empty());
        assert_eq!(
            classic.drives[0].required_bytes,
            1024 * 1024 * 1024 + 55 * 1024 * 1024
        );

        let classic_with_saves = check_space_for_update_with_mirror_and_saves(
            dir.path(),
            Some(100 * 1024 * 1024),
            false,
            true,
            Some(temp_mirror.clone()),
        );
        assert!(!classic_with_saves.drives.is_empty());
        assert_eq!(
            classic_with_saves.drives[0].required_bytes,
            1024 * 1024 * 1024 + 55 * 1024 * 1024 + 256 * 1024 * 1024
        );

        let next_gen = check_space_for_update_with_mirror_and_saves(
            dir.path(),
            Some(100 * 1024 * 1024),
            true,
            false,
            Some(temp_mirror),
        );
        assert!(
            next_gen
                .drives
                .iter()
                .map(|d| d.required_bytes)
                .sum::<u64>()
                > classic.drives[0].required_bytes
        );
    }

    #[test]
    fn capture_classic_backup_snapshots_binaries_shaders_and_hashes() {
        use sha2::Digest as _;

        let dir = tempfile::tempdir().unwrap();
        let base = dir.path();

        let expected: &[(&str, &[u8])] = &[
            ("DukkanGamesEngine.exe", b"engine-binary-bytes"),
            ("DukkanGamesPort.exe", b"port-launcher-bytes"),
            ("shader-prep-receipt.json", b"{\"ok\":true}"),
            ("launcher-config.json", b"{\"mode\":\"classic\"}"),
            ("shader-replace/nested/pass.spv", b"spirv-shader-data"),
        ];
        for (rel, content) in expected {
            let path = base.join(rel);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, content).unwrap();
        }

        capture_classic_backup(base, true).unwrap();

        let backup = base.join("classic-backup");
        let manifest: serde_json::Value =
            serde_json::from_slice(&fs::read(backup.join("manifest.json")).unwrap()).unwrap();
        assert_eq!(manifest["classicVersion"], "0.7.5-dukkangames.5");
        assert_eq!(manifest["classicTag"], "v0.7.5-dukkangames.5");
        assert_eq!(manifest["classicExeCaptured"], true);
        assert_eq!(manifest["confirmedUpgrade"], true);

        let files = manifest["files"].as_array().unwrap();
        assert_eq!(files.len(), expected.len());
        for (rel, content) in expected {
            assert_eq!(fs::read(backup.join(rel)).unwrap(), *content);
            let digest = sha2::Sha256::digest(content);
            let expected_hex = format!("{digest:x}");
            let entry = files
                .iter()
                .find(|f| f["relPath"].as_str() == Some(*rel))
                .expect("missing manifest entry");
            assert_eq!(entry["sha256"].as_str(), Some(expected_hex.as_str()));
            assert_eq!(entry["bytes"].as_u64(), Some(content.len() as u64));
        }
    }
}

use std::{
    cmp::Ordering,
    collections::HashSet,
    fs::{self, File},
    io::{Read, Seek, SeekFrom, Write},
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering as AtomicOrdering},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, anyhow, bail, ensure};
use reqwest::blocking::Client;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Emitter};
use tempfile::NamedTempFile;
use zip::ZipArchive;

use crate::process;

const LEGACY_RETIRED_VODKA_SHADERS: &[&str] = &[
    "adc5c689b0552cc2.mesh",
    "89a622617919c92a.mesh",
    "a6a6702e5c2a8ba9.mesh",
    "b7a81f5b96f4ca93.mesh",
    "64ea0f3428db6a24.pixel",
    "6539386abadf88c7.pixel",
    "43e24028d4a1faef.pixel",
    "43fc2af170920f1.pixel",
    "456f02b52910aabc.pixel",
    "2d0cace65bc05bb2.pixel",
    "e732a8b4bea4c0dd.vertex",
    "1d7b30217b395cd8.vertex",
    "23f70fe3863757dc.vertex",
    "25ebc92075b62822.vertex",
    "72c739b61097456d.vertex",
    "f841ad74ec6e7367.mesh",
    "5bd95fdec765c0d6.mesh",
    "6697dff15287e544.compute",
];

const UPDATE_JOURNAL_NAME: &str = ".update-journal.json";

pub const REPO: &str = env!("DUKKAN_PORT_UPDATE_REPO");
pub const LEGACY_V084_BRIDGE_TAG: &str = "v0.8.4-dukkangames.3";
pub const LEGACY_V084_TAG: &str = "v0.8.4-dukkangames.2";
pub const LEGACY_V084_VERSION: &str = "0.8.4-dukkangames.3";
pub const CLASSIC_ENGINE_REL: &str = "presets/classic-engine/DukkanGamesClassic.exe";
pub const CLASSIC_ENGINE_NAME: &str = "DukkanGamesClassic.exe";
pub const ASSET_NAME: &str = "dukkangames-port-win64.zip";
const LEGACY_ASSET_NAME: &str = "dukkan-port-win64.zip";
pub const CHECKSUMS_NAME: &str = "SHA256SUMS.txt";
pub const CHECKSUMS_SIG_NAME: &str = "SHA256SUMS.txt.sig";
pub const EXPERIMENTAL_FLAG_FILE: &str = "experimental.flag";
pub const CURRENT_VERSION: &str = env!("DUKKAN_PORT_APP_VERSION");
pub const UPDATE_PUBLIC_KEY: &[u8; 32] = include_bytes!("../dukkan-update-ed25519.pub");

const BUILD_STAMP_PREFIXES: &[&[u8]] = &[b"DUKKAN-PORT-BUILD-ID:"];

fn find_build_stamp(exe: &[u8]) -> Result<&str> {
    ensure!(exe.starts_with(b"MZ"), "Not a DukkanGames Port executable");
    let mut stamp = None;
    for prefix in BUILD_STAMP_PREFIXES {
        let first = prefix[0];
        for (offset, _) in exe.iter().enumerate().filter(|(_, b)| **b == first) {
            let Some(tail) = exe[offset..].strip_prefix(*prefix) else {
                continue;
            };
            let Some(id) = tail.get(..28) else {
                continue;
            };
            if id[..12].iter().all(u8::is_ascii_hexdigit)
                && id[12] == b'-'
                && id[13..27].iter().all(u8::is_ascii_digit)
                && id[27] == b';'
            {
                let text = std::str::from_utf8(&id[..27])?;
                ensure!(
                    stamp.is_none_or(|prev| prev == text),
                    "Conflicting DukkanGames Engine build IDs"
                );
                stamp = Some(text);
            }
        }
    }
    stamp.context("Missing DukkanGames Engine build ID")
}

/// Reads the release build ID embedded in `path` without executing the binary.
pub(crate) fn installed_build_id(path: &Path) -> Option<String> {
    let file = File::open(path).ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() > MAX_RELEASE_MEMBER {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(MAX_RELEASE_MEMBER + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 != meta.len() {
        return None;
    }
    Some(find_build_stamp(&bytes).ok()?.to_owned())
}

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

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelReleaseInfo {
    pub channel: String,
    pub current_version: String,
    pub target_tag: String,
    pub target_version: String,
    pub available: bool,
    pub requires_shader_prep: bool,
    pub summary: String,
    pub published_at: Option<String>,
}

const DEFAULT_CLASSIC_VERSION: &str = "0.7.5-dukkangames.5";
const DEFAULT_CLASSIC_TAG: &str = "v0.7.5-dukkangames.5";
const CLASSIC_BACKUP_DIR: &str = "classic-backup";
const CLASSIC_MANIFEST_NAME: &str = "manifest.json";
#[allow(dead_code)]
const CLASSIC_BACKUP_HEADROOM_BYTES: u64 = 52 * 1024 * 1024;

const PREVIOUS_BACKUP_DIR: &str = "previous-update-backup";
const PREVIOUS_MANIFEST_NAME: &str = "manifest.json";
const PREVIOUS_MANIFEST_SCHEMA_VERSION: u32 = 1;
pub const PREVIOUS_UPDATE_HEADROOM_BYTES: u64 = 128 * 1024 * 1024;
static PREVIOUS_TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PreviousUpdateFile {
    pub rel_path: String,
    pub sha256: String,
    pub size: u64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PreviousUpdateManifest {
    pub schema_version: u32,
    pub previous_version: String,
    pub target_version: String,
    pub captured_at_unix: u64,
    pub files: Vec<PreviousUpdateFile>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviousUpdateStatus {
    pub available: bool,
    pub previous_version: String,
    pub target_version: String,
    pub captured_at_unix: Option<u64>,
    pub legacy_target_version: String,
    pub switch_mode: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClassicRollbackStatus {
    pub available: bool,
    pub classic_version: String,
    pub classic_tag: String,
    pub confirmed_upgrade: bool,
    pub has_classic_cache: bool,
    pub captured_at_unix: Option<u64>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct ClassicBackupFile {
    rel_path: String,
    sha256: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct ClassicBackupManifest {
    classic_version: String,
    classic_tag: String,
    confirmed_upgrade: bool,
    captured_at_unix: u64,
    #[serde(default)]
    has_classic_receipt: bool,
    #[serde(default)]
    has_classic_config: bool,
    #[serde(default)]
    classic_exe_captured: bool,
    #[serde(default)]
    files: Vec<ClassicBackupFile>,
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
    prerelease: bool,
    #[serde(default)]
    draft: bool,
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

fn is_experimental_tag(tag: &str) -> bool {
    let Some(rest) = tag.strip_prefix('v') else {
        return false;
    };
    let Some((core, pre)) = rest.split_once("-exp.") else {
        return false;
    };
    let all_digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let mut parts = core.split('.');
    let (Some(maj), Some(min), Some(pat), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return false;
    };
    all_digits(maj) && all_digits(min) && all_digits(pat) && all_digits(pre)
}

fn is_experimental_unlocked_for_version(base: &Path, config_channel: &str, version: &str) -> bool {
    base.join(EXPERIMENTAL_FLAG_FILE).is_file()
        || config_channel.eq_ignore_ascii_case("experimental")
        || version.contains("-exp.")
}

pub fn is_experimental_unlocked(base: &Path, config_channel: &str) -> bool {
    is_experimental_unlocked_for_version(base, config_channel, CURRENT_VERSION)
}

fn select_latest_experimental_release(releases: &[GitHubRelease]) -> Option<&GitHubRelease> {
    releases
        .iter()
        .filter(|r| !r.draft && r.prerelease && is_experimental_tag(&r.tag_name))
        .filter_map(|r| parse_semver(&r.tag_name).map(|ver| (ver, r)))
        .max_by(|(a, _), (b, _)| a.cmp(b))
        .map(|(_, r)| r)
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

/// Remove any `.old` / `.new` launcher artifact left behind by a previous self-update,
/// and recover from any interrupted `.update-journal.json` transaction first.
pub fn cleanup_old_launcher() {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    if let Some(install_dir) = exe.parent() {
        let _ = recover_pending_update_journal(install_dir);
        sweep_previous_update_temp_dirs(install_dir);
    }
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

pub const MIN_UPDATE_STAGING_BYTES: u64 = 1024 * 1024 * 1024;
pub const NEW_SHADER_CACHE_TARGET_BYTES: u64 = 4_831_838_208;
pub const MIN_UPDATE_CACHE_GROWTH_BYTES: u64 = 1_610_612_736;
pub const SAVE_BACKUP_HEADROOM_BYTES: u64 = 256 * 1024 * 1024;

fn assess_update_space_for_paths_with_extras(
    install_dir: &Path,
    cache_dir: &Path,
    mirror_dir: Option<&Path>,
    has_saves: bool,
    asset_size: Option<u64>,
    require_new_cache_headroom: bool,
    extra_entries: &[(&Path, u64)],
) -> crate::pcsetup::SpacePreflight {
    let install_req = asset_size
        .unwrap_or(160 * 1024 * 1024)
        .saturating_mul(3)
        .max(MIN_UPDATE_STAGING_BYTES);
    let mut entries: Vec<(&Path, u64)> = Vec::new();
    if !install_dir.as_os_str().is_empty() {
        entries.push((install_dir, install_req));
    }
    if require_new_cache_headroom && !cache_dir.as_os_str().is_empty() {
        let existing = crate::pcsetup::dir_size_bytes_capped(cache_dir, NEW_SHADER_CACHE_TARGET_BYTES);
        let needed = NEW_SHADER_CACHE_TARGET_BYTES
            .saturating_sub(existing)
            .max(MIN_UPDATE_CACHE_GROWTH_BYTES);
        entries.push((cache_dir, needed));
    }
    if has_saves
        && let Some(mirror) = mirror_dir
        && !mirror.as_os_str().is_empty()
    {
        entries.push((mirror, SAVE_BACKUP_HEADROOM_BYTES));
    }
    for &(path, bytes) in extra_entries {
        if !path.as_os_str().is_empty() && bytes > 0 {
            entries.push((path, bytes));
        }
    }
    crate::pcsetup::assess_space_requirements(&entries)
}

pub fn assess_update_space_for_paths(
    install_dir: &Path,
    cache_dir: &Path,
    mirror_dir: Option<&Path>,
    has_saves: bool,
    asset_size: Option<u64>,
    require_new_cache_headroom: bool,
) -> crate::pcsetup::SpacePreflight {
    assess_update_space_for_paths_with_extras(
        install_dir,
        cache_dir,
        mirror_dir,
        has_saves,
        asset_size,
        require_new_cache_headroom,
        &[],
    )
}

fn native_space_extras(install_dir: &Path, cfg: &crate::config::Config) -> Vec<(PathBuf, u64)> {
    let mut probe = cfg.clone();
    if probe.paths.larp_exe.as_os_str().is_empty() {
        probe.paths.larp_exe = install_dir.join("DukkanGamesEngine.exe");
    }
    if probe.paths.cache_dir.as_os_str().is_empty() {
        probe.paths.cache_dir = install_dir.join("cache-v06");
    }
    if crate::native::is_ready(&probe) {
        return Vec::new();
    }
    let Ok(st) = crate::native::state(&probe) else {
        return Vec::new();
    };
    let root = st.folder.parent().unwrap_or(&st.folder).to_path_buf();
    let cache = probe.paths.cache_dir;
    let same_drive = !cache.as_os_str().is_empty()
        && root.components().next() == cache.components().next();
    let mut out = Vec::new();
    if same_drive {
        let req = st.needed_bytes.max(st.cache_needed_bytes);
        if req > 0 {
            out.push((root, req));
        }
    } else {
        if !st.made && st.needed_bytes > 0 {
            out.push((root, st.needed_bytes));
        }
        if st.cache_needed_bytes > 0 && !cache.as_os_str().is_empty() {
            out.push((cache, st.cache_needed_bytes));
        }
    }
    out
}

pub fn check_space_for_update(
    base: &Path,
    asset_size: Option<u64>,
    check_native_prep_room: bool,
) -> crate::pcsetup::SpacePreflight {
    let install_dir = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| base.to_path_buf());
    let cfg = crate::config::Config::read_saved(base)
        .ok()
        .flatten()
        .or_else(|| crate::config::Config::read_saved(&install_dir).ok().flatten())
        .unwrap_or_else(|| crate::config::Config::initial(base));
    let cache_dir = crate::config::resolve_native_cache_dir(&cfg.paths.cache_dir);
    let extra = [base.join("data")];
    let save_candidates = collect_save_backup_candidates(&install_dir, &extra);
    let has_saves = save_candidates
        .iter()
        .any(|dir| !dir.as_os_str().is_empty() && crate::pcsetup::has_saved_game_data(dir));
    let mirror = crate::pcsetup::default_pre_update_backup_mirror();
    let snapshot_headroom = measure_install_release_bytes(&install_dir).max(PREVIOUS_UPDATE_HEADROOM_BYTES);
    let mut owned_extras: Vec<(PathBuf, u64)> = vec![(base.to_path_buf(), snapshot_headroom)];
    if check_native_prep_room {
        let probe = crate::hardware::native_rebar_status();
        let resolved = crate::hardware::resolve_active_engine(&cfg.launch.engine, &probe);
        if resolved.active == "native" {
            owned_extras.extend(native_space_extras(&install_dir, &cfg));
        } else {
            let classic_cache = crate::config::map_cache_dir_for_engine(
                &cfg.paths.cache_dir,
                crate::config::ENGINE_CLASSIC,
            );
            let classic_ready = crate::shader_prep::read_classic_receipt(&install_dir).is_some()
                && crate::shader_prep::classic_cache_has_files(&classic_cache);
            if !classic_ready {
                owned_extras.push((classic_cache, crate::shader_prep::CLASSIC_CACHE_MIN_FREE_BYTES));
            }
        }
    }
    let extras: Vec<(&Path, u64)> = owned_extras.iter().map(|(p, b)| (p.as_path(), *b)).collect();
    assess_update_space_for_paths_with_extras(
        &install_dir,
        &cache_dir,
        mirror.as_deref(),
        has_saves,
        asset_size,
        false,
        &extras,
    )
}

fn format_space_error(preflight: &crate::pcsetup::SpacePreflight, action_label: &str) -> String {
    let fmt_gb = |bytes: u64| format!("{:.1} GB", bytes as f64 / (1u64 << 30) as f64);
    let details: Vec<String> = preflight
        .drives
        .iter()
        .filter(|d| !d.ok)
        .map(|d| {
            format!(
                "Drive {} has {} free, needs {} (clear at least {} more)",
                d.drive,
                fmt_gb(d.free_bytes),
                fmt_gb(d.required_bytes),
                fmt_gb(d.shortage_bytes)
            )
        })
        .collect();
    if details.is_empty() {
        format!("Not enough free disk space to {action_label}.")
    } else {
        format!(
            "Not enough free disk space to {action_label}: {}.",
            details.join("; ")
        )
    }
}

fn check_stable_for_base() -> Result<UpdateInfo> {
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

fn fetch_latest_experimental_release(
    repo: &str,
    api_url: &str,
    allow_local_http: bool,
    public_key: &[u8; 32],
) -> Result<UpdateInfo> {
    fetch_latest_experimental_release_for_version(
        repo,
        CURRENT_VERSION,
        api_url,
        allow_local_http,
        public_key,
    )
}

fn fetch_latest_experimental_release_for_version(
    repo: &str,
    current_version: &str,
    api_url: &str,
    allow_local_http: bool,
    public_key: &[u8; 32],
) -> Result<UpdateInfo> {
    ensure!(
        !repo.is_empty(),
        "This build has no DukkanGames Port update repository configured."
    );
    let list_url = format!("{}/repos/{repo}/releases?per_page=30", api_url.trim_end_matches('/'));
    let client = http_client(Duration::from_secs(20), allow_local_http)?;
    let response = client
        .get(&list_url)
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .send()
        .context("Checking GitHub for experimental DukkanGames Port releases")?;
    let status = response.status();
    if status == reqwest::StatusCode::FORBIDDEN || status == reqwest::StatusCode::TOO_MANY_REQUESTS {
        bail!("GitHub API rate limit reached while checking experimental releases (HTTP {status})");
    }
    ensure!(status.is_success(), "GitHub returned HTTP {status}");
    let mut body = String::new();
    response.take(2_097_153).read_to_string(&mut body)?;
    ensure!(body.len() <= 2_097_152, "Release metadata too large");
    let releases: Vec<GitHubRelease> =
        serde_json::from_str(&body).with_context(|| "Parsing GitHub releases list")?;
    let release = select_latest_experimental_release(&releases)
        .context("No published experimental release found")?;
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

    if !allow_local_http {
        for (file, entry) in [
            (ASSET_NAME, asset),
            (CHECKSUMS_NAME, checksums),
            (CHECKSUMS_SIG_NAME, checksums_sig),
        ] {
            ensure!(
                entry.is_some_and(|a| release_asset(repo, &release.tag_name, file, &a.browser_download_url)),
                "Missing or invalid experimental DukkanGames Port release file {file}"
            );
        }
    }

    let sums = checksums.context("Missing SHA256SUMS.txt on experimental release")?;
    let sig = checksums_sig.context("Missing SHA256SUMS.txt.sig on experimental release")?;
    let signed_digest = Some(signed_checksum(
        &client,
        &sums.browser_download_url,
        &sig.browser_download_url,
        repo,
        &release.tag_name,
        public_key,
    )?);

    Ok(UpdateInfo {
        signed_digest,
        current_version: current_version.to_owned(),
        latest_version,
        update_available: is_newer(current_version, release.tag_name.trim().trim_start_matches(['v', 'V'])),
        release_name: release
            .name
            .clone()
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| release.tag_name.clone()),
        release_url: if !release
            .html_url
            .starts_with(&format!("https://github.com/{repo}/releases/"))
        {
            format!("https://github.com/{repo}/releases/tag/{}", release.tag_name)
        } else {
            release.html_url.clone()
        },
        notes: release.body.clone().unwrap_or_default(),
        asset_url: asset.map(|a| a.browser_download_url.clone()),
        asset_size: asset.map(|a| a.size),
        checksums_url: checksums.map(|a| a.browser_download_url.clone()),
        checksums_sig_url: checksums_sig.map(|a| a.browser_download_url.clone()),
        source: "GitHub".to_owned(),
        space_check: None,
    })
}

fn select_experimental_or_stable_update(
    exp_res: Result<UpdateInfo>,
    stable_res: Result<UpdateInfo>,
    current_version: &str,
) -> Result<UpdateInfo> {
    if let Ok(stable) = &stable_res
        && stable.update_available
    {
        let exp_or_current = match &exp_res {
            Ok(exp) if exp.update_available => exp.latest_version.as_str(),
            _ => current_version,
        };
        if is_newer(exp_or_current, &stable.latest_version) {
            return stable_res;
        }
    }
    exp_res.or(stable_res)
}

fn dir_has_entries(dir: &Path) -> bool {
    dir.is_dir()
        && fs::read_dir(dir)
            .ok()
            .is_some_and(|mut it| it.next().is_some())
}

fn is_native_prep_ready(base: &Path) -> bool {
    let cfg = crate::config::Config::read_saved(base)
        .ok()
        .flatten()
        .unwrap_or_else(|| crate::config::Config::initial(base));
    let native_dir = cfg
        .paths
        .larp_exe
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(|p| p.join(crate::native::FOLDER))
        .filter(|p| p.is_dir())
        .unwrap_or_else(|| base.join(crate::native::FOLDER));
    if !native_dir.join("render.pack").is_file() || !native_dir.join("prepared.txt").is_file() {
        return false;
    }
    let cache_dir = if cfg.paths.cache_dir.as_os_str().is_empty() {
        base.join("cache-native")
    } else {
        cfg.paths.cache_dir
    };
    dir_has_entries(&crate::native::pipelines(&cache_dir))
        || dir_has_entries(&crate::native::pipelines(&base.join("cache")))
}

fn select_latest_v1_stable_release(releases: &[GitHubRelease]) -> Option<&GitHubRelease> {
    releases
        .iter()
        .filter(|r| !r.draft && !r.prerelease && !is_experimental_tag(&r.tag_name))
        .filter_map(|r| {
            let ver = parse_semver(&r.tag_name)?;
            (ver.major >= 1 && ver.pre.is_empty()).then_some((ver, r))
        })
        .max_by(|(a, _), (b, _)| a.cmp(b))
        .map(|(_, r)| r)
}

fn fetch_latest_v1_stable_release_for_version(
    repo: &str,
    current_version: &str,
    api_url: &str,
    allow_local_http: bool,
    public_key: &[u8; 32],
) -> Result<UpdateInfo> {
    ensure!(
        !repo.is_empty(),
        "This build has no DukkanGames Port update repository configured."
    );
    let list_url = format!("{}/repos/{repo}/releases?per_page=30", api_url.trim_end_matches('/'));
    let client = http_client(Duration::from_secs(20), allow_local_http)?;
    let response = client
        .get(&list_url)
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .send()
        .context("Checking GitHub for v1.0 DukkanGames Port releases")?;
    let status = response.status();
    ensure!(status.is_success(), "GitHub returned HTTP {status}");
    let mut body = String::new();
    response.take(2_097_153).read_to_string(&mut body)?;
    ensure!(body.len() <= 2_097_152, "Release metadata too large");
    let releases: Vec<GitHubRelease> =
        serde_json::from_str(&body).with_context(|| "Parsing GitHub releases list")?;
    let release = select_latest_v1_stable_release(&releases)
        .context("No published v1.0 stable release found")?;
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
                "Missing or invalid v1.0 DukkanGames Port release file {file}"
            );
        }
    }

    let signed_digest = if update_available {
        let sums = checksums.context("Missing SHA256SUMS.txt on v1.0 release")?;
        let sig = checksums_sig.context("Missing SHA256SUMS.txt.sig on v1.0 release")?;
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
            .clone()
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| release.tag_name.clone()),
        release_url: if !release
            .html_url
            .starts_with(&format!("https://github.com/{repo}/releases/"))
        {
            format!("https://github.com/{repo}/releases/tag/{}", release.tag_name)
        } else {
            release.html_url.clone()
        },
        notes: release.body.clone().unwrap_or_default(),
        asset_url: asset.map(|a| a.browser_download_url.clone()),
        asset_size: asset.map(|a| a.size),
        checksums_url: checksums.map(|a| a.browser_download_url.clone()),
        checksums_sig_url: checksums_sig.map(|a| a.browser_download_url.clone()),
        source: "GitHub".to_owned(),
        space_check: None,
    })
}

/// Only the configured DukkanGames Port fork repository can supply an update.
pub fn check_for_base(base: &Path) -> Result<UpdateInfo> {
    ensure!(!REPO.is_empty(), "This build has no DukkanGames Port update repository configured.");
    let is_exp = crate::config::Config::read_saved(base)
        .ok()
        .flatten()
        .is_some_and(|c| c.update_channel.eq_ignore_ascii_case("experimental"));
    let mut info = if is_exp {
        let exp_res =
            fetch_latest_experimental_release(REPO, "https://api.github.com", false, UPDATE_PUBLIC_KEY);
        let stable_res = check_stable_for_base().and_then(|stable| {
            if stable.update_available {
                Ok(stable)
            } else if let Ok(v1) = fetch_latest_v1_stable_release_for_version(
                REPO,
                CURRENT_VERSION,
                "https://api.github.com",
                false,
                UPDATE_PUBLIC_KEY,
            ) && v1.update_available
            {
                Ok(v1)
            } else {
                Ok(stable)
            }
        });
        select_experimental_or_stable_update(exp_res, stable_res, CURRENT_VERSION)?
    } else {
        let stable = check_stable_for_base()?;
        if stable.update_available {
            stable
        } else if let Ok(v1) = fetch_latest_v1_stable_release_for_version(
            REPO,
            CURRENT_VERSION,
            "https://api.github.com",
            false,
            UPDATE_PUBLIC_KEY,
        ) && (v1.update_available
            || parse_semver(&stable.latest_version).is_some_and(|v| v.major < 1))
        {
            v1
        } else {
            stable
        }
    };
    info.space_check = Some(check_space_for_update(base, info.asset_size, true));
    Ok(info)
}

#[cfg(test)]
fn check_for_base_with_api(
    base: &Path,
    repo: &str,
    current_version: &str,
    api_base_url: &str,
    allow_local_http: bool,
    public_key: &[u8; 32],
) -> Result<UpdateInfo> {
    ensure!(!repo.is_empty(), "This build has no DukkanGames Port update repository configured.");
    let is_exp = crate::config::Config::read_saved(base)
        .ok()
        .flatten()
        .is_some_and(|c| c.update_channel.eq_ignore_ascii_case("experimental"));
    let latest_url = format!(
        "{}/repos/{repo}/releases/latest",
        api_base_url.trim_end_matches('/')
    );
    let mut info = if is_exp {
        let exp_res = fetch_latest_experimental_release_for_version(
            repo,
            current_version,
            api_base_url,
            allow_local_http,
            public_key,
        );
        let stable_res =
            check_release_url(repo, current_version, &latest_url, allow_local_http, public_key)
                .map(|stable| {
                    if !stable.update_available
                        && let Ok(v1) = fetch_latest_v1_stable_release_for_version(
                            repo,
                            current_version,
                            api_base_url,
                            allow_local_http,
                            public_key,
                        )
                        && v1.update_available
                    {
                        v1
                    } else {
                        stable
                    }
                });
        select_experimental_or_stable_update(exp_res, stable_res, current_version)?
    } else {
        let stable =
            check_release_url(repo, current_version, &latest_url, allow_local_http, public_key)?;
        if stable.update_available {
            stable
        } else if let Ok(v1) = fetch_latest_v1_stable_release_for_version(
            repo,
            current_version,
            api_base_url,
            allow_local_http,
            public_key,
        ) && (v1.update_available
            || parse_semver(&stable.latest_version).is_some_and(|v| v.major < 1))
        {
            v1
        } else {
            stable
        }
    };
    info.space_check = Some(check_space_for_update(base, info.asset_size, true));
    Ok(info)
}

pub fn check_channel_release_for_base(base: &Path, channel: &str) -> Result<ChannelReleaseInfo> {
    let norm = channel.trim().to_ascii_lowercase();
    let (info, requires_shader_prep) = match norm.as_str() {
        "experimental" => {
            let info = fetch_latest_experimental_release(
                REPO,
                "https://api.github.com",
                false,
                UPDATE_PUBLIC_KEY,
            )?;
            let req_prep = !is_native_prep_ready(base);
            (info, req_prep)
        }
        "stable" => {
            let info = check_stable_for_base()?;
            let is_v1 = parse_semver(&info.latest_version).is_some_and(|v| v.major >= 1);
            let req_prep = if is_v1 {
                !is_native_prep_ready(base)
            } else {
                !(base.join("cache-v06").is_dir()
                    && base.join("shader-prep-receipt.json").is_file())
            };
            (info, req_prep)
        }
        _ => bail!("Invalid release channel: {channel}"),
    };
    let target_tag = if info.latest_version.starts_with('v') {
        info.latest_version.clone()
    } else {
        format!("v{}", info.latest_version)
    };
    let available = !info.latest_version.is_empty() && info.latest_version != CURRENT_VERSION;
    Ok(ChannelReleaseInfo {
        channel: norm,
        current_version: CURRENT_VERSION.to_owned(),
        target_tag,
        target_version: info.latest_version,
        available,
        requires_shader_prep,
        summary: info.notes,
        published_at: None,
    })
}

/// Only the configured DukkanGames Port fork repository can supply an update.
#[allow(dead_code)]
pub fn check() -> Result<UpdateInfo> {
    let fallback_base = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
        .unwrap_or_default();
    check_for_base(&fallback_base)
}

pub fn check_release_url(
    repo: &str,
    current_version: &str,
    latest_api_url: &str,
    allow_local_http: bool,
    public_key: &[u8; 32],
) -> Result<UpdateInfo> {
    check_release_url_inner(repo, current_version, latest_api_url, allow_local_http, public_key, false)
}

fn check_release_url_inner(
    repo: &str,
    current_version: &str,
    latest_api_url: &str,
    allow_local_http: bool,
    public_key: &[u8; 32],
    require_signed: bool,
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
    ensure!(!release.draft, "Refusing to use draft release {}", release.tag_name);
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
    let verify_release = update_available || require_signed;
    if verify_release && !allow_local_http {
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

    let signed_digest = if verify_release {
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

fn fetch_tagged_release_via_web(
    repo: &str,
    tag_name: &str,
    public_key: &[u8; 32],
) -> Result<UpdateInfo> {
    ensure!(
        !tag_name.is_empty() && tag_name.bytes().all(|b| b.is_ascii_alphanumeric() || b".-+_".contains(&b)),
        "Invalid release tag"
    );
    let client = http_client(Duration::from_secs(20), false)?;
    let latest_version = tag_name.trim().trim_start_matches(['v', 'V']).to_owned();
    let base_dl = format!("https://github.com/{repo}/releases/download/{tag_name}");
    let asset_url = format!("{base_dl}/{ASSET_NAME}");
    let checksums_url = format!("{base_dl}/{CHECKSUMS_NAME}");
    let checksums_sig_url = format!("{base_dl}/{CHECKSUMS_SIG_NAME}");
    let signed_digest = Some(signed_checksum(
        &client,
        &checksums_url,
        &checksums_sig_url,
        repo,
        tag_name,
        public_key,
    )?);

    Ok(UpdateInfo {
        signed_digest,
        current_version: CURRENT_VERSION.to_owned(),
        latest_version,
        update_available: false,
        release_name: format!("DukkanGames Port {tag_name}"),
        release_url: format!("https://github.com/{repo}/releases/tag/{tag_name}"),
        notes: String::new(),
        asset_url: Some(asset_url),
        asset_size: None,
        checksums_url: Some(checksums_url),
        checksums_sig_url: Some(checksums_sig_url),
        source: "GitHub".to_owned(),
        space_check: None,
    })
}

pub fn fetch_tagged_release(
    repo: &str,
    tag: &str,
    api_url: Option<&str>,
    allow_local_http: bool,
    public_key: &[u8; 32],
) -> Result<UpdateInfo> {
    ensure!(!repo.is_empty(), "This build has no DukkanGames Port update repository configured.");
    let owned_url;
    let target_url = match api_url {
        Some(url) => url,
        None => {
            owned_url = format!("https://api.github.com/repos/{repo}/releases/tags/{tag}");
            &owned_url
        }
    };
    match check_release_url_inner(repo, CURRENT_VERSION, target_url, allow_local_http, public_key, true) {
        Ok(info) => Ok(info),
        Err(api_err) if api_url.is_none() && !allow_local_http => {
            fetch_tagged_release_via_web(repo, tag, public_key).or(Err(api_err))
        }
        Err(err) => Err(err),
    }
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
    download_verified_zip_with_progress(client, info, dir, &mut |stage, msg, bytes, total| {
        emit_progress(app, stage, msg, bytes, total);
    })
}

fn download_verified_zip_with_progress(
    client: &Client,
    info: &UpdateInfo,
    dir: &Path,
    on_progress: &mut dyn FnMut(&str, String, u64, Option<u64>),
) -> Result<NamedTempFile> {
    let asset_url = info
        .asset_url
        .as_deref()
        .context("Release is missing dukkangames-port-win64.zip")?;

    let expected_hash = info
        .signed_digest
        .as_deref()
        .context("Missing verified Ed25519 digest")?;

    on_progress(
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
            on_progress(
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

    on_progress(
        "verifying",
        "Verifying SHA-256 checksum…".to_owned(),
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
    let mut rest = Vec::new();
    for part in parts {
        match part {
            Component::Normal(p) => rest.push(p.to_string_lossy().to_ascii_lowercase()),
            _ => return true,
        }
    }
    if top == "native" {
        if rest.is_empty() {
            return true;
        }
        let norm = format!("native/{}", rest.join("/"));
        return !matches!(
            norm.as_str(),
            "native/tequila_native.dll"
                | "native/tequila-native.exe"
                | "native/d3d12/d3d12core.dll"
        );
    }
    let is_single = rest.is_empty();
    if matches!(
        top.as_str(),
        "data"
            | "saves"
            | "save-profiles"
            | "save-backups"
            | "savesvault"
            | "storage"
            | "profiles"
            | "classic-backup"
            | "previous-update-backup"
            | "pre-v3-backup"
            | "7952987a"
            | "cache"
            | "cache-v06"
            | "cache-v07"
            | "cache-v08"
            | "cache-native"
            | "cache-classic"
            | "native-controls"
            | "pipelines"
            | "shaders"
            | "logs"
            | "mods"
            | "arabic_data"
            | "bug-reports"
            | "webview"
            | "dlss"
            | "dlss-int8"
            | "fsr"
            | "xess"
            | "mfg"
            | "streamline"
            | "d3d12"
            | "dstorage"
            | "dittosr"
    ) {
        return true;
    }
    is_single
        && matches!(
            top.as_str(),
            "launcher-config.json"
                | "shader-prep-receipt.json"
                | "shader-prep-receipt-v07.json"
                | "shader-prep-receipt-v08.json"
                | "shader-prep-receipt-classic.json"
                | "shader-prep-receipt-classic.json.part"
                | "lmb.toml"
                | "experimental.flag"
                | "config.json"
                | "activation-receipt.json"
                | "game-icon.ico"
                | "achievements.json"
                | "settings.ini"
                | "bindings.ini"
                | "options.ini"
                | "env.ini"
                | "controls.ini"
                | "usermappings.json"
                | "mappings.json"
                | "controller-mappings.json"
                | "input-mappings.json"
                | "gamecontrollerdb.txt"
                | "keybinds.ini"
                | "rtx40mfg-ui.ini"
                | "truekeys.ini"
                | "dinput8.ini"
                | "xinput.ini"
                | "mod-order.txt"
                | "all-off.txt"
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
    let file_lower = clean.file_name()?.to_str()?.to_ascii_lowercase();
    if file_lower.ends_with(".mappings.json")
        || matches!(
            file_lower.as_str(),
            "bindings.ini" | "launcher-config.json" | "usermappings.json"
        )
    {
        return None;
    }
    let mut iter = clean.components();
    let first = iter.next()?.as_os_str().to_str()?;
    let second = iter.next();
    match (first, second) {
        (
            "DukkanGamesEngine.exe"
                | "DukkanGamesEngine-znver5.exe"
                | "DukkanGamesEngine-alderlake.exe"
                | "DukkanGamesClassic.exe"
                | "DukkanGamesPort.exe"
                | "DukkanGamesMods.exe"
                | "LICENSE"
                | "ATTRIBUTION.md"
                | "README.md"
                | "CHANGELOG.md"
                | "THIRD-PARTY.txt",
            None,
        ) => Some(clean),
        ("scripts" | "licenses" | "presets" | "docs", Some(_)) => Some(clean),
        ("native", Some(_)) => {
            let norm = clean.to_string_lossy().replace('\\', "/").to_ascii_lowercase();
            crate::native::SHIPPED
                .iter()
                .any(|s| s.eq_ignore_ascii_case(&norm))
                .then_some(clean)
        }
        ("shader-replace", Some(part)) => {
            let name = part.as_os_str().to_str()?;
            if name == "nvidia-od" {
                let nested = iter.next()?.as_os_str().to_str()?;
                if nested == "heap-2097152" {
                    let leaf = iter.next()?.as_os_str().to_str()?;
                    if Path::new(crate::pcsetup::SHADOW_OD).file_name()? != leaf {
                        return None;
                    }
                } else if Path::new(crate::pcsetup::SHADOW_OD).file_name()? != nested {
                    return None;
                }
            } else if matches!(name, "6_10" | "heap-2097152") {
                let nested = iter.next()?.as_os_str().to_str()?;
                if name == "6_10" && nested == "heap-2097152" {
                    let leaf = iter.next()?.as_os_str().to_str()?;
                    if !update_shader_name(leaf) {
                        return None;
                    }
                } else if !update_shader_name(nested) {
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

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PersistedUpdateJournal {
    backup_dir: PathBuf,
    #[serde(default)]
    entries: Vec<PersistedJournalEntry>,
    #[serde(default)]
    created_dirs: Vec<PathBuf>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PersistedJournalEntry {
    dest: PathBuf,
    backup: Option<PathBuf>,
}

fn update_journal_path(root: &Path) -> PathBuf {
    root.join(UPDATE_JOURNAL_NAME)
}

fn remove_update_journal(root: &Path) -> Result<()> {
    let path = update_journal_path(root);
    match fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err).with_context(|| format!("Removing {}", path.display())),
    }
}

/// Recovers any incomplete update recorded in `.update-journal.json` (for example after a hard
/// crash mid-update), restoring backed-up binaries and removing newly staged files without
/// touching protected user directories or configs.
pub fn recover_pending_update_journal(install_dir: &Path) -> Result<bool> {
    let journal_path = update_journal_path(install_dir);
    let Some(meta) = checked_metadata(&journal_path)? else {
        return Ok(false);
    };
    if !meta.is_file() {
        return Ok(false);
    }
    let raw = fs::read(&journal_path)
        .with_context(|| format!("Reading {}", journal_path.display()))?;
    let persisted: PersistedUpdateJournal = match serde_json::from_slice(&raw) {
        Ok(parsed) => parsed,
        Err(_) => {
            remove_update_journal(install_dir)?;
            return Ok(false);
        }
    };

    for entry in persisted.entries.into_iter().rev() {
        let Ok(rel) = entry.dest.strip_prefix(install_dir) else {
            continue;
        };
        if !rel.components().all(|c| matches!(c, Component::Normal(_)))
            || is_protected_user_path(rel)
        {
            continue;
        }
        match entry.backup {
            Some(backup) => {
                let backup_in_dir = backup
                    .strip_prefix(&persisted.backup_dir)
                    .is_ok_and(|r| r.components().all(|c| matches!(c, Component::Normal(_))))
                    || backup == append_suffix(&entry.dest, ".old");
                if !backup_in_dir
                    || !checked_metadata(&backup)?.is_some_and(|m| m.is_file())
                {
                    continue;
                }
                if let Some(dest_meta) = checked_metadata(&entry.dest)?
                    && dest_meta.is_file()
                {
                    let parent = entry.dest.parent().unwrap_or(install_dir);
                    let trash = tempfile::Builder::new()
                        .prefix(".dukkan-recover-")
                        .tempdir_in(parent)?;
                    let displaced = trash.path().join("partial");
                    move_to_vacant(&entry.dest, &displaced)?;
                    move_to_vacant(&backup, &entry.dest)?;
                    if fs::remove_file(&displaced).is_err() {
                        let _ = trash.keep();
                    }
                } else {
                    move_to_vacant(&backup, &entry.dest)?;
                }
            }
            None => {
                if checked_metadata(&entry.dest)?.is_some_and(|m| m.is_file()) {
                    let _ = fs::remove_file(&entry.dest);
                }
            }
        }
    }

    for dir in persisted.created_dirs.into_iter().rev() {
        let Ok(rel) = dir.strip_prefix(install_dir) else {
            continue;
        };
        if !is_protected_user_path(rel) {
            let _ = fs::remove_dir(&dir);
        }
    }

    if persisted.backup_dir.starts_with(install_dir)
        && persisted
            .backup_dir
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.starts_with(".dukkan-restore-"))
        && checked_metadata(&persisted.backup_dir)?.is_some_and(|m| m.is_dir())
    {
        let _ = fs::remove_dir_all(&persisted.backup_dir);
    }

    remove_update_journal(install_dir)?;
    Ok(true)
}

struct Journal<'a> {
    root: PathBuf,
    backups: tempfile::TempDir,
    changed: Vec<Change<'a>>,
    created: Vec<PathBuf>,
    disk_entries: Vec<PersistedJournalEntry>,
}

impl<'a> Journal<'a> {
    fn flush_disk_journal(&self) -> Result<()> {
        let payload = PersistedUpdateJournal {
            backup_dir: self.backups.path().to_path_buf(),
            entries: self.disk_entries.clone(),
            created_dirs: self.created.clone(),
        };
        let bytes = serde_json::to_vec(&payload)?;
        let path = update_journal_path(&self.root);
        let mut staged = NamedTempFile::new_in(&self.root)
            .with_context(|| format!("Staging {}", path.display()))?;
        staged.write_all(&bytes)?;
        staged.flush()?;
        staged.as_file().sync_all()?;
        staged
            .persist(&path)
            .map_err(|e| anyhow!("Writing {}: {}", path.display(), e.error))?;
        Ok(())
    }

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
                self.flush_disk_journal()?;
            }
        }
        Ok(())
    }

    fn save(&mut self, dest: &Path, running: bool) -> Result<Option<PathBuf>> {
        ensure_unprotected_target(&self.root, dest)?;
        let Some(meta) = checked_metadata(dest)? else {
            ensure!(!running, "Running launcher has been moved");
            self.disk_entries.push(PersistedJournalEntry {
                dest: dest.to_owned(),
                backup: None,
            });
            self.flush_disk_journal()?;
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
        self.disk_entries.push(PersistedJournalEntry {
            dest: dest.to_owned(),
            backup: Some(backup.clone()),
        });
        self.flush_disk_journal()?;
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
            let _ = remove_update_journal(&self.root);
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
        if checked_metadata(&existing)?.is_none() {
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
                        .is_some_and(|(stem, _)| LEGACY_RETIRED_VODKA_SHADERS.contains(&stem)))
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

    fn retire_extra_release_files(
        &mut self,
        root: &Path,
        keep: &HashSet<String>,
        preserve_native: bool,
    ) -> Result<()> {
        for (abs_path, clean_rel) in collect_install_release_files(root)? {
            let rel_str = clean_rel.to_string_lossy().replace('\\', "/");
            let rel_lower = rel_str.to_ascii_lowercase();
            if preserve_native && rel_lower.starts_with("native/") {
                continue;
            }
            ensure!(
                allowed_release_entry(&rel_str).is_some() && !is_protected_user_path(&clean_rel),
                "Refusing to retire non-release or protected file: {}",
                abs_path.display()
            );
            if !keep.contains(&rel_lower) {
                self.retire(&abs_path)?;
            }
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

    entries.sort_by_key(|(rel, _)| {
        if rel == Path::new("DukkanGamesEngine.exe") {
            0
        } else if matches!(
            rel.to_str(),
            Some(
                "DukkanGamesEngine-znver5.exe"
                    | "DukkanGamesEngine-alderlake.exe"
                    | "DukkanGamesMods.exe"
            )
        ) {
            1
        } else {
            2
        }
    });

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
    apply_transactional_update_with_options(extracted, install_dir, current_exe, false, false, after_replace)
}

fn apply_transactional_update_with_options(
    extracted: &ExtractedArchive,
    install_dir: &Path,
    current_exe: Option<&Path>,
    retire_extra_release_files: bool,
    preserve_native: bool,
    after_replace: impl FnOnce(Option<&Path>) -> Result<()>,
) -> Result<()> {
    let mut journal = Journal {
        root: install_dir.to_owned(),
        backups: tempfile::Builder::new()
            .prefix(".dukkan-restore-")
            .tempdir_in(install_dir)?,
        changed: Vec::new(),
        created: Vec::new(),
        disk_entries: Vec::new(),
    };
    let result = (|| -> Result<()> {
        let mut keep_rels = HashSet::with_capacity(extracted.entries.len() + 1);
        keep_rels.insert("dukkangamesport.exe".to_owned());
        let mut staged = Vec::with_capacity(extracted.entries.len());
        for (rel, bytes) in &extracted.entries {
            keep_rels.insert(rel.to_string_lossy().replace('\\', "/").to_ascii_lowercase());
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
        if retire_extra_release_files {
            journal.retire_extra_release_files(install_dir, &keep_rels, preserve_native)?;
        }
        for (file, dest, bytes, running) in launchers {
            journal.replace(dest, file, bytes, running)?;
        }
        after_replace(target)?;
        Ok(())
    })();
    if let Err(error) = result {
        return Err(journal.restore(error));
    }
    let _ = remove_update_journal(install_dir);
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
    dirs.push(install_dir.to_path_buf());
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
    if let Some(vault) = crate::pcsetup::default_saves_vault_dir() {
        dirs.push(vault);
    }
    if let Some(persistent) = crate::pcsetup::persistent_appdata_data_dir() {
        dirs.push(persistent);
    }
    for source in crate::pcsetup::find_saves(&install_dir.join("data"), extra_data_dirs.first().map(PathBuf::as_path)) {
        if !source.data_dir.as_os_str().is_empty() && !dirs.iter().any(|d| d == &source.data_dir) {
            dirs.push(source.data_dir);
        }
    }
    dirs
}

struct UpdateRestartHooks<'a> {
    current_exe: &'a Path,
    current_version: &'a str,
    allow_local_http: bool,
    mirror_override: Option<&'a Path>,
    on_progress: &'a mut dyn FnMut(&str, String, u64, Option<u64>),
    relaunch: &'a mut dyn FnMut(&Path, &[&str]) -> Result<()>,
}

fn stage_and_restart_update(
    app: &AppHandle,
    core_exe: &Path,
    extra_data_dirs: &[PathBuf],
    base_hint: &Path,
    info: UpdateInfo,
    pre_restart: impl FnOnce() -> Result<()>,
) -> Result<UpdateInfo> {
    let current_exe = std::env::current_exe().context("Locating current launcher executable")?;
    let mirror = crate::pcsetup::default_pre_update_backup_mirror();
    let mut on_progress = |stage: &str, message: String, bytes: u64, total: Option<u64>| {
        emit_progress(app, stage, message, bytes, total);
    };
    let mut relaunch = |launch_target: &Path, args: &[&str]| -> Result<()> {
        process::command(launch_target)
            .args(args)
            .spawn()
            .with_context(|| format!("Relaunching {}", launch_target.display()))?;
        Ok(())
    };
    let out = stage_and_restart_update_with_hooks(
        core_exe,
        extra_data_dirs,
        base_hint,
        info,
        UpdateRestartHooks {
            current_exe: &current_exe,
            current_version: CURRENT_VERSION,
            allow_local_http: false,
            mirror_override: mirror.as_deref(),
            on_progress: &mut on_progress,
            relaunch: &mut relaunch,
        },
        pre_restart,
    )?;
    app.exit(0);
    Ok(out)
}

fn stage_and_restart_update_with_hooks(
    core_exe: &Path,
    extra_data_dirs: &[PathBuf],
    base_hint: &Path,
    info: UpdateInfo,
    hooks: UpdateRestartHooks<'_>,
    pre_restart: impl FnOnce() -> Result<()>,
) -> Result<UpdateInfo> {
    let current_exe = hooks.current_exe;
    let install_dir = current_exe
        .parent()
        .context("Missing DukkanGames Port install directory")?;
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
    remove_file_with_retry(&append_suffix(current_exe, ".old"));
    remove_file_with_retry(&append_suffix(current_exe, ".new"));

    ensure!(!crate::native::running(), crate::native::RUNNING);
    let _ = crate::native::stop_later(&install_dir.join(crate::native::FOLDER));

    let cfg = crate::config::Config::read_saved(base_hint)
        .ok()
        .flatten()
        .or_else(|| crate::config::Config::read_saved(install_dir).ok().flatten())
        .unwrap_or_else(|| crate::config::Config::initial(base_hint));
    let cache_dir = crate::config::resolve_native_cache_dir(&cfg.paths.cache_dir);
    let save_candidates = collect_save_backup_candidates(install_dir, extra_data_dirs);
    let has_saves = save_candidates
        .iter()
        .any(|dir| !dir.as_os_str().is_empty() && crate::pcsetup::has_saved_game_data(dir));
    let snapshot_headroom = measure_install_release_bytes(install_dir).max(PREVIOUS_UPDATE_HEADROOM_BYTES);
    let mut owned_extras: Vec<(PathBuf, u64)> = vec![(base_hint.to_path_buf(), snapshot_headroom)];
    owned_extras.extend(native_space_extras(install_dir, &cfg));
    let extras: Vec<(&Path, u64)> = owned_extras.iter().map(|(p, b)| (p.as_path(), *b)).collect();
    let space = assess_update_space_for_paths_with_extras(
        install_dir,
        &cache_dir,
        hooks.mirror_override,
        has_saves,
        info.asset_size,
        false,
        &extras,
    );
    ensure!(
        space.ok,
        "{}",
        format_space_error(&space, "update DukkanGames Port and prepare Native pipelines")
    );

    let client = http_client(Duration::from_secs(1800), hooks.allow_local_http)?;
    let temp =
        download_verified_zip_with_progress(&client, &info, install_dir, &mut *hooks.on_progress)?;

    (hooks.on_progress)(
        "backing_up_saves",
        "Backing up your game saves before updating…".to_owned(),
        0,
        None,
    );
    crate::pcsetup::backup_saves_before_update_with_mirror(
        &info.latest_version,
        &save_candidates,
        hooks.mirror_override,
    )
    .context("Backing up your game saves before updating DukkanGames Port")?;

    (hooks.on_progress)(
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

    (hooks.on_progress)(
        "snapshotting",
        "Saving rollback snapshot of your current version…".to_owned(),
        0,
        None,
    );
    capture_previous_update_snapshot(base_hint, install_dir, hooks.current_version, &info.latest_version)
        .context("Saving pre-update rollback snapshot")?;

    let latest_version = info.latest_version.clone();
    let on_progress = hooks.on_progress;
    let relaunch = hooks.relaunch;
    apply_transactional_update(&extracted, install_dir, Some(current_exe), |target| {
        pre_restart()?;
        on_progress(
            "restarting",
            format!("Updated to v{latest_version} — restarting DukkanGames Port…"),
            0,
            None,
        );
        let launch_target = target.unwrap_or(current_exe);
        relaunch(launch_target, &["--wait-ms", "450"])?;
        Ok(())
    })?;
    Ok(info)
}

fn install_discovered_update_with_hooks(
    core_exe: &Path,
    extra_data_dirs: &[PathBuf],
    base_hint: &Path,
    info: UpdateInfo,
    hooks: UpdateRestartHooks<'_>,
) -> Result<UpdateInfo> {
    if !info.update_available {
        bail!("DukkanGames Port v{} is already up to date", info.current_version);
    }
    let promoted_to_stable = !is_experimental_tag(&format!("v{}", info.latest_version))
        && crate::config::Config::read_saved(base_hint)
            .ok()
            .flatten()
            .is_some_and(|c| c.update_channel.eq_ignore_ascii_case("experimental"));
    let save_base = base_hint.to_path_buf();
    stage_and_restart_update_with_hooks(core_exe, extra_data_dirs, base_hint, info, hooks, move || {
        if promoted_to_stable && let Ok(mut cfg) = crate::config::Config::load(&save_base) {
            cfg.update_channel = "stable".to_owned();
            cfg.save(&save_base)?;
        }
        Ok(())
    })
}

/// Download, Ed25519 + SHA-256 verify, back up player saves, extract, self-replace, and relaunch.
pub fn install_and_restart_with_data_dirs(
    app: &AppHandle,
    core_exe: &Path,
    extra_data_dirs: &[PathBuf],
) -> Result<UpdateInfo> {
    let base_hint = extra_data_dirs
        .first()
        .and_then(|d| d.parent())
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| {
            std::env::current_exe()
                .ok()
                .and_then(|exe| exe.parent().map(Path::to_path_buf))
                .unwrap_or_default()
        });
    let info = check_for_base(&base_hint)?;
    let current_exe = std::env::current_exe().context("Locating current launcher executable")?;
    let mirror = crate::pcsetup::default_pre_update_backup_mirror();
    let mut on_progress = |stage: &str, message: String, bytes: u64, total: Option<u64>| {
        emit_progress(app, stage, message, bytes, total);
    };
    let mut relaunch = |launch_target: &Path, args: &[&str]| -> Result<()> {
        process::command(launch_target)
            .args(args)
            .spawn()
            .with_context(|| format!("Relaunching {}", launch_target.display()))?;
        Ok(())
    };
    let out = install_discovered_update_with_hooks(
        core_exe,
        extra_data_dirs,
        &base_hint,
        info,
        UpdateRestartHooks {
            current_exe: &current_exe,
            current_version: CURRENT_VERSION,
            allow_local_http: false,
            mirror_override: mirror.as_deref(),
            on_progress: &mut on_progress,
            relaunch: &mut relaunch,
        },
    )?;
    app.exit(0);
    Ok(out)
}

/// Switch between the `stable` and `experimental` release channels, intentionally bypassing the
/// same-channel `!info.update_available` guard so Experimental -> Stable downgrades are allowed.
pub fn switch_release_channel_with_data_dirs(
    app: &AppHandle,
    core_exe: &Path,
    extra_data_dirs: &[PathBuf],
    channel: &str,
    expected_tag: &str,
) -> Result<UpdateInfo> {
    let norm = channel.trim().to_ascii_lowercase();
    match norm.as_str() {
        "experimental" => {
            ensure!(
                is_experimental_tag(expected_tag),
                "Expected experimental tag matching vX.Y.Z-exp.N, got: {expected_tag}"
            );
        }
        "stable" => {
            ensure!(
                !expected_tag.trim().is_empty() && !is_experimental_tag(expected_tag),
                "Expected non-experimental stable tag, got: {expected_tag}"
            );
        }
        _ => bail!("Invalid release channel: {channel}"),
    }

    let base_hint = extra_data_dirs
        .first()
        .and_then(|d| d.parent())
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| {
            std::env::current_exe()
                .ok()
                .and_then(|exe| exe.parent().map(Path::to_path_buf))
                .unwrap_or_default()
        });
    let mut cfg = crate::config::Config::load(&base_hint)?;

    let info = fetch_tagged_release(REPO, expected_tag, None, false, UPDATE_PUBLIC_KEY)?;
    let save_base = base_hint.clone();
    stage_and_restart_update(app, core_exe, extra_data_dirs, &base_hint, info, move || {
        cfg.update_channel = norm;
        cfg.save(&save_base)
    })
}

fn classic_backup_dir(base: &Path) -> PathBuf {
    base.join(CLASSIC_BACKUP_DIR)
}

fn classic_manifest_path(base: &Path) -> PathBuf {
    classic_backup_dir(base).join(CLASSIC_MANIFEST_NAME)
}

fn detect_classic_version_from_receipt(receipt: &serde_json::Value) -> (String, String) {
    let build_id = receipt
        .get("fingerprint")
        .and_then(|fp| fp.get("buildId"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim();
    if build_id.starts_with("2764303")
        || build_id.starts_with("a29e3ad")
        || build_id.starts_with("4cfcbbe")
        || build_id.starts_with("a5db771")
        || build_id.starts_with("LEG")
    {
        return (DEFAULT_CLASSIC_VERSION.to_owned(), DEFAULT_CLASSIC_TAG.to_owned());
    }
    (DEFAULT_CLASSIC_VERSION.to_owned(), DEFAULT_CLASSIC_TAG.to_owned())
}

fn detect_classic_version_from_receipt_or_config(
    base: &Path,
    receipt: &serde_json::Value,
) -> (String, String) {
    let extract = |val: &serde_json::Value| -> Option<(String, String)> {
        let ver = val
            .get("classicPortVersion")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())?;
        let tag = val
            .get("classicPortTag")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| format!("v{ver}"));
        Some((ver.to_owned(), tag))
    };

    if let Ok(bytes) = fs::read(base.join("launcher-config.json"))
        && let Ok(cfg_json) = serde_json::from_slice::<serde_json::Value>(&bytes)
        && let Some(found) = extract(&cfg_json)
    {
        return found;
    }
    if let Some(found) = extract(receipt) {
        return found;
    }
    detect_classic_version_from_receipt(receipt)
}

fn is_classic_receipt_json(receipt: &serde_json::Value) -> bool {
    let Some(fp) = receipt.get("fingerprint") else {
        return false;
    };
    let schema_version = fp
        .get("schemaVersion")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    let shader_abi_sig = fp
        .get("shaderAbiSig")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    schema_version < 2 || !shader_abi_sig.contains("lmb-v061-packfile-v1:")
}

fn has_classic_shader_cache(base: &Path) -> bool {
    let dir_non_empty = |dir: &Path| -> bool {
        dir.is_dir()
            && fs::read_dir(dir)
                .ok()
                .is_some_and(|mut it| it.next().is_some())
    };
    if dir_non_empty(&base.join("cache")) {
        return true;
    }
    let cfg_path = classic_backup_dir(base).join("launcher-config.json");
    if let Ok(bytes) = fs::read(&cfg_path)
        && let Ok(val) = serde_json::from_slice::<serde_json::Value>(&bytes)
        && let Some(cache_raw) = val
            .get("paths")
            .and_then(|p| p.get("cacheDir"))
            .and_then(|c| c.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
    {
        let p = Path::new(cache_raw);
        let is_non_classic = p
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| {
                n.eq_ignore_ascii_case("cache-v06") || n.eq_ignore_ascii_case("cache-native")
            });
        if !is_non_classic {
            return dir_non_empty(p);
        }
    }
    false
}

fn sha256_hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

#[allow(dead_code)]
fn manifest_has_verified_classic_binaries(
    base: &Path,
    manifest: &ClassicBackupManifest,
) -> bool {
    let backup_dir = classic_backup_dir(base);
    let mut has_engine = false;
    for entry in &manifest.files {
        let rel = entry.rel_path.replace('\\', "/");
        if rel.eq_ignore_ascii_case("DukkanGamesEngine.exe") {
            let p = backup_dir.join("DukkanGamesEngine.exe");
            if let Ok(bytes) = fs::read(&p)
                && sha256_hex(&bytes) == entry.sha256.to_ascii_lowercase()
            {
                has_engine = true;
            }
        }
    }
    has_engine
}

#[allow(dead_code)]
fn needs_classic_snapshot_capture(base: &Path) -> bool {
    let receipt_src = base.join("shader-prep-receipt.json");
    let Ok(receipt_bytes) = fs::read(&receipt_src) else {
        return false;
    };
    let Ok(receipt_json) = serde_json::from_slice::<serde_json::Value>(&receipt_bytes) else {
        return false;
    };
    if !is_classic_receipt_json(&receipt_json) {
        return false;
    }
    let manifest_path = classic_manifest_path(base);
    if let Ok(bytes) = fs::read(&manifest_path)
        && let Ok(existing) = serde_json::from_slice::<ClassicBackupManifest>(&bytes)
        && manifest_has_verified_classic_binaries(base, &existing)
    {
        return false;
    }
    true
}

fn copy_file_into_classic_backup(
    src: &Path,
    backup_dir: &Path,
    rel_path: &str,
) -> Result<ClassicBackupFile> {
    let bytes = fs::read(src).with_context(|| format!("Reading {}", src.display()))?;
    let dest = backup_dir.join(rel_path);
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("Creating {}", parent.display()))?;
    }
    crate::settings::atomic_write(&dest, &bytes)
        .with_context(|| format!("Writing {}", dest.display()))?;
    Ok(ClassicBackupFile {
        rel_path: rel_path.replace('\\', "/"),
        sha256: sha256_hex(&bytes),
    })
}

/// Captures a one-time snapshot of a pre-0.8.0 classic `shader-prep-receipt.json`,
/// `launcher-config.json`, classic binaries (`DukkanGamesEngine.exe`, `DukkanGamesPort.exe`),
/// and `shader-replace/` files into `<base>/classic-backup/` before v0.8.0 overwrites them.
pub fn capture_classic_snapshot(base: &Path) -> Result<bool> {
    let receipt_src = base.join("shader-prep-receipt.json");
    if !receipt_src.is_file() {
        return Ok(false);
    }
    let receipt_bytes = fs::read(&receipt_src)
        .with_context(|| format!("Reading {}", receipt_src.display()))?;
    let Ok(receipt_json) = serde_json::from_slice::<serde_json::Value>(&receipt_bytes) else {
        return Ok(false);
    };
    if !is_classic_receipt_json(&receipt_json) {
        return Ok(false);
    }

    let manifest_path = classic_manifest_path(base);
    if let Ok(bytes) = fs::read(&manifest_path)
        && serde_json::from_slice::<ClassicBackupManifest>(&bytes).is_ok()
    {
        return Ok(false);
    }

    let backup_dir = classic_backup_dir(base);
    fs::create_dir_all(&backup_dir)
        .with_context(|| format!("Creating {}", backup_dir.display()))?;

    crate::settings::atomic_write(&backup_dir.join("shader-prep-receipt.json"), &receipt_bytes)?;

    let cfg_src = base.join("launcher-config.json");
    let has_classic_config = if cfg_src.is_file() {
        let cfg_bytes = fs::read(&cfg_src)
            .with_context(|| format!("Reading {}", cfg_src.display()))?;
        crate::settings::atomic_write(&backup_dir.join("launcher-config.json"), &cfg_bytes)?;
        true
    } else {
        false
    };

    let mut files = Vec::new();
    let mut classic_exe_captured = false;
    let engine_src = base.join("DukkanGamesEngine.exe");
    let port_src = base.join("DukkanGamesPort.exe");
    // Never capture v0.8.0's own binaries as Classic if a user upgraded straight from .4 skipping .5.
    let running_id = std::env::current_exe()
        .ok()
        .and_then(|p| installed_build_id(&p));
    let disk_port_id = installed_build_id(&port_src);
    let disk_matches_running = running_id.is_some() && running_id == disk_port_id;
    if !disk_matches_running && engine_src.is_file() {
        files.push(copy_file_into_classic_backup(
            &engine_src,
            &backup_dir,
            "DukkanGamesEngine.exe",
        )?);
        classic_exe_captured = true;
    }
    if !disk_matches_running && port_src.is_file() {
        files.push(copy_file_into_classic_backup(
            &port_src,
            &backup_dir,
            "DukkanGamesPort.exe",
        )?);
    }
    if !disk_matches_running {
        let shader_dir = base.join("shader-replace");
        if shader_dir.is_dir() {
            fn collect_shader_files(
                root: &Path,
                dir: &Path,
                backup_dir: &Path,
                out: &mut Vec<ClassicBackupFile>,
            ) -> Result<()> {
                for entry in fs::read_dir(dir)
                    .with_context(|| format!("Reading {}", dir.display()))?
                {
                    let entry = entry?;
                    let path = entry.path();
                    if path.is_dir() {
                        collect_shader_files(root, &path, backup_dir, out)?;
                    } else if path.is_file() {
                        let rel_sub = path
                            .strip_prefix(root)
                            .unwrap_or(&path)
                            .to_string_lossy()
                            .replace('\\', "/");
                        let rel = format!("shader-replace/{rel_sub}");
                        out.push(copy_file_into_classic_backup(&path, backup_dir, &rel)?);
                    }
                }
                Ok(())
            }
            collect_shader_files(&shader_dir, &shader_dir, &backup_dir, &mut files)?;
        }
    }

    let (classic_version, classic_tag) =
        detect_classic_version_from_receipt_or_config(base, &receipt_json);
    let captured_at_unix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let manifest = ClassicBackupManifest {
        classic_version,
        classic_tag,
        confirmed_upgrade: false,
        captured_at_unix,
        has_classic_receipt: true,
        has_classic_config,
        classic_exe_captured,
        files,
    };
    let mut manifest_bytes = serde_json::to_vec_pretty(&manifest)
        .context("Serializing classic backup manifest")?;
    manifest_bytes.push(b'\n');
    crate::settings::atomic_write(&manifest_path, &manifest_bytes)?;
    Ok(true)
}

/// Safely and idempotently retires only exact `LEGACY_RETIRED_VODKA_SHADERS` files directly under
/// `<base>/shader-replace/` (e.g. after a direct `.4 -> v0.8.0` update), keeping custom user shaders
/// and Classic `cache/` untouched.
pub fn retire_legacy_shaders_on_boot(base: &Path) -> Result<usize> {
    let shader_dir = base.join("shader-replace");
    if !shader_dir.is_dir() {
        return Ok(0);
    }
    let mut removed = 0usize;
    for entry in fs::read_dir(&shader_dir)
        .with_context(|| format!("Reading {}", shader_dir.display()))?
    {
        let entry = entry?;
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
        let is_retired = name
            .rsplit_once('.')
            .is_some_and(|(stem, _)| LEGACY_RETIRED_VODKA_SHADERS.contains(&stem));
        if is_retired {
            fs::remove_file(&path)
                .with_context(|| format!("Retiring legacy shader {}", path.display()))?;
            removed += 1;
        }
    }
    Ok(removed)
}

pub fn classic_rollback_status(_base: &Path) -> ClassicRollbackStatus {
    ClassicRollbackStatus {
        available: false,
        classic_version: String::new(),
        classic_tag: String::new(),
        confirmed_upgrade: false,
        has_classic_cache: false,
        captured_at_unix: None,
    }
}

pub fn confirm_new_port_upgrade(base: &Path) -> Result<()> {
    let manifest_path = classic_manifest_path(base);
    let bytes = fs::read(&manifest_path)
        .with_context(|| format!("Reading {}", manifest_path.display()))?;
    let mut manifest: ClassicBackupManifest = serde_json::from_slice(&bytes)
        .with_context(|| format!("Parsing {}", manifest_path.display()))?;
    manifest.confirmed_upgrade = true;
    let mut out = serde_json::to_vec_pretty(&manifest)
        .context("Serializing classic backup manifest")?;
    out.push(b'\n');
    crate::settings::atomic_write(&manifest_path, &out)?;
    Ok(())
}

fn restore_classic_user_files(base: &Path, install_dir: &Path) -> Result<()> {
    let backup_dir = classic_backup_dir(base);
    let receipt_backup = backup_dir.join("shader-prep-receipt.json");
    ensure!(
        receipt_backup.is_file(),
        "Classic shader receipt backup is missing"
    );
    let receipt_bytes = fs::read(&receipt_backup)
        .with_context(|| format!("Reading {}", receipt_backup.display()))?;

    crate::settings::atomic_write(&install_dir.join("shader-prep-receipt.json"), &receipt_bytes)?;
    let same_dir = fs::canonicalize(base).ok() == fs::canonicalize(install_dir).ok()
        || base == install_dir;
    if !same_dir {
        crate::settings::atomic_write(&base.join("shader-prep-receipt.json"), &receipt_bytes)?;
    }

    let cfg_backup = backup_dir.join("launcher-config.json");
    if cfg_backup.is_file() {
        let mut cfg_bytes = fs::read(&cfg_backup)
            .with_context(|| format!("Reading {}", cfg_backup.display()))?;
        let active_data_dir = crate::config::Config::read_saved(base)
            .ok()
            .flatten()
            .or_else(|| crate::config::Config::read_saved(install_dir).ok().flatten())
            .map(|c| c.paths.data_dir)
            .filter(|d| !d.as_os_str().is_empty() && crate::pcsetup::has_saved_game_data(d));
        if let Some(active_data) = active_data_dir
            && let Ok(mut parsed) = serde_json::from_slice::<serde_json::Value>(&cfg_bytes)
        {
            let classic_data = parsed
                .get("paths")
                .and_then(|p| p.get("dataDir"))
                .and_then(|d| d.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(PathBuf::from);
            let classic_has_saves = classic_data
                .as_ref()
                .is_some_and(|d| crate::pcsetup::has_saved_game_data(d));
            if !classic_has_saves
                && let Some(paths_obj) = parsed.get_mut("paths").and_then(|p| p.as_object_mut())
            {
                paths_obj.insert(
                    "dataDir".to_owned(),
                    serde_json::Value::String(active_data.to_string_lossy().into_owned()),
                );
                if let Ok(mut updated) = serde_json::to_vec_pretty(&parsed) {
                    updated.push(b'\n');
                    cfg_bytes = updated;
                }
            }
        }
        crate::settings::atomic_write(&base.join("launcher-config.json"), &cfg_bytes)?;
        if !same_dir && install_dir.join("launcher-config.json").is_file() {
            crate::settings::atomic_write(&install_dir.join("launcher-config.json"), &cfg_bytes)?;
        }
    }
    Ok(())
}

fn verified_offline_classic_files(
    base: &Path,
    manifest: &ClassicBackupManifest,
) -> Option<(ExtractedArchive, u64)> {
    if manifest.files.is_empty() {
        return None;
    }
    let backup_dir = classic_backup_dir(base);
    let mut has_engine = false;
    let mut launcher_bytes = None;
    let mut entries = Vec::new();
    let mut new_shader_files = std::collections::HashSet::new();
    let mut total_bytes = 0u64;

    for item in &manifest.files {
        let rel = item.rel_path.replace('\\', "/");
        if rel.is_empty() || rel.contains("..") || rel.starts_with('/') {
            return None;
        }
        let disk_path = backup_dir.join(&rel);
        let bytes = fs::read(&disk_path).ok()?;
        if sha256_hex(&bytes) != item.sha256.to_ascii_lowercase() {
            return None;
        }
        total_bytes = total_bytes.saturating_add(bytes.len() as u64);
        if rel.eq_ignore_ascii_case("DukkanGamesPort.exe") {
            launcher_bytes = Some(bytes);
        } else if rel.eq_ignore_ascii_case("DukkanGamesEngine.exe") {
            has_engine = true;
            entries.push((PathBuf::from("DukkanGamesEngine.exe"), bytes));
        } else if let Some(name) = rel.strip_prefix("shader-replace/") {
            if name.contains('/') || name.is_empty() {
                return None;
            }
            new_shader_files.insert(PathBuf::from(name.to_ascii_lowercase()));
            entries.push((PathBuf::from(&rel), bytes));
        }
    }

    if !has_engine {
        return None;
    }
    let launcher = launcher_bytes?;
    Some((
        ExtractedArchive {
            entries,
            launcher,
            new_shader_files,
        },
        total_bytes,
    ))
}

/// Restores the Classic Port release offline from `<base>/classic-backup/` when complete and
/// SHA-256 verified, or falls back to downloading & Ed25519-verifying the tagged release online.
#[allow(dead_code)]
pub fn rollback_to_classic_port(
    app: &AppHandle,
    base: &Path,
    core_exe: &Path,
    extra_data_dirs: &[PathBuf],
) -> Result<UpdateInfo> {
    let manifest_bytes = fs::read(classic_manifest_path(base))
        .context("Classic Port backup manifest not found")?;
    let manifest: ClassicBackupManifest = serde_json::from_slice(&manifest_bytes)
        .context("Invalid Classic Port backup manifest")?;
    ensure!(
        classic_backup_dir(base).join("shader-prep-receipt.json").is_file(),
        "Classic Port shader receipt backup is missing"
    );

    let current_exe = std::env::current_exe().context("Locating current launcher executable")?;
    let install_dir = current_exe
        .parent()
        .context("Missing DukkanGames Port install directory")?;
    let local_core = install_dir.join("DukkanGamesEngine.exe");
    ensure!(
        current_exe
            .file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case("DukkanGamesPort.exe"))
            && local_core.is_file()
            && (core_exe.as_os_str().is_empty()
                || (core_exe.canonicalize().ok() == local_core.canonicalize().ok()
                    && local_core.exists())),
        "Keep DukkanGamesPort.exe beside DukkanGamesEngine.exe before switching back."
    );
    remove_file_with_retry(&append_suffix(&current_exe, ".old"));
    remove_file_with_retry(&append_suffix(&current_exe, ".new"));

    let save_candidates = collect_save_backup_candidates(install_dir, extra_data_dirs);
    let has_saves = save_candidates
        .iter()
        .any(|dir| !dir.as_os_str().is_empty() && crate::pcsetup::has_saved_game_data(dir));
    let mirror = crate::pcsetup::default_pre_update_backup_mirror();

    // 100% offline path when classic-backup/ has complete, SHA-256 verified binaries.
    if let Some((extracted, total_bytes)) = verified_offline_classic_files(base, &manifest) {
        let rollback_space = assess_update_space_for_paths(
            install_dir,
            Path::new(""),
            mirror.as_deref(),
            has_saves,
            Some(total_bytes),
            false,
        );
        ensure!(
            rollback_space.ok,
            "{}",
            format_space_error(&rollback_space, "switch back to Classic Port")
        );

        emit_progress(
            app,
            "backing_up_saves",
            "Backing up your game saves before switching…",
            0,
            None,
        );
        crate::pcsetup::backup_saves_before_update(&manifest.classic_version, &save_candidates)
            .context("Backing up your game saves before switching to Classic Port")?;

        emit_progress(
            app,
            "installing",
            format!("Restoring Classic Port v{} offline…", manifest.classic_version),
            0,
            None,
        );
        let _ = retire_legacy_shaders_on_boot(install_dir);
        apply_transactional_update(&extracted, install_dir, Some(&current_exe), |target| {
            restore_classic_user_files(base, install_dir)?;
            emit_progress(
                app,
                "restarting",
                format!(
                    "Restored Classic Port v{} — restarting…",
                    manifest.classic_version
                ),
                0,
                None,
            );
            let launch_target = target.unwrap_or(&current_exe);
            process::command(launch_target)
                .args(["--wait-ms", "450"])
                .spawn()
                .with_context(|| format!("Relaunching {}", launch_target.display()))?;
            Ok(())
        })?;
        let info = UpdateInfo {
            signed_digest: None,
            current_version: CURRENT_VERSION.to_owned(),
            latest_version: manifest.classic_version,
            update_available: false,
            release_name: format!("Classic Port {}", manifest.classic_tag),
            release_url: String::new(),
            notes: String::new(),
            asset_url: None,
            asset_size: Some(total_bytes),
            checksums_url: None,
            checksums_sig_url: None,
            source: "Offline Backup".to_owned(),
            space_check: Some(rollback_space),
        };
        app.exit(0);
        return Ok(info);
    }

    // Online fallback when offline classic binaries are missing or fail integrity check.
    emit_progress(
        app,
        "checking",
        format!("Verifying Classic Port v{} release…", manifest.classic_version),
        0,
        None,
    );
    let info = fetch_tagged_release(
        REPO,
        &manifest.classic_tag,
        None,
        false,
        UPDATE_PUBLIC_KEY,
    )?;

    let rollback_space = assess_update_space_for_paths(
        install_dir,
        Path::new(""),
        mirror.as_deref(),
        has_saves,
        info.asset_size,
        false,
    );
    ensure!(
        rollback_space.ok,
        "{}",
        format_space_error(&rollback_space, "switch back to Classic Port")
    );

    let client = http_client(Duration::from_secs(1800), false)?;
    let temp = download_verified_zip(app, &client, &info, install_dir)?;

    emit_progress(
        app,
        "backing_up_saves",
        "Backing up your game saves before switching…",
        0,
        None,
    );
    crate::pcsetup::backup_saves_before_update(&info.latest_version, &save_candidates)
        .context("Backing up your game saves before switching to Classic Port")?;

    emit_progress(
        app,
        "installing",
        format!("Restoring Classic Port v{}…", info.latest_version),
        0,
        None,
    );
    let archive_file = temp
        .reopen()
        .context("Reopening downloaded Classic Port archive")?;
    let extracted = read_release_archive(archive_file)?;
    drop(temp);
    apply_transactional_update(&extracted, install_dir, Some(&current_exe), |target| {
        restore_classic_user_files(base, install_dir)?;
        emit_progress(
            app,
            "restarting",
            format!("Restored Classic Port v{} — restarting…", info.latest_version),
            0,
            None,
        );
        let launch_target = target.unwrap_or(&current_exe);
        process::command(launch_target)
            .args(["--wait-ms", "450"])
            .spawn()
            .with_context(|| format!("Relaunching {}", launch_target.display()))?;
        Ok(())
    })?;
    app.exit(0);
    Ok(info)
}

fn previous_backup_dir(base: &Path) -> PathBuf {
    base.join(PREVIOUS_BACKUP_DIR)
}

fn previous_manifest_path(base: &Path) -> PathBuf {
    previous_backup_dir(base).join(PREVIOUS_MANIFEST_NAME)
}

fn unique_previous_temp_name(kind: &str) -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let seq = PREVIOUS_TEMP_SEQ.fetch_add(1, AtomicOrdering::Relaxed);
    format!(".previous-update-{kind}-{}-{nanos}-{seq}", std::process::id())
}

/// Best-effort cleanup of stale staging/old/consumed directories left by interrupted
/// previous-update snapshot captures or rollbacks.
pub fn sweep_previous_update_temp_dirs(base: &Path) {
    let Ok(rd) = fs::read_dir(base) else {
        return;
    };
    for entry in rd.flatten() {
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if name_str.starts_with(".previous-update-staging-")
            || name_str.starts_with(".previous-update-old-")
            || name_str.starts_with(".previous-update-consumed-")
        {
            let path = entry.path();
            if let Ok(Some(meta)) = checked_metadata(&path)
                && meta.is_dir()
            {
                let _ = fs::remove_dir_all(&path);
            }
        }
    }
}

fn collect_install_release_files(install_dir: &Path) -> Result<Vec<(PathBuf, PathBuf)>> {
    let mut out = Vec::new();
    let Ok(rd) = fs::read_dir(install_dir) else {
        return Ok(out);
    };
    for entry in rd {
        let entry = entry?;
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        let path = entry.path();
        if matches!(
            name_str.to_ascii_lowercase().as_str(),
            "scripts" | "licenses" | "presets" | "docs" | "shader-replace" | "native"
        ) {
            let Some(meta) = checked_metadata(&path)? else {
                continue;
            };
            if !meta.is_dir() {
                continue;
            }
            let mut stack = vec![path];
            while let Some(dir) = stack.pop() {
                for child in fs::read_dir(&dir)
                    .with_context(|| format!("Reading {}", dir.display()))?
                {
                    let child = child?;
                    let child_path = child.path();
                    let Some(cmeta) = checked_metadata(&child_path)? else {
                        continue;
                    };
                    let rel = child_path
                        .strip_prefix(install_dir)
                        .context("Computing relative release path")?;
                    if cmeta.is_dir() {
                        let rel_lower = rel.to_string_lossy().replace('\\', "/").to_ascii_lowercase();
                        if !is_protected_user_path(rel) || rel_lower == "native/d3d12" {
                            stack.push(child_path);
                        }
                    } else if cmeta.is_file() {
                        let rel_str = rel.to_string_lossy().replace('\\', "/");
                        if let Some(clean_rel) = allowed_release_entry(&rel_str)
                            && !is_protected_user_path(&clean_rel)
                        {
                            out.push((child_path, clean_rel));
                        }
                    }
                }
            }
            continue;
        }
        if is_protected_user_path(Path::new(&*name_str)) {
            continue;
        }
        if allowed_release_entry(&name_str).is_some() {
            let Some(meta) = checked_metadata(&path)? else {
                continue;
            };
            ensure!(
                meta.is_file(),
                "Release entry is not a regular file: {}",
                path.display()
            );
            out.push((path, PathBuf::from(&*name_str)));
        }
    }
    Ok(out)
}

fn measure_install_release_bytes(install_dir: &Path) -> u64 {
    let Ok(files) = collect_install_release_files(install_dir) else {
        return 0;
    };
    files
        .into_iter()
        .filter_map(|(path, _)| fs::symlink_metadata(&path).ok().map(|m| m.len()))
        .fold(0u64, u64::saturating_add)
}

/// Captures an offline snapshot of the current release binaries/assets in `install_dir`
/// into `<base>/previous-update-backup/`, retaining only the single latest previous update
/// and excluding all protected user configs, saves, bindings, mappings, and mods.
pub fn capture_previous_update_snapshot(
    base: &Path,
    install_dir: &Path,
    previous_version: &str,
    target_version: &str,
) -> Result<bool> {
    if previous_version.trim().is_empty() {
        return Ok(false);
    }
    fs::create_dir_all(base).with_context(|| format!("Creating {}", base.display()))?;
    sweep_previous_update_temp_dirs(base);

    let engine_path = install_dir.join("DukkanGamesEngine.exe");
    let port_path = install_dir.join("DukkanGamesPort.exe");
    if !checked_metadata(&engine_path)?.is_some_and(|m| m.is_file())
        || !checked_metadata(&port_path)?.is_some_and(|m| m.is_file())
    {
        return Ok(false);
    }

    let release_files = collect_install_release_files(install_dir)?;
    let has_engine = release_files
        .iter()
        .any(|(_, rel)| rel == Path::new("DukkanGamesEngine.exe"));
    let has_port = release_files
        .iter()
        .any(|(_, rel)| rel == Path::new("DukkanGamesPort.exe"));
    if !has_engine || !has_port {
        return Ok(false);
    }

    let staging_dir = base.join(unique_previous_temp_name("staging"));
    fs::create_dir_all(&staging_dir)
        .with_context(|| format!("Creating {}", staging_dir.display()))?;

    let staged_result = (|| -> Result<()> {
        let mut files = Vec::with_capacity(release_files.len());
        for (src_path, clean_rel) in release_files {
            let rel_str = clean_rel.to_string_lossy().replace('\\', "/");
            ensure!(
                allowed_release_entry(&rel_str).is_some() && !is_protected_user_path(&clean_rel),
                "Refusing to snapshot non-release or protected file: {}",
                src_path.display()
            );
            let bytes = fs::read(&src_path)
                .with_context(|| format!("Reading {} for rollback snapshot", src_path.display()))?;
            let size = bytes.len() as u64;
            let sha256 = sha256_hex(&bytes);
            let dest = staging_dir.join(&clean_rel);
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent)
                    .with_context(|| format!("Creating {}", parent.display()))?;
            }
            let mut out = File::create(&dest)
                .with_context(|| format!("Creating snapshot file {}", dest.display()))?;
            out.write_all(&bytes)?;
            out.flush()?;
            out.sync_all()?;
            files.push(PreviousUpdateFile {
                rel_path: rel_str,
                sha256,
                size,
            });
        }
        files.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
        let captured_at_unix = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let manifest = PreviousUpdateManifest {
            schema_version: PREVIOUS_MANIFEST_SCHEMA_VERSION,
            previous_version: previous_version.trim().to_owned(),
            target_version: target_version.trim().to_owned(),
            captured_at_unix,
            files,
        };
        let mut manifest_bytes = serde_json::to_vec_pretty(&manifest)
            .context("Serializing previous-update manifest")?;
        manifest_bytes.push(b'\n');
        let manifest_dest = staging_dir.join(PREVIOUS_MANIFEST_NAME);
        let mut mf = File::create(&manifest_dest)
            .with_context(|| format!("Creating {}", manifest_dest.display()))?;
        mf.write_all(&manifest_bytes)?;
        mf.flush()?;
        mf.sync_all()?;
        Ok(())
    })();

    if let Err(err) = staged_result {
        let _ = fs::remove_dir_all(&staging_dir);
        return Err(err);
    }

    let backup_dir = previous_backup_dir(base);
    let old_dir = if checked_metadata(&backup_dir)?.is_some() {
        let candidate = base.join(unique_previous_temp_name("old"));
        if let Err(err) = fs::rename(&backup_dir, &candidate) {
            let _ = fs::remove_dir_all(&staging_dir);
            return Err(err).context("Rotating previous update snapshot");
        }
        Some(candidate)
    } else {
        None
    };

    if let Err(err) = fs::rename(&staging_dir, &backup_dir) {
        if let Some(old) = &old_dir {
            let _ = fs::rename(old, &backup_dir);
        }
        let _ = fs::remove_dir_all(&staging_dir);
        return Err(err).context("Activating previous update snapshot");
    }

    if let Some(old) = old_dir {
        let _ = fs::remove_dir_all(&old);
    }
    Ok(true)
}

fn checked_snapshot_leaf_metadata(
    backup_dir: &Path,
    clean_rel: &Path,
) -> Result<Option<fs::Metadata>> {
    let mut cur = backup_dir.to_path_buf();
    let mut components = clean_rel.components().peekable();
    while let Some(comp) = components.next() {
        let Component::Normal(part) = comp else {
            bail!("Invalid snapshot path component: {}", clean_rel.display());
        };
        cur.push(part);
        let Some(meta) = checked_metadata(&cur)? else {
            return Ok(None);
        };
        if components.peek().is_some() {
            ensure!(
                meta.is_dir(),
                "Snapshot parent is not a directory: {}",
                cur.display()
            );
        } else {
            return Ok(Some(meta));
        }
    }
    Ok(None)
}

pub fn previous_update_status(base: &Path) -> PreviousUpdateStatus {
    let unavailable = || PreviousUpdateStatus {
        available: false,
        previous_version: String::new(),
        target_version: String::new(),
        captured_at_unix: None,
        legacy_target_version: LEGACY_V084_VERSION.to_owned(),
        switch_mode: "online_download".to_owned(),
    };
    let backup_dir = previous_backup_dir(base);
    let Ok(Some(dir_meta)) = checked_metadata(&backup_dir) else {
        return unavailable();
    };
    if !dir_meta.is_dir() {
        return unavailable();
    }
    let manifest_path = previous_manifest_path(base);
    let Ok(Some(m_meta)) = checked_metadata(&manifest_path) else {
        return unavailable();
    };
    if !m_meta.is_file() {
        return unavailable();
    }
    let Ok(bytes) = fs::read(&manifest_path) else {
        return unavailable();
    };
    let Ok(manifest) = serde_json::from_slice::<PreviousUpdateManifest>(&bytes) else {
        return unavailable();
    };
    if manifest.schema_version != PREVIOUS_MANIFEST_SCHEMA_VERSION
        || manifest.previous_version.trim().is_empty()
        || manifest.files.is_empty()
    {
        return unavailable();
    }

    let mut seen = HashSet::with_capacity(manifest.files.len());
    let mut has_engine = false;
    let mut has_port = false;
    for item in &manifest.files {
        let Some(clean) = allowed_release_entry(&item.rel_path) else {
            return unavailable();
        };
        if is_protected_user_path(&clean) {
            return unavailable();
        }
        let norm = clean.to_string_lossy().replace('\\', "/").to_ascii_lowercase();
        if !seen.insert(norm.clone()) {
            return unavailable();
        }
        let Ok(Some(f_meta)) = checked_snapshot_leaf_metadata(&backup_dir, &clean) else {
            return unavailable();
        };
        if !f_meta.is_file() || f_meta.len() != item.size {
            return unavailable();
        }
        if norm == "dukkangamesengine.exe" && item.size > 0 {
            has_engine = true;
        } else if norm == "dukkangamesport.exe" && item.size > 0 {
            has_port = true;
        }
    }
    if !has_engine || !has_port {
        return unavailable();
    }
    let is_legacy_backup = parse_semver(&manifest.previous_version).is_some_and(|v| v.major < 1);
    PreviousUpdateStatus {
        available: true,
        previous_version: manifest.previous_version,
        target_version: manifest.target_version,
        captured_at_unix: Some(manifest.captured_at_unix),
        legacy_target_version: LEGACY_V084_VERSION.to_owned(),
        switch_mode: if is_legacy_backup {
            "offline_rollback"
        } else {
            "online_download"
        }
        .to_owned(),
    }
}

fn verified_previous_update_files(
    base: &Path,
) -> Result<(PreviousUpdateManifest, ExtractedArchive, u64)> {
    let backup_dir = previous_backup_dir(base);
    ensure!(
        checked_metadata(&backup_dir)?.is_some_and(|m| m.is_dir()),
        "Previous update snapshot folder is missing"
    );
    let manifest_path = previous_manifest_path(base);
    ensure!(
        checked_metadata(&manifest_path)?.is_some_and(|m| m.is_file()),
        "Previous update snapshot manifest is missing"
    );
    let raw = fs::read(&manifest_path)
        .with_context(|| format!("Reading {}", manifest_path.display()))?;
    let manifest: PreviousUpdateManifest = serde_json::from_slice(&raw)
        .with_context(|| format!("Parsing {}", manifest_path.display()))?;
    ensure!(
        manifest.schema_version == PREVIOUS_MANIFEST_SCHEMA_VERSION,
        "Unsupported previous update snapshot schema version {}",
        manifest.schema_version
    );
    ensure!(
        !manifest.previous_version.trim().is_empty(),
        "Previous update snapshot is missing previousVersion"
    );

    let mut seen = HashSet::with_capacity(manifest.files.len());
    let mut entries: Vec<(PathBuf, Vec<u8>)> = Vec::new();
    let mut launcher_bytes: Option<Vec<u8>> = None;
    let mut has_engine = false;
    let mut remaining = 512 * 1024 * 1024u64;
    let mut total_bytes = 0u64;

    for item in &manifest.files {
        let clean = allowed_release_entry(&item.rel_path)
            .with_context(|| format!("Disallowed snapshot entry: {}", item.rel_path))?;
        ensure!(
            !is_protected_user_path(&clean),
            "Protected user path inside snapshot: {}",
            item.rel_path
        );
        let norm = clean.to_string_lossy().replace('\\', "/").to_ascii_lowercase();
        ensure!(seen.insert(norm), "Duplicate snapshot entry: {}", item.rel_path);

        let disk_path = backup_dir.join(&clean);
        let meta = checked_snapshot_leaf_metadata(&backup_dir, &clean)?
            .with_context(|| format!("Missing snapshot file: {}", item.rel_path))?;
        ensure!(
            meta.is_file(),
            "Snapshot entry is not a regular file: {}",
            item.rel_path
        );
        ensure!(
            item.size <= MAX_RELEASE_MEMBER.min(remaining),
            "Snapshot member {} exceeds size limit",
            clean.display()
        );
        ensure!(
            meta.len() == item.size,
            "Snapshot file size mismatch for {}",
            item.rel_path
        );
        let mut bytes = Vec::with_capacity(item.size.min(MAX_RELEASE_MEMBER) as usize);
        File::open(&disk_path)?
            .take(MAX_RELEASE_MEMBER + 1)
            .read_to_end(&mut bytes)
            .with_context(|| format!("Reading snapshot file {}", disk_path.display()))?;
        ensure!(
            bytes.len() as u64 == item.size,
            "Snapshot file length changed while reading {}",
            item.rel_path
        );
        let actual_hash = sha256_hex(&bytes);
        ensure!(
            actual_hash.eq_ignore_ascii_case(&item.sha256),
            "Snapshot SHA-256 mismatch for {}: expected {}, got {actual_hash}",
            item.rel_path,
            item.sha256
        );

        remaining = remaining
            .checked_sub(item.size)
            .context("Previous update snapshot exceeds unpacked size limit")?;
        total_bytes = total_bytes.saturating_add(item.size);

        if clean == Path::new("DukkanGamesPort.exe") {
            ensure!(!bytes.is_empty(), "Snapshot DukkanGamesPort.exe is empty");
            launcher_bytes = Some(bytes);
        } else {
            if clean == Path::new("DukkanGamesEngine.exe") {
                ensure!(!bytes.is_empty(), "Snapshot DukkanGamesEngine.exe is empty");
                has_engine = true;
            }
            entries.push((clean, bytes));
        }
    }

    ensure!(has_engine, "Previous update snapshot is missing DukkanGamesEngine.exe");
    let launcher = launcher_bytes.context("Previous update snapshot is missing DukkanGamesPort.exe")?;

    entries.sort_by_key(|(rel, _)| {
        if rel == Path::new("DukkanGamesEngine.exe") {
            0
        } else if matches!(
            rel.to_str(),
            Some(
                "DukkanGamesEngine-znver5.exe"
                    | "DukkanGamesEngine-alderlake.exe"
                    | "DukkanGamesMods.exe"
            )
        ) {
            1
        } else {
            2
        }
    });

    let mut new_shader_files = HashSet::new();
    for (rel, _) in &entries {
        if let Ok(inner) = rel.strip_prefix("shader-replace") {
            let norm = PathBuf::from(inner.to_string_lossy().replace('\\', "/").to_ascii_lowercase());
            new_shader_files.insert(norm);
        }
    }

    Ok((
        manifest,
        ExtractedArchive {
            entries,
            launcher,
            new_shader_files,
        },
        total_bytes,
    ))
}

/// Downloads, Ed25519 + SHA-256 verifies, backs up player saves, preserves `native/` and
/// protected user paths, installs the signed legacy `v0.8.4-dukkangames.2` release, and relaunches.
pub fn download_and_install_legacy_v084(
    app: &AppHandle,
    base: &Path,
    core_exe: &Path,
    extra_data_dirs: &[PathBuf],
) -> Result<UpdateInfo> {
    let current_exe = std::env::current_exe().context("Locating current launcher executable")?;
    let install_dir = current_exe
        .parent()
        .context("Missing DukkanGames Port install directory")?;
    let local_core = install_dir.join("DukkanGamesEngine.exe");
    ensure!(
        current_exe
            .file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case("DukkanGamesPort.exe"))
            && local_core.is_file()
            && (core_exe.as_os_str().is_empty()
                || (core_exe.canonicalize().ok() == local_core.canonicalize().ok()
                    && local_core.exists())),
        "Keep DukkanGamesPort.exe beside DukkanGamesEngine.exe before rolling back."
    );
    remove_file_with_retry(&append_suffix(&current_exe, ".old"));
    remove_file_with_retry(&append_suffix(&current_exe, ".new"));

    ensure!(!crate::native::running(), crate::native::RUNNING);
    let _ = crate::native::stop_later(&install_dir.join(crate::native::FOLDER));

    let info = fetch_tagged_release(REPO, LEGACY_V084_BRIDGE_TAG, None, false, UPDATE_PUBLIC_KEY)
        .or_else(|_| fetch_tagged_release(REPO, LEGACY_V084_TAG, None, false, UPDATE_PUBLIC_KEY))?;
    let mirror = crate::pcsetup::default_pre_update_backup_mirror();
    let save_candidates = collect_save_backup_candidates(install_dir, extra_data_dirs);
    let has_saves = save_candidates
        .iter()
        .any(|dir| !dir.as_os_str().is_empty() && crate::pcsetup::has_saved_game_data(dir));
    let space = assess_update_space_for_paths(
        install_dir,
        Path::new(""),
        mirror.as_deref(),
        has_saves,
        info.asset_size,
        false,
    );
    ensure!(
        space.ok,
        "{}",
        format_space_error(&space, "download and install DukkanGames Port v0.8.4")
    );

    let mut on_progress = |stage: &str, message: String, bytes: u64, total: Option<u64>| {
        emit_progress(app, stage, message, bytes, total);
    };
    let client = http_client(Duration::from_secs(1800), false)?;
    let temp = download_verified_zip_with_progress(&client, &info, install_dir, &mut on_progress)?;

    on_progress(
        "backing_up_saves",
        "Backing up your game saves before switching to v0.8.4…".to_owned(),
        0,
        None,
    );
    crate::pcsetup::backup_saves_before_update_with_mirror(
        &info.latest_version,
        &save_candidates,
        mirror.as_deref(),
    )
    .context("Backing up your game saves before switching to DukkanGames Port v0.8.4")?;

    on_progress(
        "installing",
        format!("Installing DukkanGames Port v{}…", info.latest_version),
        0,
        None,
    );
    let archive_file = temp
        .reopen()
        .context("Reopening downloaded legacy update archive")?;
    let extracted = read_release_archive(archive_file)?;
    drop(temp);

    let latest_version = info.latest_version.clone();
    let base_owned = base.to_path_buf();
    let mut launch_err = None;
    apply_transactional_update_with_options(
        &extracted,
        install_dir,
        Some(&current_exe),
        true,
        true,
        |target| {
            let _ = fs::write(base_owned.join(".from-v1-rollback"), b"1\n");
            consume_previous_update_backup(&base_owned);
            on_progress(
                "restarting",
                format!("Switched to v{latest_version} — restarting DukkanGames Port…"),
                0,
                None,
            );
            let launch_target = target.unwrap_or(&current_exe);
            if let Err(err) = process::command(launch_target)
                .args(["--wait-ms", "450"])
                .spawn()
                .with_context(|| format!("Relaunching {}", launch_target.display()))
            {
                launch_err = Some(err);
            }
            Ok(())
        },
    )?;
    if let Some(err) = launch_err {
        return Err(err);
    }
    app.exit(0);
    Ok(info)
}

fn consume_previous_update_backup(base: &Path) {
    let backup_dir = previous_backup_dir(base);
    if checked_metadata(&backup_dir).ok().flatten().is_some() {
        let consumed = base.join(unique_previous_temp_name("consumed"));
        if fs::rename(&backup_dir, &consumed).is_ok() {
            let _ = fs::remove_dir_all(&consumed);
        }
    }
}

fn should_use_offline_rollback_for_legacy_v084(status: &PreviousUpdateStatus) -> bool {
    status.available
        && status.switch_mode == "offline_rollback"
        && parse_semver(&status.previous_version).is_some_and(|v| v.major < 1)
}

fn dispatch_legacy_v084_switch<T, FOffline, FOnline>(
    base: &Path,
    on_offline: FOffline,
    on_online: FOnline,
) -> Result<T>
where
    FOffline: FnOnce() -> Result<T>,
    FOnline: FnOnce() -> Result<T>,
{
    let status = previous_update_status(base);
    if should_use_offline_rollback_for_legacy_v084(&status) {
        on_offline()
    } else {
        on_online()
    }
}

/// Switches to legacy DukkanGames Port `v0.8.4`, preferring an offline rollback snapshot ONLY
/// when the snapshot actually holds a legacy `< 1.0` build and otherwise downloading the signed
/// legacy release from GitHub.
pub fn switch_to_legacy_v084(
    app: &AppHandle,
    base: &Path,
    core_exe: &Path,
    extra_data_dirs: &[PathBuf],
) -> Result<UpdateInfo> {
    dispatch_legacy_v084_switch(
        base,
        || rollback_to_previous_update(app, base, core_exe, extra_data_dirs),
        || download_and_install_legacy_v084(app, base, core_exe, extra_data_dirs),
    )
}

/// Restores the previously installed version offline from `<base>/previous-update-backup/`,
/// retiring any extra release files added by the newer update while preserving all user data,
/// settings, saves, key bindings, mappings, and mods, then relaunches immediately.
pub fn rollback_to_previous_update(
    app: &AppHandle,
    base: &Path,
    core_exe: &Path,
    extra_data_dirs: &[PathBuf],
) -> Result<UpdateInfo> {
    let current_exe = std::env::current_exe().context("Locating current launcher executable")?;
    let mirror = crate::pcsetup::default_pre_update_backup_mirror();
    let mut on_progress = |stage: &str, message: String, bytes: u64, total: Option<u64>| {
        emit_progress(app, stage, message, bytes, total);
    };
    let mut relaunch = |launch_target: &Path, args: &[&str]| -> Result<()> {
        process::command(launch_target)
            .args(args)
            .spawn()
            .with_context(|| format!("Relaunching {}", launch_target.display()))?;
        Ok(())
    };
    let info = rollback_to_previous_update_with_hooks(
        &current_exe,
        CURRENT_VERSION,
        base,
        core_exe,
        extra_data_dirs,
        mirror.as_deref(),
        &mut on_progress,
        &mut relaunch,
    )?;
    app.exit(0);
    Ok(info)
}

fn file_size_and_sha256(path: &Path) -> Result<(u64, String)> {
    let mut file = File::open(path).with_context(|| format!("Opening {}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut total = 0u64;
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file
            .read(&mut buf)
            .with_context(|| format!("Reading {}", path.display()))?;
        if n == 0 {
            break;
        }
        total += n as u64;
        hasher.update(&buf[..n]);
    }
    Ok((total, format!("{:x}", hasher.finalize())))
}

/// Materializes `presets/classic-engine/DukkanGamesClassic.exe` beside the launcher
/// as `DukkanGamesClassic.exe` atomically when missing or changed.
pub fn materialize_classic_engine(install_dir: &Path) -> Result<Option<PathBuf>> {
    let src = install_dir
        .join("presets")
        .join("classic-engine")
        .join(CLASSIC_ENGINE_NAME);
    let dest = install_dir.join(CLASSIC_ENGINE_NAME);
    if !src.is_file() {
        return Ok(dest.is_file().then_some(dest));
    }
    let (src_size, src_sha) = file_size_and_sha256(&src)?;
    if dest.is_file()
        && let Ok((dest_size, dest_sha)) = file_size_and_sha256(&dest)
        && dest_size == src_size
        && dest_sha == src_sha
    {
        return Ok(Some(dest));
    }
    let part = install_dir.join(format!("{CLASSIC_ENGINE_NAME}.part"));
    {
        let mut reader = File::open(&src).with_context(|| format!("Opening {}", src.display()))?;
        let mut writer =
            File::create(&part).with_context(|| format!("Creating {}", part.display()))?;
        std::io::copy(&mut reader, &mut writer)
            .with_context(|| format!("Copying {} to {}", src.display(), part.display()))?;
        writer
            .sync_all()
            .with_context(|| format!("Flushing {}", part.display()))?;
    }
    let mut last_err = None;
    for attempt in 0..5 {
        match fs::rename(&part, &dest) {
            Ok(()) => return Ok(Some(dest)),
            Err(err) => {
                last_err = Some(err);
                if attempt < 4 {
                    std::thread::sleep(Duration::from_millis(50 * (attempt as u64 + 1)));
                }
            }
        }
    }
    let _ = fs::remove_file(&part);
    Err(last_err.unwrap()).with_context(|| format!("Renaming {} to {}", part.display(), dest.display()))
}

fn rollback_to_previous_update_with_hooks(
    current_exe: &Path,
    current_version: &str,
    base: &Path,
    core_exe: &Path,
    extra_data_dirs: &[PathBuf],
    mirror_override: Option<&Path>,
    on_progress: &mut dyn FnMut(&str, String, u64, Option<u64>),
    relaunch: &mut dyn FnMut(&Path, &[&str]) -> Result<()>,
) -> Result<UpdateInfo> {
    let install_dir = current_exe
        .parent()
        .context("Missing DukkanGames Port install directory")?;
    let local_core = install_dir.join("DukkanGamesEngine.exe");
    ensure!(
        current_exe
            .file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case("DukkanGamesPort.exe"))
            && local_core.is_file()
            && (core_exe.as_os_str().is_empty()
                || (core_exe.canonicalize().ok() == local_core.canonicalize().ok()
                    && local_core.exists())),
        "Keep DukkanGamesPort.exe beside DukkanGamesEngine.exe before rolling back."
    );
    remove_file_with_retry(&append_suffix(current_exe, ".old"));
    remove_file_with_retry(&append_suffix(current_exe, ".new"));

    ensure!(!crate::native::running(), crate::native::RUNNING);
    let _ = crate::native::stop_later(&install_dir.join(crate::native::FOLDER));

    let (manifest, extracted, total_bytes) = verified_previous_update_files(base)?;
    let preserve_native = parse_semver(&manifest.previous_version).is_some_and(|v| v.major < 1);
    let pre_v1_config_bytes = if preserve_native {
        let pre_cfg_path = previous_backup_dir(base).join("pre-v1-launcher-config.json");
        if let Some(meta) = checked_metadata(&pre_cfg_path)? {
            ensure!(
                meta.is_file(),
                "Previous update pre-v1-launcher-config.json is not a regular file"
            );
            Some(
                fs::read(&pre_cfg_path)
                    .with_context(|| format!("Reading {}", pre_cfg_path.display()))?,
            )
        } else {
            None
        }
    } else {
        None
    };

    let save_candidates = collect_save_backup_candidates(install_dir, extra_data_dirs);
    let has_saves = save_candidates
        .iter()
        .any(|dir| !dir.as_os_str().is_empty() && crate::pcsetup::has_saved_game_data(dir));
    let rollback_space = assess_update_space_for_paths(
        install_dir,
        Path::new(""),
        mirror_override,
        has_saves,
        Some(total_bytes),
        false,
    );
    ensure!(
        rollback_space.ok,
        "{}",
        format_space_error(&rollback_space, "roll back to the previous update")
    );

    on_progress(
        "backing_up_saves",
        "Backing up your game saves before rolling back…".to_owned(),
        0,
        None,
    );
    crate::pcsetup::backup_saves_before_update_with_mirror(
        &manifest.previous_version,
        &save_candidates,
        mirror_override,
    )
    .context("Backing up your game saves before rolling back to the previous update")?;

    on_progress(
        "installing",
        format!("Restoring DukkanGames Port v{}…", manifest.previous_version),
        0,
        None,
    );
    let previous_version = manifest.previous_version.clone();
    apply_transactional_update_with_options(
        &extracted,
        install_dir,
        Some(current_exe),
        true,
        preserve_native,
        |target| {
            if let Some(cfg_bytes) = pre_v1_config_bytes.as_deref() {
                crate::settings::atomic_write(&base.join("launcher-config.json"), cfg_bytes)
                    .context("Restoring pre-v1 launcher-config.json")?;
            }
            if preserve_native {
                let _ = fs::write(base.join(".from-v1-rollback"), b"1\n");
                let classic_in_manifest = manifest
                    .files
                    .iter()
                    .any(|f| f.rel_path.eq_ignore_ascii_case(CLASSIC_ENGINE_NAME));
                if !classic_in_manifest {
                    remove_file_with_retry(&install_dir.join(CLASSIC_ENGINE_NAME));
                }
            }
            on_progress(
                "restarting",
                format!("Restored v{previous_version} — restarting DukkanGames Port…"),
                0,
                None,
            );
            let launch_target = target.unwrap_or(current_exe);
            relaunch(launch_target, &["--wait-ms", "450"])?;
            Ok(())
        },
    )?;

    consume_previous_update_backup(base);

    Ok(UpdateInfo {
        signed_digest: None,
        current_version: current_version.to_owned(),
        latest_version: manifest.previous_version,
        update_available: false,
        release_name: format!("Previous Update v{}", manifest.target_version),
        release_url: String::new(),
        notes: String::new(),
        asset_url: None,
        asset_size: Some(total_bytes),
        checksums_url: None,
        checksums_sig_url: None,
        source: "Previous Update Backup".to_owned(),
        space_check: Some(rollback_space),
    })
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
            allowed_release_entry("DukkanGamesEngine-znver5.exe"),
            Some(PathBuf::from("DukkanGamesEngine-znver5.exe"))
        );
        assert_eq!(
            allowed_release_entry("DukkanGamesEngine-alderlake.exe"),
            Some(PathBuf::from("DukkanGamesEngine-alderlake.exe"))
        );
        assert_eq!(
            allowed_release_entry("DukkanGamesMods.exe"),
            Some(PathBuf::from("DukkanGamesMods.exe"))
        );
        assert_eq!(
            allowed_release_entry("THIRD-PARTY.txt"),
            Some(PathBuf::from("THIRD-PARTY.txt"))
        );
        assert_eq!(
            allowed_release_entry("presets/standard-mods/vise-menu.asi"),
            Some(PathBuf::from("presets/standard-mods/vise-menu.asi"))
        );
        assert_eq!(
            allowed_release_entry("presets/standard-mods/companions/mango-menu/MangoMenu/settings.ini"),
            Some(PathBuf::from("presets/standard-mods/companions/mango-menu/MangoMenu/settings.ini"))
        );
        assert_eq!(
            allowed_release_entry("presets/native-controls/native-bindings.default.ini"),
            Some(PathBuf::from("presets/native-controls/native-bindings.default.ini"))
        );
        assert!(allowed_release_entry("presets").is_none());
        assert_eq!(
            allowed_release_entry("shader-replace/6_10/0123456789abcdef.pixel.dxil"),
            Some(PathBuf::from("shader-replace/6_10/0123456789abcdef.pixel.dxil"))
        );
        assert_eq!(
            allowed_release_entry("shader-replace/heap-2097152/0123456789abcdef.pixel.dxil"),
            Some(PathBuf::from("shader-replace/heap-2097152/0123456789abcdef.pixel.dxil"))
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
        let retired = format!("{}.dxil", LEGACY_RETIRED_VODKA_SHADERS[0]);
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
    fn native_release_zip_retires_legacy_and_shipped_shaders_keeping_custom() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let current = root.join("DukkanGamesPort.exe");
        let core = root.join("DukkanGamesEngine.exe");
        let shader_dir = root.join("shader-replace");
        let od_path = shader_dir.join(crate::pcsetup::SHADOW_OD);
        fs::create_dir_all(od_path.parent().unwrap()).unwrap();
        fs::write(&current, b"old-launcher").unwrap();
        fs::write(&core, b"old-core").unwrap();

        let retired = format!("{}.dxil", LEGACY_RETIRED_VODKA_SHADERS[0]);
        let shipped = crate::pcsetup::SHIPPED_SHADERS
            .iter()
            .copied()
            .find(|name| name.ends_with(".dxil"))
            .expect("SHIPPED_SHADERS must include a .dxil entry");
        let custom = "deadbeefdeadbeef.pixel.dxil";
        fs::write(shader_dir.join(&retired), b"retired-bytes").unwrap();
        fs::write(shader_dir.join(shipped), b"shipped-bytes").unwrap();
        fs::write(&od_path, b"old-od-guard").unwrap();
        fs::write(shader_dir.join(custom), b"custom-bytes").unwrap();

        let zip_path = dir.path().join("native.zip");
        let f = File::create(&zip_path).unwrap();
        let mut zw = zip::ZipWriter::new(f);
        let opts = SimpleFileOptions::default();
        for (name, data) in [
            ("DukkanGamesPort.exe", b"new-launcher".as_slice()),
            ("DukkanGamesEngine.exe", b"new-core".as_slice()),
        ] {
            zw.start_file(name, opts).unwrap();
            zw.write_all(data).unwrap();
        }
        zw.finish().unwrap();

        let extracted = read_release_archive(File::open(&zip_path).unwrap()).unwrap();
        assert!(extracted.new_shader_files.is_empty());
        apply_transactional_update(&extracted, root, Some(&current), |_| Ok(())).unwrap();

        assert!(!shader_dir.join(&retired).exists());
        assert!(!shader_dir.join(shipped).exists());
        assert!(!od_path.exists());
        assert_eq!(fs::read(shader_dir.join(custom)).unwrap(), b"custom-bytes");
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
            "cache-v06/shaders/shaders.data",
            "pipelines/blobs.index",
            "shaders/shaders.data",
            "dstorage/dstorage.dll",
            "dittosr/amd_fidelityfx_dx12.dll",
            "arabic_data/ar_strings_packed.bin",
            "bug-reports/crash.zip",
            "options.ini",
            "env.ini",
            "controls.ini",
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
            disk_entries: Vec::new(),
        };
        assert!(journal.save(&save_file, false).is_err());
        assert!(journal.retire(&cfg_file).is_err());
    }

    #[test]
    fn update_journal_recovers_after_simulated_crash_without_touching_protected_paths() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let engine = root.join("DukkanGamesEngine.exe");
        let new_extra = root.join("DukkanGamesMods.exe");
        let cache_v06 = root.join("cache-v06").join("shaders");
        let backup_dir = root.join(".dukkan-restore-crash");
        fs::create_dir_all(&cache_v06).unwrap();
        fs::create_dir_all(&backup_dir).unwrap();

        let protected = cache_v06.join("shaders.data");
        fs::write(&protected, b"v06-shaders").unwrap();
        fs::write(&engine, b"partial-new-engine").unwrap();
        fs::write(&new_extra, b"partial-new-mods-cli").unwrap();
        let backup_engine = backup_dir.join("0");
        fs::write(&backup_engine, b"original-good-engine").unwrap();

        let persisted = PersistedUpdateJournal {
            backup_dir: backup_dir.clone(),
            entries: vec![
                PersistedJournalEntry {
                    dest: engine.clone(),
                    backup: Some(backup_engine),
                },
                PersistedJournalEntry {
                    dest: new_extra.clone(),
                    backup: None,
                },
                // Even a tampered journal entry pointing at a protected file must be ignored.
                PersistedJournalEntry {
                    dest: protected.clone(),
                    backup: None,
                },
            ],
            created_dirs: vec![],
        };
        fs::write(
            update_journal_path(root),
            serde_json::to_vec(&persisted).unwrap(),
        )
        .unwrap();

        assert!(recover_pending_update_journal(root).unwrap());
        assert_eq!(fs::read(&engine).unwrap(), b"original-good-engine");
        assert!(!new_extra.exists());
        assert_eq!(fs::read(&protected).unwrap(), b"v06-shaders");
        assert!(!update_journal_path(root).exists());
        assert!(!backup_dir.exists());
        assert!(!recover_pending_update_journal(root).unwrap());
    }

    #[test]
    fn installed_build_id_reads_dukkan_stamps_safely() {
        let dir = tempfile::tempdir().unwrap();
        let dukkan = dir.path().join("DukkanGamesEngine.exe");
        fs::write(&dukkan, b"MZ\0padding\0DUKKAN-PORT-BUILD-ID:7ad29128b712-20261215201426;\0").unwrap();
        assert_eq!(installed_build_id(&dukkan).as_deref(), Some("7ad29128b712-20261215201426"));

        let upstream = dir.path().join("vodka.exe");
        fs::write(&upstream, b"MZ\0padding\0VODKA-BUILD-ID:88d765f72692-20261211220843;\0").unwrap();
        assert_eq!(installed_build_id(&upstream), None);

        let tequila = dir.path().join("tequila.exe");
        fs::write(&tequila, b"MZ\0padding\0TEQUILA-BUILD-ID:88d765f72692-20261211220843;\0").unwrap();
        assert_eq!(installed_build_id(&tequila), None);

        let not_pe = dir.path().join("txt.exe");
        fs::write(&not_pe, b"DUKKAN-PORT-BUILD-ID:7ad29128b712-20261215201426;").unwrap();
        assert_eq!(installed_build_id(&not_pe), None);
    }

    #[test]
    fn classic_backup_folder_is_protected_and_blocked_from_archives() {
        assert!(is_protected_user_path(Path::new("classic-backup")));
        assert!(is_protected_user_path(Path::new("classic-backup/manifest.json")));
        assert!(is_protected_user_path(Path::new("classic-backup/shader-prep-receipt.json")));
        assert!(allowed_release_entry("classic-backup/manifest.json").is_none());
        assert!(allowed_release_entry("classic-backup/shader-prep-receipt.json").is_none());
    }

    #[test]
    fn capture_classic_snapshot_and_confirm_upgrade_preserve_legacy_receipt() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path();

        // Modern v2 receipt with lmb-v061-packfile-v1 must NOT be captured
        let modern_receipt = serde_json::json!({
            "fingerprint": {
                "schemaVersion": 2,
                "buildId": "7ad29128b712-20261215201426",
                "shaderAbiSig": "lmb-v061-packfile-v1:abc"
            },
            "completedAtUnix": 1700000000u64
        });
        fs::write(
            base.join("shader-prep-receipt.json"),
            serde_json::to_vec(&modern_receipt).unwrap(),
        )
        .unwrap();
        assert!(!capture_classic_snapshot(base).unwrap());
        assert!(!classic_rollback_status(base).available);

        // Legacy v1 receipt (e.g. buildId starting with a29e3ad) MUST be captured
        let classic_receipt_bytes = br#"{"fingerprint":{"schemaVersion":1,"buildId":"a29e3ad-20261101","shaderAbiSig":"legacy"},"completedAtUnix":1690000000}"#;
        fs::write(base.join("shader-prep-receipt.json"), classic_receipt_bytes).unwrap();
        let classic_cfg_bytes = br#"{"paths":{"cacheDir":"C:\\Port\\cache"}}"#;
        fs::write(base.join("launcher-config.json"), classic_cfg_bytes).unwrap();
        fs::create_dir_all(base.join("cache").join("shaders")).unwrap();
        fs::write(base.join("cache").join("shaders").join("blob.bin"), b"cached").unwrap();

        assert!(capture_classic_snapshot(base).unwrap());
        // Idempotent on subsequent calls
        assert!(!capture_classic_snapshot(base).unwrap());

        let status = classic_rollback_status(base);
        // Classic rollback is permanently unavailable in v1.0 Native-only builds.
        assert!(!status.available);
        assert_eq!(
            fs::read(classic_backup_dir(base).join("shader-prep-receipt.json")).unwrap(),
            classic_receipt_bytes
        );
        assert_eq!(
            fs::read(classic_backup_dir(base).join("launcher-config.json")).unwrap(),
            classic_cfg_bytes
        );

        confirm_new_port_upgrade(base).unwrap();
        let confirmed = classic_rollback_status(base);
        assert!(!confirmed.available);
    }

    #[test]
    fn mock_classic_rollback_restores_exes_and_receipt_without_touching_caches() {
        let rng = SystemRandom::new();
        let pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng).unwrap();
        let key = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap();
        let pub_arr: [u8; 32] = key.public_key().as_ref().try_into().unwrap();

        let dir = tempfile::tempdir().unwrap();
        let install_dir = dir.path().join("install");
        let base_dir = dir.path().join("appdata");
        fs::create_dir_all(&install_dir).unwrap();
        fs::create_dir_all(&base_dir).unwrap();

        // Set up existing v0.8.0 EXEs and both classic & v0.6 caches
        let current = install_dir.join("DukkanGamesPort.exe");
        let core = install_dir.join("DukkanGamesEngine.exe");
        fs::write(&current, b"v080-launcher").unwrap();
        fs::write(&core, b"v080-engine").unwrap();

        let classic_cache = install_dir.join("cache").join("shaders");
        let v06_cache = install_dir.join("cache-v06").join("shaders");
        fs::create_dir_all(&classic_cache).unwrap();
        fs::create_dir_all(&v06_cache).unwrap();
        fs::write(classic_cache.join("classic.bin"), b"classic-shader-data").unwrap();
        fs::write(v06_cache.join("shaders.data"), b"v06-shader-data").unwrap();

        let classic_receipt = br#"{"fingerprint":{"schemaVersion":1,"buildId":"2764303-classic","shaderAbiSig":""},"completedAtUnix":1680000000}"#;
        let classic_cfg = br#"{"paths":{"cacheDir":"cache"}}"#;
        fs::write(base_dir.join("shader-prep-receipt.json"), classic_receipt).unwrap();
        fs::write(base_dir.join("launcher-config.json"), classic_cfg).unwrap();
        assert!(capture_classic_snapshot(&base_dir).unwrap());

        // Overwrite live receipt & config as if v0.8.0 modified them
        fs::write(base_dir.join("shader-prep-receipt.json"), b"v080-receipt").unwrap();
        fs::write(base_dir.join("launcher-config.json"), b"v080-config").unwrap();

        // Build mock classic ZIP + signed SHA256SUMS.txt
        let zip_path = dir.path().join("classic.zip");
        {
            let f = File::create(&zip_path).unwrap();
            let mut zw = zip::ZipWriter::new(f);
            let opts = SimpleFileOptions::default();
            zw.start_file("DukkanGamesPort.exe", opts).unwrap();
            zw.write_all(b"classic-launcher-exe").unwrap();
            zw.start_file("DukkanGamesEngine.exe", opts).unwrap();
            zw.write_all(b"classic-engine-exe").unwrap();
            zw.finish().unwrap();
        }
        let zip_bytes = fs::read(&zip_path).unwrap();
        let zip_hash = format!("{:x}", Sha256::digest(&zip_bytes));
        let sums = format!(
            "# DukkanGames Port Lhbsh12/dukkangames-port {DEFAULT_CLASSIC_TAG}\n{zip_hash}  {ASSET_NAME}\n"
        );
        let sig_hex: String = key
            .sign(sums.as_bytes())
            .as_ref()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let http_base = format!("http://{addr}");
        let release_json = serde_json::json!({
            "tag_name": DEFAULT_CLASSIC_TAG,
            "name": format!("DukkanGames Port {DEFAULT_CLASSIC_TAG}"),
            "html_url": format!("https://github.com/Lhbsh12/dukkangames-port/releases/tag/{DEFAULT_CLASSIC_TAG}"),
            "assets": [
                { "name": ASSET_NAME, "browser_download_url": format!("{http_base}/win64.zip"), "size": zip_bytes.len() },
                { "name": CHECKSUMS_NAME, "browser_download_url": format!("{http_base}/SHA256SUMS.txt"), "size": sums.len() },
                { "name": CHECKSUMS_SIG_NAME, "browser_download_url": format!("{http_base}/SHA256SUMS.txt.sig"), "size": sig_hex.len() }
            ]
        })
        .to_string();

        let handle = thread::spawn(move || {
            for _ in 0..3 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut buf = [0u8; 2048];
                let n = stream.read(&mut buf).unwrap();
                let req = String::from_utf8_lossy(&buf[..n]);
                let (ctype, body) = if req.starts_with("GET /tag ") {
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

        // Verify fetch_tagged_release verifies Ed25519 even though version is older than CURRENT_VERSION
        let info = fetch_tagged_release(
            "Lhbsh12/dukkangames-port",
            DEFAULT_CLASSIC_TAG,
            Some(&format!("{http_base}/tag")),
            true,
            &pub_arr,
        )
        .unwrap();
        assert!(!info.update_available);
        assert_eq!(info.signed_digest.as_deref(), Some(zip_hash.as_str()));
        handle.join().unwrap();

        let extracted = read_release_archive(File::open(&zip_path).unwrap()).unwrap();
        apply_transactional_update(&extracted, &install_dir, Some(&current), |_| {
            restore_classic_user_files(&base_dir, &install_dir)
        })
        .unwrap();

        assert_eq!(fs::read(&core).unwrap(), b"classic-engine-exe");
        assert_eq!(fs::read(&current).unwrap(), b"classic-launcher-exe");
        assert_eq!(fs::read(install_dir.join("shader-prep-receipt.json")).unwrap(), classic_receipt);
        assert_eq!(fs::read(base_dir.join("shader-prep-receipt.json")).unwrap(), classic_receipt);
        assert_eq!(fs::read(base_dir.join("launcher-config.json")).unwrap(), classic_cfg);
        assert_eq!(fs::read(classic_cache.join("classic.bin")).unwrap(), b"classic-shader-data");
        assert_eq!(fs::read(v06_cache.join("shaders.data")).unwrap(), b"v06-shader-data");
    }

    #[test]
    fn has_classic_shader_cache_ignores_v06_cache_directory() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path();
        let v06 = base.join("cache-v06");
        fs::create_dir_all(&v06).unwrap();
        fs::write(v06.join("shaders.data"), b"v06").unwrap();
        assert!(!has_classic_shader_cache(base));

        let native_cache = base.join("cache-native");
        fs::create_dir_all(&native_cache).unwrap();
        fs::write(native_cache.join("index.bin"), b"native").unwrap();
        assert!(!has_classic_shader_cache(base));

        let classic = base.join("cache");
        fs::create_dir_all(&classic).unwrap();
        fs::write(classic.join("classic.bin"), b"classic").unwrap();
        assert!(has_classic_shader_cache(base));
    }

    #[test]
    fn assess_update_space_for_paths_aggregates_same_drive_headroom() {
        let dir = tempfile::tempdir().unwrap();
        let install = dir.path().join("port");
        let cache = dir.path().join("cache-v06");
        let mirror = dir.path().join("mirror");
        fs::create_dir_all(&install).unwrap();
        fs::create_dir_all(&cache).unwrap();
        fs::create_dir_all(&mirror).unwrap();

        let cold = assess_update_space_for_paths(&install, &cache, Some(&mirror), true, Some(100_000_000), true);
        let expected_cold = MIN_UPDATE_STAGING_BYTES + NEW_SHADER_CACHE_TARGET_BYTES + SAVE_BACKUP_HEADROOM_BYTES;
        assert_eq!(cold.drives.len(), 1);
        assert_eq!(cold.drives[0].required_bytes, expected_cold);

        let rollback = assess_update_space_for_paths(&install, &cache, Some(&mirror), false, Some(100_000_000), false);
        assert_eq!(rollback.drives.len(), 1);
        assert_eq!(rollback.drives[0].required_bytes, MIN_UPDATE_STAGING_BYTES);
    }

    #[test]
    fn restore_classic_user_files_preserves_active_saves_datadir_when_classic_had_none() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().join("base");
        let install = dir.path().join("install");
        let active_data = dir.path().join("active-data");
        let active_saves = active_data.join("7952987A").join("saves");
        fs::create_dir_all(&base).unwrap();
        fs::create_dir_all(&install).unwrap();
        fs::create_dir_all(&active_saves).unwrap();
        fs::write(active_saves.join("slot1.dat"), b"keep-me").unwrap();

        let classic_receipt = br#"{"fingerprint":{"schemaVersion":1,"buildId":"2764303-classic","shaderAbiSig":""}}"#;
        let classic_cfg = serde_json::json!({"paths": {"cacheDir": "cache", "dataDir": dir.path().join("empty-data")}})
            .to_string()
            .into_bytes();
        fs::write(base.join("shader-prep-receipt.json"), classic_receipt).unwrap();
        fs::write(base.join("launcher-config.json"), &classic_cfg).unwrap();
        assert!(capture_classic_snapshot(&base).unwrap());

        let new_cfg = serde_json::json!({"paths": {"cacheDir": "cache-v06", "dataDir": active_data}})
            .to_string()
            .into_bytes();
        fs::write(base.join("launcher-config.json"), &new_cfg).unwrap();
        restore_classic_user_files(&base, &install).unwrap();

        let restored: serde_json::Value =
            serde_json::from_slice(&fs::read(base.join("launcher-config.json")).unwrap()).unwrap();
        assert_eq!(
            restored["paths"]["dataDir"].as_str(),
            Some(active_data.to_string_lossy().as_ref())
        );
    }

    #[test]
    fn capture_classic_snapshot_uses_explicit_config_version_and_tag() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path();
        let classic_receipt =
            br#"{"fingerprint":{"schemaVersion":1,"buildId":"2764303-classic","shaderAbiSig":""}}"#;
        let classic_cfg = serde_json::json!({
            "classicPortVersion": "0.7.5-dukkangames.5",
            "classicPortTag": "v0.7.5-dukkangames.5",
            "paths": { "cacheDir": "cache" }
        });
        fs::write(base.join("shader-prep-receipt.json"), classic_receipt).unwrap();
        fs::write(
            base.join("launcher-config.json"),
            serde_json::to_vec(&classic_cfg).unwrap(),
        )
        .unwrap();

        assert!(capture_classic_snapshot(base).unwrap());
        let manifest: ClassicBackupManifest =
            serde_json::from_slice(&fs::read(classic_manifest_path(base)).unwrap()).unwrap();
        assert_eq!(manifest.classic_version, "0.7.5-dukkangames.5");
        assert_eq!(manifest.classic_tag, "v0.7.5-dukkangames.5");
    }

    #[test]
    fn offline_classic_snapshot_verifies_hashes_and_rejects_tampering() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().join("base");
        let install = dir.path().join("install");
        fs::create_dir_all(base.join("shader-replace")).unwrap();
        fs::create_dir_all(&install).unwrap();

        let classic_receipt =
            br#"{"fingerprint":{"schemaVersion":1,"buildId":"2764303-classic","shaderAbiSig":""}}"#;
        let classic_cfg = br#"{"paths":{"cacheDir":"cache"}}"#;
        fs::write(base.join("shader-prep-receipt.json"), classic_receipt).unwrap();
        fs::write(base.join("launcher-config.json"), classic_cfg).unwrap();
        fs::write(base.join("DukkanGamesEngine.exe"), b"classic-engine").unwrap();
        fs::write(base.join("DukkanGamesPort.exe"), b"classic-launcher").unwrap();
        fs::write(
            base.join("shader-replace").join("custom-classic.pixel"),
            b"classic-shader",
        )
        .unwrap();

        assert!(capture_classic_snapshot(&base).unwrap());
        let manifest: ClassicBackupManifest =
            serde_json::from_slice(&fs::read(classic_manifest_path(&base)).unwrap()).unwrap();
        assert!(manifest.classic_exe_captured);
        assert_eq!(manifest.files.len(), 3);

        // Overwrite live files as if v0.8.0 replaced them, then verify v0.8.0 startup does NOT overwrite backup
        fs::write(base.join("DukkanGamesEngine.exe"), b"v080-engine").unwrap();
        fs::write(base.join("DukkanGamesPort.exe"), b"v080-launcher").unwrap();
        fs::write(base.join("shader-prep-receipt.json"), b"v080-receipt").unwrap();
        fs::write(base.join("launcher-config.json"), b"v080-config").unwrap();
        assert!(!capture_classic_snapshot(&base).unwrap());
        assert_eq!(
            fs::read(classic_backup_dir(&base).join("DukkanGamesEngine.exe")).unwrap(),
            b"classic-engine"
        );

        // Even if receipt looks classic again, verified backup binaries must never be overwritten
        fs::write(base.join("shader-prep-receipt.json"), classic_receipt).unwrap();
        assert!(!capture_classic_snapshot(&base).unwrap());
        assert_eq!(
            fs::read(classic_backup_dir(&base).join("DukkanGamesEngine.exe")).unwrap(),
            b"classic-engine"
        );

        // Complete offline verification + restore into install dir
        let (extracted, total_bytes) = verified_offline_classic_files(&base, &manifest).unwrap();
        assert!(total_bytes > 0);
        let target_port = install.join("DukkanGamesPort.exe");
        fs::write(&target_port, b"v080-launcher").unwrap();
        fs::write(install.join("DukkanGamesEngine.exe"), b"v080-engine").unwrap();
        apply_transactional_update(&extracted, &install, Some(&target_port), |_| {
            restore_classic_user_files(&base, &install)
        })
        .unwrap();

        assert_eq!(fs::read(&target_port).unwrap(), b"classic-launcher");
        assert_eq!(
            fs::read(install.join("DukkanGamesEngine.exe")).unwrap(),
            b"classic-engine"
        );
        assert_eq!(
            fs::read(install.join("shader-replace").join("custom-classic.pixel")).unwrap(),
            b"classic-shader"
        );
        assert_eq!(
            fs::read(install.join("shader-prep-receipt.json")).unwrap(),
            classic_receipt
        );
        assert_eq!(
            fs::read(base.join("launcher-config.json")).unwrap(),
            classic_cfg
        );

        // Tampering with a backed-up binary fails SHA-256 verification and triggers online fallback
        fs::write(
            classic_backup_dir(&base).join("DukkanGamesEngine.exe"),
            b"tampered-engine",
        )
        .unwrap();
        assert!(verified_offline_classic_files(&base, &manifest).is_none());
    }

    #[test]
    fn retire_legacy_shaders_on_boot_removes_only_retired_vodka_shaders() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path();
        let shader_dir = base.join("shader-replace");
        let cache_dir = base.join("cache");
        fs::create_dir_all(&shader_dir).unwrap();
        fs::create_dir_all(&cache_dir).unwrap();

        let retired = shader_dir.join(format!("{}.spv", LEGACY_RETIRED_VODKA_SHADERS[0]));
        let custom = shader_dir.join("user_custom_shader.pixel");
        let cache_file = cache_dir.join("classic.bin");
        fs::write(&retired, b"stale-vodka").unwrap();
        fs::write(&custom, b"keep-custom").unwrap();
        fs::write(&cache_file, b"keep-cache").unwrap();

        assert_eq!(retire_legacy_shaders_on_boot(base).unwrap(), 1);
        assert!(!retired.exists());
        assert_eq!(fs::read(&custom).unwrap(), b"keep-custom");
        assert_eq!(fs::read(&cache_file).unwrap(), b"keep-cache");

        // Idempotent second call
        assert_eq!(retire_legacy_shaders_on_boot(base).unwrap(), 0);
    }

    #[test]
    fn experimental_tag_validation_is_strict() {
        assert!(is_experimental_tag("v0.9.0-exp.1"));
        assert!(is_experimental_tag("v1.0.0-exp.12"));
        assert!(!is_experimental_tag("v0.9.0-experimental.1"));
        assert!(!is_experimental_tag("v0.9.0-dukkangames.1"));
        assert!(!is_experimental_tag("v0.9.0-exp.abc"));
        assert!(!is_experimental_tag("../v0.9.0-exp.1"));
    }

    #[test]
    fn semver_orders_experimental_below_same_stable_release() {
        let s8 = parse_semver("v0.8.0-dukkangames.5").unwrap();
        let e1 = parse_semver("v0.9.0-exp.1").unwrap();
        let e2 = parse_semver("v0.9.0-exp.2").unwrap();
        let s9 = parse_semver("v0.9.0-dukkangames.1").unwrap();
        assert!(s8 < e1);
        assert!(e1 < e2);
        assert!(e2 < s9);
    }

    #[test]
    fn protected_user_paths_include_channel_and_v07_state() {
        assert!(is_protected_user_path(Path::new("profiles/foo.json")));
        assert!(is_protected_user_path(Path::new("SavesVault/x")));
        assert!(is_protected_user_path(Path::new("cache-v07/a")));
        assert!(is_protected_user_path(Path::new("lmb.toml")));
        assert!(is_protected_user_path(Path::new("shader-prep-receipt-v07.json")));
        assert!(is_protected_user_path(Path::new("experimental.flag")));
    }

    #[test]
    fn experimental_unlock_checks_flag_and_channel() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path();
        assert!(!is_experimental_unlocked_for_version(base, "stable", "1.0.0-dukkangames.1"));
        assert!(is_experimental_unlocked_for_version(base, "experimental", "1.0.0-dukkangames.1"));
        assert_eq!(
            is_experimental_unlocked(base, "stable"),
            CURRENT_VERSION.contains("-exp.")
        );

        fs::write(base.join(EXPERIMENTAL_FLAG_FILE), b"").unwrap();
        assert!(is_experimental_unlocked_for_version(base, "stable", "1.0.0-dukkangames.1"));
    }

    #[test]
    fn select_latest_experimental_release_filters_drafts_and_non_prereleases() {
        let mk = |tag: &str, prerelease: bool, draft: bool| GitHubRelease {
            tag_name: tag.to_owned(),
            name: None,
            body: None,
            html_url: String::new(),
            prerelease,
            draft,
            assets: Vec::new(),
        };
        let releases = vec![
            mk("v0.9.0-exp.1", true, false),
            mk("v0.9.0-exp.3", true, true),
            mk("v0.9.0-exp.2", false, false),
            mk("v0.9.0-dukkangames.1", false, false),
        ];
        assert_eq!(
            select_latest_experimental_release(&releases).map(|r| r.tag_name.as_str()),
            Some("v0.9.0-exp.1")
        );

        let stable_only = vec![mk("v0.9.0-dukkangames.1", false, false)];
        assert!(select_latest_experimental_release(&stable_only).is_none());
    }

    #[test]
    fn capture_previous_update_snapshot_captures_release_files_and_skips_protected_paths() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().join("base");
        let install = dir.path().join("install");
        fs::create_dir_all(&base).unwrap();
        fs::create_dir_all(install.join("presets/standard-mods")).unwrap();
        fs::create_dir_all(install.join("shader-replace")).unwrap();
        fs::create_dir_all(install.join("data/7952987A/saves/slot1")).unwrap();
        fs::create_dir_all(install.join("mods")).unwrap();
        fs::create_dir_all(install.join("classic-backup")).unwrap();

        fs::write(install.join("DukkanGamesEngine.exe"), b"v1-engine").unwrap();
        fs::write(install.join("DukkanGamesPort.exe"), b"v1-port").unwrap();
        fs::write(
            install.join("presets/standard-mods/vise-menu.asi"),
            b"v1-vise",
        )
        .unwrap();
        fs::write(
            install.join("shader-replace/0123456789abcdef.pixel.dxil"),
            b"v1-shader",
        )
        .unwrap();

        // Protected user paths that must never enter previous-update-backup/
        fs::write(
            install.join("data/7952987A/saves/slot1/save.dat"),
            b"user-save",
        )
        .unwrap();
        fs::write(install.join("launcher-config.json"), b"{\"keep\":true}").unwrap();
        fs::write(install.join("bindings.ini"), b"Jump=Space").unwrap();
        fs::write(install.join("UserMappings.json"), b"{\"pad\":1}").unwrap();
        fs::write(install.join("mods/GTA6_Arabic_Subs.asi"), b"arabic-mod").unwrap();
        fs::write(install.join("classic-backup/manifest.json"), b"{}").unwrap();

        assert!(
            capture_previous_update_snapshot(&base, &install, "0.8.0-dukkangames.4", "0.8.0-dukkangames.5")
                .unwrap()
        );

        let status = previous_update_status(&base);
        assert!(status.available);
        assert_eq!(status.previous_version, "0.8.0-dukkangames.4");
        assert_eq!(status.target_version, "0.8.0-dukkangames.5");
        assert!(status.captured_at_unix.is_some());

        let snap_dir = previous_backup_dir(&base);
        let manifest: PreviousUpdateManifest =
            serde_json::from_slice(&fs::read(previous_manifest_path(&base)).unwrap()).unwrap();
        assert_eq!(manifest.schema_version, 1);
        assert_eq!(manifest.previous_version, "0.8.0-dukkangames.4");
        assert_eq!(manifest.target_version, "0.8.0-dukkangames.5");
        assert_eq!(manifest.files.len(), 4);

        for item in &manifest.files {
            let file_bytes = fs::read(snap_dir.join(&item.rel_path)).unwrap();
            assert_eq!(file_bytes.len() as u64, item.size);
            assert_eq!(sha256_hex(&file_bytes), item.sha256);
        }

        assert!(!snap_dir.join("data").exists());
        assert!(!snap_dir.join("launcher-config.json").exists());
        assert!(!snap_dir.join("bindings.ini").exists());
        assert!(!snap_dir.join("UserMappings.json").exists());
        assert!(!snap_dir.join("mods").exists());
        assert!(!snap_dir.join("classic-backup").exists());
    }

    #[test]
    fn capture_previous_update_snapshot_retains_only_latest_single_snapshot() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().join("base");
        let install = dir.path().join("install");
        fs::create_dir_all(&base).unwrap();
        fs::create_dir_all(&install).unwrap();

        fs::write(install.join("DukkanGamesEngine.exe"), b"v1-engine").unwrap();
        fs::write(install.join("DukkanGamesPort.exe"), b"v1-port").unwrap();
        fs::write(install.join("CHANGELOG.md"), b"v1-changelog").unwrap();
        assert!(
            capture_previous_update_snapshot(&base, &install, "0.8.0-dukkangames.1", "0.8.0-dukkangames.2")
                .unwrap()
        );

        // Update install to v2 (remove CHANGELOG.md, update binaries) and capture v2 -> v3
        fs::remove_file(install.join("CHANGELOG.md")).unwrap();
        fs::write(install.join("DukkanGamesEngine.exe"), b"v2-engine").unwrap();
        fs::write(install.join("DukkanGamesPort.exe"), b"v2-port").unwrap();
        assert!(
            capture_previous_update_snapshot(&base, &install, "0.8.0-dukkangames.2", "0.8.0-dukkangames.3")
                .unwrap()
        );

        let status = previous_update_status(&base);
        assert!(status.available);
        assert_eq!(status.previous_version, "0.8.0-dukkangames.2");
        assert_eq!(status.target_version, "0.8.0-dukkangames.3");

        let snap_dir = previous_backup_dir(&base);
        assert_eq!(
            fs::read(snap_dir.join("DukkanGamesEngine.exe")).unwrap(),
            b"v2-engine"
        );
        assert!(!snap_dir.join("CHANGELOG.md").exists());

        // No leftover staging or old temp directories remain in base
        let temp_leftovers: Vec<String> = fs::read_dir(&base)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with(".previous-update-"))
            .collect();
        assert!(
            temp_leftovers.is_empty(),
            "Unexpected leftover temp dirs: {temp_leftovers:?}"
        );
    }

    #[test]
    fn rollback_previous_update_restores_binaries_retires_extra_v2_files_and_preserves_all_user_data() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().join("base");
        let install = dir.path().join("install");
        fs::create_dir_all(&base).unwrap();
        fs::create_dir_all(install.join("presets/standard-mods")).unwrap();
        fs::create_dir_all(install.join("data/7952987A/saves/slot1")).unwrap();
        fs::create_dir_all(install.join("mods")).unwrap();

        let current_port = install.join("DukkanGamesPort.exe");
        let engine = install.join("DukkanGamesEngine.exe");
        let v1_preset = install.join("presets/standard-mods/v1-mod.asi");
        fs::write(&engine, b"v1-engine").unwrap();
        fs::write(&current_port, b"v1-port").unwrap();
        fs::write(&v1_preset, b"v1-preset-bytes").unwrap();

        // Protected user files in base & install
        let user_cfg = base.join("launcher-config.json");
        let user_save = install.join("data/7952987A/saves/slot1/save.dat");
        let user_settings = install.join("data/7952987A/settings.ini");
        let user_bindings = install.join("bindings.ini");
        let user_mappings = install.join("UserMappings.json");
        let user_mod = install.join("mods/GTA6_Arabic_Subs.asi");
        let user_act = install.join("activation-receipt.json");
        let user_shader_rec = install.join("shader-prep-receipt.json");
        fs::write(&user_cfg, b"{\"user\":\"cfg\"}").unwrap();
        fs::write(&user_save, b"precious-save-bytes").unwrap();
        fs::write(&user_settings, b"upscaler=dlss\n").unwrap();
        fs::write(&user_bindings, b"Jump=Space\n").unwrap();
        fs::write(&user_mappings, b"{\"controller\":\"xbox\"}").unwrap();
        fs::write(&user_mod, b"user-arabic-mod").unwrap();
        fs::write(&user_act, b"{\"receipt\":\"valid\"}").unwrap();
        fs::write(&user_shader_rec, b"{\"schemaVersion\":2}").unwrap();

        // Capture v1 snapshot before applying v2
        assert!(
            capture_previous_update_snapshot(&base, &install, "0.8.0-dukkangames.4", "0.8.0-dukkangames.5")
                .unwrap()
        );

        // Apply mock v1 -> v2 update that replaces binaries and adds extra v2-only release files
        let v2_zip = dir.path().join("v2.zip");
        {
            let f = File::create(&v2_zip).unwrap();
            let mut zw = zip::ZipWriter::new(f);
            let opts = SimpleFileOptions::default();
            for (name, data) in [
                ("DukkanGamesPort.exe", b"v2-port".as_slice()),
                ("DukkanGamesEngine.exe", b"v2-engine".as_slice()),
                ("DukkanGamesMods.exe", b"v2-mods-cli".as_slice()),
                ("DukkanGamesEngine-znver5.exe", b"v2-znver5".as_slice()),
                ("THIRD-PARTY.txt", b"v2-notices".as_slice()),
                ("presets/standard-mods/new-mod.asi", b"v2-new-mod".as_slice()),
            ] {
                zw.start_file(name, opts).unwrap();
                zw.write_all(data).unwrap();
            }
            zw.finish().unwrap();
        }
        let v2_extracted = read_release_archive(File::open(&v2_zip).unwrap()).unwrap();
        apply_transactional_update(&v2_extracted, &install, Some(&current_port), |_| Ok(())).unwrap();
        remove_file_with_retry(&append_suffix(&current_port, ".old"));

        assert_eq!(fs::read(&engine).unwrap(), b"v2-engine");
        assert_eq!(fs::read(&current_port).unwrap(), b"v2-port");
        assert!(install.join("DukkanGamesMods.exe").is_file());
        assert!(install.join("DukkanGamesEngine-znver5.exe").is_file());
        assert!(install.join("THIRD-PARTY.txt").is_file());
        assert!(install.join("presets/standard-mods/new-mod.asi").is_file());
        assert!(previous_update_status(&base).available);

        // Tampering with snapshot file must fail SHA-256 verification and leave live install untouched
        let snap_engine = previous_backup_dir(&base).join("DukkanGamesEngine.exe");
        let original_snap_engine = fs::read(&snap_engine).unwrap();
        fs::write(&snap_engine, b"tampered-!").unwrap();
        assert!(verified_previous_update_files(&base).is_err());
        assert_eq!(fs::read(&engine).unwrap(), b"v2-engine");
        fs::write(&snap_engine, original_snap_engine).unwrap();

        // Simulate failed rollback during after_replace: Journal::restore must restore retired v2 files!
        let (_manifest, v1_extracted, _total) = verified_previous_update_files(&base).unwrap();
        let failed = apply_transactional_update_with_options(
            &v1_extracted,
            &install,
            Some(&current_port),
            true,
            false,
            |_| bail!("simulated relaunch failure"),
        );
        assert!(failed.is_err());
        assert_eq!(fs::read(&engine).unwrap(), b"v2-engine");
        assert_eq!(fs::read(&current_port).unwrap(), b"v2-port");
        assert_eq!(
            fs::read(install.join("DukkanGamesMods.exe")).unwrap(),
            b"v2-mods-cli"
        );
        assert_eq!(
            fs::read(install.join("DukkanGamesEngine-znver5.exe")).unwrap(),
            b"v2-znver5"
        );
        assert_eq!(fs::read(install.join("THIRD-PARTY.txt")).unwrap(), b"v2-notices");
        assert_eq!(
            fs::read(install.join("presets/standard-mods/new-mod.asi")).unwrap(),
            b"v2-new-mod"
        );
        remove_file_with_retry(&append_suffix(&current_port, ".old"));

        // Successful rollback restores v1 files, retires all v2-only release files, preserves user data
        apply_transactional_update_with_options(
            &v1_extracted,
            &install,
            Some(&current_port),
            true,
            false,
            |_| Ok(()),
        )
        .unwrap();

        assert_eq!(fs::read(&engine).unwrap(), b"v1-engine");
        assert_eq!(fs::read(&current_port).unwrap(), b"v1-port");
        assert_eq!(fs::read(&v1_preset).unwrap(), b"v1-preset-bytes");
        assert!(!install.join("DukkanGamesMods.exe").exists());
        assert!(!install.join("DukkanGamesEngine-znver5.exe").exists());
        assert!(!install.join("THIRD-PARTY.txt").exists());
        assert!(!install.join("presets/standard-mods/new-mod.asi").exists());

        assert_eq!(fs::read(&user_cfg).unwrap(), b"{\"user\":\"cfg\"}");
        assert_eq!(fs::read(&user_save).unwrap(), b"precious-save-bytes");
        assert_eq!(fs::read(&user_settings).unwrap(), b"upscaler=dlss\n");
        assert_eq!(fs::read(&user_bindings).unwrap(), b"Jump=Space\n");
        assert_eq!(fs::read(&user_mappings).unwrap(), b"{\"controller\":\"xbox\"}");
        assert_eq!(fs::read(&user_mod).unwrap(), b"user-arabic-mod");
        assert_eq!(fs::read(&user_act).unwrap(), b"{\"receipt\":\"valid\"}");
        assert_eq!(fs::read(&user_shader_rec).unwrap(), b"{\"schemaVersion\":2}");
    }

    #[test]
    fn is_protected_user_path_blocks_snapshot_mappings_and_ini_configs() {
        for path in [
            "previous-update-backup",
            "previous-update-backup/manifest.json",
            "cache-v08/shaders.data",
            "pre-v3-backup/state.json",
            "shader-prep-receipt-v08.json",
            "UserMappings.json",
            "mappings.json",
            "controller-mappings.json",
            "input-mappings.json",
            "gamecontrollerdb.txt",
            "keybinds.ini",
            "RTX40MFG-UI.ini",
            "truekeys.ini",
            "dinput8.ini",
            "xinput.ini",
            "mod-order.txt",
            "all-off.txt",
        ] {
            assert!(
                is_protected_user_path(Path::new(path)),
                "Expected protected path: {path}"
            );
            assert!(
                allowed_release_entry(path).is_none(),
                "Expected archive block: {path}"
            );
        }

        // Nested banned filenames anywhere inside release subfolders must also be rejected
        for nested_bad in [
            "presets/standard-mods/custom.mappings.json",
            "scripts/bindings.ini",
            "presets/launcher-config.json",
            "scripts/UserMappings.json",
        ] {
            assert!(
                allowed_release_entry(nested_bad).is_none(),
                "Expected nested archive block: {nested_bad}"
            );
        }

        // Presets MangoMenu settings.ini stays allowed
        assert_eq!(
            allowed_release_entry(
                "presets/standard-mods/companions/mango-menu/MangoMenu/settings.ini"
            ),
            Some(PathBuf::from(
                "presets/standard-mods/companions/mango-menu/MangoMenu/settings.ini"
            ))
        );
    }

    #[test]
    fn stale_old_launcher_file_is_cleaned_before_update_or_rollback() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let current = root.join("DukkanGamesPort.exe");
        let core = root.join("DukkanGamesEngine.exe");
        let stale_old = append_suffix(&current, ".old");
        fs::write(&current, b"v2-launcher").unwrap();
        fs::write(&core, b"v2-core").unwrap();
        fs::write(&stale_old, b"stale-old-launcher").unwrap();

        let extracted = ExtractedArchive {
            entries: vec![(PathBuf::from("DukkanGamesEngine.exe"), b"v1-core".to_vec())],
            launcher: b"v1-launcher".to_vec(),
            new_shader_files: HashSet::new(),
        };

        // Without cleaning .old first, Journal::save refuses
        assert!(apply_transactional_update(&extracted, root, Some(&current), |_| Ok(())).is_err());

        // Cleaning stale .old via remove_file_with_retry allows transactional update/rollback to proceed
        remove_file_with_retry(&stale_old);
        assert!(!stale_old.exists());
        apply_transactional_update(&extracted, root, Some(&current), |_| Ok(())).unwrap();
        assert_eq!(fs::read(&current).unwrap(), b"v1-launcher");
        assert_eq!(fs::read(&core).unwrap(), b"v1-core");
    }

    #[test]
    fn previous_update_snapshot_rejects_linked_or_invalid_intermediate_dir() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().join("base");
        let install = dir.path().join("install");
        fs::create_dir_all(&base).unwrap();
        fs::create_dir_all(install.join("presets/standard-mods")).unwrap();
        fs::write(install.join("DukkanGamesEngine.exe"), b"v1-engine").unwrap();
        fs::write(install.join("DukkanGamesPort.exe"), b"v1-port").unwrap();
        fs::write(install.join("presets/standard-mods/mod.asi"), b"v1-mod").unwrap();

        assert!(
            capture_previous_update_snapshot(&base, &install, "0.8.0-dukkangames.4", "0.8.0-dukkangames.5")
                .unwrap()
        );
        assert!(previous_update_status(&base).available);

        let snap_presets = previous_backup_dir(&base).join("presets");
        fs::remove_dir_all(&snap_presets).unwrap();

        #[cfg(windows)]
        {
            let target_outside = dir.path().join("outside-presets");
            fs::create_dir_all(target_outside.join("standard-mods")).unwrap();
            fs::write(target_outside.join("standard-mods/mod.asi"), b"v1-mod").unwrap();
            let status = std::process::Command::new("cmd")
                .args([
                    "/c",
                    "mklink",
                    "/J",
                    &snap_presets.to_string_lossy(),
                    &target_outside.to_string_lossy(),
                ])
                .output()
                .unwrap();
            assert!(status.status.success(), "mklink /J failed: {:?}", status);
            assert!(!previous_update_status(&base).available);
            assert!(verified_previous_update_files(&base).is_err());
            fs::remove_dir(&snap_presets).unwrap();
        }

        // Also reject when an intermediate directory component is replaced by a regular file
        fs::write(&snap_presets, b"not-a-dir").unwrap();
        assert!(!previous_update_status(&base).available);
        assert!(verified_previous_update_files(&base).is_err());
    }

    #[test]
    fn is_protected_user_path_native_allows_only_three_shipped_files_and_protects_user_state() {
        for allowed in [
            "native/tequila_native.dll",
            "native/tequila-native.exe",
            "native/d3d12/d3d12core.dll",
            "native/D3D12/D3D12Core.dll",
        ] {
            assert!(
                !is_protected_user_path(Path::new(allowed)),
                "Expected shipped native file to be updatable: {allowed}"
            );
            assert!(
                allowed_release_entry(allowed).is_some(),
                "Expected shipped native file to be allowed in release ZIP: {allowed}"
            );
        }

        for protected_native in [
            "native",
            "native/d3d12",
            "native/tequila.exe",
            "native/render.pack",
            "native/render.pack.from",
            "native/render.pack.missing.txt",
            "native/render.pack.0.part",
            "native/render.pipelines",
            "native/render.pipelines.from",
            "native/render.pipelines.tmp.part",
            "native/prepared.txt",
            "native/preparing.lock",
            "native/preparing.stop",
            "native/making",
            "native/making/render.pack-1-b9/0",
            "native/vcruntime140.dll",
            "native/vcruntime140_1.dll",
            "native/msvcp140.dll",
            "native/unknown-user-file.bin",
            "native/D3D12/other.dll",
        ] {
            assert!(
                is_protected_user_path(Path::new(protected_native)),
                "Expected generated/unknown native path to be protected: {protected_native}"
            );
            assert!(
                allowed_release_entry(protected_native).is_none(),
                "Expected generated/unknown native path to be blocked from release ZIP: {protected_native}"
            );
        }

        for protected_top in [
            "save-profiles",
            "save-profiles/p1/saves/slot.dat",
            "storage",
            "storage/settings.bin",
            "game-icon.ico",
            "achievements.json",
            "mods/removed/old-mod.dll",
            "previous-update-backup",
            "classic-backup",
            "profiles",
            "savesvault",
            "cache-v07",
            "cache-v08",
            "cache-native/dstorage/index.bin",
            "native-controls/native-input/native-input.ini",
            "experimental.flag",
            "shader-prep-receipt-v07.json",
            "shader-prep-receipt-v08.json",
            "lmb.toml",
            "all-off.txt",
            "mod-order.txt",
        ] {
            assert!(
                is_protected_user_path(Path::new(protected_top)),
                "Expected protected user path: {protected_top}"
            );
            assert!(
                allowed_release_entry(protected_top).is_none(),
                "Expected protected user path to be blocked from release ZIP: {protected_top}"
            );
        }

        assert_eq!(
            allowed_release_entry("ATTRIBUTION.md"),
            Some(PathBuf::from("ATTRIBUTION.md"))
        );
        assert!(is_protected_user_path(Path::new("cache-classic")));
        assert!(is_protected_user_path(Path::new("cache-classic/pipelines/a.bin")));
        assert!(is_protected_user_path(Path::new("shader-prep-receipt-classic.json")));
        assert!(allowed_release_entry("cache-classic/pipelines/a.bin").is_none());
        assert!(allowed_release_entry("shader-prep-receipt-classic.json").is_none());
        assert_eq!(
            allowed_release_entry(CLASSIC_ENGINE_NAME),
            Some(PathBuf::from(CLASSIC_ENGINE_NAME))
        );
        assert_eq!(
            allowed_release_entry(CLASSIC_ENGINE_REL),
            Some(PathBuf::from(CLASSIC_ENGINE_REL))
        );
    }

    #[test]
    fn materialize_classic_engine_copies_skips_matching_and_updates_changed() {
        let dir = tempfile::tempdir().unwrap();
        let install = dir.path();
        assert_eq!(materialize_classic_engine(install).unwrap(), None);

        let dest = install.join(CLASSIC_ENGINE_NAME);
        fs::write(&dest, b"preexisting").unwrap();
        assert_eq!(materialize_classic_engine(install).unwrap(), Some(dest.clone()));
        assert_eq!(fs::read(&dest).unwrap(), b"preexisting");

        let src_dir = install.join("presets").join("classic-engine");
        fs::create_dir_all(&src_dir).unwrap();
        let src = src_dir.join(CLASSIC_ENGINE_NAME);
        fs::write(&src, b"classic-v1").unwrap();
        assert_eq!(materialize_classic_engine(install).unwrap(), Some(dest.clone()));
        assert_eq!(fs::read(&dest).unwrap(), b"classic-v1");
        assert!(!install.join(format!("{CLASSIC_ENGINE_NAME}.part")).exists());

        // Matching size & hash keeps file intact.
        assert_eq!(materialize_classic_engine(install).unwrap(), Some(dest.clone()));
        assert_eq!(fs::read(&dest).unwrap(), b"classic-v1");

        // Changed source atomically updates destination.
        fs::write(&src, b"classic-v2-updated").unwrap();
        assert_eq!(materialize_classic_engine(install).unwrap(), Some(dest.clone()));
        assert_eq!(fs::read(&dest).unwrap(), b"classic-v2-updated");
    }

    #[test]
    fn v1_to_v084_rollback_preserves_native_tree_and_user_state_while_retiring_extra_v1_files() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().join("base");
        let install = dir.path().join("install");
        fs::create_dir_all(&base).unwrap();
        fs::create_dir_all(install.join("native/D3D12")).unwrap();
        fs::create_dir_all(install.join("data/7952987A/save-profiles/main/saves")).unwrap();
        fs::create_dir_all(install.join("data/7952987A/storage")).unwrap();
        fs::create_dir_all(install.join("cache-v06/shaders")).unwrap();
        fs::create_dir_all(install.join("arabic_data/v1")).unwrap();

        let current_port = install.join("DukkanGamesPort.exe");
        let engine = install.join("DukkanGamesEngine.exe");
        fs::write(&engine, b"v084-engine").unwrap();
        fs::write(&current_port, b"v084-port").unwrap();
        assert!(
            capture_previous_update_snapshot(&base, &install, "0.8.4-dukkangames.2", "1.0.0-exp.1")
                .unwrap()
        );

        // Apply v1.0.0-exp.1 update that adds native/* and ATTRIBUTION.md + DukkanGamesMods.exe
        let v1_zip = dir.path().join("v1.zip");
        {
            let f = File::create(&v1_zip).unwrap();
            let mut zw = zip::ZipWriter::new(f);
            let opts = SimpleFileOptions::default();
            for (name, data) in [
                ("DukkanGamesPort.exe", b"v1-port".as_slice()),
                ("DukkanGamesEngine.exe", b"v1-engine".as_slice()),
                ("DukkanGamesMods.exe", b"v1-mods".as_slice()),
                ("ATTRIBUTION.md", b"v1-attribution".as_slice()),
                ("native/tequila_native.dll", b"v1-native-dll".as_slice()),
                ("native/tequila-native.exe", b"v1-native-exe".as_slice()),
                ("native/D3D12/D3D12Core.dll", b"v1-d3d12core".as_slice()),
            ] {
                zw.start_file(name, opts).unwrap();
                zw.write_all(data).unwrap();
            }
            zw.finish().unwrap();
        }
        let v1_extracted = read_release_archive(File::open(&v1_zip).unwrap()).unwrap();
        apply_transactional_update(&v1_extracted, &install, Some(&current_port), |_| Ok(())).unwrap();
        remove_file_with_retry(&append_suffix(&current_port, ".old"));

        // Player runs Native prep + creates user state
        fs::write(install.join("native/render.pack"), b"native-pack").unwrap();
        fs::write(install.join("native/tequila.exe"), b"native-game-exe").unwrap();
        fs::write(install.join("native/prepared.txt"), b"ok").unwrap();
        fs::write(install.join("game-icon.ico"), b"ico-bytes").unwrap();
        fs::write(install.join("cache-v06/shaders/s.bin"), b"v06-cache").unwrap();
        fs::write(install.join("arabic_data/v1/ar_strings_packed.bin"), b"ar-v1").unwrap();
        fs::write(
            install.join("data/7952987A/save-profiles/main/saves/s.dat"),
            b"profile-save",
        )
        .unwrap();
        fs::write(install.join("data/7952987A/storage/s.bin"), b"storage-bin").unwrap();

        let (manifest, v084_extracted, _) = verified_previous_update_files(&base).unwrap();
        let preserve_native = parse_semver(&manifest.previous_version).is_some_and(|v| v.major < 1);
        assert!(preserve_native);

        apply_transactional_update_with_options(
            &v084_extracted,
            &install,
            Some(&current_port),
            true,
            preserve_native,
            |_| Ok(()),
        )
        .unwrap();

        // v0.8.4 binaries restored, extra non-native v1 files retired
        assert_eq!(fs::read(&engine).unwrap(), b"v084-engine");
        assert_eq!(fs::read(&current_port).unwrap(), b"v084-port");
        assert!(!install.join("DukkanGamesMods.exe").exists());
        assert!(!install.join("ATTRIBUTION.md").exists());

        // native/* (both shipped 3 files and generated files) + all user state preserved!
        assert_eq!(fs::read(install.join("native/tequila_native.dll")).unwrap(), b"v1-native-dll");
        assert_eq!(fs::read(install.join("native/tequila-native.exe")).unwrap(), b"v1-native-exe");
        assert_eq!(fs::read(install.join("native/D3D12/D3D12Core.dll")).unwrap(), b"v1-d3d12core");
        assert_eq!(fs::read(install.join("native/render.pack")).unwrap(), b"native-pack");
        assert_eq!(fs::read(install.join("native/tequila.exe")).unwrap(), b"native-game-exe");
        assert_eq!(fs::read(install.join("native/prepared.txt")).unwrap(), b"ok");
        assert_eq!(fs::read(install.join("game-icon.ico")).unwrap(), b"ico-bytes");
        assert_eq!(fs::read(install.join("cache-v06/shaders/s.bin")).unwrap(), b"v06-cache");
        assert_eq!(fs::read(install.join("arabic_data/v1/ar_strings_packed.bin")).unwrap(), b"ar-v1");
        assert_eq!(
            fs::read(install.join("data/7952987A/save-profiles/main/saves/s.dat")).unwrap(),
            b"profile-save"
        );
        assert_eq!(fs::read(install.join("data/7952987A/storage/s.bin")).unwrap(), b"storage-bin");
    }

    #[test]
    fn experimental_channel_promotes_to_newer_stable_and_inspects_native_prep() {
        let mk_info = |ver: &str, avail: bool| UpdateInfo {
            current_version: "1.0.0-exp.1".to_owned(),
            latest_version: ver.to_owned(),
            update_available: avail,
            release_name: ver.to_owned(),
            release_url: String::new(),
            notes: String::new(),
            asset_url: None,
            asset_size: None,
            checksums_url: None,
            checksums_sig_url: None,
            source: "GitHub".to_owned(),
            space_check: None,
            signed_digest: None,
        };

        // Stable 1.0.0-dukkangames.1 beats 1.0.0-exp.1
        let promoted = select_experimental_or_stable_update(
            Ok(mk_info("1.0.0-exp.1", false)),
            Ok(mk_info("1.0.0-dukkangames.1", true)),
            "1.0.0-exp.1",
        )
        .unwrap();
        assert_eq!(promoted.latest_version, "1.0.0-dukkangames.1");
        assert!(promoted.update_available);

        // Newer experimental 1.0.0-exp.2 beats older stable 0.8.4-dukkangames.2
        let stays_exp = select_experimental_or_stable_update(
            Ok(mk_info("1.0.0-exp.2", true)),
            Ok(mk_info("0.8.4-dukkangames.2", false)),
            "1.0.0-exp.1",
        )
        .unwrap();
        assert_eq!(stays_exp.latest_version, "1.0.0-exp.2");

        // Native prep state inspection
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path();
        assert!(!is_native_prep_ready(base));
        fs::create_dir_all(base.join("native")).unwrap();
        fs::write(base.join("native/render.pack"), b"pack").unwrap();
        assert!(!is_native_prep_ready(base));
        fs::write(base.join("native/prepared.txt"), b"ok").unwrap();
        assert!(!is_native_prep_ready(base));
        fs::create_dir_all(base.join("cache-native/pipelines/pc")).unwrap();
        fs::write(base.join("cache-native/pipelines/pc/created.bin"), b"pipe").unwrap();
        assert!(is_native_prep_ready(base));
    }

    #[test]
    fn mock_server_e2e_upgrade_promotion_and_offline_rollback_preserves_native_and_user_data() {
        use std::net::TcpStream;
        use std::sync::{
            Arc, Mutex,
            atomic::{AtomicBool, Ordering},
        };

        let rng = SystemRandom::new();
        let pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng).unwrap();
        let key = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap();
        let pub_arr: [u8; 32] = key.public_key().as_ref().try_into().unwrap();
        let repo = "Lhbsh12/dukkangames-port";

        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().join("base");
        let install = dir.path().join("install");
        let mirror = dir.path().join("save-backup-mirror");
        fs::create_dir_all(&base).unwrap();
        fs::create_dir_all(&install).unwrap();
        fs::create_dir_all(&mirror).unwrap();

        let port_exe = install.join("DukkanGamesPort.exe");
        let engine_exe = install.join("DukkanGamesEngine.exe");
        fs::write(&port_exe, b"v084-port").unwrap();
        fs::write(&engine_exe, b"v084-engine").unwrap();

        // Seed all protected user data directories and files
        let data_root = install.join("data");
        fs::create_dir_all(data_root.join("7952987A/saves/slot1")).unwrap();
        fs::create_dir_all(data_root.join("7952987A/save-profiles/main/saves")).unwrap();
        fs::create_dir_all(data_root.join("7952987A/storage")).unwrap();
        fs::create_dir_all(install.join("saves")).unwrap();
        fs::create_dir_all(install.join("save-profiles/alt")).unwrap();
        fs::create_dir_all(install.join("storage")).unwrap();
        fs::create_dir_all(install.join("cache-v06/shaders")).unwrap();
        fs::create_dir_all(install.join("mods")).unwrap();
        fs::create_dir_all(install.join("arabic_data/v1")).unwrap();

        let protected_files: Vec<(PathBuf, Vec<u8>)> = vec![
            (data_root.join("7952987A/saves/slot1/save.dat"), b"save-slot1".to_vec()),
            (install.join("saves/root-save.dat"), b"root-save".to_vec()),
            (data_root.join("7952987A/save-profiles/main/saves/p.dat"), b"profile-save".to_vec()),
            (install.join("save-profiles/alt/meta.json"), b"{\"name\":\"Alt\"}".to_vec()),
            (data_root.join("7952987A/storage/state.bin"), b"storage-data".to_vec()),
            (install.join("storage/root-state.bin"), b"root-storage".to_vec()),
            (install.join("cache-v06/shaders/s.bin"), b"v06-cache".to_vec()),
            (install.join("settings.ini"), b"hdr = on\n".to_vec()),
            (data_root.join("7952987A/settings.ini"), b"upscaler = dlss\n".to_vec()),
            (install.join("bindings.ini"), b"Jump=Space\n".to_vec()),
            (install.join("mods/custom.asi"), b"custom-mod".to_vec()),
            (install.join("arabic_data/v1/ar_strings_packed.bin"), b"ar-pack".to_vec()),
            (install.join("activation-receipt.json"), b"{\"ok\":true}".to_vec()),
            (base.join("experimental.flag"), b"1".to_vec()),
            (install.join("experimental.flag"), b"1".to_vec()),
            (install.join("game-icon.ico"), b"vi-icon-bytes".to_vec()),
        ];
        for (path, bytes) in &protected_files {
            fs::write(path, bytes).unwrap();
        }

        let mut cfg = crate::config::Config::initial(&base);
        cfg.paths.data_dir = data_root.clone();
        cfg.paths.cache_dir = install.join("cache-v06");
        cfg.paths.larp_exe = engine_exe.clone();
        cfg.update_channel = "experimental".to_owned();
        cfg.save(&base).unwrap();

        let make_release_assets = |tag: &str, files: &[(&str, &[u8])]| {
            let zip_path = dir.path().join(format!("{tag}.zip"));
            {
                let f = File::create(&zip_path).unwrap();
                let mut zw = zip::ZipWriter::new(f);
                let opts = SimpleFileOptions::default();
                for (name, bytes) in files {
                    zw.start_file(*name, opts).unwrap();
                    zw.write_all(bytes).unwrap();
                }
                zw.finish().unwrap();
            }
            let zip_bytes = fs::read(&zip_path).unwrap();
            let hash = format!("{:x}", Sha256::digest(&zip_bytes));
            let sums = format!("# DukkanGames Port {repo} {tag}\n{hash}  {ASSET_NAME}\n").into_bytes();
            let sig: Vec<u8> = key
                .sign(&sums)
                .as_ref()
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>()
                .into_bytes();
            (zip_bytes, sums, sig)
        };

        let (exp_zip, exp_sums, exp_sig) = make_release_assets(
            "v1.0.0-exp.1",
            &[
                ("DukkanGamesPort.exe", b"v1exp1-port"),
                ("DukkanGamesEngine.exe", b"v1exp1-engine"),
                ("DukkanGamesMods.exe", b"v1exp1-mods"),
                ("ATTRIBUTION.md", b"v1exp1-attr"),
                ("native/tequila_native.dll", b"v1exp1-native-dll"),
                ("native/tequila-native.exe", b"v1exp1-native-exe"),
                ("native/D3D12/D3D12Core.dll", b"v1exp1-d3d12core"),
            ],
        );
        let (stable_zip, stable_sums, stable_sig) = make_release_assets(
            "v1.0.0",
            &[
                ("DukkanGamesPort.exe", b"v1stable-port"),
                ("DukkanGamesEngine.exe", b"v1stable-engine"),
                ("DukkanGamesMods.exe", b"v1stable-mods"),
                ("docs/extra-v1-stable.md", b"v1stable-extra"),
                ("native/tequila_native.dll", b"v1stable-native-dll"),
                ("native/tequila-native.exe", b"v1stable-native-exe"),
                ("native/D3D12/D3D12Core.dll", b"v1stable-d3d12core"),
            ],
        );

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let http_base = format!("http://{addr}");

        let exp_release_obj = |base_url: &str| {
            serde_json::json!({
                "tag_name": "v1.0.0-exp.1",
                "name": "DukkanGames Port v1.0.0-exp.1",
                "prerelease": true,
                "draft": false,
                "html_url": format!("https://github.com/{repo}/releases/tag/v1.0.0-exp.1"),
                "assets": [
                    { "name": ASSET_NAME, "browser_download_url": format!("{base_url}/exp/win64.zip"), "size": exp_zip.len() },
                    { "name": CHECKSUMS_NAME, "browser_download_url": format!("{base_url}/exp/SHA256SUMS.txt"), "size": exp_sums.len() },
                    { "name": CHECKSUMS_SIG_NAME, "browser_download_url": format!("{base_url}/exp/SHA256SUMS.txt.sig"), "size": exp_sig.len() }
                ]
            })
        };
        let stable_v084_obj = serde_json::json!({
            "tag_name": "v0.8.4-dukkangames.2",
            "name": "DukkanGames Port v0.8.4-dukkangames.2",
            "prerelease": false,
            "draft": false,
            "html_url": format!("https://github.com/{repo}/releases/tag/v0.8.4-dukkangames.2"),
            "assets": []
        })
        .to_string()
        .into_bytes();
        let stable_v1_obj = serde_json::json!({
            "tag_name": "v1.0.0",
            "name": "DukkanGames Port v1.0.0",
            "prerelease": false,
            "draft": false,
            "html_url": format!("https://github.com/{repo}/releases/tag/v1.0.0"),
            "assets": [
                { "name": ASSET_NAME, "browser_download_url": format!("{http_base}/stable/win64.zip"), "size": stable_zip.len() },
                { "name": CHECKSUMS_NAME, "browser_download_url": format!("{http_base}/stable/SHA256SUMS.txt"), "size": stable_sums.len() },
                { "name": CHECKSUMS_SIG_NAME, "browser_download_url": format!("{http_base}/stable/SHA256SUMS.txt.sig"), "size": stable_sig.len() }
            ]
        })
        .to_string()
        .into_bytes();
        let exp_list_bytes = serde_json::to_vec(&vec![exp_release_obj(&http_base)]).unwrap();

        let promote_phase = Arc::new(AtomicBool::new(false));
        let stop_server = Arc::new(AtomicBool::new(false));
        let promote_srv = Arc::clone(&promote_phase);
        let stop_srv = Arc::clone(&stop_server);

        let handle = thread::spawn(move || {
            while !stop_srv.load(Ordering::Relaxed) {
                let Ok((mut stream, _)) = listener.accept() else {
                    break;
                };
                if stop_srv.load(Ordering::Relaxed) {
                    break;
                }
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).unwrap_or(0);
                if n == 0 {
                    continue;
                }
                let req = String::from_utf8_lossy(&buf[..n]);
                let path = req
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .unwrap_or("/");
                let (status, ctype, body): (&str, &str, Vec<u8>) = match path {
                    p if p.starts_with("/repos/") && p.contains("/releases?") => {
                        ("200 OK", "application/json", exp_list_bytes.clone())
                    }
                    p if p.starts_with("/repos/") && p.ends_with("/releases/latest") => {
                        if promote_srv.load(Ordering::Relaxed) {
                            ("200 OK", "application/json", stable_v1_obj.clone())
                        } else {
                            ("200 OK", "application/json", stable_v084_obj.clone())
                        }
                    }
                    "/exp/win64.zip" => ("200 OK", "application/zip", exp_zip.clone()),
                    "/exp/SHA256SUMS.txt" => ("200 OK", "text/plain", exp_sums.clone()),
                    "/exp/SHA256SUMS.txt.sig" => ("200 OK", "text/plain", exp_sig.clone()),
                    "/stable/win64.zip" => ("200 OK", "application/zip", stable_zip.clone()),
                    "/stable/SHA256SUMS.txt" => ("200 OK", "text/plain", stable_sums.clone()),
                    "/stable/SHA256SUMS.txt.sig" => ("200 OK", "text/plain", stable_sig.clone()),
                    _ => ("404 Not Found", "text/plain", b"not found".to_vec()),
                };
                let header = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(header.as_bytes());
                let _ = stream.write_all(&body);
            }
        });

        let relaunch_log: Arc<Mutex<Vec<(PathBuf, Vec<String>)>>> = Arc::default();
        let extra_data_dirs = vec![data_root.clone()];

        // 1. Signed v0.8.4 -> v1.0.0-exp.1 upgrade via mock server
        let exp_info = check_for_base_with_api(
            &base,
            repo,
            "0.8.4-dukkangames.2",
            &http_base,
            true,
            &pub_arr,
        )
        .unwrap();
        assert!(exp_info.update_available);
        assert_eq!(exp_info.latest_version, "1.0.0-exp.1");
        {
            let log_ref = Arc::clone(&relaunch_log);
            let mut progress_noop = |_: &str, _: String, _: u64, _: Option<u64>| {};
            let mut relaunch_rec = |target: &Path, args: &[&str]| -> Result<()> {
                log_ref.lock().unwrap().push((
                    target.to_path_buf(),
                    args.iter().map(|s| (*s).to_owned()).collect(),
                ));
                Ok(())
            };
            install_discovered_update_with_hooks(
                &engine_exe,
                &extra_data_dirs,
                &base,
                exp_info,
                UpdateRestartHooks {
                    current_exe: &port_exe,
                    current_version: "0.8.4-dukkangames.2",
                    allow_local_http: true,
                    mirror_override: Some(&mirror),
                    on_progress: &mut progress_noop,
                    relaunch: &mut relaunch_rec,
                },
            )
            .unwrap();
        }
        assert_eq!(fs::read(&port_exe).unwrap(), b"v1exp1-port");
        assert_eq!(fs::read(&engine_exe).unwrap(), b"v1exp1-engine");
        assert!(install.join("DukkanGamesMods.exe").is_file());
        assert!(install.join("ATTRIBUTION.md").is_file());
        assert!(previous_update_status(&base).available);
        assert_eq!(previous_update_status(&base).previous_version, "0.8.4-dukkangames.2");
        assert_eq!(
            crate::config::Config::load(&base).unwrap().update_channel,
            "experimental"
        );
        assert!(dir_has_entries(&mirror));
        assert!(dir_has_entries(&data_root.join("7952987A/save-backups")));
        assert_eq!(
            relaunch_log.lock().unwrap().last().unwrap(),
            &(port_exe.clone(), vec!["--wait-ms".to_owned(), "450".to_owned()])
        );

        // Simulate Native generated files created after v1.0.0-exp.1 prep
        fs::write(install.join("native/render.pack"), b"generated-pack").unwrap();
        fs::write(install.join("native/tequila.exe"), b"generated-tequila").unwrap();
        fs::write(install.join("native/prepared.txt"), b"ok").unwrap();

        // 2. Offline rollback from v1.0.0-exp.1 -> v0.8.4 (major < 1 preserves native/*)
        {
            let log_ref = Arc::clone(&relaunch_log);
            let mut progress_noop = |_: &str, _: String, _: u64, _: Option<u64>| {};
            let mut relaunch_rec = |target: &Path, args: &[&str]| -> Result<()> {
                log_ref.lock().unwrap().push((
                    target.to_path_buf(),
                    args.iter().map(|s| (*s).to_owned()).collect(),
                ));
                Ok(())
            };
            let rb = rollback_to_previous_update_with_hooks(
                &port_exe,
                "1.0.0-exp.1",
                &base,
                &engine_exe,
                &extra_data_dirs,
                Some(&mirror),
                &mut progress_noop,
                &mut relaunch_rec,
            )
            .unwrap();
            assert_eq!(rb.latest_version, "0.8.4-dukkangames.2");
        }
        assert_eq!(fs::read(&port_exe).unwrap(), b"v084-port");
        assert_eq!(fs::read(&engine_exe).unwrap(), b"v084-engine");
        assert!(!install.join("DukkanGamesMods.exe").exists());
        assert!(!install.join("ATTRIBUTION.md").exists());
        assert!(!previous_backup_dir(&base).exists());
        assert!(!previous_update_status(&base).available);
        assert_eq!(
            fs::read(install.join("native/tequila_native.dll")).unwrap(),
            b"v1exp1-native-dll"
        );
        assert_eq!(
            fs::read(install.join("native/render.pack")).unwrap(),
            b"generated-pack"
        );
        assert_eq!(
            fs::read(install.join("native/tequila.exe")).unwrap(),
            b"generated-tequila"
        );
        assert_eq!(
            relaunch_log.lock().unwrap().last().unwrap(),
            &(port_exe.clone(), vec!["--wait-ms".to_owned(), "450".to_owned()])
        );
        for (path, bytes) in &protected_files {
            assert_eq!(fs::read(path).unwrap(), *bytes, "{}", path.display());
        }

        // 3. Re-upgrade v0.8.4 -> v1.0.0-exp.1, then promote experimental -> stable v1.0.0
        let reexp_info = check_for_base_with_api(
            &base,
            repo,
            "0.8.4-dukkangames.2",
            &http_base,
            true,
            &pub_arr,
        )
        .unwrap();
        {
            let mut progress_noop = |_: &str, _: String, _: u64, _: Option<u64>| {};
            let mut relaunch_noop = |_: &Path, _: &[&str]| -> Result<()> { Ok(()) };
            install_discovered_update_with_hooks(
                &engine_exe,
                &extra_data_dirs,
                &base,
                reexp_info,
                UpdateRestartHooks {
                    current_exe: &port_exe,
                    current_version: "0.8.4-dukkangames.2",
                    allow_local_http: true,
                    mirror_override: Some(&mirror),
                    on_progress: &mut progress_noop,
                    relaunch: &mut relaunch_noop,
                },
            )
            .unwrap();
        }
        promote_phase.store(true, Ordering::Relaxed);
        let promo_info =
            check_for_base_with_api(&base, repo, "1.0.0-exp.1", &http_base, true, &pub_arr).unwrap();
        assert!(promo_info.update_available);
        assert_eq!(promo_info.latest_version, "1.0.0");
        {
            let log_ref = Arc::clone(&relaunch_log);
            let mut progress_noop = |_: &str, _: String, _: u64, _: Option<u64>| {};
            let mut relaunch_rec = |target: &Path, args: &[&str]| -> Result<()> {
                log_ref.lock().unwrap().push((
                    target.to_path_buf(),
                    args.iter().map(|s| (*s).to_owned()).collect(),
                ));
                Ok(())
            };
            install_discovered_update_with_hooks(
                &engine_exe,
                &extra_data_dirs,
                &base,
                promo_info,
                UpdateRestartHooks {
                    current_exe: &port_exe,
                    current_version: "1.0.0-exp.1",
                    allow_local_http: true,
                    mirror_override: Some(&mirror),
                    on_progress: &mut progress_noop,
                    relaunch: &mut relaunch_rec,
                },
            )
            .unwrap();
        }
        assert_eq!(fs::read(&port_exe).unwrap(), b"v1stable-port");
        assert_eq!(fs::read(&engine_exe).unwrap(), b"v1stable-engine");
        assert!(install.join("docs/extra-v1-stable.md").is_file());
        assert_eq!(
            crate::config::Config::load(&base).unwrap().update_channel,
            "stable"
        );
        assert_eq!(previous_update_status(&base).previous_version, "1.0.0-exp.1");
        assert_eq!(
            relaunch_log.lock().unwrap().last().unwrap(),
            &(port_exe.clone(), vec!["--wait-ms".to_owned(), "450".to_owned()])
        );

        // 4. Offline rollback from v1.0.0 -> v1.0.0-exp.1 retires extra stable file & consumes snapshot
        {
            let log_ref = Arc::clone(&relaunch_log);
            let mut progress_noop = |_: &str, _: String, _: u64, _: Option<u64>| {};
            let mut relaunch_rec = |target: &Path, args: &[&str]| -> Result<()> {
                log_ref.lock().unwrap().push((
                    target.to_path_buf(),
                    args.iter().map(|s| (*s).to_owned()).collect(),
                ));
                Ok(())
            };
            let rb2 = rollback_to_previous_update_with_hooks(
                &port_exe,
                "1.0.0",
                &base,
                &engine_exe,
                &extra_data_dirs,
                Some(&mirror),
                &mut progress_noop,
                &mut relaunch_rec,
            )
            .unwrap();
            assert_eq!(rb2.latest_version, "1.0.0-exp.1");
        }
        assert_eq!(fs::read(&port_exe).unwrap(), b"v1exp1-port");
        assert_eq!(fs::read(&engine_exe).unwrap(), b"v1exp1-engine");
        assert!(!install.join("docs/extra-v1-stable.md").exists());
        assert!(!previous_backup_dir(&base).exists());
        assert!(!previous_update_status(&base).available);
        assert!(!classic_rollback_status(&base).available);
        assert_eq!(
            fs::read(install.join("native/render.pack")).unwrap(),
            b"generated-pack"
        );
        for (path, bytes) in &protected_files {
            assert_eq!(fs::read(path).unwrap(), *bytes, "{}", path.display());
        }

        stop_server.store(true, Ordering::Relaxed);
        let _ = TcpStream::connect(addr);
        handle.join().unwrap();
    }

    #[test]
    fn v1_to_v084_rollback_restores_pre_v1_launcher_config_when_present() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().join("base");
        let install = dir.path().join("install");
        let mirror = dir.path().join("mirror");
        fs::create_dir_all(&base).unwrap();
        fs::create_dir_all(&install).unwrap();

        let port_exe = install.join("DukkanGamesPort.exe");
        let engine_exe = install.join("DukkanGamesEngine.exe");
        fs::write(&port_exe, b"v084-port").unwrap();
        fs::write(&engine_exe, b"v084-engine").unwrap();
        assert!(
            capture_previous_update_snapshot(&base, &install, "0.8.4-dukkangames.2", "1.0.0-exp.1")
                .unwrap()
        );

        let pre_v1_cfg = br#"{
  "autoTuneMode": "dukkan-enhanced-2",
  "launch": {
    "streamBudget": 4096,
    "keptMipsMb": 1024,
    "dualsenseSpeaker": true
  }
}
"#;
        fs::write(
            previous_backup_dir(&base).join("pre-v1-launcher-config.json"),
            pre_v1_cfg,
        )
        .unwrap();

        // Simulate v1.0.0-exp.1 install and v1 Config::load mutations
        fs::write(&port_exe, b"v1-port").unwrap();
        fs::write(&engine_exe, b"v1-engine").unwrap();
        fs::write(
            base.join("launcher-config.json"),
            br#"{"engine":"native","autoTuneMode":"8gb-vram","launch":{"streamBudget":null}}"#,
        )
        .unwrap();

        let mut progress_noop = |_: &str, _: String, _: u64, _: Option<u64>| {};
        let mut relaunch_noop = |_: &Path, _: &[&str]| -> Result<()> { Ok(()) };
        let rb = rollback_to_previous_update_with_hooks(
            &port_exe,
            "1.0.0-exp.1",
            &base,
            &engine_exe,
            &[],
            Some(&mirror),
            &mut progress_noop,
            &mut relaunch_noop,
        )
        .unwrap();

        assert_eq!(rb.latest_version, "0.8.4-dukkangames.2");
        assert_eq!(fs::read(&port_exe).unwrap(), b"v084-port");
        assert_eq!(fs::read(&engine_exe).unwrap(), b"v084-engine");
        assert_eq!(
            fs::read(base.join("launcher-config.json")).unwrap(),
            pre_v1_cfg
        );
        assert!(!previous_backup_dir(&base).exists());
    }

    #[test]
    fn previous_update_status_empty_dir_uses_online_legacy_download() {
        let dir = tempfile::tempdir().unwrap();
        let status = previous_update_status(dir.path());
        assert!(!status.available);
        assert_eq!(status.legacy_target_version, "0.8.4-dukkangames.3");
        assert_eq!(status.switch_mode, "online_download");
        assert!(!should_use_offline_rollback_for_legacy_v084(&status));
    }

    #[test]
    fn switch_to_legacy_v084_skips_v1_snapshot_and_uses_online_download() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().join("base");
        let install = dir.path().join("install");
        fs::create_dir_all(&base).unwrap();
        fs::create_dir_all(&install).unwrap();

        fs::write(install.join("DukkanGamesPort.exe"), b"v1-port").unwrap();
        fs::write(install.join("DukkanGamesEngine.exe"), b"v1-engine").unwrap();
        assert!(
            capture_previous_update_snapshot(
                &base,
                &install,
                "1.0.0-dukkangames.1",
                "1.0.0-dukkangames.2",
            )
            .unwrap()
        );

        // Snapshot is valid for general rollback to v1.0.0-dukkangames.1,
        // but MUST NOT be treated as an offline v0.8.4 rollback.
        let v1_status = previous_update_status(&base);
        assert!(v1_status.available);
        assert_eq!(v1_status.previous_version, "1.0.0-dukkangames.1");
        assert_eq!(v1_status.switch_mode, "online_download");
        assert!(!should_use_offline_rollback_for_legacy_v084(&v1_status));
        let chosen = dispatch_legacy_v084_switch(
            &base,
            || Ok("offline_rollback"),
            || Ok("online_download"),
        )
        .unwrap();
        assert_eq!(chosen, "online_download");

        // Replacing snapshot with a true legacy < 1.0 backup enables offline v0.8.4 switching.
        assert!(
            capture_previous_update_snapshot(
                &base,
                &install,
                "0.8.4-dukkangames.3",
                "1.0.0-dukkangames.1",
            )
            .unwrap()
        );
        let legacy_status = previous_update_status(&base);
        assert!(legacy_status.available);
        assert_eq!(legacy_status.previous_version, "0.8.4-dukkangames.3");
        assert_eq!(legacy_status.switch_mode, "offline_rollback");
        assert!(should_use_offline_rollback_for_legacy_v084(&legacy_status));
        let chosen_legacy = dispatch_legacy_v084_switch(
            &base,
            || Ok("offline_rollback"),
            || Ok("online_download"),
        )
        .unwrap();
        assert_eq!(chosen_legacy, "offline_rollback");

        // Consuming stale v1.0+ previous-update-backup when switching online to v0.8.4
        // prevents v0.8.4 from seeing a stale Rollback v1.x entry while keeping user files intact.
        fs::write(base.join("launcher-config.json"), br#"{"ok":true}"#).unwrap();
        assert!(
            capture_previous_update_snapshot(
                &base,
                &install,
                "1.0.0-dukkangames.1",
                "1.0.0-dukkangames.2",
            )
            .unwrap()
        );
        assert!(previous_update_status(&base).available);
        consume_previous_update_backup(&base);
        assert!(!previous_update_status(&base).available);
        assert!(!previous_backup_dir(&base).exists());
        assert_eq!(fs::read(base.join("launcher-config.json")).unwrap(), br#"{"ok":true}"#);
    }

    #[test]
    fn v1_stable_discovers_newer_v1_hotfix_while_v084_bridge_stays_latest() {
        let rng = SystemRandom::new();
        let pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng).unwrap();
        let key = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap();
        let pub_arr: [u8; 32] = key.public_key().as_ref().try_into().unwrap();
        let repo = "Lhbsh12/dukkangames-port";
        let hash = "6d8e088e9e26c112fccf49f4655b974637f537947412da59fe8942ec71a720ae";
        let sums = format!(
            "# DukkanGames Port {repo} v1.0.0-dukkangames.2\n{hash}  dukkangames-port-win64.zip\n"
        );
        let sig_hex: String = key
            .sign(sums.as_bytes())
            .as_ref()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let base_url = format!("http://{addr}");
        let latest_json = format!(
            r#"{{"tag_name":"v0.8.4-dukkangames.3","draft":false,"prerelease":false,"html_url":"https://github.com/{repo}/releases/tag/v0.8.4-dukkangames.3","assets":[]}}"#
        );
        let list_json = format!(
            r#"[
              {{"tag_name":"v0.8.4-dukkangames.3","draft":false,"prerelease":false,"html_url":"https://github.com/{repo}/releases/tag/v0.8.4-dukkangames.3","assets":[]}},
              {{"tag_name":"v1.0.0-dukkangames.2","draft":false,"prerelease":false,"html_url":"https://github.com/{repo}/releases/tag/v1.0.0-dukkangames.2","assets":[
                {{"name":"dukkangames-port-win64.zip","browser_download_url":"{base_url}/v1.zip","size":1024}},
                {{"name":"SHA256SUMS.txt","browser_download_url":"{base_url}/v1.sums","size":{}}},
                {{"name":"SHA256SUMS.txt.sig","browser_download_url":"{base_url}/v1.sig","size":{}}}
              ]}}
            ]"#,
            sums.len(),
            sig_hex.len()
        );
        let server = thread::spawn(move || {
            for _ in 0..4 {
                let Ok((mut stream, _)) = listener.accept() else { break };
                let mut req_buf = [0u8; 2048];
                let n = stream.read(&mut req_buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&req_buf[..n]);
                let path = req
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .unwrap_or("");
                let (ct, body) = if path.contains("/releases/latest") {
                    ("application/json", latest_json.as_bytes())
                } else if path.contains("/releases?per_page=") {
                    ("application/json", list_json.as_bytes())
                } else if path == "/v1.sums" {
                    ("text/plain", sums.as_bytes())
                } else if path == "/v1.sig" {
                    ("text/plain", sig_hex.as_bytes())
                } else {
                    ("text/plain", b"not found".as_slice())
                };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: {ct}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(resp.as_bytes());
                let _ = stream.write_all(body);
            }
        });

        let dir = tempfile::tempdir().unwrap();
        let info = check_for_base_with_api(
            dir.path(),
            repo,
            "1.0.0-dukkangames.1",
            &base_url,
            true,
            &pub_arr,
        )
        .unwrap();
        server.join().unwrap();

        assert!(info.update_available);
        assert_eq!(info.latest_version, "1.0.0-dukkangames.2");
        assert_eq!(info.signed_digest.as_deref(), Some(hash));
    }
}

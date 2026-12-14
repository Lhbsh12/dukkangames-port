use std::{
    env, fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, anyhow, bail, ensure};
use ring::signature::{ED25519, UnparsedPublicKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{dukkan_config, process::command};

/// Ed25519 public key matching `dukkangames.com` backend `ActivationReceipt.ed25519Sig`.
pub const RECEIPT_ED25519_PUBLIC_KEY: [u8; 32] = [
    0x40, 0xcb, 0x90, 0x89, 0xb0, 0xdf, 0xf0, 0x7f, 0x6a, 0xb5, 0x7f, 0x72, 0x2e, 0xca, 0xa4, 0xde,
    0x90, 0xef, 0xa9, 0x64, 0x9f, 0x13, 0x33, 0xdf, 0x6a, 0xe4, 0xf4, 0x11, 0xa8, 0xa3, 0x07, 0x09,
];

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActivationReceipt {
    #[serde(default = "default_version")]
    pub version: u32,
    pub code_prefix: String,
    pub machine_hash: String,
    pub activated_at: serde_json::Value,
    #[serde(default)]
    pub issued_at: Option<serde_json::Value>,
    #[serde(default)]
    pub signature: Option<String>,
    #[serde(default)]
    pub ed25519_sig: Option<String>,
}

fn default_version() -> u32 {
    1
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActivationStatus {
    pub valid: bool,
    pub reason: String,
    pub code_prefix: Option<String>,
    pub activated_at: Option<String>,
    pub receipt_path: String,
}

impl ActivationStatus {
    fn invalid(reason: impl Into<String>, receipt_path: &Path) -> Self {
        Self {
            valid: false,
            reason: reason.into(),
            code_prefix: None,
            activated_at: None,
            receipt_path: receipt_path.display().to_string(),
        }
    }
}

pub fn default_receipt_path(base: Option<&Path>) -> Option<PathBuf> {
    if let Some(override_path) = env::var_os("DUKKAN_PORT_RECEIPT").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(override_path));
    }
    if let Some(cfg_path) = dukkan_config::default_config_path()
        && let Some(parent) = cfg_path.parent()
    {
        let primary = parent.join("activation-receipt.json");
        if primary.is_file() || base.is_none() {
            return Some(primary);
        }
        if let Some(b) = base {
            let beside = b.join("activation-receipt.json");
            if beside.is_file() {
                return Some(beside);
            }
        }
        return Some(primary);
    }
    base.map(|b| b.join("activation-receipt.json"))
}

pub fn compute_machine_hash(machine_guid: &str, smbios_uuid: &str) -> Result<String> {
    let guid = machine_guid.trim().to_ascii_lowercase();
    let uuid = smbios_uuid.trim().to_ascii_lowercase();
    ensure!(
        !guid.is_empty() && guid != "unavailable",
        "MachineGuid unavailable"
    );
    ensure!(!uuid.is_empty(), "SMBIOS UUID token unavailable");
    let material = format!("dukkan-pc-v1:{guid}|{uuid}");
    let digest = Sha256::digest(material.as_bytes());
    Ok(hex_encode(&digest))
}

fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

fn decode_hex_bytes(input: &str) -> Result<Vec<u8>> {
    let clean = input.trim();
    ensure!(clean.len() % 2 == 0 && !clean.is_empty(), "Invalid hex length");
    let mut out = Vec::with_capacity(clean.len() / 2);
    for pair in clean.as_bytes().chunks_exact(2) {
        let hi = (pair[0] as char)
            .to_digit(16)
            .ok_or_else(|| anyhow!("Invalid hex digit"))?;
        let lo = (pair[1] as char)
            .to_digit(16)
            .ok_or_else(|| anyhow!("Invalid hex digit"))?;
        out.push(((hi << 4) | lo) as u8);
    }
    Ok(out)
}

pub fn parse_smbios_type1_uuid(raw: &[u8]) -> Option<String> {
    if raw.len() < 12 {
        return None;
    }
    let declared_len = u32::from_le_bytes([raw[4], raw[5], raw[6], raw[7]]) as usize;
    let table_end = raw.len().min(8usize.saturating_add(declared_len));
    let mut pos = 8usize;

    while pos + 4 <= table_end {
        let stype = raw[pos];
        let slen = raw[pos + 1] as usize;
        if slen < 4 || pos + slen > table_end {
            break;
        }
        if stype == 1 && slen >= 24 {
            let u = &raw[pos + 8..pos + 24];
            if u.iter().any(|&b| b != 0x00) && u.iter().any(|&b| b != 0xff) {
                return Some(format!(
                    "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
                    u[3], u[2], u[1], u[0],
                    u[5], u[4],
                    u[7], u[6],
                    u[8], u[9],
                    u[10], u[11], u[12], u[13], u[14], u[15]
                ));
            }
        }
        if stype == 127 {
            break;
        }
        let mut next = pos + slen;
        while next + 1 < table_end && !(raw[next] == 0 && raw[next + 1] == 0) {
            next += 1;
        }
        if next + 1 >= table_end {
            break;
        }
        pos = next + 2;
    }
    None
}

#[cfg(windows)]
fn read_machine_guid() -> Result<String> {
    let out = command("reg.exe")
        .args([
            "query",
            r"HKLM\SOFTWARE\Microsoft\Cryptography",
            "/v",
            "MachineGuid",
            "/reg:64",
        ])
        .output()
        .context("Querying Windows MachineGuid")?;
    ensure!(out.status.success(), "MachineGuid query failed");
    let text = String::from_utf8_lossy(&out.stdout);
    let parsed = text.lines().find_map(|line| {
        let trimmed = line.trim();
        let rest = trimmed.strip_prefix("MachineGuid")?.trim_start();
        let (_kind, data) = rest.split_once(char::is_whitespace)?;
        Some(data.trim().to_owned())
    });
    parsed.filter(|s| !s.is_empty()).context("MachineGuid missing")
}

#[cfg(not(windows))]
fn read_machine_guid() -> Result<String> {
    bail!("Windows MachineGuid unavailable")
}

#[cfg(windows)]
fn read_smbios_uuid() -> Option<String> {
    use windows::Win32::System::SystemInformation::{FIRMWARE_TABLE_PROVIDER, GetSystemFirmwareTable};

    const RSMB: FIRMWARE_TABLE_PROVIDER = FIRMWARE_TABLE_PROVIDER(0x5253_4D42);
    unsafe {
        let needed = GetSystemFirmwareTable(RSMB, 0, None);
        if needed == 0 || needed > 1024 * 1024 {
            return None;
        }
        let mut buf = vec![0u8; needed as usize];
        let written = GetSystemFirmwareTable(RSMB, 0, Some(&mut buf));
        if written == 0 {
            return None;
        }
        buf.truncate(written as usize);
        parse_smbios_type1_uuid(&buf)
    }
}

#[cfg(not(windows))]
fn read_smbios_uuid() -> Option<String> {
    None
}

pub fn local_machine_hash() -> Result<String> {
    let guid = read_machine_guid()?;
    let uuid = read_smbios_uuid().unwrap_or_else(|| "no-smbios-uuid".to_owned());
    compute_machine_hash(&guid, &uuid)
}

fn decode_base64(input: &str) -> Result<Vec<u8>> {
    fn val(b: u8) -> Result<u8> {
        match b {
            b'A'..=b'Z' => Ok(b - b'A'),
            b'a'..=b'z' => Ok(b - b'a' + 26),
            b'0'..=b'9' => Ok(b - b'0' + 52),
            b'+' => Ok(62),
            b'/' => Ok(63),
            _ => Err(anyhow!("Invalid base64 byte")),
        }
    }

    let bytes: Vec<u8> = input
        .bytes()
        .filter(|b| !b.is_ascii_whitespace())
        .collect();
    ensure!(bytes.len() % 4 == 0 && !bytes.is_empty(), "Invalid base64 length");
    let mut out = Vec::with_capacity((bytes.len() / 4) * 3);
    for chunk in bytes.chunks_exact(4) {
        if chunk[0] == b'=' || chunk[1] == b'=' {
            bail!("Invalid base64 padding");
        }
        let a = val(chunk[0])?;
        let b = val(chunk[1])?;
        out.push((a << 2) | (b >> 4));
        if chunk[2] != b'=' {
            let c = val(chunk[2])?;
            out.push((b << 4) | (c >> 2));
            if chunk[3] != b'=' {
                let d = val(chunk[3])?;
                out.push((c << 6) | d);
            }
        } else {
            ensure!(chunk[3] == b'=', "Invalid base64 padding tail");
        }
    }
    Ok(out)
}

fn decode_sig_bytes(sig_text: &str) -> Result<Vec<u8>> {
    let trimmed = sig_text.trim();
    if trimmed.len() == 128 && trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        return decode_hex_bytes(trimmed);
    }
    let b64_bytes = decode_base64(trimmed)?;
    ensure!(b64_bytes.len() == 64, "Invalid Ed25519 signature byte length");
    Ok(b64_bytes)
}

fn value_to_scalar_string(value: &serde_json::Value) -> Option<String> {
    match value {
        serde_json::Value::String(s) => Some(s.clone()),
        serde_json::Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

pub fn receipt_payload_string(receipt: &ActivationReceipt) -> String {
    let activated = value_to_scalar_string(&receipt.activated_at).unwrap_or_default();
    let issued = receipt
        .issued_at
        .as_ref()
        .and_then(value_to_scalar_string)
        .unwrap_or_default();
    format!(
        "v{}|{}|{}|{}|{}",
        receipt.version, receipt.code_prefix, receipt.machine_hash, activated, issued
    )
}

pub fn verify_receipt_with_key(
    receipt_path: &Path,
    expected_machine_hash: Option<&str>,
    pubkey_bytes: &[u8],
) -> ActivationStatus {
    let Ok(bytes) = fs::read(receipt_path) else {
        return ActivationStatus::invalid("missing_receipt", receipt_path);
    };
    let Ok(receipt) = serde_json::from_slice::<ActivationReceipt>(&bytes) else {
        return ActivationStatus::invalid("invalid_receipt_json", receipt_path);
    };
    let Some(activated_str) = value_to_scalar_string(&receipt.activated_at)
        .filter(|s| !s.trim().is_empty())
    else {
        return ActivationStatus::invalid("invalid_receipt_fields", receipt_path);
    };
    if receipt.version != 1
        || receipt.code_prefix.trim().is_empty()
        || receipt.machine_hash.trim().is_empty()
    {
        return ActivationStatus::invalid("invalid_receipt_fields", receipt_path);
    }
    let Some(sig_text) = receipt.ed25519_sig.as_deref() else {
        return ActivationStatus::invalid("missing_signature", receipt_path);
    };
    let Ok(sig_bytes) = decode_sig_bytes(sig_text) else {
        return ActivationStatus::invalid("invalid_signature", receipt_path);
    };
    let payload = receipt_payload_string(&receipt);
    let pk = UnparsedPublicKey::new(&ED25519, pubkey_bytes);
    if pk.verify(payload.as_bytes(), &sig_bytes).is_err() {
        return ActivationStatus::invalid("invalid_signature", receipt_path);
    }
    let Some(local_hash) = expected_machine_hash else {
        return ActivationStatus::invalid("machine_id_unavailable", receipt_path);
    };
    if receipt.machine_hash.trim().to_ascii_lowercase() != local_hash.trim().to_ascii_lowercase() {
        return ActivationStatus {
            valid: false,
            reason: "pc_mismatch".to_owned(),
            code_prefix: Some(receipt.code_prefix),
            activated_at: Some(activated_str),
            receipt_path: receipt_path.display().to_string(),
        };
    }
    ActivationStatus {
        valid: true,
        reason: "valid".to_owned(),
        code_prefix: Some(receipt.code_prefix),
        activated_at: Some(activated_str),
        receipt_path: receipt_path.display().to_string(),
    }
}

pub fn verify_local_receipt(base: Option<&Path>) -> ActivationStatus {
    let Some(path) = default_receipt_path(base) else {
        return ActivationStatus {
            valid: false,
            reason: "missing_receipt".to_owned(),
            code_prefix: None,
            activated_at: None,
            receipt_path: String::new(),
        };
    };
    let hash = local_machine_hash().ok();
    verify_receipt_with_key(&path, hash.as_deref(), &RECEIPT_ED25519_PUBLIC_KEY)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::{
        rand::SystemRandom,
        signature::{Ed25519KeyPair, KeyPair},
    };

    #[test]
    fn verifies_website_iso8601_hex_ed25519_receipt_and_rejects_tamper_or_wrong_pc() {
        let rng = SystemRandom::new();
        let pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng).unwrap();
        let kp = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap();
        let machine_hash = compute_machine_hash("guid-1", "uuid-1").unwrap();

        let mut receipt = ActivationReceipt {
            version: 1,
            code_prefix: "DKN-AB12".into(),
            machine_hash: machine_hash.clone(),
            activated_at: serde_json::json!("2026-12-14T17:20:00.000Z"),
            issued_at: Some(serde_json::json!("2026-12-14T17:20:01.000Z")),
            signature: Some("hmac-legacy".into()),
            ed25519_sig: None,
        };
        let payload = receipt_payload_string(&receipt);
        let sig = kp.sign(payload.as_bytes());
        receipt.ed25519_sig = Some(hex_encode(sig.as_ref()));

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("activation-receipt.json");
        fs::write(&path, serde_json::to_vec_pretty(&receipt).unwrap()).unwrap();

        let ok = verify_receipt_with_key(&path, Some(&machine_hash), kp.public_key().as_ref());
        assert!(ok.valid, "{ok:?}");
        assert_eq!(ok.reason, "valid");
        assert_eq!(ok.activated_at.as_deref(), Some("2026-12-14T17:20:00.000Z"));

        // Wrong PC hash
        let wrong_pc = compute_machine_hash("guid-2", "uuid-2").unwrap();
        let mismatch = verify_receipt_with_key(&path, Some(&wrong_pc), kp.public_key().as_ref());
        assert!(!mismatch.valid);
        assert_eq!(mismatch.reason, "pc_mismatch");

        // Tampered code prefix invalidates Ed25519 signature
        receipt.code_prefix = "DKN-XXXX".into();
        fs::write(&path, serde_json::to_vec_pretty(&receipt).unwrap()).unwrap();
        let tampered = verify_receipt_with_key(&path, Some(&machine_hash), kp.public_key().as_ref());
        assert!(!tampered.valid);
        assert_eq!(tampered.reason, "invalid_signature");

        // Missing file
        let missing = verify_receipt_with_key(
            &dir.path().join("nope.json"),
            Some(&machine_hash),
            kp.public_key().as_ref(),
        );
        assert!(!missing.valid);
        assert_eq!(missing.reason, "missing_receipt");
    }

    #[test]
    fn verifies_live_website_ed25519_pubkey_against_js_signed_fixture() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("activation-receipt.json");
        let fixture = r#"{
          "version": 1,
          "codePrefix": "DKN-TEST",
          "machineHash": "0000000000000000000000000000000000000000000000000000000000000000",
          "activatedAt": "2026-12-14T17:35:00.000Z",
          "issuedAt": "2026-12-14T17:35:01.000Z",
          "signature": "89737504280cb8ef15dc2dff06a3590e83236966a7b1fac6ccafefd18cdfa601",
          "ed25519Sig": "c83c8ba64aadeb9f5329a493f0d695e8fe93518c7f63640a34aa14df20030b5d8256d181f210c569ff8a72a3b1673d42517a1bb2070d247e6f61cd764e10a707"
        }"#;
        fs::write(&path, fixture).unwrap();
        let res = verify_receipt_with_key(
            &path,
            Some("0000000000000000000000000000000000000000000000000000000000000000"),
            &RECEIPT_ED25519_PUBLIC_KEY,
        );
        assert!(res.valid, "{res:?}");
        assert_eq!(res.reason, "valid");
        assert_eq!(res.code_prefix.as_deref(), Some("DKN-TEST"));
    }
}

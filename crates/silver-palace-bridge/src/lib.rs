//! Embedded `#![no_std]` Win32 PE64 bridge and launch payload builder for Silver Palace (Global).

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use aes::Aes192;
use aes::cipher::{BlockDecryptMut, BlockEncryptMut, KeyIvInit, block_padding::Pkcs7};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use chrono::Local;
use dolphin_domain::BackendError;
use rand_core::{OsRng, RngCore};
use sha2::{Digest, Sha256};

type Aes192CbcEnc = cbc::Encryptor<Aes192>;
type Aes192CbcDec = cbc::Decryptor<Aes192>;

/// File name of the materialized Win32 bridge executable.
pub const BRIDGE_EXE_NAME: &str = "dolphin-silver-palace-bridge.exe";

/// Persisted per-device UDID file stored alongside the materialized bridge.
pub const DEVICE_UDID_FILENAME: &str = "device_udid.txt";

const TRANSPORT_AES_KEY: &[u8; 24] = b"vs0U9Jo1Iz3TpEfnTORHm7Eh";
const TRANSPORT_AES_IV: &[u8; 16] = b"1aORFg5tC2AT5MBM";
const TICKET_KEY_TOKEN: &str = "dnMwVTlKbzFJejNUcEVmblRPUkhtN0Vo";
const LAUNCH_ENV_GLOBAL: &str = "official_global_release";
const LAUNCH_ENV_CN: &str = "official_cn_release";

/// Embedded `#![no_std]` Win32 PE binary built at compile time by `build.rs`.
pub const BRIDGE_EXE_BYTES: &[u8] =
    include_bytes!(concat!(env!("OUT_DIR"), "/dolphin-silver-palace-bridge.exe"));

/// Exact byte length of `BRIDGE_EXE_BYTES`.
pub const fn bridge_exe_size() -> u64 {
    BRIDGE_EXE_BYTES.len() as u64
}

/// 64-character lowercase hex SHA-256 of `BRIDGE_EXE_BYTES` (cached via `OnceLock`).
pub fn bridge_exe_sha256() -> &'static str {
    static SHA256: OnceLock<String> = OnceLock::new();
    SHA256
        .get_or_init(|| hex::encode(Sha256::digest(BRIDGE_EXE_BYTES)))
        .as_str()
}

/// Checks whether `<dir>/dolphin-silver-palace-bridge.exe` is a regular file whose size and
/// SHA-256 match `BRIDGE_EXE_BYTES`.
pub fn is_bridge_exe_valid(dir: &Path) -> bool {
    let path = dir.join(BRIDGE_EXE_NAME);
    let Ok(meta) = std::fs::metadata(&path) else {
        return false;
    };
    if !meta.is_file() || meta.len() != bridge_exe_size() {
        return false;
    }
    let Ok(bytes) = std::fs::read(&path) else {
        return false;
    };
    hex::encode(Sha256::digest(&bytes)) == bridge_exe_sha256()
}

/// Ensures `<dir>/dolphin-silver-palace-bridge.exe` is materialized atomically on disk.
/// Returns `Ok((path, false))` if already valid, or `Ok((path, true))` if written/repaired.
pub fn materialize_bridge_exe(dir: &Path) -> Result<(PathBuf, bool), BackendError> {
    let path = dir.join(BRIDGE_EXE_NAME);
    if is_bridge_exe_valid(dir) {
        return Ok((path, false));
    }
    dolphin_storage::atomic_write_bytes(&path, BRIDGE_EXE_BYTES).map_err(|err| {
        BackendError::Io(format!(
            "Failed to materialize {} at {}: {err}",
            BRIDGE_EXE_NAME,
            path.display()
        ))
    })?;
    Ok((path, true))
}

/// Loads or generates a persistent 36-character lowercase hex device UDID under `bridge_dir`.
pub fn ensure_device_udid(bridge_dir: &Path) -> Result<String, BackendError> {
    let path = bridge_dir.join(DEVICE_UDID_FILENAME);
    if let Ok(raw) = std::fs::read_to_string(&path) {
        let trimmed = raw.trim().to_ascii_lowercase();
        if trimmed.len() == 36
            && trimmed
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        {
            return Ok(trimmed);
        }
    }

    let mut random_bytes = [0u8; 18];
    OsRng.fill_bytes(&mut random_bytes);
    let udid = hex::encode(random_bytes);

    dolphin_storage::atomic_write_bytes(&path, udid.as_bytes()).map_err(|err| {
        BackendError::Io(format!(
            "Failed to persist Silver Palace device UDID at {}: {err}",
            path.display()
        ))
    })?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    }

    Ok(udid)
}

/// Deterministically derives an uppercase locally-administered unicast MAC address from a UDID.
pub fn format_fallback_mac_from_udid(device_udid: &str) -> String {
    let digest = Sha256::digest(device_udid.as_bytes());
    let mut mac = [0u8; 6];
    mac.copy_from_slice(&digest[..6]);
    // Set locally-administered bit (0x02), clear multicast bit (0x01).
    mac[0] = (mac[0] | 0x02) & !0x01;
    format!(
        "{:02X}:{:02X}:{:02X}:{:02X}:{:02X}:{:02X}",
        mac[0], mac[1], mac[2], mac[3], mac[4], mac[5]
    )
}

fn is_valid_non_zero_mac(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.len() != 17 {
        return None;
    }
    let parts: Vec<&str> = trimmed.split(':').collect();
    if parts.len() != 6 {
        return None;
    }
    let mut octets = [0u8; 6];
    for (i, part) in parts.iter().enumerate() {
        if part.len() != 2 {
            return None;
        }
        octets[i] = u8::from_str_radix(part, 16).ok()?;
    }
    if octets.iter().all(|&b| b == 0) {
        return None;
    }
    Some(format!(
        "{:02X}:{:02X}:{:02X}:{:02X}:{:02X}:{:02X}",
        octets[0], octets[1], octets[2], octets[3], octets[4], octets[5]
    ))
}

fn is_virtual_iface_name(name: &str) -> bool {
    name == "lo"
        || name.starts_with("docker")
        || name.starts_with("br-")
        || name.starts_with("veth")
        || name.starts_with("virbr")
        || name.starts_with("wg")
        || name.starts_with("tailscale")
        || name.starts_with("tun")
        || name.starts_with("tap")
}

/// Detects an uppercase host MAC address from `/sys/class/net`, preferring an `up` physical NIC.
/// Falls back to a deterministic locally-administered MAC derived from `device_udid`.
pub fn detect_host_mac_address(device_udid: &str) -> String {
    let mut best_up: Option<String> = None;
    let mut best_any: Option<String> = None;

    if let Ok(entries) = std::fs::read_dir("/sys/class/net") {
        let mut names: Vec<String> = entries
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .collect();
        names.sort();

        for name in names {
            if is_virtual_iface_name(&name) {
                continue;
            }
            let base = Path::new("/sys/class/net").join(&name);
            let Ok(addr_raw) = std::fs::read_to_string(base.join("address")) else {
                continue;
            };
            let Some(mac) = is_valid_non_zero_mac(&addr_raw) else {
                continue;
            };
            let is_up = std::fs::read_to_string(base.join("operstate"))
                .map(|s| s.trim().eq_ignore_ascii_case("up"))
                .unwrap_or(false);
            if is_up && best_up.is_none() {
                best_up = Some(mac.clone());
            }
            if best_any.is_none() {
                best_any = Some(mac);
            }
        }
    }

    best_up
        .or(best_any)
        .unwrap_or_else(|| format_fallback_mac_from_udid(device_udid))
}

/// Encrypts `plaintext` with Silver Palace's AES-192-CBC (PKCS7) transport cipher and Base64-encodes it.
pub fn encrypt_transport_b64(plaintext: &[u8]) -> Result<String, BackendError> {
    let mut buf = vec![0u8; plaintext.len() + 16];
    buf[..plaintext.len()].copy_from_slice(plaintext);
    let ct = Aes192CbcEnc::new(TRANSPORT_AES_KEY.into(), TRANSPORT_AES_IV.into())
        .encrypt_padded_mut::<Pkcs7>(&mut buf, plaintext.len())
        .map_err(|e| BackendError::Runtime(format!("AES-192-CBC encrypt failed: {e}")))?;
    Ok(B64.encode(ct))
}

/// Base64-decodes and decrypts Silver Palace's AES-192-CBC (PKCS7) transport ciphertext.
pub fn decrypt_transport_b64(ciphertext_b64: &str) -> Result<Vec<u8>, BackendError> {
    let mut raw = B64
        .decode(ciphertext_b64.trim())
        .map_err(|e| BackendError::Validation(format!("Invalid base64 transport payload: {e}")))?;
    let pt = Aes192CbcDec::new(TRANSPORT_AES_KEY.into(), TRANSPORT_AES_IV.into())
        .decrypt_padded_mut::<Pkcs7>(&mut raw)
        .map_err(|e| BackendError::Validation(format!("AES-192-CBC decrypt failed: {e}")))?;
    Ok(pt.to_vec())
}

/// Inputs required to construct a Silver Palace direct-launch bridge command line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SilverPalaceLaunchParams {
    pub device_udid: String,
    pub mac_address: String,
    pub wine_game_root: String,
    pub wine_shipping_exe: String,
    pub is_cn: bool,
    pub user_args: Vec<String>,
}

/// Generates fresh session identifiers, encrypts the SharedMemory JSON payload and `-Key`,
/// and returns CLI arguments for `dolphin-silver-palace-bridge.exe`.
pub fn build_bridge_args(params: &SilverPalaceLaunchParams) -> Result<Vec<String>, BackendError> {
    if params.wine_shipping_exe.trim().is_empty() {
        return Err(BackendError::Validation(
            "Silver Palace shipping executable path cannot be empty".to_string(),
        ));
    }

    let mut uuid_bytes = [0u8; 16];
    OsRng.fill_bytes(&mut uuid_bytes);
    let session_uuid = hex::encode(uuid_bytes);

    let mem_name = format!("SilverPalace_{session_uuid}");
    let pipe_name = format!(r"\\.\pipe\SPLauncher_{session_uuid}");
    let key_b64 = encrypt_transport_b64(mem_name.as_bytes())?;

    let now = Local::now();
    let timestamp = now.timestamp();
    let local_ts_ms = now.format("%Y-%m-%d %H:%M:%S%.3f").to_string();
    let ticket = format!("||{}|{}|{}", params.mac_address, local_ts_ms, TICKET_KEY_TOKEN);
    let install_dir = format!(
        r"{}\SDKGamedata\Paks",
        params.wine_game_root.trim_end_matches(['\\', '/'])
    );

    let launch_env = if params.is_cn { LAUNCH_ENV_CN } else { LAUNCH_ENV_GLOBAL };
    let payload_json = serde_json::json!({
        "DeviceUDID": params.device_udid,
        "InstallDir": install_dir,
        "IpcPipeName": pipe_name,
        "SubPlatform": "",
        "Ticket": ticket,
        "Timestamp": timestamp,
        "TrackId": "",
        "account": "",
        "env": launch_env,
        "heEpicEnv": launch_env,
    });
    let payload_str = serde_json::to_string(&payload_json)
        .map_err(|e| BackendError::Runtime(format!("Failed serializing bridge payload: {e}")))?;
    let payload_b64 = encrypt_transport_b64(payload_str.as_bytes())?;

    let mut args = vec![
        "--mem".to_string(),
        mem_name,
        "--pipe".to_string(),
        pipe_name,
        "--key".to_string(),
        key_b64,
        "--payload".to_string(),
        payload_b64,
        "--game".to_string(),
        params.wine_shipping_exe.clone(),
    ];
    if !params.user_args.is_empty() {
        args.push("--".to_string());
        args.extend(params.user_args.iter().cloned());
    }
    Ok(args)
}

#[cfg(test)]
#[allow(dead_code)]
#[path = "../win32/cmdline.rs"]
mod cmdline;

#[cfg(test)]
mod tests {
    use super::*;

    fn to_wide(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }

    fn from_wide(w: &[u16]) -> String {
        String::from_utf16_lossy(w)
    }

    #[test]
    fn embedded_bridge_is_valid_x86_64_pe() {
        assert!(!BRIDGE_EXE_BYTES.is_empty());
        assert_eq!(bridge_exe_size(), BRIDGE_EXE_BYTES.len() as u64);
        assert!(BRIDGE_EXE_BYTES.len() >= 0x40);
        assert_eq!(&BRIDGE_EXE_BYTES[0..2], b"MZ");

        let e_lfanew = u32::from_le_bytes([
            BRIDGE_EXE_BYTES[0x3c],
            BRIDGE_EXE_BYTES[0x3d],
            BRIDGE_EXE_BYTES[0x3e],
            BRIDGE_EXE_BYTES[0x3f],
        ]) as usize;

        assert!(e_lfanew + 6 <= BRIDGE_EXE_BYTES.len());
        assert_eq!(&BRIDGE_EXE_BYTES[e_lfanew..e_lfanew + 4], b"PE\0\0");

        let machine = u16::from_le_bytes([
            BRIDGE_EXE_BYTES[e_lfanew + 4],
            BRIDGE_EXE_BYTES[e_lfanew + 5],
        ]);
        assert_eq!(machine, 0x8664, "PE machine must be IMAGE_FILE_MACHINE_AMD64");

        let sha = bridge_exe_sha256();
        assert_eq!(sha.len(), 64);
        assert!(sha.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')));
    }

    #[test]
    fn materialize_bridge_exe_writes_skips_and_recovers_from_corruption() {
        let tmp = tempfile::tempdir().expect("create tempdir");
        let dir = tmp.path();

        assert!(!is_bridge_exe_valid(dir));

        let (path1, written1) = materialize_bridge_exe(dir).expect("first materialize");
        assert!(written1);
        assert_eq!(path1, dir.join(BRIDGE_EXE_NAME));
        assert!(is_bridge_exe_valid(dir));
        assert_eq!(std::fs::read(&path1).unwrap(), BRIDGE_EXE_BYTES);

        let (path2, written2) = materialize_bridge_exe(dir).expect("second materialize");
        assert!(!written2);
        assert_eq!(path2, path1);

        let mut corrupted = std::fs::read(&path1).unwrap();
        corrupted[0] ^= 0xFF;
        std::fs::write(&path1, &corrupted).unwrap();
        assert!(!is_bridge_exe_valid(dir));

        let (path3, written3) = materialize_bridge_exe(dir).expect("third materialize");
        assert!(written3);
        assert_eq!(path3, path1);
        assert!(is_bridge_exe_valid(dir));
    }

    #[test]
    fn ensure_device_udid_persists_36_hex_lowercase() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let first = ensure_device_udid(tmp.path()).expect("first udid");
        assert_eq!(first.len(), 36);
        assert!(first.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')));

        let second = ensure_device_udid(tmp.path()).expect("second udid");
        assert_eq!(first, second);
    }

    #[test]
    fn detect_host_mac_address_fallback_is_deterministic_locally_administered() {
        let mac1 = format_fallback_mac_from_udid("7490e28267250e752bbd5144c2946e51f724");
        let mac2 = format_fallback_mac_from_udid("7490e28267250e752bbd5144c2946e51f724");
        assert_eq!(mac1, mac2);
        assert_eq!(mac1.len(), 17);
        let octets: Vec<u8> = mac1
            .split(':')
            .map(|p| u8::from_str_radix(p, 16).expect("hex octet"))
            .collect();
        assert_eq!(octets.len(), 6);
        assert_ne!(octets[0] & 0x02, 0, "locally administered bit must be set");
        assert_eq!(octets[0] & 0x01, 0, "multicast bit must be clear");

        let live_mac = detect_host_mac_address("7490e28267250e752bbd5144c2946e51f724");
        assert_eq!(live_mac.len(), 17);
        assert_eq!(live_mac.split(':').count(), 6);
    }

    #[test]
    fn build_bridge_args_roundtrips_aes192_payload_and_key() {
        let params = SilverPalaceLaunchParams {
            device_udid: "0123456789abcdef0123456789abcdef0123".to_string(),
            mac_address: "02:AA:BB:CC:DD:EE".to_string(),
            wine_game_root: r"z:\mnt\HDD_Data\games\Silver Palace\".to_string(),
            wine_shipping_exe:
                r"z:\mnt\HDD_Data\games\Silver Palace\SilverPalace\Binaries\Win64\SilverPalaceClient-Win64-Shipping.exe"
                    .to_string(),
            is_cn: false,
            user_args: vec!["-dx12".to_string(), "-windowed".to_string()],
        };

        let args = build_bridge_args(&params).expect("build_bridge_args");
        let get_flag = |flag: &str| -> String {
            let pos = args.iter().position(|a| a == flag).expect(flag);
            args[pos + 1].clone()
        };

        let mem = get_flag("--mem");
        let pipe = get_flag("--pipe");
        let key_b64 = get_flag("--key");
        let payload_b64 = get_flag("--payload");
        let game = get_flag("--game");

        assert!(mem.starts_with("SilverPalace_"));
        assert_eq!(mem.len(), "SilverPalace_".len() + 32);
        assert!(pipe.starts_with(r"\\.\pipe\SPLauncher_"));
        assert_eq!(game, params.wine_shipping_exe);

        let dec_key = String::from_utf8(decrypt_transport_b64(&key_b64).expect("dec key")).unwrap();
        assert_eq!(dec_key, mem);

        let dec_payload =
            String::from_utf8(decrypt_transport_b64(&payload_b64).expect("dec payload")).unwrap();
        let val: serde_json::Value = serde_json::from_str(&dec_payload).expect("json");
        assert_eq!(val["DeviceUDID"], params.device_udid);
        assert_eq!(
            val["InstallDir"],
            r"z:\mnt\HDD_Data\games\Silver Palace\SDKGamedata\Paks"
        );
        assert_eq!(val["IpcPipeName"], pipe);
        assert_eq!(val["SubPlatform"], "");
        assert_eq!(val["TrackId"], "");
        assert_eq!(val["account"], "");
        assert_eq!(val["env"], "official_global_release");
        assert_eq!(val["heEpicEnv"], "official_global_release");
        assert!(val["Timestamp"].as_i64().unwrap_or(0) > 1_700_000_000);

        let ticket = val["Ticket"].as_str().expect("Ticket string");
        let parts: Vec<&str> = ticket.split('|').collect();
        assert_eq!(parts.len(), 5);
        assert_eq!(parts[0], "");
        assert_eq!(parts[1], "");
        assert_eq!(parts[2], "02:AA:BB:CC:DD:EE");
        assert_eq!(parts[3].len(), 23); // YYYY-MM-DD HH:MM:SS.mmm
        assert_eq!(parts[4], "dnMwVTlKbzFJejNUcEVmblRPUkhtN0Vo");

        let sep = args.iter().position(|a| a == "--").expect("-- separator");
        assert_eq!(&args[sep + 1..], &["-dx12", "-windowed"]);
    }

    #[test]
    fn cmdline_parser_handles_spaces_and_separator() {
        let raw = to_wide(
            r#"bridge.exe --game "z:\Games\Silver Palace\SilverPalaceClient-Win64-Shipping.exe" -- -dx12"#,
        );
        let mut parser = cmdline::Win32CmdParser::new(&raw);
        let mut buf: cmdline::WideBuf<256> = cmdline::WideBuf::new();
        let mut parsed = Vec::new();
        while parser.next_arg(&mut buf).expect("parse") {
            parsed.push(from_wide(buf.as_slice()));
        }
        assert_eq!(
            parsed,
            vec![
                "bridge.exe",
                "--game",
                r"z:\Games\Silver Palace\SilverPalaceClient-Win64-Shipping.exe",
                "--",
                "-dx12",
            ]
        );
    }
}

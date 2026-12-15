//! Embedded `#![no_std]` Win32 PE64 bridge for `3dmloader.dll` hook injection under Wine/Proton.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use dolphin_domain::BackendError;
use sha2::{Digest, Sha256};

/// File name of the materialized Win32 XXMI bridge executable.
/// Must match `loader = XXMI Launcher.exe` in official `d3dx.ini` packages so `d3d11.dll`'s
/// `DllMain` permits `3dmloader.dll::HookLibrary` to load it cleanly.
pub const BRIDGE_EXE_NAME: &str = "XXMI Launcher.exe";

/// Stdout line emitted by the bridge once `3dmloader.dll::HookLibrary` has armed the hook.
pub const HOOK_READY_SIGNAL: &str = "XXMI_HOOK_READY";

/// Embedded `#![no_std]` Win32 PE binary built at compile time by `build.rs`.
pub const BRIDGE_EXE_BYTES: &[u8] =
    include_bytes!(concat!(env!("OUT_DIR"), "/dolphin-xxmi-bridge.exe"));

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

/// Checks whether `<dir>/dolphin-xxmi-bridge.exe` is a regular file whose size and SHA-256 match.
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

/// Ensures `<dir>/dolphin-xxmi-bridge.exe` is materialized atomically on disk.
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

/// Parameters required to invoke `dolphin-xxmi-bridge.exe` inside a Wine/Proton prefix.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XxmiBridgeParams {
    pub wine_loader_dll: String,
    pub wine_d3d11_dll: String,
    pub target_exe: String,
    pub timeout_secs: u32,
}

/// Validates parameters and formats CLI arguments for `dolphin-xxmi-bridge.exe`.
pub fn build_bridge_args(params: &XxmiBridgeParams) -> Result<Vec<String>, BackendError> {
    let loader = params.wine_loader_dll.trim();
    let dll = params.wine_d3d11_dll.trim();
    let target = params.target_exe.trim();
    if loader.is_empty() {
        return Err(BackendError::Validation(
            "XXMI 3dmloader.dll Wine path cannot be empty".into(),
        ));
    }
    if dll.is_empty() {
        return Err(BackendError::Validation(
            "XXMI d3d11.dll Wine path cannot be empty".into(),
        ));
    }
    if target.is_empty() {
        return Err(BackendError::Validation(
            "XXMI target executable filename cannot be empty".into(),
        ));
    }
    let timeout = params.timeout_secs.clamp(5, 600);
    Ok(vec![
        "--loader".into(),
        loader.to_string(),
        "--dll".into(),
        dll.to_string(),
        "--target".into(),
        target.to_string(),
        "--timeout".into(),
        timeout.to_string(),
    ])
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
        let tmp = tempfile::tempdir().expect("tempdir");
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
    fn build_bridge_args_validates_empty_inputs_and_formats_flags() {
        assert!(
            build_bridge_args(&XxmiBridgeParams {
                wine_loader_dll: "".into(),
                wine_d3d11_dll: r"Z:\xxmi\d3d11.dll".into(),
                target_exe: "StarRail.exe".into(),
                timeout_secs: 60,
            })
            .is_err()
        );
        assert!(
            build_bridge_args(&XxmiBridgeParams {
                wine_loader_dll: r"Z:\xxmi\3dmloader.dll".into(),
                wine_d3d11_dll: "   ".into(),
                target_exe: "StarRail.exe".into(),
                timeout_secs: 60,
            })
            .is_err()
        );
        assert!(
            build_bridge_args(&XxmiBridgeParams {
                wine_loader_dll: r"Z:\xxmi\3dmloader.dll".into(),
                wine_d3d11_dll: r"Z:\xxmi\d3d11.dll".into(),
                target_exe: "".into(),
                timeout_secs: 60,
            })
            .is_err()
        );

        let args = build_bridge_args(&XxmiBridgeParams {
            wine_loader_dll: r"Z:\home\user\xxmi\libs\3dmloader.dll".into(),
            wine_d3d11_dll: r"Z:\home\user\xxmi\packages\wwmi\d3d11.dll".into(),
            target_exe: "Client-Win64-Shipping.exe".into(),
            timeout_secs: 60,
        })
        .expect("valid args");

        assert_eq!(
            args,
            vec![
                "--loader",
                r"Z:\home\user\xxmi\libs\3dmloader.dll",
                "--dll",
                r"Z:\home\user\xxmi\packages\wwmi\d3d11.dll",
                "--target",
                "Client-Win64-Shipping.exe",
                "--timeout",
                "60",
            ]
        );
    }

    #[test]
    fn cmdline_parser_parses_quoted_wine_paths_with_spaces() {
        let raw = to_wide(
            r#"dolphin-xxmi-bridge.exe --loader "Z:\home\my user\xxmi\libs\3dmloader.dll" --dll "Z:\home\my user\xxmi\packages\gimi\d3d11.dll" --target YuanShen.exe --timeout 45"#,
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
                "dolphin-xxmi-bridge.exe",
                "--loader",
                r"Z:\home\my user\xxmi\libs\3dmloader.dll",
                "--dll",
                r"Z:\home\my user\xxmi\packages\gimi\d3d11.dll",
                "--target",
                "YuanShen.exe",
                "--timeout",
                "45",
            ]
        );
        assert_eq!(cmdline::parse_wide_u32(&to_wide("45")), Some(45));
        assert_eq!(cmdline::parse_wide_u32(&to_wide("abc")), None);
    }
}

//! Recognize the official mainland China setup and its installed launcher.
//! The caller selects the executable; Dolphin never reproduces the launch protocol.

use std::path::{Path, PathBuf};

use dolphin_domain::BackendError;

use crate::validate_local_exe_path_str;

pub const GAME_ID: &str = "silver_palace_cn";
pub const TITLE: &str = "白银之城 (Silver Palace CN)";
pub const OFFICIAL_SITE: &str = "https://www.silverpalace.cn/zh-cn/entrance";

fn numeric_parts(s: &str, separator: char, count: usize) -> bool {
    let parts: Vec<_> = s.split(separator).collect();
    parts.len() == count
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
}

/// Only accepts the versioned setup name observed in the publisher's package format.
/// The filename is a UI check, not an authenticity or region signature.
fn is_setup_filename(name: &str) -> bool {
    name.strip_prefix("silverpalace_")
        .and_then(|s| s.strip_suffix(".exe"))
        .and_then(|s| s.rsplit_once('_'))
        .is_some_and(|(version, build)| {
            numeric_parts(version, '.', 3) && numeric_parts(build, '.', 1)
        })
}

fn has_cn_launcher(root: &Path) -> bool {
    std::fs::read_dir(root).ok().is_some_and(|entries| {
        entries.filter_map(Result::ok).any(|entry| {
            entry.file_name().to_str().is_some_and(|name| {
                numeric_parts(name, '.', 4)
                    && entry.path().join("SilverPalaceLauncherCN.exe").is_file()
            })
        })
    })
}

/// Retains the stable top-level Launcher.exe, not a versioned child that an update may replace.
pub fn resolve_executable(raw: &str) -> Result<PathBuf, BackendError> {
    let path = validate_local_exe_path_str(raw)?;
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let is_cn_launcher = name == "launcher.exe" && path.parent().is_some_and(has_cn_launcher);
    if !is_setup_filename(&name) && !is_cn_launcher {
        return Err(BackendError::Validation(
            "Select the official SilverPalace_<version>_<build>.exe setup or the installed CN Launcher.exe (next to its version folder).".into(),
        ));
    }
    std::path::absolute(path).map_err(|error| BackendError::Io(error.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn recognizes_uploaded_setup_and_rejects_unrelated_executables() {
        let root = tempfile::tempdir().unwrap();
        let setup = root.path().join("SilverPalace_1.2.8_2416.exe");
        fs::write(&setup, b"MZ").unwrap();
        assert_eq!(resolve_executable(setup.to_str().unwrap()).unwrap(), setup);
        for name in [
            "SilverPalace.exe",
            "SilverPalace_1.2.8_other.exe",
            "Update.exe",
        ] {
            let path = root.path().join(name);
            fs::write(&path, b"MZ").unwrap();
            assert!(resolve_executable(path.to_str().unwrap()).is_err());
        }
    }

    #[test]
    fn uses_stable_wrapper_only_with_a_cn_launcher_and_accepts_new_versions() {
        let root = tempfile::tempdir().unwrap();
        let wrapper = root.path().join("Launcher.exe");
        fs::write(&wrapper, b"MZ").unwrap();
        let version = root.path().join("1.2.9.2500");
        fs::create_dir(&version).unwrap();
        fs::write(version.join("SilverPalaceLauncher.exe"), b"MZ").unwrap();
        assert!(resolve_executable(wrapper.to_str().unwrap()).is_err());

        let cn = version.join("SilverPalaceLauncherCN.exe");
        fs::write(&cn, b"MZ").unwrap();
        assert_eq!(
            resolve_executable(wrapper.to_str().unwrap()).unwrap(),
            wrapper
        );
        assert!(resolve_executable(cn.to_str().unwrap()).is_err());
    }
}

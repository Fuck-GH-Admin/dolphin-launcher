//! Official GitHub XXMI package manager, manual updater, and isolated `<data_dir>/xxmi/` storage.

use std::collections::HashMap;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use dolphin_backend_api::BackendFuture;
use dolphin_domain::{
    BackendError, BackendEvent, NRMM_GITHUB_REPO, NrmmState, XxmiOverview, XxmiPackageId,
    XxmiPackageState, XxmiSettings,
};
use dolphin_storage::{LinuxDirs, atomic_write_bytes};
use serde::{Deserialize, Serialize};

use crate::{LinuxBackend, LinuxBackendInner};

const VERSION_MARKER_FILE: &str = "version.json";
const GITHUB_USER_AGENT: &str = "dolphin-launcher";

/// In-memory runtime cache for manual XXMI update checks and active download state.
#[derive(Debug, Default)]
pub struct XxmiRuntimeState {
    pub latest_versions: HashMap<XxmiPackageId, String>,
    pub busy_package: Option<XxmiPackageId>,
    pub nrmm_latest_version: Option<String>,
    pub nrmm_busy: bool,
    pub nrmm_error: Option<String>,
    pub checking_updates: bool,
    pub last_checked_at: Option<u64>,
    pub errors: HashMap<XxmiPackageId, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct XxmiVersionMarker {
    version: String,
    repo: String,
    updated_at: u64,
}

#[derive(Debug, Deserialize)]
struct GitHubReleaseResponse {
    tag_name: String,
    #[serde(default)]
    assets: Vec<GitHubReleaseAsset>,
}

#[derive(Debug, Deserialize)]
struct GitHubReleaseAsset {
    name: String,
    browser_download_url: String,
}

/// Root directory `<data_dir>/xxmi`.
pub fn xxmi_root_dir(dirs: &LinuxDirs) -> PathBuf {
    dirs.data_dir.join("xxmi")
}

/// Directory for the embedded Win32 bridge `<data_dir>/xxmi/bin`.
pub fn xxmi_bin_dir(dirs: &LinuxDirs) -> PathBuf {
    xxmi_root_dir(dirs).join("bin")
}

/// Directory for core `XXMI-Libs-Package` (`<data_dir>/xxmi/libs`).
pub fn xxmi_libs_dir(dirs: &LinuxDirs) -> PathBuf {
    xxmi_root_dir(dirs).join("libs")
}

/// Directory for a given package (`libs/` for `Libs`, `packages/<dir_name>/` for importers).
pub fn xxmi_package_dir(dirs: &LinuxDirs, pkg: XxmiPackageId) -> PathBuf {
    if pkg == XxmiPackageId::Libs {
        xxmi_libs_dir(dirs)
    } else {
        xxmi_root_dir(dirs).join("packages").join(pkg.dir_name())
    }
}

/// Mods folder `<data_dir>/xxmi/packages/<dir_name>/Mods`.
pub fn xxmi_mods_dir(dirs: &LinuxDirs, pkg: XxmiPackageId) -> PathBuf {
    xxmi_package_dir(dirs, pkg).join("Mods")
}

/// Directory for No Reload Mod Manager `<data_dir>/xxmi/nrmm`.
pub fn nrmm_dir(dirs: &LinuxDirs) -> PathBuf {
    xxmi_root_dir(dirs).join("nrmm")
}

/// Executable Linux AppImage path `<data_dir>/xxmi/nrmm/no_reload_mod_manager.AppImage`.
pub fn nrmm_appimage_path(dirs: &LinuxDirs) -> PathBuf {
    nrmm_dir(dirs).join("no_reload_mod_manager.AppImage")
}

/// Returns `true` when the NRMM Linux AppImage is installed on disk.
pub fn is_nrmm_installed(dirs: &LinuxDirs) -> bool {
    nrmm_appimage_path(dirs).is_file()
}

/// Resolves NRMM's Flutter data directory (`~/.local/share/no_reload_mod_manager`).
fn nrmm_user_data_dir() -> Option<PathBuf> {
    if let Ok(xdg) = std::env::var("XDG_DATA_HOME") {
        let trimmed = xdg.trim();
        if !trimmed.is_empty() {
            return Some(PathBuf::from(trimmed).join("no_reload_mod_manager"));
        }
    }
    std::env::var_os("HOME").map(|home| {
        PathBuf::from(home)
            .join(".local")
            .join("share")
            .join("no_reload_mod_manager")
    })
}

/// Exact `shared_preferences.json` keys used by No Reload Mod Manager for each XXMI package.
const NRMM_MODS_PATH_KEYS: &[(XxmiPackageId, &str)] = &[
    (XxmiPackageId::Gimi, "flutter.modsPathGenshin"),
    (XxmiPackageId::Srmi, "flutter.modsPathHsr"),
    (XxmiPackageId::Zzmi, "flutter.modsPathZzz"),
    (XxmiPackageId::Wwmi, "flutter.modsPathWuwa"),
    (XxmiPackageId::Efmi, "flutter.modsPathEndfield2"),
];

/// Safely merges installed XXMI package `Mods/` paths into NRMM's `shared_preferences.json`
/// without overwriting any other user preferences (hotkeys, language, window geometry, etc.).
pub fn sync_nrmm_mods_paths_to(dirs: &LinuxDirs, prefs_path: &Path) -> Result<usize, BackendError> {
    let mut map: serde_json::Map<String, serde_json::Value> = std::fs::read_to_string(prefs_path)
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default();

    let mut updated = 0usize;
    for &(pkg, key) in NRMM_MODS_PATH_KEYS {
        let mods_dir = xxmi_mods_dir(dirs, pkg);
        if is_package_installed(dirs, pkg) || mods_dir.is_dir() {
            let _ = std::fs::create_dir_all(&mods_dir);
            let path_str = mods_dir.to_string_lossy().into_owned();
            if map.get(key).and_then(|v| v.as_str()) != Some(path_str.as_str()) {
                map.insert(key.to_string(), serde_json::Value::String(path_str));
                updated += 1;
            }
        }
    }

    if updated > 0 || !prefs_path.is_file() {
        let bytes = serde_json::to_vec(&serde_json::Value::Object(map)).map_err(|e| {
            BackendError::Io(format!("Failed serializing NRMM shared_preferences.json: {e}"))
        })?;
        atomic_write_bytes(prefs_path, &bytes).map_err(|e| {
            BackendError::Io(format!(
                "Failed writing NRMM preferences at {}: {e}",
                prefs_path.display()
            ))
        })?;
    }
    Ok(updated)
}

/// Auto-syncs installed XXMI `Mods/` paths into the user's NRMM `shared_preferences.json`.
pub fn sync_nrmm_mods_paths(dirs: &LinuxDirs) -> Result<usize, BackendError> {
    let Some(user_dir) = nrmm_user_data_dir() else {
        return Ok(0);
    };
    sync_nrmm_mods_paths_to(dirs, &user_dir.join("shared_preferences.json"))
}

/// Returns `true` when NRMM's single-instance Unix socket is currently accepting connections.
pub fn is_nrmm_running() -> bool {
    #[cfg(unix)]
    {
        if let Some(user_dir) = nrmm_user_data_dir() {
            let sock = user_dir.join("socket");
            if sock.exists() && std::os::unix::net::UnixStream::connect(&sock).is_ok() {
                return true;
            }
        }
    }
    false
}

/// Launches the installed NRMM Linux AppImage after auto-syncing `Mods/` paths.
/// Returns `Ok(false)` when NRMM is already running (avoiding duplicate zombie instances),
/// or `Ok(true)` when a fresh instance was spawned.
pub fn launch_nrmm_process(dirs: &LinuxDirs, _skip_if_running: bool) -> Result<bool, BackendError> {
    let appimage = nrmm_appimage_path(dirs);
    if !appimage.is_file() {
        return Err(BackendError::NotFound(
            "No Reload Mod Manager is not downloaded yet. Download it in Settings → XXMI Mods."
                .into(),
        ));
    }
    let _ = sync_nrmm_mods_paths(dirs);

    if is_nrmm_running() {
        return Ok(false);
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&appimage, std::fs::Permissions::from_mode(0o755));
    }

    let mut cmd = std::process::Command::new(&appimage);
    // NRMM's Flutter plugins (`window_manager`, `tray_manager`, `hotkey_manager`) rely on X11 APIs;
    // forcing XWayland when `DISPLAY` is available ensures tray unhide & Alt+W work on Wayland DEs.
    if std::env::var_os("DISPLAY").is_some() && std::env::var_os("GDK_BACKEND").is_none() {
        cmd.env("GDK_BACKEND", "x11");
    }
    if !Path::new("/dev/fuse").exists() {
        cmd.env("APPIMAGE_EXTRACT_AND_RUN", "1");
    }
    let mut child = cmd
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|e| {
            BackendError::Runtime(format!(
                "Failed to launch No Reload Mod Manager ({}): {e}",
                appimage.display()
            ))
        })?;
    // Reap child in a background thread so exited NRMM processes never linger as `<defunct>` zombies.
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(true)
}

/// Returns `true` when core `XXMI-Libs` DLLs exist on disk.
pub fn is_libs_installed(dirs: &LinuxDirs) -> bool {
    let dir = xxmi_libs_dir(dirs);
    dir.join("3dmloader.dll").is_file()
        && dir.join("d3d11.dll").is_file()
        && dir.join("d3dcompiler_47.dll").is_file()
}

/// Returns `true` when `pkg` is installed on disk.
pub fn is_package_installed(dirs: &LinuxDirs, pkg: XxmiPackageId) -> bool {
    if pkg == XxmiPackageId::Libs {
        return is_libs_installed(dirs);
    }
    let dir = xxmi_package_dir(dirs, pkg);
    dir.join("d3dx.ini").is_file() && dir.join("d3d11.dll").is_file()
}

/// Validates that both `XXMI-Libs` and the game's importer package are installed before enabling.
pub fn validate_game_ready_to_enable(
    dirs: &LinuxDirs,
    game_id: &str,
) -> Result<XxmiPackageId, BackendError> {
    let pkg = XxmiPackageId::from_game_id(game_id).ok_or_else(|| {
        BackendError::Validation(format!("Game '{game_id}' is not supported by XXMI"))
    })?;
    if !is_libs_installed(dirs) {
        return Err(BackendError::Validation(
            "Download XXMI Core Libraries (or download this game's XXMI package) before enabling."
                .into(),
        ));
    }
    if !is_package_installed(dirs, pkg) {
        return Err(BackendError::Validation(format!(
            "Download {} ({}) before enabling XXMI for this game.",
            pkg.display_name(),
            pkg.short_code()
        )));
    }
    Ok(pkg)
}

/// Strips whitespace and a leading `v`/`V` prefix from a GitHub release tag.
pub fn normalize_version_tag(raw: &str) -> String {
    let trimmed = raw.trim();
    trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed)
        .to_string()
}

fn parse_version_tuple(raw: &str) -> Option<Vec<u64>> {
    let norm = normalize_version_tag(raw);
    let core = norm.split(['-', '+']).next().unwrap_or("");
    if core.is_empty() {
        return None;
    }
    let parts: Option<Vec<u64>> = core.split('.').map(|s| s.parse::<u64>().ok()).collect();
    parts
}

/// Returns `true` when `latest` is strictly newer than `installed`.
pub fn is_newer_version(installed: &str, latest: &str) -> bool {
    let inst_norm = normalize_version_tag(installed);
    let lat_norm = normalize_version_tag(latest);
    if inst_norm.is_empty() || lat_norm.is_empty() || inst_norm.eq_ignore_ascii_case(&lat_norm) {
        return false;
    }
    match (parse_version_tuple(&inst_norm), parse_version_tuple(&lat_norm)) {
        (Some(mut a), Some(mut b)) => {
            let max_len = a.len().max(b.len());
            a.resize(max_len, 0);
            b.resize(max_len, 0);
            b > a
        }
        _ => inst_norm != lat_norm,
    }
}

fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Atomically writes `version.json` inside a package directory.
pub fn write_version_marker(dir: &Path, version: &str, repo: &str) -> Result<(), BackendError> {
    let marker = XxmiVersionMarker {
        version: normalize_version_tag(version),
        repo: repo.to_string(),
        updated_at: unix_now_secs(),
    };
    let bytes = serde_json::to_vec_pretty(&marker)
        .map_err(|e| BackendError::Io(format!("Failed serializing XXMI version marker: {e}")))?;
    atomic_write_bytes(&dir.join(VERSION_MARKER_FILE), &bytes)
        .map_err(|e| BackendError::Io(format!("Failed writing XXMI version marker: {e}")))
}

fn read_version_marker(dir: &Path) -> Option<String> {
    let raw = std::fs::read_to_string(dir.join(VERSION_MARKER_FILE)).ok()?;
    let marker: XxmiVersionMarker = serde_json::from_str(&raw).ok()?;
    let norm = normalize_version_tag(&marker.version);
    (!norm.is_empty()).then_some(norm)
}

/// Builds a live [`XxmiOverview`] snapshot from disk state, persisted settings, and in-memory cache.
pub fn build_xxmi_overview(
    dirs: &LinuxDirs,
    settings: &XxmiSettings,
    latest_cache: &HashMap<XxmiPackageId, String>,
    busy: Option<XxmiPackageId>,
    checking: bool,
    last_checked_at: Option<u64>,
) -> XxmiOverview {
    build_xxmi_overview_with_errors(
        dirs,
        settings,
        latest_cache,
        busy,
        checking,
        last_checked_at,
        &HashMap::new(),
    )
}

pub fn build_xxmi_overview_with_errors(
    dirs: &LinuxDirs,
    settings: &XxmiSettings,
    latest_cache: &HashMap<XxmiPackageId, String>,
    busy: Option<XxmiPackageId>,
    checking: bool,
    last_checked_at: Option<u64>,
    errors: &HashMap<XxmiPackageId, String>,
) -> XxmiOverview {
    let packages = XxmiPackageId::ALL
        .into_iter()
        .map(|id| {
            let dir = xxmi_package_dir(dirs, id);
            let installed = is_package_installed(dirs, id);
            let installed_version = if installed {
                read_version_marker(&dir)
            } else {
                None
            };
            let latest_version = latest_cache.get(&id).map(|v| normalize_version_tag(v));
            let update_available = match (&installed_version, &latest_version) {
                (Some(inst), Some(lat)) => is_newer_version(inst, lat),
                _ => false,
            };
            let enabled = id
                .game_id()
                .is_some_and(|gid| installed && settings.is_game_enabled(gid));
            XxmiPackageState {
                id,
                game_id: id.game_id().map(str::to_string),
                display_name: id.display_name().to_string(),
                short_code: id.short_code().to_string(),
                repo: id.repo().to_string(),
                installed,
                installed_version,
                latest_version,
                update_available,
                enabled,
                busy: busy == Some(id),
                error: errors.get(&id).cloned(),
                has_existing_user_data: false,
            }
        })
        .collect();

    let nrmm_installed = is_nrmm_installed(dirs);
    let nrmm_installed_version = if nrmm_installed {
        read_version_marker(&nrmm_dir(dirs))
    } else {
        None
    };

    XxmiOverview {
        enabled: settings.enabled,
        packages,
        nrmm: NrmmState {
            installed: nrmm_installed,
            installed_version: nrmm_installed_version,
            latest_version: None,
            update_available: false,
            auto_launch: nrmm_installed && settings.nrmm_auto_launch,
            busy: false,
            error: None,
        },
        checking_updates: checking,
        last_checked_at,
    }
}

fn validate_zip_relative_path(raw_name: &str) -> Result<PathBuf, BackendError> {
    let normalized = raw_name.replace('\\', "/");
    if normalized.starts_with('/') || normalized.starts_with("//") {
        return Err(BackendError::Validation(format!(
            "Refusing to extract absolute ZIP path: {raw_name}"
        )));
    }
    let path = Path::new(&normalized);
    let mut clean = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::Normal(part) => {
                let s = part.to_string_lossy();
                if s.contains(':') {
                    return Err(BackendError::Validation(format!(
                        "Refusing to extract drive-prefixed ZIP path: {raw_name}"
                    )));
                }
                clean.push(part);
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(BackendError::Validation(format!(
                    "Refusing to extract unsafe ZIP path: {raw_name}"
                )));
            }
        }
    }
    Ok(clean)
}

fn is_preserved_user_path(rel_path: &Path) -> bool {
    let Some(first) = rel_path.components().next() else {
        return false;
    };
    let Component::Normal(os_name) = first else {
        return false;
    };
    let name = os_name.to_string_lossy();
    name.eq_ignore_ascii_case("Mods")
        || name.eq_ignore_ascii_case("ShaderFixes")
        || name.eq_ignore_ascii_case("d3dx_user.ini")
}

/// Extracts an official XXMI release ZIP into `dest_dir` with strict zip-slip/symlink rejection.
/// When `preserve_user_paths` is `true`, existing files in `Mods/`, `ShaderFixes/`, and `d3dx_user.ini`
/// are never overwritten or deleted.
pub fn extract_xxmi_zip_preserving_user_data(
    zip_bytes: &[u8],
    dest_dir: &Path,
    preserve_user_paths: bool,
) -> Result<(), BackendError> {
    let cursor = std::io::Cursor::new(zip_bytes);
    let mut archive = zip::ZipArchive::new(cursor)
        .map_err(|e| BackendError::Validation(format!("Invalid XXMI ZIP archive: {e}")))?;

    // Pass 1: Validate every entry before touching the filesystem.
    let mut validated: Vec<(usize, PathBuf, bool)> = Vec::with_capacity(archive.len());
    for i in 0..archive.len() {
        let entry = archive
            .by_index(i)
            .map_err(|e| BackendError::Io(format!("Failed reading ZIP entry #{i}: {e}")))?;
        if let Some(mode) = entry.unix_mode()
            && (mode & 0o170000) == 0o120000
        {
            return Err(BackendError::Validation(format!(
                "Refusing to extract symlink entry from XXMI ZIP: {}",
                entry.name()
            )));
        }
        let rel = validate_zip_relative_path(entry.name())?;
        let is_dir = entry.is_dir() || entry.name().ends_with('/') || entry.name().ends_with('\\');
        if !rel.as_os_str().is_empty() {
            validated.push((i, rel, is_dir));
        }
    }

    std::fs::create_dir_all(dest_dir)
        .map_err(|e| BackendError::Io(format!("Failed creating {}: {e}", dest_dir.display())))?;

    // Pass 2: Extract safely.
    for (idx, rel, is_dir) in validated {
        let target = dest_dir.join(&rel);
        if is_dir {
            std::fs::create_dir_all(&target).map_err(|e| {
                BackendError::Io(format!("Failed creating dir {}: {e}", target.display()))
            })?;
            continue;
        }
        if preserve_user_paths && is_preserved_user_path(&rel) && target.exists() {
            continue;
        }
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|e| {
                BackendError::Io(format!("Failed creating parent {}: {e}", parent.display()))
            })?;
        }
        let mut entry = archive
            .by_index(idx)
            .map_err(|e| BackendError::Io(format!("Failed reading ZIP entry #{idx}: {e}")))?;
        let mut buf = Vec::with_capacity(entry.size() as usize);
        entry
            .read_to_end(&mut buf)
            .map_err(|e| BackendError::Io(format!("Failed decompressing {}: {e}", rel.display())))?;
        atomic_write_bytes(&target, &buf)
            .map_err(|e| BackendError::Io(format!("Failed writing {}: {e}", target.display())))?;
    }

    Ok(())
}

/// Copies `d3d11.dll`, `3dmigoto.dll` (Wine basename-collision-free alias of `d3d11.dll`),
/// and `d3dcompiler_47.dll` from `libs_dir` into an importer `pkg_dir`.
pub fn sync_libs_dlls_into_package(libs_dir: &Path, pkg_dir: &Path) -> Result<(), BackendError> {
    std::fs::create_dir_all(pkg_dir)
        .map_err(|e| BackendError::Io(format!("Failed creating {}: {e}", pkg_dir.display())))?;
    for (src_name, dst_name) in [
        ("d3d11.dll", "d3d11.dll"),
        ("d3d11.dll", "3dmigoto.dll"),
        ("d3dcompiler_47.dll", "d3dcompiler_47.dll"),
    ] {
        let src = libs_dir.join(src_name);
        let bytes = std::fs::read(&src).map_err(|e| {
            BackendError::Io(format!(
                "Missing XXMI core DLL {}: {e}",
                src.display()
            ))
        })?;
        let dst = pkg_dir.join(dst_name);
        atomic_write_bytes(&dst, &bytes).map_err(|e| {
            BackendError::Io(format!(
                "Failed syncing {} to {}: {e}",
                dst_name,
                dst.display()
            ))
        })?;
    }
    Ok(())
}

async fn fetch_latest_github_release(
    http: &reqwest::Client,
    repo: &str,
) -> Result<GitHubReleaseResponse, BackendError> {
    let url = format!("https://api.github.com/repos/{repo}/releases/latest");
    let resp = http
        .get(&url)
        .header(reqwest::header::USER_AGENT, GITHUB_USER_AGENT)
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .send()
        .await
        .map_err(|e| BackendError::Network(format!("Failed querying GitHub {repo}: {e}")))?;

    if !resp.status().is_success() {
        return Err(BackendError::Network(format!(
            "GitHub API returned {} for {repo}",
            resp.status()
        )));
    }
    resp.json::<GitHubReleaseResponse>()
        .await
        .map_err(|e| BackendError::Network(format!("Failed parsing GitHub release for {repo}: {e}")))
}

async fn download_and_install_single_package(
    http: &reqwest::Client,
    dirs: &LinuxDirs,
    pkg: XxmiPackageId,
) -> Result<String, BackendError> {
    let release = fetch_latest_github_release(http, pkg.repo()).await?;
    let zip_asset = release
        .assets
        .iter()
        .find(|a| a.name.to_ascii_lowercase().ends_with(".zip"))
        .ok_or_else(|| {
            BackendError::Network(format!(
                "No .zip release asset found for {} ({})",
                pkg.short_code(),
                pkg.repo()
            ))
        })?;

    let resp = http
        .get(&zip_asset.browser_download_url)
        .header(reqwest::header::USER_AGENT, GITHUB_USER_AGENT)
        .send()
        .await
        .map_err(|e| {
            BackendError::Network(format!(
                "Failed downloading {} from GitHub: {e}",
                zip_asset.name
            ))
        })?;

    if !resp.status().is_success() {
        return Err(BackendError::Network(format!(
            "GitHub download returned {} for {}",
            resp.status(),
            zip_asset.name
        )));
    }

    let bytes = resp
        .bytes()
        .await
        .map_err(|e| BackendError::Network(format!("Failed reading download stream: {e}")))?;

    let dest_dir = xxmi_package_dir(dirs, pkg);
    let preserve_user_paths = pkg != XxmiPackageId::Libs;
    extract_xxmi_zip_preserving_user_data(&bytes, &dest_dir, preserve_user_paths)?;

    let libs_dir = xxmi_libs_dir(dirs);
    if pkg == XxmiPackageId::Libs {
        // Re-sync updated core DLLs into all already-installed game importer directories.
        for game_pkg in XxmiPackageId::GAME_PACKAGES {
            let game_dir = xxmi_package_dir(dirs, game_pkg);
            if game_dir.join("d3dx.ini").is_file() {
                sync_libs_dlls_into_package(&libs_dir, &game_dir)?;
            }
        }
    } else {
        sync_libs_dlls_into_package(&libs_dir, &dest_dir)?;
        let mods_dir = xxmi_mods_dir(dirs, pkg);
        std::fs::create_dir_all(&mods_dir).map_err(|e| {
            BackendError::Io(format!(
                "Failed creating Mods directory {}: {e}",
                mods_dir.display()
            ))
        })?;
    }

    let normalized_tag = normalize_version_tag(&release.tag_name);
    write_version_marker(&dest_dir, &normalized_tag, pkg.repo())?;
    if pkg != XxmiPackageId::Libs && is_nrmm_installed(dirs) {
        let _ = sync_nrmm_mods_paths(dirs);
    }
    Ok(normalized_tag)
}

async fn download_and_install_nrmm(
    http: &reqwest::Client,
    dirs: &LinuxDirs,
) -> Result<String, BackendError> {
    let release = fetch_latest_github_release(http, NRMM_GITHUB_REPO).await?;
    let asset = release
        .assets
        .iter()
        .find(|a| {
            let lower = a.name.to_ascii_lowercase();
            lower.ends_with(".appimage") && lower.contains("linux")
        })
        .or_else(|| {
            release
                .assets
                .iter()
                .find(|a| a.name.to_ascii_lowercase().ends_with(".appimage"))
        })
        .ok_or_else(|| {
            BackendError::Runtime(format!(
                "No Linux .AppImage asset found in {NRMM_GITHUB_REPO} release {}",
                release.tag_name
            ))
        })?;

    let resp = http
        .get(&asset.browser_download_url)
        .header(reqwest::header::USER_AGENT, GITHUB_USER_AGENT)
        .send()
        .await
        .map_err(|e| BackendError::Network(format!("Failed downloading {}: {e}", asset.name)))?;
    if !resp.status().is_success() {
        return Err(BackendError::Network(format!(
            "Downloading {} returned HTTP {}",
            asset.name,
            resp.status()
        )));
    }
    let bytes = resp.bytes().await.map_err(|e| {
        BackendError::Network(format!("Failed reading {} body: {e}", asset.name))
    })?;

    let dest_dir = nrmm_dir(dirs);
    std::fs::create_dir_all(&dest_dir).map_err(|e| {
        BackendError::Io(format!(
            "Failed creating NRMM directory {}: {e}",
            dest_dir.display()
        ))
    })?;
    let appimage_path = nrmm_appimage_path(dirs);
    atomic_write_bytes(&appimage_path, &bytes).map_err(|e| {
        BackendError::Io(format!(
            "Failed writing NRMM AppImage {}: {e}",
            appimage_path.display()
        ))
    })?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&appimage_path, std::fs::Permissions::from_mode(0o755));
    }

    let normalized_tag = normalize_version_tag(&release.tag_name);
    write_version_marker(&dest_dir, &normalized_tag, NRMM_GITHUB_REPO)?;
    let _ = sync_nrmm_mods_paths(dirs);
    Ok(normalized_tag)
}

impl LinuxBackendInner {
    pub(crate) fn snapshot_xxmi_overview(&self) -> XxmiOverview {
        let settings = {
            let guard = self
                .schema
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.global.xxmi.to_domain()
        };
        let rt = self
            .xxmi_runtime
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut overview = build_xxmi_overview_with_errors(
            &self.config.dirs,
            &settings,
            &rt.latest_versions,
            rt.busy_package,
            rt.checking_updates,
            rt.last_checked_at,
            &rt.errors,
        );
        let nrmm_latest = rt.nrmm_latest_version.as_deref().map(normalize_version_tag);
        let nrmm_update = match (&overview.nrmm.installed_version, &nrmm_latest) {
            (Some(inst), Some(lat)) => is_newer_version(inst, lat),
            _ => false,
        };
        overview.nrmm.latest_version = nrmm_latest;
        overview.nrmm.update_available = nrmm_update;
        overview.nrmm.busy = rt.nrmm_busy;
        overview.nrmm.error = rt.nrmm_error.clone();
        overview
    }
}

impl LinuxBackend {
    pub(crate) fn get_xxmi_overview_impl(&self) -> BackendFuture<Result<XxmiOverview, BackendError>> {
        self.bridge(|inner| async move { Ok(inner.snapshot_xxmi_overview()) })
    }

    pub(crate) fn set_xxmi_enabled_impl(
        &self,
        enabled: bool,
    ) -> BackendFuture<Result<XxmiOverview, BackendError>> {
        self.bridge(move |inner| async move {
            let updated_global = {
                let mut guard = inner
                    .schema
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                guard.global.xxmi.enabled = enabled;
                inner.store.save_atomic(&guard)?;
                guard.global.to_domain()
            };
            inner.emit(BackendEvent::GlobalSettingsUpdated(updated_global));
            let overview = inner.snapshot_xxmi_overview();
            inner.emit(BackendEvent::XxmiUpdated(overview.clone()));
            Ok(overview)
        })
    }

    pub(crate) fn set_xxmi_game_enabled_impl(
        &self,
        game_id: &str,
        enabled: bool,
    ) -> BackendFuture<Result<XxmiOverview, BackendError>> {
        let game_id = game_id.trim().to_ascii_lowercase();
        self.bridge(move |inner| async move {
            let pkg = XxmiPackageId::from_game_id(&game_id).ok_or_else(|| {
                BackendError::Validation(format!("Game '{game_id}' is not supported by XXMI"))
            })?;
            if enabled {
                validate_game_ready_to_enable(&inner.config.dirs, &game_id)?;
            }
            let updated_global = {
                let mut guard = inner
                    .schema
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                guard
                    .global
                    .xxmi
                    .enabled_games
                    .insert(pkg.game_id().unwrap_or(&game_id).to_string(), enabled);
                inner.store.save_atomic(&guard)?;
                guard.global.to_domain()
            };
            inner.emit(BackendEvent::GlobalSettingsUpdated(updated_global));
            let overview = inner.snapshot_xxmi_overview();
            inner.emit(BackendEvent::XxmiUpdated(overview.clone()));
            Ok(overview)
        })
    }

    pub(crate) fn check_xxmi_updates_impl(
        &self,
    ) -> BackendFuture<Result<XxmiOverview, BackendError>> {
        self.bridge(|inner| async move {
            {
                let mut rt = inner
                    .xxmi_runtime
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                if rt.checking_updates {
                    return Ok(inner.snapshot_xxmi_overview());
                }
                rt.checking_updates = true;
                rt.errors.clear();
                rt.nrmm_error = None;
            }
            inner.emit(BackendEvent::XxmiUpdated(inner.snapshot_xxmi_overview()));

            let mut tasks = tokio::task::JoinSet::new();
            for pkg in XxmiPackageId::ALL {
                let http = inner.http.clone();
                tasks.spawn(async move {
                    let res = fetch_latest_github_release(&http, pkg.repo()).await;
                    (Some(pkg), res)
                });
            }
            {
                let http = inner.http.clone();
                tasks.spawn(async move {
                    let res = fetch_latest_github_release(&http, NRMM_GITHUB_REPO).await;
                    (None, res)
                });
            }

            let mut any_error: Option<String> = None;
            while let Some(joined) = tasks.join_next().await {
                if let Ok((pkg_opt, res)) = joined {
                    let mut rt = inner
                        .xxmi_runtime
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    match (pkg_opt, res) {
                        (Some(pkg), Ok(release)) => {
                            rt.latest_versions
                                .insert(pkg, normalize_version_tag(&release.tag_name));
                            rt.errors.remove(&pkg);
                        }
                        (Some(pkg), Err(err)) => {
                            let msg = err.to_string();
                            rt.errors.insert(pkg, msg.clone());
                            if any_error.is_none() {
                                any_error = Some(msg);
                            }
                        }
                        (None, Ok(release)) => {
                            rt.nrmm_latest_version = Some(normalize_version_tag(&release.tag_name));
                            rt.nrmm_error = None;
                        }
                        (None, Err(err)) => {
                            let msg = err.to_string();
                            rt.nrmm_error = Some(msg.clone());
                            if any_error.is_none() {
                                any_error = Some(msg);
                            }
                        }
                    }
                }
            }

            {
                let mut rt = inner
                    .xxmi_runtime
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                rt.checking_updates = false;
                rt.last_checked_at = Some(unix_now_secs());
            }

            let overview = inner.snapshot_xxmi_overview();
            inner.emit(BackendEvent::XxmiUpdated(overview.clone()));
            if let Some(err_msg) = any_error {
                inner.emit(BackendEvent::Toast {
                    message: "Some XXMI update checks failed.".into(),
                    is_error: true,
                    detail_log: Some(err_msg),
                });
            }
            Ok(overview)
        })
    }

    pub(crate) fn download_or_update_xxmi_package_impl(
        &self,
        pkg: XxmiPackageId,
    ) -> BackendFuture<Result<XxmiOverview, BackendError>> {
        self.bridge(move |inner| async move {
            {
                let mut rt = inner
                    .xxmi_runtime
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                if rt.busy_package.is_some() {
                    return Err(BackendError::Validation(
                        "Another XXMI package download is already in progress.".into(),
                    ));
                }
                rt.busy_package = Some(pkg);
                rt.errors.remove(&pkg);
            }
            inner.emit(BackendEvent::XxmiUpdated(inner.snapshot_xxmi_overview()));

            let result: Result<(), BackendError> = async {
                if pkg != XxmiPackageId::Libs && !is_libs_installed(&inner.config.dirs) {
                    let libs_ver = download_and_install_single_package(
                        &inner.http,
                        &inner.config.dirs,
                        XxmiPackageId::Libs,
                    )
                    .await?;
                    let mut rt = inner
                        .xxmi_runtime
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    rt.latest_versions.insert(XxmiPackageId::Libs, libs_ver);
                }
                let ver =
                    download_and_install_single_package(&inner.http, &inner.config.dirs, pkg)
                        .await?;
                let mut rt = inner
                    .xxmi_runtime
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                rt.latest_versions.insert(pkg, ver);
                Ok(())
            }
            .await;

            {
                let mut rt = inner
                    .xxmi_runtime
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                rt.busy_package = None;
                if let Err(ref err) = result {
                    rt.errors.insert(pkg, err.to_string());
                }
            }

            let overview = inner.snapshot_xxmi_overview();
            inner.emit(BackendEvent::XxmiUpdated(overview.clone()));
            match result {
                Ok(()) => {
                    inner.emit(BackendEvent::info_toast(format!(
                        "{} ({}) is ready.",
                        pkg.display_name(),
                        pkg.short_code()
                    )));
                    Ok(overview)
                }
                Err(err) => {
                    inner.emit(BackendEvent::error_toast(
                        format!("Failed to download {} ({})", pkg.display_name(), pkg.short_code()),
                        err.to_string(),
                    ));
                    Err(err)
                }
            }
        })
    }

    pub(crate) fn open_xxmi_mods_dir_impl(
        &self,
        game_id: &str,
    ) -> BackendFuture<Result<(), BackendError>> {
        let game_id = game_id.trim().to_ascii_lowercase();
        self.bridge(move |inner| async move {
            let pkg = XxmiPackageId::from_game_id(&game_id).ok_or_else(|| {
                BackendError::Validation(format!("Game '{game_id}' is not supported by XXMI"))
            })?;
            let mods_dir = xxmi_mods_dir(&inner.config.dirs, pkg);
            std::fs::create_dir_all(&mods_dir).map_err(|e| {
                BackendError::Io(format!(
                    "Failed creating Mods directory {}: {e}",
                    mods_dir.display()
                ))
            })?;
            std::process::Command::new("xdg-open")
                .arg(&mods_dir)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .map_err(|e| {
                    BackendError::Io(format!(
                        "Failed to open Mods folder {}: {e}",
                        mods_dir.display()
                    ))
                })?;
            Ok(())
        })
    }

    pub(crate) fn download_or_update_nrmm_impl(
        &self,
    ) -> BackendFuture<Result<XxmiOverview, BackendError>> {
        self.bridge(|inner| async move {
            {
                let mut rt = inner
                    .xxmi_runtime
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                if rt.nrmm_busy {
                    return Err(BackendError::Validation(
                        "No Reload Mod Manager download is already in progress.".into(),
                    ));
                }
                rt.nrmm_busy = true;
                rt.nrmm_error = None;
            }
            inner.emit(BackendEvent::XxmiUpdated(inner.snapshot_xxmi_overview()));

            let result = download_and_install_nrmm(&inner.http, &inner.config.dirs).await;

            {
                let mut rt = inner
                    .xxmi_runtime
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                rt.nrmm_busy = false;
                match &result {
                    Ok(ver) => {
                        rt.nrmm_latest_version = Some(ver.clone());
                        rt.nrmm_error = None;
                    }
                    Err(err) => {
                        rt.nrmm_error = Some(err.to_string());
                    }
                }
            }

            let overview = inner.snapshot_xxmi_overview();
            inner.emit(BackendEvent::XxmiUpdated(overview.clone()));
            match result {
                Ok(ver) => {
                    inner.emit(BackendEvent::info_toast(format!(
                        "No Reload Mod Manager v{ver} is ready (Mods paths auto-synced)."
                    )));
                    Ok(overview)
                }
                Err(err) => {
                    inner.emit(BackendEvent::error_toast(
                        "Failed to download No Reload Mod Manager",
                        err.to_string(),
                    ));
                    Err(err)
                }
            }
        })
    }

    pub(crate) fn launch_nrmm_impl(&self) -> BackendFuture<Result<(), BackendError>> {
        self.bridge(|inner| async move {
            let dirs = inner.config.dirs.clone();
            let launched =
                tokio::task::spawn_blocking(move || launch_nrmm_process(&dirs, false))
                    .await
                    .map_err(|e| {
                        BackendError::Runtime(format!("NRMM launch task failed: {e}"))
                    })??;
            if launched {
                inner.emit(BackendEvent::info_toast(
                    "No Reload Mod Manager launched (check System Tray or press Alt+W in-game).",
                ));
            } else {
                inner.emit(BackendEvent::info_toast(
                    "No Reload Mod Manager is already running (open from System Tray or press Alt+W).",
                ));
            }
            Ok(())
        })
    }

    pub(crate) fn set_nrmm_auto_launch_impl(
        &self,
        enabled: bool,
    ) -> BackendFuture<Result<XxmiOverview, BackendError>> {
        self.bridge(move |inner| async move {
            if enabled && !is_nrmm_installed(&inner.config.dirs) {
                return Err(BackendError::Validation(
                    "Download No Reload Mod Manager before enabling Auto-Launch.".into(),
                ));
            }
            {
                let mut guard = inner
                    .schema
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                guard.global.xxmi.nrmm_auto_launch = enabled;
                inner.store.save_atomic(&guard)?;
            }
            let overview = inner.snapshot_xxmi_overview();
            inner.emit(BackendEvent::XxmiUpdated(overview.clone()));
            Ok(overview)
        })
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::io::Write;

    use dolphin_domain::{BackendError, XxmiPackageId, XxmiSettings};
    use dolphin_storage::LinuxDirs;

    use super::*;

    fn build_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut cursor = std::io::Cursor::new(Vec::new());
        {
            let mut writer = zip::ZipWriter::new(&mut cursor);
            let options = zip::write::SimpleFileOptions::default();
            for (name, data) in entries {
                if name.ends_with('/') {
                    writer.add_directory(*name, options).expect("add_directory");
                } else {
                    writer.start_file(*name, options).expect("start_file");
                    writer.write_all(data).expect("write_all");
                }
            }
            writer.finish().expect("finish zip");
        }
        cursor.into_inner()
    }

    #[test]
    fn extract_xxmi_zip_rejects_path_traversal_and_absolute_paths() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let traversal = build_zip(&[("../evil.dll", b"boom")]);
        assert!(extract_xxmi_zip_preserving_user_data(&traversal, tmp.path(), true).is_err());

        let abs = build_zip(&[("/tmp/evil.dll", b"boom")]);
        assert!(extract_xxmi_zip_preserving_user_data(&abs, tmp.path(), true).is_err());
    }

    #[test]
    fn extract_xxmi_zip_preserves_mods_shaderfixes_and_d3dx_user_ini() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let dest = tmp.path();
        std::fs::create_dir_all(dest.join("Mods/custom_skin")).unwrap();
        std::fs::create_dir_all(dest.join("ShaderFixes")).unwrap();
        std::fs::create_dir_all(dest.join("Core")).unwrap();
        std::fs::write(dest.join("Mods/custom_skin/mod.ini"), b"user_mod").unwrap();
        std::fs::write(dest.join("ShaderFixes/custom.txt"), b"user_shader").unwrap();
        std::fs::write(dest.join("d3dx_user.ini"), b"user_prefs=1").unwrap();
        std::fs::write(dest.join("d3dx.ini"), b"old_d3dx").unwrap();
        std::fs::write(dest.join("Core/old.ini"), b"old_core").unwrap();

        let update_zip = build_zip(&[
            ("d3dx.ini", b"new_d3dx"),
            ("Core/new.ini", b"new_core"),
            ("Mods/", b""),
            ("Mods/custom_skin/mod.ini", b"OVERWRITE_ATTEMPT"),
            ("ShaderFixes/custom.txt", b"OVERWRITE_ATTEMPT"),
            ("d3dx_user.ini", b"OVERWRITE_ATTEMPT"),
        ]);

        extract_xxmi_zip_preserving_user_data(&update_zip, dest, true).expect("extract update");

        assert_eq!(std::fs::read(dest.join("d3dx.ini")).unwrap(), b"new_d3dx");
        assert_eq!(std::fs::read(dest.join("Core/new.ini")).unwrap(), b"new_core");
        assert_eq!(
            std::fs::read(dest.join("Mods/custom_skin/mod.ini")).unwrap(),
            b"user_mod"
        );
        assert_eq!(
            std::fs::read(dest.join("ShaderFixes/custom.txt")).unwrap(),
            b"user_shader"
        );
        assert_eq!(
            std::fs::read(dest.join("d3dx_user.ini")).unwrap(),
            b"user_prefs=1"
        );
    }

    #[test]
    fn set_xxmi_game_enabled_rejects_uninstalled_package() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let dirs = LinuxDirs {
            config_dir: tmp.path().join("config"),
            data_dir: tmp.path().join("data"),
            cache_dir: tmp.path().join("cache"),
        };
        let err = validate_game_ready_to_enable(&dirs, "wuwa").unwrap_err();
        assert!(matches!(err, BackendError::Validation(_)));
    }

    #[test]
    fn update_available_is_false_until_newer_latest_version_cached() {
        assert_eq!(normalize_version_tag("v1.4.6"), "1.4.6");
        assert_eq!(normalize_version_tag(" 1.4.6 "), "1.4.6");

        let tmp = tempfile::tempdir().expect("tempdir");
        let dirs = LinuxDirs {
            config_dir: tmp.path().join("config"),
            data_dir: tmp.path().join("data"),
            cache_dir: tmp.path().join("cache"),
        };
        let libs_dir = xxmi_libs_dir(&dirs);
        std::fs::create_dir_all(&libs_dir).unwrap();
        std::fs::write(libs_dir.join("3dmloader.dll"), b"dll").unwrap();
        std::fs::write(libs_dir.join("d3d11.dll"), b"dll").unwrap();
        std::fs::write(libs_dir.join("d3dcompiler_47.dll"), b"dll").unwrap();
        write_version_marker(&libs_dir, "v1.4.6", XxmiPackageId::Libs.repo()).unwrap();

        let settings = XxmiSettings::default();
        let empty_cache = HashMap::new();
        let overview = build_xxmi_overview(&dirs, &settings, &empty_cache, None, false, None);
        let libs = overview.libs().expect("libs state");
        assert!(libs.installed);
        assert!(!libs.update_available);

        let same_cache = HashMap::from([(XxmiPackageId::Libs, "1.4.6".to_string())]);
        let overview_same = build_xxmi_overview(&dirs, &settings, &same_cache, None, false, Some(10));
        assert!(!overview_same.libs().unwrap().update_available);

        let newer_cache = HashMap::from([(XxmiPackageId::Libs, "v1.5.0".to_string())]);
        let overview_newer =
            build_xxmi_overview(&dirs, &settings, &newer_cache, None, false, Some(20));
        assert!(overview_newer.libs().unwrap().update_available);
    }

    #[test]
    fn sync_libs_dlls_into_package_copies_d3d11_and_d3dcompiler() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let libs_dir = tmp.path().join("libs");
        let pkg_dir = tmp.path().join("wwmi");
        std::fs::create_dir_all(&libs_dir).unwrap();
        std::fs::create_dir_all(&pkg_dir).unwrap();
        std::fs::write(libs_dir.join("d3d11.dll"), b"d3d11-bytes").unwrap();
        std::fs::write(libs_dir.join("d3dcompiler_47.dll"), b"d3dcomp-bytes").unwrap();

        sync_libs_dlls_into_package(&libs_dir, &pkg_dir).expect("sync dlls");
        assert_eq!(std::fs::read(pkg_dir.join("d3d11.dll")).unwrap(), b"d3d11-bytes");
        assert_eq!(
            std::fs::read(pkg_dir.join("d3dcompiler_47.dll")).unwrap(),
            b"d3dcomp-bytes"
        );
    }

    #[test]
    fn sync_nrmm_mods_paths_merges_installed_games_and_preserves_user_prefs() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let dirs = LinuxDirs {
            config_dir: tmp.path().join("config"),
            data_dir: tmp.path().join("data"),
            cache_dir: tmp.path().join("cache"),
        };
        for pkg in [
            XxmiPackageId::Gimi,
            XxmiPackageId::Srmi,
            XxmiPackageId::Zzmi,
            XxmiPackageId::Wwmi,
            XxmiPackageId::Efmi,
        ] {
            std::fs::create_dir_all(xxmi_mods_dir(&dirs, pkg)).unwrap();
        }

        let prefs = tmp.path().join("nrmm/shared_preferences.json");
        std::fs::create_dir_all(prefs.parent().unwrap()).unwrap();
        std::fs::write(
            &prefs,
            r#"{"flutter.windowWidth":750.0,"flutter.customHotkey":"Alt+M"}"#,
        )
        .unwrap();

        let count = sync_nrmm_mods_paths_to(&dirs, &prefs).expect("sync prefs");
        assert_eq!(count, 5);

        let parsed: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&prefs).unwrap()).unwrap();
        assert_eq!(parsed["flutter.windowWidth"], 750.0);
        assert_eq!(parsed["flutter.customHotkey"], "Alt+M");
        assert_eq!(
            parsed["flutter.modsPathGenshin"].as_str(),
            Some(xxmi_mods_dir(&dirs, XxmiPackageId::Gimi).to_string_lossy().as_ref())
        );
        assert_eq!(
            parsed["flutter.modsPathHsr"].as_str(),
            Some(xxmi_mods_dir(&dirs, XxmiPackageId::Srmi).to_string_lossy().as_ref())
        );
        assert_eq!(
            parsed["flutter.modsPathZzz"].as_str(),
            Some(xxmi_mods_dir(&dirs, XxmiPackageId::Zzmi).to_string_lossy().as_ref())
        );
        assert_eq!(
            parsed["flutter.modsPathWuwa"].as_str(),
            Some(xxmi_mods_dir(&dirs, XxmiPackageId::Wwmi).to_string_lossy().as_ref())
        );
        assert_eq!(
            parsed["flutter.modsPathEndfield2"].as_str(),
            Some(xxmi_mods_dir(&dirs, XxmiPackageId::Efmi).to_string_lossy().as_ref())
        );
    }
}

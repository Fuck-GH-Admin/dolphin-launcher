//! Automatic housekeeping for game session logs and artwork search preview caches.

use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// Maximum retained tail size for `game-session-*.log` after a game exits or on startup (64 KiB).
pub const MAX_GAME_SESSION_LOG_BYTES: u64 = 64 * 1024;
/// Maximum age for orphaned `game-session-*.log` files belonging to removed installs (7 days).
pub const ORPHAN_LOG_MAX_AGE: Duration = Duration::from_secs(7 * 24 * 3600);
/// Maximum age for temporary artwork search preview thumbnails under `media/_previews/` (7 days).
pub const PREVIEW_MAX_AGE: Duration = Duration::from_secs(7 * 24 * 3600);
/// Maximum number of preview thumbnails retained in `media/_previews/`.
pub const PREVIEW_MAX_FILES: usize = 30;

/// Trims a game session log in place so it keeps at most the last `max_bytes` bytes,
/// aligned to the next newline boundary when possible.
pub fn trim_game_session_log(path: &Path, max_bytes: u64) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() || meta.len() <= max_bytes {
        return false;
    }

    let Ok(mut file) = File::open(path) else {
        return false;
    };
    let start_pos = meta.len().saturating_sub(max_bytes);
    if file.seek(SeekFrom::Start(start_pos)).is_err() {
        return false;
    }
    let mut buf = Vec::with_capacity(max_bytes as usize);
    if file.read_to_end(&mut buf).is_err() {
        return false;
    }

    // Align to the first newline so the trimmed log starts cleanly on a full line.
    let slice = if let Some(nl_idx) = buf.iter().position(|&b| b == b'\n') {
        if nl_idx + 1 < buf.len() {
            &buf[nl_idx + 1..]
        } else {
            &buf[..]
        }
    } else {
        &buf[..]
    };

    let tmp_path = path.with_extension("log.trim.tmp");
    let header = b"[dolphin-launcher] log auto-trimmed to recent tail\n";
    let write_ok = File::create(&tmp_path).and_then(|mut out| {
        out.write_all(header)?;
        out.write_all(slice)?;
        out.flush()
    });
    if write_ok.is_err() {
        let _ = fs::remove_file(&tmp_path);
        return false;
    }
    if fs::rename(&tmp_path, path).is_err() {
        let _ = fs::remove_file(&tmp_path);
        return false;
    }
    true
}

/// Performs startup housekeeping inside `cache_dir`:
/// - Removes legacy `game-session.log` and stale orphaned `game-session-*.log` files.
/// - Trims oversized `game-session-*.log` files down to [`MAX_GAME_SESSION_LOG_BYTES`].
/// - Prunes `media/_previews/` files older than [`PREVIEW_MAX_AGE`] and caps count to [`PREVIEW_MAX_FILES`].
pub fn prune_cache_housekeeping(cache_dir: &Path, active_install_ids: &HashSet<String>) {
    prune_game_session_logs(cache_dir, active_install_ids, SystemTime::now());
    prune_preview_cache(
        &cache_dir.join("media").join("_previews"),
        SystemTime::now(),
        PREVIEW_MAX_AGE,
        PREVIEW_MAX_FILES,
    );
}

fn prune_game_session_logs(
    cache_dir: &Path,
    active_install_ids: &HashSet<String>,
    now: SystemTime,
) {
    let active_filenames: HashSet<String> = active_install_ids
        .iter()
        .map(|id| {
            let sanitized = dolphin_storage::sanitize_session_filename(id);
            format!("game-session-{sanitized}.log")
        })
        .collect();

    let Ok(entries) = fs::read_dir(cache_dir) else {
        return;
    };

    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !name.starts_with("game-session") || !name.ends_with(".log") {
            continue;
        }
        if name == "game-session.log" {
            let _ = fs::remove_file(&path);
            continue;
        }
        if !active_filenames.contains(name) {
            let is_stale = entry
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .and_then(|mtime| now.duration_since(mtime).ok())
                .is_some_and(|age| age > ORPHAN_LOG_MAX_AGE);
            if is_stale {
                let _ = fs::remove_file(&path);
                continue;
            }
        }
        trim_game_session_log(&path, MAX_GAME_SESSION_LOG_BYTES);
    }
}

fn prune_preview_cache(
    previews_dir: &Path,
    now: SystemTime,
    max_age: Duration,
    max_files: usize,
) {
    let Ok(entries) = fs::read_dir(previews_dir) else {
        return;
    };

    let mut kept: Vec<(PathBuf, SystemTime)> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let mtime = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        let is_expired = now
            .duration_since(mtime)
            .ok()
            .is_some_and(|age| age > max_age);
        if is_expired {
            let _ = fs::remove_file(&path);
        } else {
            kept.push((path, mtime));
        }
    }

    if kept.len() > max_files {
        // Keep the newest `max_files`, remove the oldest overflow.
        kept.sort_by_key(|a| std::cmp::Reverse(a.1));
        for (path, _) in kept.into_iter().skip(max_files) {
            let _ = fs::remove_file(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trim_game_session_log_keeps_recent_tail_aligned_to_newline() {
        let dir = std::env::temp_dir().join(format!(
            "dolphin_trim_log_test_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        let log_path = dir.join("game-session-wuwa.log");
        let mut content = String::new();
        for i in 0..2000 {
            content.push_str(&format!("line-{i:04}: Niagara Parameter Not Assigned\n"));
        }
        fs::write(&log_path, &content).unwrap();
        assert!(fs::metadata(&log_path).unwrap().len() > 2048);

        assert!(trim_game_session_log(&log_path, 1024));
        let trimmed = fs::read_to_string(&log_path).unwrap();
        assert!(trimmed.starts_with("[dolphin-launcher] log auto-trimmed"));
        assert!(trimmed.contains("line-1999: Niagara Parameter Not Assigned"));
        assert!(trimmed.len() <= 1024 + 64);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn prune_preview_cache_enforces_max_file_cap() {
        let dir = std::env::temp_dir().join(format!(
            "dolphin_preview_prune_test_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        for i in 0..10 {
            fs::write(dir.join(format!("thumb_{i}.jpg")), vec![0u8; 64]).unwrap();
        }
        prune_preview_cache(&dir, SystemTime::now(), PREVIEW_MAX_AGE, 4);
        let remaining = fs::read_dir(&dir).unwrap().count();
        assert_eq!(remaining, 4);
        let _ = fs::remove_dir_all(&dir);
    }
}

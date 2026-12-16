//! GitHub Releases changelog history fetcher with 15-minute atomic disk cache.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use dolphin_domain::ReleaseChangelogEntry;
use dolphin_storage::atomic_write_bytes;
use serde::{Deserialize, Serialize};

pub const LAUNCHER_RELEASES_API: &str =
    "https://api.github.com/repos/budicuy/dolphin-launcher/releases?per_page=10";
pub const LAUNCHER_RELEASES_WEB: &str =
    "https://github.com/budicuy/dolphin-launcher/releases";
pub const PROTON_RELEASES_API: &str =
    "https://api.github.com/repos/budicuy/dolphin-proton/releases?per_page=10";
pub const PROTON_RELEASES_WEB: &str =
    "https://github.com/budicuy/dolphin-proton/releases";
pub const HUD_RELEASES_API: &str =
    "https://api.github.com/repos/budicuy/dolphin-hud/releases?per_page=10";
pub const HUD_RELEASES_WEB: &str =
    "https://github.com/budicuy/dolphin-hud/releases";

/// Disk cache TTL for GitHub Releases changelog history (15 minutes).
pub const CHANGELOG_TTL_SECS: u64 = 15 * 60;
/// Maximum number of recent version releases displayed in Settings.
pub const MAX_CHANGELOG_ENTRIES: usize = 5;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CachedChangelogEntry {
    version: String,
    title: String,
    body: String,
    published_at: String,
    html_url: String,
    prerelease: bool,
}

impl From<&ReleaseChangelogEntry> for CachedChangelogEntry {
    fn from(e: &ReleaseChangelogEntry) -> Self {
        Self {
            version: e.version.clone(),
            title: e.title.clone(),
            body: e.body.clone(),
            published_at: e.published_at.clone(),
            html_url: e.html_url.clone(),
            prerelease: e.prerelease,
        }
    }
}

impl From<CachedChangelogEntry> for ReleaseChangelogEntry {
    fn from(e: CachedChangelogEntry) -> Self {
        Self {
            version: e.version,
            title: e.title,
            body: e.body,
            published_at: e.published_at,
            html_url: e.html_url,
            prerelease: e.prerelease,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CachedChangelogFile {
    fetched_at_unix: u64,
    entries: Vec<CachedChangelogEntry>,
}

#[derive(Debug, Deserialize)]
struct GitHubReleaseDto {
    #[serde(default)]
    tag_name: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    published_at: Option<String>,
    #[serde(default)]
    html_url: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
}

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn launcher_changelog_cache_path(cache_dir: &Path) -> PathBuf {
    cache_dir.join("release-changelog-launcher.json")
}

pub fn proton_changelog_cache_path(cache_dir: &Path) -> PathBuf {
    cache_dir.join("release-changelog-proton.json")
}

pub fn hud_changelog_cache_path(cache_dir: &Path) -> PathBuf {
    cache_dir.join("release-changelog-dolphin-hud.json")
}

/// Returns `true` for real version tags (`v0.10.0`, `v0.2.0`, `dolphin-proton-0.2.0`),
/// filtering out internal/non-version releases such as `build-cache` or `nightly`.
pub fn is_release_version_tag(tag: &str) -> bool {
    let trimmed = tag.trim();
    if trimmed.is_empty()
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains("..")
    {
        return false;
    }
    if let Some(rest) = trimmed.strip_prefix('v').or_else(|| trimmed.strip_prefix('V')) {
        return rest.chars().next().is_some_and(|c| c.is_ascii_digit());
    }
    if let Some(rest) = trimmed.strip_prefix("dolphin-proton-") {
        return rest.chars().next().is_some_and(|c| c.is_ascii_digit());
    }
    false
}

fn read_cache_file(path: &Path) -> Option<CachedChangelogFile> {
    let raw = std::fs::read_to_string(path).ok()?;
    serde_json::from_str::<CachedChangelogFile>(&raw).ok()
}

fn write_cache_file(path: &Path, entries: &[ReleaseChangelogEntry]) {
    let payload = CachedChangelogFile {
        fetched_at_unix: now_unix_secs(),
        entries: entries.iter().map(CachedChangelogEntry::from).collect(),
    };
    if let Ok(bytes) = serde_json::to_vec_pretty(&payload) {
        let _ = atomic_write_bytes(path, &bytes);
    }
}

/// Immediately loads cached release changelog entries from disk without network I/O.
pub fn load_cached_changelog(cache_path: &Path) -> Vec<ReleaseChangelogEntry> {
    read_cache_file(cache_path)
        .map(|f| f.entries.into_iter().map(Into::into).collect())
        .unwrap_or_default()
}

/// Synthesizes a 1-entry fallback changelog from an update manifest's `release_notes`
/// when neither GitHub API nor disk cache has entries yet.
pub fn synthesize_fallback_entry(
    version: Option<&str>,
    release_notes: Option<&str>,
    published_at: Option<&str>,
    repo_releases_url: &str,
) -> Vec<ReleaseChangelogEntry> {
    let Some(notes) = release_notes.map(str::trim).filter(|s| !s.is_empty()) else {
        return Vec::new();
    };
    let ver = version
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Latest");
    vec![ReleaseChangelogEntry {
        version: ver.to_string(),
        title: ver.to_string(),
        body: notes.to_string(),
        published_at: published_at.unwrap_or_default().trim().to_string(),
        html_url: repo_releases_url.to_string(),
        prerelease: false,
    }]
}

/// Fetches the latest 5 version releases from `api_url` with a 15-minute disk cache.
/// On network/rate-limit failure, falls back to any stale disk cache entries.
pub async fn fetch_or_cached_changelog(
    http: &reqwest::Client,
    api_url: &str,
    cache_path: &Path,
    force_refresh: bool,
) -> Vec<ReleaseChangelogEntry> {
    let cached = read_cache_file(cache_path);
    if !force_refresh
        && let Some(ref c) = cached
        && !c.entries.is_empty()
        && now_unix_secs().saturating_sub(c.fetched_at_unix) < CHANGELOG_TTL_SECS
    {
        return c.entries.iter().cloned().map(Into::into).collect();
    }

    let fetched = fetch_github_releases(http, api_url).await;
    match fetched {
        Ok(entries) if !entries.is_empty() => {
            write_cache_file(cache_path, &entries);
            entries
        }
        _ => cached
            .map(|c| c.entries.into_iter().map(Into::into).collect())
            .unwrap_or_default(),
    }
}

async fn fetch_github_releases(
    http: &reqwest::Client,
    api_url: &str,
) -> Result<Vec<ReleaseChangelogEntry>, String> {
    let resp = http
        .get(api_url)
        .header(reqwest::header::USER_AGENT, "dolphin-launcher")
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .timeout(Duration::from_secs(10))
        .send()
        .await
        .map_err(|e| format!("GitHub releases request failed: {e}"))?;

    if !resp.status().is_success() {
        return Err(format!("GitHub releases HTTP {}", resp.status()));
    }

    let dtos = resp
        .json::<Vec<GitHubReleaseDto>>()
        .await
        .map_err(|e| format!("Invalid GitHub releases JSON: {e}"))?;

    let entries = dtos
        .into_iter()
        .filter(|r| !r.draft && is_release_version_tag(&r.tag_name))
        .take(MAX_CHANGELOG_ENTRIES)
        .map(|r| {
            let title = r
                .name
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(r.tag_name.trim())
                .to_string();
            ReleaseChangelogEntry {
                version: r.tag_name.trim().to_string(),
                title,
                body: r.body.unwrap_or_default().trim().to_string(),
                published_at: r.published_at.unwrap_or_default().trim().to_string(),
                html_url: r.html_url.trim().to_string(),
                prerelease: r.prerelease,
            }
        })
        .collect();

    Ok(entries)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use super::*;

    async fn spawn_mock_releases_server(
        status: u16,
        body: String,
    ) -> (String, Arc<AtomicUsize>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let hits = Arc::new(AtomicUsize::new(0));
        let hits_c = Arc::clone(&hits);

        tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    break;
                };
                let body = body.clone();
                let hits = Arc::clone(&hits_c);
                tokio::spawn(async move {
                    let mut buf = [0u8; 2048];
                    let _ = socket.read(&mut buf).await;
                    hits.fetch_add(1, Ordering::SeqCst);
                    let reason = if status == 200 { "OK" } else { "Forbidden" };
                    let head = format!(
                        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = socket.write_all(head.as_bytes()).await;
                    let _ = socket.write_all(body.as_bytes()).await;
                });
            }
        });

        (format!("http://{addr}/releases"), hits)
    }

    #[test]
    fn is_release_version_tag_filters_internal_and_accepts_semver() {
        assert!(is_release_version_tag("v0.10.0"));
        assert!(is_release_version_tag("v0.2.0"));
        assert!(is_release_version_tag("dolphin-proton-0.2.0"));
        assert!(!is_release_version_tag("build-cache"));
        assert!(!is_release_version_tag("nightly"));
        assert!(!is_release_version_tag(""));
    }

    #[tokio::test]
    async fn fetch_or_cached_filters_build_cache_caps_at_5_respects_15m_ttl_and_falls_back_on_403() {
        let payload = serde_json::json!([
            {"tag_name": "v0.10.0", "name": "v0.10.0", "body": "Added Aniimo", "published_at": "2026-12-14T08:00:00Z", "html_url": "https://github.com/budicuy/dolphin-launcher/releases/tag/v0.10.0", "draft": false, "prerelease": true},
            {"tag_name": "build-cache", "name": "Internal Cache", "body": "ignore", "published_at": "2026-12-14T07:00:00Z", "html_url": "https://example.invalid/cache", "draft": false, "prerelease": true},
            {"tag_name": "v0.9.9-draft", "name": "Draft", "body": "ignore", "published_at": "2026-12-14T06:00:00Z", "html_url": "https://example.invalid/draft", "draft": true, "prerelease": false},
            {"tag_name": "v0.9.0", "name": "v0.9.0", "body": "Silver Palace", "published_at": "2026-12-14T05:00:00Z", "html_url": "https://example.invalid/v0.9.0", "draft": false, "prerelease": true},
            {"tag_name": "v0.8.0", "name": "v0.8.0", "body": "Library", "published_at": "2026-12-06T00:00:00Z", "html_url": "https://example.invalid/v0.8.0", "draft": false, "prerelease": true},
            {"tag_name": "v0.7.0", "name": "v0.7.0", "body": "Appearance", "published_at": "2026-12-05T00:00:00Z", "html_url": "https://example.invalid/v0.7.0", "draft": false, "prerelease": true},
            {"tag_name": "v0.6.0", "name": "v0.6.0", "body": "Overlays", "published_at": "2026-12-04T00:00:00Z", "html_url": "https://example.invalid/v0.6.0", "draft": false, "prerelease": true},
            {"tag_name": "v0.5.0", "name": "v0.5.0", "body": "Older than 5", "published_at": "2026-12-03T00:00:00Z", "html_url": "https://example.invalid/v0.5.0", "draft": false, "prerelease": true}
        ])
        .to_string();

        let (url, hits) = spawn_mock_releases_server(200, payload).await;
        let http = reqwest::Client::new();
        let tmp = tempfile::tempdir().unwrap();
        let cache_path = launcher_changelog_cache_path(tmp.path());

        // 1. Cold fetch hits server once, filters build-cache & draft, caps to 5.
        let entries = fetch_or_cached_changelog(&http, &url, &cache_path, false).await;
        assert_eq!(hits.load(Ordering::SeqCst), 1);
        assert_eq!(entries.len(), 5);
        assert_eq!(entries[0].version, "v0.10.0");
        assert_eq!(entries[4].version, "v0.6.0");

        // 2. Second call within 15m TTL hits disk cache without HTTP request.
        let cached = fetch_or_cached_changelog(&http, &url, &cache_path, false).await;
        assert_eq!(hits.load(Ordering::SeqCst), 1);
        assert_eq!(cached, entries);

        // 3. force_refresh=true bypasses 15m TTL.
        let refreshed = fetch_or_cached_changelog(&http, &url, &cache_path, true).await;
        assert_eq!(hits.load(Ordering::SeqCst), 2);
        assert_eq!(refreshed.len(), 5);

        // 4. Rate-limit HTTP 403 on force_refresh falls back to stale disk cache.
        let (rl_url, _) = spawn_mock_releases_server(403, r#"{"message":"rate limit"}"#.into()).await;
        let fallback = fetch_or_cached_changelog(&http, &rl_url, &cache_path, true).await;
        assert_eq!(fallback.len(), 5);
        assert_eq!(fallback[0].version, "v0.10.0");
    }
}

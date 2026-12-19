//! Kuro Games unified launcher v2 CDN resolver for `resourcePacks`, `cdnList` failover,
//! path traversal guards, patch dates, and background media.

use std::collections::HashMap;
use std::io::Read;
use std::path::Path;

use dolphin_domain::{BackendError, GameManifestSpec, MediaAssetInfo, OptionalPackageInfo};
use dolphin_storage::validate_safe_relative_path;
use flate2::read::GzDecoder;
use serde::Deserialize;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KuroFilePlan {
    pub dest: String,
    pub md5: String,
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KuroPreflightMetadata {
    pub latest_version: String,
    pub total_size_bytes: u64,
    pub optional_packages: Vec<OptionalPackageInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KuroResolvedRelease {
    pub version: String,
    pub cdn_base_urls: Vec<String>,
    pub resources_base_path: String,
    pub total_size_bytes: u64,
    pub files: Vec<KuroFilePlan>,
}

#[derive(Debug, Deserialize)]
struct KuroIndexResponse {
    #[serde(default, rename = "cdnList")]
    cdn_list: Vec<KuroCdnEntry>,
    #[serde(default, rename = "resourcePacks")]
    resource_packs: HashMap<String, KuroResourcePackEntry>,
}

#[derive(Debug, Clone, Deserialize)]
struct KuroResourcePackEntry {
    #[serde(default)]
    version: String,
    #[serde(default, rename = "indexFile")]
    index_file: String,
    #[serde(default, rename = "baseUrl")]
    base_url: String,
    #[serde(default)]
    size: u64,
}

#[derive(Debug, Deserialize)]
struct KuroCdnEntry {
    #[serde(default, rename = "P")]
    priority: i64,
    url: String,
}

#[derive(Debug, Deserialize)]
struct KuroResourcePayload {
    #[serde(default)]
    resource: Vec<KuroRawResourceItem>,
}

#[derive(Debug, Deserialize)]
struct KuroRawResourceItem {
    dest: String,
    md5: String,
    size: u64,
}

#[derive(Debug, Deserialize)]
struct KuroLauncherIndex {
    #[serde(default)]
    config: Option<KuroLauncherConfig>,
}

#[derive(Debug, Deserialize)]
struct KuroLauncherConfig {
    #[serde(default, rename = "functionCode")]
    function_code: Option<KuroFunctionCode>,
}

#[derive(Debug, Deserialize)]
struct KuroFunctionCode {
    #[serde(default)]
    background: Option<String>,
}

#[derive(Debug, Deserialize)]
struct KuroBackgroundJson {
    #[serde(default, rename = "backgroundFile")]
    background_file: Option<String>,
    #[serde(default, rename = "backgroundFileType")]
    background_file_type: Option<i64>,
    #[serde(default, rename = "firstFrameImage")]
    first_frame_image: Option<String>,
}

const KURO_QUALITY_PACKS: [(&str, &str); 3] = [
    ("sd", "SD Quality Pack"),
    ("hd", "HD Quality Pack"),
    ("uhd", "UHD Quality Pack"),
];

fn primary_resource_pack(
    resource_packs: &HashMap<String, KuroResourcePackEntry>,
) -> Option<&KuroResourcePackEntry> {
    resource_packs
        .get("common")
        .or_else(|| resource_packs.get("default"))
}

fn unified_optional_packages(
    resource_packs: &HashMap<String, KuroResourcePackEntry>,
) -> Vec<OptionalPackageInfo> {
    let mut optional = Vec::new();
    for (id, label) in KURO_QUALITY_PACKS {
        if let Some(pack) = resource_packs.get(id)
            && pack.size > 0
        {
            optional.push(OptionalPackageInfo {
                id: id.to_string(),
                label: label.to_string(),
                download_size_bytes: pack.size,
                required_disk_bytes: pack.size,
            });
        }
    }
    optional
}

async fn fetch_json_maybe_gzip<T: serde::de::DeserializeOwned>(
    http: &reqwest::Client,
    url: &str,
) -> Result<T, BackendError> {
    let mut last_err: Option<BackendError> = None;
    let mut bytes = None;

    for attempt in 1..=3u64 {
        let resp = match http
            .get(url)
            .header(
                reqwest::header::CACHE_CONTROL,
                crate::http::CACHE_CONTROL_NO_CACHE,
            )
            .header(reqwest::header::PRAGMA, crate::http::PRAGMA_NO_CACHE)
            .send()
            .await
        {
            Ok(r) => r,
            Err(e) => {
                last_err = Some(BackendError::Network(format!(
                    "Kuro HTTP request failed ({url}): {e}"
                )));
                if attempt < 3 {
                    tokio::time::sleep(std::time::Duration::from_millis(250 * attempt)).await;
                }
                continue;
            }
        };

        let status = resp.status();
        if !status.is_success() {
            let err = BackendError::Network(format!("Kuro CDN returned HTTP {status} for {url}"));
            if status.is_server_error() || status == reqwest::StatusCode::TOO_MANY_REQUESTS {
                last_err = Some(err);
                if attempt < 3 {
                    tokio::time::sleep(std::time::Duration::from_millis(250 * attempt)).await;
                }
                continue;
            }
            return Err(err);
        }

        match resp.bytes().await {
            Ok(b) => {
                bytes = Some(b);
                break;
            }
            Err(e) => {
                last_err = Some(BackendError::Network(format!(
                    "Failed reading Kuro response ({url}): {e}"
                )));
                if attempt < 3 {
                    tokio::time::sleep(std::time::Duration::from_millis(250 * attempt)).await;
                }
            }
        }
    }

    let bytes = bytes.ok_or_else(|| {
        last_err.unwrap_or_else(|| {
            BackendError::Network(format!("Kuro HTTP request failed ({url}): unknown error"))
        })
    })?;

    let decoded = if bytes.starts_with(&[0x1f, 0x8b]) {
        let mut decoder = GzDecoder::new(&bytes[..]);
        let mut out = Vec::new();
        decoder
            .read_to_end(&mut out)
            .map_err(|e| BackendError::Validation(format!("Invalid Kuro gzip payload: {e}")))?;
        out
    } else {
        bytes.to_vec()
    };

    serde_json::from_slice(&decoded)
        .map_err(|e| BackendError::Validation(format!("Invalid Kuro JSON payload ({url}): {e}")))
}

async fn fetch_kuro_index(
    http: &reqwest::Client,
    spec: &GameManifestSpec,
) -> Result<KuroIndexResponse, BackendError> {
    let url = spec.endpoint_url.trim();
    if url.is_empty() {
        return Err(BackendError::Validation(format!(
            "Kuro manifest for '{}' has an empty endpoint_url",
            spec.game_id
        )));
    }
    let index: KuroIndexResponse = fetch_json_maybe_gzip(http, url).await?;
    if index.resource_packs.is_empty() {
        return Err(BackendError::Validation(format!(
            "Kuro v2 index ({url}) does not define 'resourcePacks'"
        )));
    }
    Ok(index)
}

fn require_primary_pack<'a>(
    spec: &GameManifestSpec,
    index: &'a KuroIndexResponse,
) -> Result<&'a KuroResourcePackEntry, BackendError> {
    primary_resource_pack(&index.resource_packs).ok_or_else(|| {
        BackendError::NotFound(format!(
            "Kuro v2 index for '{}' defines neither 'common' nor 'default' pack",
            spec.game_id
        ))
    })
}

fn sorted_cdn_urls(list: &[KuroCdnEntry]) -> Vec<String> {
    let mut entries: Vec<&KuroCdnEntry> = list.iter().collect();
    entries.sort_by_key(|a| std::cmp::Reverse(a.priority));
    entries
        .into_iter()
        .map(|c| c.url.trim_end_matches('/').to_string())
        .filter(|u| !u.is_empty())
        .collect()
}

async fn fetch_kuro_resource_payload_from_cdns(
    http: &reqwest::Client,
    cdns: &[String],
    index_file: &str,
) -> Result<KuroResourcePayload, BackendError> {
    let index_rel = index_file.trim_start_matches('/');
    if index_rel.is_empty() {
        return Err(BackendError::Validation(
            "Kuro pack entry has an empty indexFile".to_string(),
        ));
    }
    let mut last_err = None;
    for cdn in cdns {
        let url = format!("{cdn}/{index_rel}");
        match fetch_json_maybe_gzip::<KuroResourcePayload>(http, &url).await {
            Ok(p) => return Ok(p),
            Err(err) => last_err = Some(err),
        }
    }
    Err(last_err.unwrap_or_else(|| BackendError::Network("All Kuro CDNs failed".to_string())))
}

fn append_kuro_resources(
    items: Vec<KuroRawResourceItem>,
    exclude_prefixes: &[String],
    files: &mut Vec<KuroFilePlan>,
    total_size: &mut u64,
    seen: &mut HashMap<String, usize>,
) -> Result<(), BackendError> {
    for item in items {
        let normalized_dest = item.dest.trim_start_matches('/').to_string();
        let _ = validate_safe_relative_path(&normalized_dest)?;
        if exclude_prefixes
            .iter()
            .any(|p| !p.is_empty() && normalized_dest.starts_with(p))
        {
            continue;
        }
        if let Some(&idx) = seen.get(&normalized_dest) {
            let prev_size = files[idx].size;
            *total_size = total_size
                .saturating_sub(prev_size)
                .saturating_add(item.size);
            files[idx] = KuroFilePlan {
                dest: normalized_dest,
                md5: item.md5,
                size: item.size,
            };
        } else {
            let idx = files.len();
            seen.insert(normalized_dest.clone(), idx);
            *total_size = total_size.saturating_add(item.size);
            files.push(KuroFilePlan {
                dest: normalized_dest,
                md5: item.md5,
                size: item.size,
            });
        }
    }
    Ok(())
}

fn append_kuro_direct_entries(
    items: Vec<KuroRawResourceItem>,
    resources_base_path: &str,
    exclude_prefixes: &[String],
    entries: &mut Vec<crate::DirectFileEntry>,
    total_size: &mut u64,
    seen: &mut HashMap<String, usize>,
) -> Result<(), BackendError> {
    let base = resources_base_path.trim_matches('/');
    for item in items {
        let normalized_dest = item.dest.trim_start_matches('/').to_string();
        let _ = validate_safe_relative_path(&normalized_dest)?;
        if exclude_prefixes
            .iter()
            .any(|p| !p.is_empty() && normalized_dest.starts_with(p))
        {
            continue;
        }
        let url_rel_path = if base.is_empty() {
            normalized_dest.clone()
        } else {
            format!("{base}/{normalized_dest}")
        };
        let entry = crate::DirectFileEntry {
            dest: normalized_dest.clone(),
            url_rel_path,
            source_offset: None,
            md5: item.md5,
            size: item.size,
        };
        if let Some(&idx) = seen.get(&normalized_dest) {
            let prev_size = entries[idx].size;
            *total_size = total_size
                .saturating_sub(prev_size)
                .saturating_add(entry.size);
            entries[idx] = entry;
        } else {
            let idx = entries.len();
            seen.insert(normalized_dest, idx);
            *total_size = total_size.saturating_add(entry.size);
            entries.push(entry);
        }
    }
    Ok(())
}

/// Resolves the live version string from the Kuro unified launcher v2 `index.json`.
pub async fn resolve_kuro_latest_version(
    http: &reqwest::Client,
    spec: &GameManifestSpec,
) -> Result<String, BackendError> {
    let index = fetch_kuro_index(http, spec).await?;
    let primary = require_primary_pack(spec, &index)?;
    let ver = primary.version.trim();
    if ver.is_empty() {
        return Err(BackendError::Validation(format!(
            "Kuro v2 primary pack for '{}' returned an empty version",
            spec.game_id
        )));
    }
    Ok(ver.to_string())
}

/// Resolves latest version, core pack size, and optional `SD`/`HD`/`UHD` quality packs from v2 `resourcePacks`.
pub async fn resolve_kuro_preflight(
    http: &reqwest::Client,
    spec: &GameManifestSpec,
) -> Result<KuroPreflightMetadata, BackendError> {
    let index = fetch_kuro_index(http, spec).await?;
    let primary = require_primary_pack(spec, &index)?;
    let ver = primary.version.trim();
    if ver.is_empty() {
        return Err(BackendError::Validation(format!(
            "Kuro v2 primary pack for '{}' returned an empty version",
            spec.game_id
        )));
    }
    Ok(KuroPreflightMetadata {
        latest_version: ver.to_string(),
        total_size_bytes: primary.size,
        optional_packages: unified_optional_packages(&index.resource_packs),
    })
}

/// Resolves the full file list from Kuro unified launcher v2 `resourcePacks` (+ selected quality packs).
pub async fn resolve_kuro_release(
    http: &reqwest::Client,
    spec: &GameManifestSpec,
    selected_components: &[String],
) -> Result<crate::DirectFileRelease, BackendError> {
    let index = fetch_kuro_index(http, spec).await?;
    let cdns = sorted_cdn_urls(&index.cdn_list);
    if cdns.is_empty() {
        return Err(BackendError::NotFound(
            "Kuro index.json returned no CDN URLs".to_string(),
        ));
    }
    let primary = require_primary_pack(spec, &index)?;
    let version = primary.version.trim();
    if version.is_empty() {
        return Err(BackendError::Validation(format!(
            "Kuro v2 primary pack for '{}' returned an empty version",
            spec.game_id
        )));
    }

    let mut packs_to_fetch = vec![primary];
    for (id, _) in KURO_QUALITY_PACKS {
        if selected_components
            .iter()
            .any(|c| c.eq_ignore_ascii_case(id))
            && let Some(pack) = index.resource_packs.get(id)
        {
            packs_to_fetch.push(pack);
        }
    }

    let mut entries = Vec::new();
    let mut total_size = 0u64;
    let mut seen = HashMap::new();
    for pack in packs_to_fetch {
        let payload = fetch_kuro_resource_payload_from_cdns(http, &cdns, &pack.index_file).await?;
        append_kuro_direct_entries(
            payload.resource,
            &pack.base_url,
            &spec.exclude_prefixes,
            &mut entries,
            &mut total_size,
            &mut seen,
        )?;
    }

    Ok(crate::DirectFileRelease {
        version: version.to_string(),
        cdn_base_urls: cdns,
        total_size_bytes: total_size,
        headers: Vec::new(),
        files: entries,
    })
}

/// Resolves ONLY the single quality pack `indexFile.json` matching `pack_id` (case-insensitive)
/// from Kuro unified launcher v2 `resourcePacks`.
pub async fn resolve_kuro_pack_only(
    http: &reqwest::Client,
    spec: &GameManifestSpec,
    pack_id: &str,
) -> Result<KuroResolvedRelease, BackendError> {
    let index = fetch_kuro_index(http, spec).await?;
    let has_quality_packs = KURO_QUALITY_PACKS
        .iter()
        .any(|(id, _)| index.resource_packs.contains_key(*id));
    if !has_quality_packs {
        return Err(BackendError::Validation(format!(
            "Optional packs are not supported for single-pack Kuro game '{}'",
            spec.game_id
        )));
    }

    let wanted = pack_id.trim();
    let (canonical_id, _) = KURO_QUALITY_PACKS
        .into_iter()
        .find(|(id, _)| id.eq_ignore_ascii_case(wanted))
        .ok_or_else(|| {
            BackendError::NotFound(format!(
                "Optional pack '{pack_id}' not found for '{}'",
                spec.game_id
            ))
        })?;
    let pack = index.resource_packs.get(canonical_id).ok_or_else(|| {
        BackendError::NotFound(format!(
            "Optional pack '{pack_id}' not found for '{}'",
            spec.game_id
        ))
    })?;
    let cdns = sorted_cdn_urls(&index.cdn_list);
    if cdns.is_empty() {
        return Err(BackendError::NotFound(
            "Kuro index.json returned no CDN URLs".to_string(),
        ));
    }

    let payload = fetch_kuro_resource_payload_from_cdns(http, &cdns, &pack.index_file).await?;
    let mut files = Vec::new();
    let mut total_size = 0u64;
    let mut seen = HashMap::new();
    append_kuro_resources(
        payload.resource,
        &spec.exclude_prefixes,
        &mut files,
        &mut total_size,
        &mut seen,
    )?;

    let version = {
        let v = pack.version.trim();
        if !v.is_empty() {
            v.to_string()
        } else {
            require_primary_pack(spec, &index)?.version.trim().to_string()
        }
    };
    if version.is_empty() {
        return Err(BackendError::Validation(format!(
            "Kuro v2 pack '{canonical_id}' for '{}' returned an empty version",
            spec.game_id
        )));
    }

    Ok(KuroResolvedRelease {
        version,
        cdn_base_urls: cdns,
        resources_base_path: pack.base_url.trim_matches('/').to_string(),
        total_size_bytes: total_size,
        files,
    })
}

/// Parses an HTTP `Last-Modified` RFC 2822 header (e.g. `"Fri, 16 Oct 2026 15:18:05 GMT"`)
/// into `"YYYY-MM-DD"`.
pub fn parse_rfc2822_last_modified(header: &str) -> Option<String> {
    let body = match header.split_once(',') {
        Some((_, rest)) => rest.trim(),
        None => header.trim(),
    };
    let mut parts = body.split_whitespace();
    let day_str = parts.next()?;
    let month_str = parts.next()?;
    let year_str = parts.next()?;

    let day: u8 = day_str.parse().ok()?;
    if !(1..=31).contains(&day) {
        return None;
    }

    let month = match month_str.to_ascii_lowercase().as_str() {
        "jan" => "01",
        "feb" => "02",
        "mar" => "03",
        "apr" => "04",
        "may" => "05",
        "jun" => "06",
        "jul" => "07",
        "aug" => "08",
        "sep" => "09",
        "oct" => "10",
        "nov" => "11",
        "dec" => "12",
        _ => return None,
    };

    if year_str.len() != 4 || !year_str.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let year: u16 = year_str.parse().ok()?;
    if year < 1970 {
        return None;
    }

    Some(format!("{year:04}-{month}-{day:02}"))
}

/// Fetches the latest official patch date (`YYYY-MM-DD`) for a Kuro Games title by issuing a
/// lightweight `HEAD` request to its v2 launcher index URL and reading `Last-Modified`.
pub async fn fetch_kuro_latest_patch_date(
    http: &reqwest::Client,
    spec: &GameManifestSpec,
) -> Option<String> {
    let target_url = spec.endpoint_url.trim();
    if target_url.is_empty() {
        return None;
    }
    let resp = http.head(target_url).send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let last_mod = resp
        .headers()
        .get(reqwest::header::LAST_MODIFIED)?
        .to_str()
        .ok()?;
    parse_rfc2822_last_modified(last_mod)
}

/// Fetches latest background image (`firstFrameImage` or `backgroundFile` when `backgroundFileType == 1`)
/// from Kuro unified launcher v2 JSON or manifest `media_image_url`.
pub async fn fetch_kuro_media(
    http: &reqwest::Client,
    spec: &GameManifestSpec,
) -> Result<MediaAssetInfo, BackendError> {
    let Some(launcher_idx_url) = spec.media_endpoint_url.as_deref() else {
        return Ok(MediaAssetInfo {
            image_url: spec.media_image_url.clone(),
            icon_url: spec.icon_url.clone(),
        });
    };
    let idx: KuroLauncherIndex = match fetch_json_maybe_gzip(http, launcher_idx_url).await {
        Ok(i) => i,
        Err(err) => {
            if spec.media_image_url.is_some() || spec.icon_url.is_some() {
                return Ok(MediaAssetInfo {
                    image_url: spec.media_image_url.clone(),
                    icon_url: spec.icon_url.clone(),
                });
            }
            return Err(err);
        }
    };
    let Some(bg_hash) = idx
        .config
        .and_then(|c| c.function_code)
        .and_then(|fc| fc.background)
        .filter(|h| !h.trim().is_empty())
    else {
        return Ok(MediaAssetInfo {
            image_url: spec.media_image_url.clone(),
            icon_url: spec.icon_url.clone(),
        });
    };

    let dir_prefix = launcher_idx_url
        .trim_end_matches('/')
        .strip_suffix("/index.json")
        .unwrap_or_else(|| launcher_idx_url.trim_end_matches('/'));
    let bg_url = format!("{dir_prefix}/background/{bg_hash}/en.json");

    let bg: KuroBackgroundJson = fetch_json_maybe_gzip(http, &bg_url).await?;
    let image_url = bg
        .first_frame_image
        .filter(|u| !u.trim().is_empty())
        .or_else(|| {
            if bg.background_file_type == Some(1) {
                bg.background_file.filter(|u| !u.trim().is_empty())
            } else {
                None
            }
        })
        .or_else(|| spec.media_image_url.clone());

    Ok(MediaAssetInfo {
        image_url,
        icon_url: None,
    })
}

/// Detects local Kuro game version from `.dolphin-manifest.json` or `launcherDownloadConfig.json`.
pub fn detect_kuro_local_version(install_dir: &Path) -> Option<String> {
    #[derive(Deserialize)]
    struct LocalManifest {
        #[serde(default)]
        version: String,
    }
    if let Ok(raw) = std::fs::read_to_string(install_dir.join(".dolphin-manifest.json"))
        && let Ok(parsed) = serde_json::from_str::<LocalManifest>(&raw)
        && !parsed.version.trim().is_empty()
    {
        return Some(parsed.version);
    }
    if let Ok(raw) = std::fs::read_to_string(install_dir.join("launcherDownloadConfig.json"))
        && let Ok(parsed) = serde_json::from_str::<LocalManifest>(&raw)
        && !parsed.version.trim().is_empty()
    {
        return Some(parsed.version);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_rfc2822_last_modified_handles_all_months_and_invalid_inputs() {
        let months = [
            ("Jan", "01"),
            ("Feb", "02"),
            ("Mar", "03"),
            ("Apr", "04"),
            ("May", "05"),
            ("Jun", "06"),
            ("Jul", "07"),
            ("Aug", "08"),
            ("Sep", "09"),
            ("Oct", "10"),
            ("Nov", "11"),
            ("Dec", "12"),
        ];
        for (mon, num) in months {
            let input = format!("Fri, 16 {mon} 2026 09:00:00 GMT");
            assert_eq!(
                parse_rfc2822_last_modified(&input).as_deref(),
                Some(format!("2026-{num}-16").as_str())
            );
        }

        assert_eq!(
            parse_rfc2822_last_modified("Sun, 3 Jan 2026 00:00:00 GMT").as_deref(),
            Some("2026-01-03")
        );
        assert_eq!(parse_rfc2822_last_modified(""), None);
        assert_eq!(parse_rfc2822_last_modified("invalid"), None);
        assert_eq!(
            parse_rfc2822_last_modified("Fri, 32 Oct 2026 00:00:00 GMT"),
            None
        );
        assert_eq!(
            parse_rfc2822_last_modified("Fri, 16 Xyz 2026 00:00:00 GMT"),
            None
        );
    }
}

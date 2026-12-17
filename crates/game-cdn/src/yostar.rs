//! Yostar PC Launcher CDN resolver (e.g. Arknights Global EN).
//!
//! Resolves signed launcher config, file-based JSON manifests, primary/backup CDN mirrors,
//! and per-file CRC-64-ECMA integrity hashes into [`DirectFileRelease`].

use std::time::{SystemTime, UNIX_EPOCH};

use dolphin_domain::{BackendError, GameManifestSpec, MediaAssetInfo};
use dolphin_storage::validate_safe_relative_path;
use md5::{Digest, Md5};
use serde::de::{self, Deserializer};
use serde::Deserialize;

use crate::{DirectFileEntry, DirectFileRelease, UnifiedPreflightMetadata};

pub const YOSTAR_USER_AGENT: &str = "YostarLauncher/1.8.1";
const YOSTAR_LAUNCHER_VERSION: &str = "1.8.1";
const YOSTAR_AUTH_SALT: &str = "DE7108E9B2842FD460F4777702727869";
const GB: u64 = 1024 * 1024 * 1024;
const MB: u64 = 1024 * 1024;

#[derive(Debug, Deserialize)]
struct YostarEnvelope<T> {
    code: i64,
    #[serde(default)]
    msg: String,
    data: Option<T>,
}

#[derive(Debug, Deserialize)]
struct YostarGameConfig {
    game_latest_version: String,
    game_latest_file_path: String,
    #[serde(default)]
    decompression_size: String,
}

#[derive(Debug, Deserialize)]
struct YostarManifestUrlData {
    url: String,
}

#[derive(Debug, Deserialize)]
struct YostarCdnData {
    #[serde(default)]
    primary_cdn: String,
    #[serde(default)]
    back_up_cdn: String,
}

#[derive(Debug, Deserialize)]
struct YostarFileManifest {
    source: String,
    #[serde(default)]
    file: Vec<YostarManifestEntry>,
}

#[derive(Debug, Deserialize)]
struct YostarManifestEntry {
    path: String,
    hash: String,
    #[serde(deserialize_with = "deserialize_u64_from_str_or_int")]
    size: u64,
}

fn deserialize_u64_from_str_or_int<'de, D>(deserializer: D) -> Result<u64, D::Error>
where
    D: Deserializer<'de>,
{
    struct StringOrU64Visitor;

    impl<'de> de::Visitor<'de> for StringOrU64Visitor {
        type Value = u64;

        fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            formatter.write_str("a u64 integer or a numeric string")
        }

        fn visit_u64<E>(self, value: u64) -> Result<u64, E>
        where
            E: de::Error,
        {
            Ok(value)
        }

        fn visit_i64<E>(self, value: i64) -> Result<u64, E>
        where
            E: de::Error,
        {
            u64::try_from(value).map_err(|_| E::custom(format!("negative integer {value}")))
        }

        fn visit_str<E>(self, value: &str) -> Result<u64, E>
        where
            E: de::Error,
        {
            value
                .trim()
                .parse::<u64>()
                .map_err(|e| E::custom(format!("invalid u64 string '{value}': {e}")))
        }
    }

    deserializer.deserialize_any(StringOrU64Visitor)
}

/// Builds the signed JSON `Authorization` header required by `api-launcher-*.yo-star.com`.
pub fn build_yostar_auth_header(game_tag: &str, unix_secs: u64) -> String {
    // Field order inside `head` is significant for the server-side MD5 signature check.
    let head_json = format!(
        r#"{{"game_tag":"{game_tag}","time":{unix_secs},"version":"{YOSTAR_LAUNCHER_VERSION}"}}"#
    );
    let mut hasher = Md5::new();
    hasher.update(head_json.as_bytes());
    hasher.update(YOSTAR_AUTH_SALT.as_bytes());
    let sign = hex::encode(hasher.finalize());
    format!(r#"{{"head":{head_json},"sign":"{sign}"}}"#)
}

/// Percent-encodes URL path segments while keeping `/` separators intact
/// (e.g. `[uc]envsystems.ab` -> `%5Buc%5Denvsystems.ab`).
pub fn percent_encode_url_path(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for byte in path.bytes() {
        let is_safe = byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b'-' | b'_' | b'.' | b'~');
        if is_safe {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

fn parse_human_size_bytes(raw: &str) -> Option<u64> {
    let s = raw.trim().to_ascii_uppercase();
    if s.is_empty() {
        return None;
    }
    if let Some(num) = s.strip_suffix("GB") {
        let val = num.trim().parse::<f64>().ok()?;
        return (val > 0.0).then_some((val * (GB as f64)) as u64);
    }
    if let Some(num) = s.strip_suffix("MB") {
        let val = num.trim().parse::<f64>().ok()?;
        return (val > 0.0).then_some((val * (MB as f64)) as u64);
    }
    s.parse::<u64>().ok().filter(|&v| v > 0)
}

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

async fn yostar_api_get<T: for<'de> Deserialize<'de>>(
    http: &reqwest::Client,
    api_base: &str,
    path_and_query: &str,
    game_tag: &str,
    label: &str,
) -> Result<T, BackendError> {
    let url = format!(
        "{}/{}",
        api_base.trim_end_matches('/'),
        path_and_query.trim_start_matches('/')
    );
    let auth = build_yostar_auth_header(game_tag, now_unix_secs());
    let resp = http
        .get(&url)
        .header("Authorization", auth)
        .header(reqwest::header::USER_AGENT, YOSTAR_USER_AGENT)
        .send()
        .await
        .map_err(|e| BackendError::Network(format!("{label} request failed ({url}): {e}")))?;
    if !resp.status().is_success() {
        return Err(BackendError::Network(format!(
            "{label} returned HTTP {} ({url})",
            resp.status()
        )));
    }
    let env: YostarEnvelope<T> = resp
        .json()
        .await
        .map_err(|e| BackendError::Network(format!("{label} JSON parse failed ({url}): {e}")))?;
    if env.code != 200 {
        return Err(BackendError::Network(format!(
            "{label} API error code={} msg='{}'",
            env.code, env.msg
        )));
    }
    env.data.ok_or_else(|| {
        BackendError::Network(format!("{label} returned empty data payload ({url})"))
    })
}

async fn fetch_yostar_config(
    http: &reqwest::Client,
    spec: &GameManifestSpec,
) -> Result<YostarGameConfig, BackendError> {
    let cfg: YostarGameConfig = yostar_api_get(
        http,
        &spec.endpoint_url,
        "/api/launcher/game/config",
        &spec.global_app_id,
        "Yostar game config",
    )
    .await?;
    if cfg.game_latest_version.trim().is_empty() {
        return Err(BackendError::Network(
            "Yostar game config returned empty game_latest_version".into(),
        ));
    }
    Ok(cfg)
}

async fn fetch_yostar_manifest(
    http: &reqwest::Client,
    spec: &GameManifestSpec,
    cfg: &YostarGameConfig,
) -> Result<YostarFileManifest, BackendError> {
    let mut url = reqwest::Url::parse(&format!(
        "{}/api/launcher/game/config/json",
        spec.endpoint_url.trim_end_matches('/')
    ))
    .map_err(|e| BackendError::Validation(format!("Invalid Yostar endpoint URL: {e}")))?;
    url.query_pairs_mut()
        .append_pair("version", cfg.game_latest_version.trim())
        .append_pair("file_path", cfg.game_latest_file_path.trim());

    let auth = build_yostar_auth_header(&spec.global_app_id, now_unix_secs());
    let resp = http
        .get(url.clone())
        .header("Authorization", auth)
        .header(reqwest::header::USER_AGENT, YOSTAR_USER_AGENT)
        .send()
        .await
        .map_err(|e| BackendError::Network(format!("Yostar config/json failed ({url}): {e}")))?;
    if !resp.status().is_success() {
        return Err(BackendError::Network(format!(
            "Yostar config/json returned HTTP {} ({url})",
            resp.status()
        )));
    }
    let env: YostarEnvelope<YostarManifestUrlData> = resp
        .json()
        .await
        .map_err(|e| BackendError::Network(format!("Yostar config/json parse failed: {e}")))?;
    if env.code != 200 {
        return Err(BackendError::Network(format!(
            "Yostar config/json API error code={} msg='{}'",
            env.code, env.msg
        )));
    }
    let manifest_url = env
        .data
        .map(|d| d.url)
        .filter(|u| !u.trim().is_empty())
        .ok_or_else(|| BackendError::Network("Yostar config/json returned empty manifest URL".into()))?;

    let mf_resp = http
        .get(&manifest_url)
        .header(reqwest::header::USER_AGENT, YOSTAR_USER_AGENT)
        .send()
        .await
        .map_err(|e| {
            BackendError::Network(format!(
                "Yostar manifest download failed ({manifest_url}): {e}"
            ))
        })?;
    if !mf_resp.status().is_success() {
        return Err(BackendError::Network(format!(
            "Yostar manifest returned HTTP {} ({manifest_url})",
            mf_resp.status()
        )));
    }
    let manifest: YostarFileManifest = mf_resp.json().await.map_err(|e| {
        BackendError::Network(format!("Yostar manifest JSON parse failed ({manifest_url}): {e}"))
    })?;
    if manifest.file.is_empty() {
        return Err(BackendError::Network(
            "Yostar manifest contained zero files".into(),
        ));
    }
    Ok(manifest)
}

pub async fn resolve_yostar_latest_version(
    http: &reqwest::Client,
    spec: &GameManifestSpec,
) -> Result<String, BackendError> {
    let cfg = fetch_yostar_config(http, spec).await?;
    Ok(cfg.game_latest_version.trim().to_string())
}

pub async fn resolve_yostar_preflight(
    http: &reqwest::Client,
    spec: &GameManifestSpec,
) -> Result<UnifiedPreflightMetadata, BackendError> {
    let cfg = fetch_yostar_config(http, spec).await?;
    let manifest = fetch_yostar_manifest(http, spec, &cfg).await?;
    let download_size_bytes: u64 = manifest
        .file
        .iter()
        .fold(0u64, |acc, f| acc.saturating_add(f.size));
    let required_disk_bytes = parse_human_size_bytes(&cfg.decompression_size)
        .unwrap_or_else(|| download_size_bytes.saturating_add(2 * GB))
        .max(download_size_bytes);

    Ok(UnifiedPreflightMetadata {
        latest_version: cfg.game_latest_version.trim().to_string(),
        download_size_bytes,
        required_disk_bytes,
        optional_packages: Vec::new(),
    })
}

pub async fn resolve_yostar_release(
    http: &reqwest::Client,
    spec: &GameManifestSpec,
) -> Result<DirectFileRelease, BackendError> {
    let cfg = fetch_yostar_config(http, spec).await?;
    let (manifest, cdn_data) = tokio::try_join!(
        fetch_yostar_manifest(http, spec, &cfg),
        yostar_api_get::<YostarCdnData>(
            http,
            &spec.endpoint_url,
            "/api/launcher/advanced/game/download/cdn",
            &spec.global_app_id,
            "Yostar CDN list",
        )
    )?;

    let mut cdn_base_urls = Vec::new();
    for raw in [cdn_data.primary_cdn, cdn_data.back_up_cdn] {
        let trimmed = raw.trim().trim_end_matches('/').to_string();
        if !trimmed.is_empty() && !cdn_base_urls.contains(&trimmed) {
            cdn_base_urls.push(trimmed);
        }
    }
    if cdn_base_urls.is_empty() {
        return Err(BackendError::Network(
            "Yostar CDN endpoint returned no valid CDN URLs".into(),
        ));
    }

    let source_prefix = manifest.source.trim().trim_matches('/');
    let mut total_size_bytes = 0u64;
    let mut files = Vec::with_capacity(manifest.file.len());
    for entry in manifest.file {
        let rel_raw = entry.path.trim().trim_start_matches('/');
        let safe_rel = validate_safe_relative_path(rel_raw)?;
        let dest = safe_rel.to_string_lossy().replace('\\', "/");

        let hash_trimmed = entry.hash.trim();
        hash_trimmed.parse::<u64>().map_err(|e| {
            BackendError::Validation(format!(
                "Invalid Yostar CRC64 hash '{hash_trimmed}' for {dest}: {e}"
            ))
        })?;

        let raw_url_path = if source_prefix.is_empty() {
            dest.clone()
        } else {
            format!("{source_prefix}/{dest}")
        };
        let url_rel_path = percent_encode_url_path(&raw_url_path);

        total_size_bytes = total_size_bytes.saturating_add(entry.size);
        files.push(DirectFileEntry {
            dest,
            url_rel_path,
            source_offset: None,
            md5: format!("crc64:{hash_trimmed}"),
            size: entry.size,
        });
    }

    Ok(DirectFileRelease {
        version: cfg.game_latest_version.trim().to_string(),
        cdn_base_urls,
        total_size_bytes,
        headers: vec![(
            reqwest::header::USER_AGENT.as_str().to_string(),
            YOSTAR_USER_AGENT.to_string(),
        )],
        files,
    })
}

#[derive(Debug, Deserialize)]
struct YostarBaseConfigData {
    #[serde(default)]
    launcher_background_img: String,
}

pub async fn fetch_yostar_media(
    http: &reqwest::Client,
    spec: &GameManifestSpec,
) -> Result<MediaAssetInfo, BackendError> {
    let dynamic_image = yostar_api_get::<YostarBaseConfigData>(
        http,
        &spec.endpoint_url,
        "/api/launcher/base/config",
        &spec.global_app_id,
        "base config",
    )
    .await
    .ok()
    .map(|cfg| cfg.launcher_background_img.trim().to_string())
    .filter(|u| !u.is_empty());

    Ok(MediaAssetInfo {
        image_url: dynamic_image.or_else(|| spec.media_image_url.clone()),
        icon_url: spec.icon_url.clone(),
    })
}

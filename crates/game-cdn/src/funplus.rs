//! FunPlus / KingsGroup (`Aniimo`) native CDN resolver (`/api/version/list`).

use dolphin_domain::{BackendError, GameManifestSpec, MediaAssetInfo};
use dolphin_storage::validate_safe_relative_path;
use serde::Deserialize;
use serde::de::{self, Deserializer};

use crate::http::fetch_json_maybe_gzip;
use crate::{Archive7zRelease, UnifiedPreflightMetadata};

const REQUIRED_DISK_HEADROOM_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const UNPACKED_ESTIMATE_MULTIPLIER: u64 = 4;

#[derive(Debug, Deserialize)]
struct FunplusVersionListEnvelope {
    code: i64,
    #[serde(default)]
    msg: Option<String>,
    #[serde(default)]
    data: Option<FunplusVersionListData>,
}

#[derive(Debug, Deserialize)]
struct FunplusVersionListData {
    #[serde(default)]
    primitive_game: Option<FunplusPrimitiveGame>,
}

#[derive(Debug, Deserialize)]
struct FunplusPrimitiveGame {
    #[serde(default)]
    version_number: String,
    #[serde(default)]
    md5: String,
    #[serde(default)]
    url: String,
    #[serde(default)]
    back_url: String,
    #[serde(default, deserialize_with = "deserialize_opt_u64_from_str_or_int")]
    package_file_size: Option<u64>,
    #[serde(default, deserialize_with = "deserialize_opt_u64_from_str_or_int")]
    disk_space: Option<u64>,
    #[serde(default)]
    ext: Option<FunplusPrimitiveGameExt>,
}

#[derive(Debug, Deserialize)]
struct FunplusPrimitiveGameExt {
    #[serde(
        rename = "7z_file_size",
        default,
        deserialize_with = "deserialize_opt_u64_from_str_or_int"
    )]
    seven_z_file_size: Option<u64>,
    #[serde(default, deserialize_with = "deserialize_opt_u64_from_str_or_int")]
    disk_space: Option<u64>,
}

fn deserialize_opt_u64_from_str_or_int<'de, D>(deserializer: D) -> Result<Option<u64>, D::Error>
where
    D: Deserializer<'de>,
{
    struct OptU64Visitor;

    impl<'de> de::Visitor<'de> for OptU64Visitor {
        type Value = Option<u64>;

        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("null, an integer, or a numeric string")
        }

        fn visit_none<E>(self) -> Result<Self::Value, E> {
            Ok(None)
        }

        fn visit_unit<E>(self) -> Result<Self::Value, E> {
            Ok(None)
        }

        fn visit_u64<E>(self, value: u64) -> Result<Self::Value, E> {
            Ok(Some(value))
        }

        fn visit_i64<E>(self, value: i64) -> Result<Self::Value, E>
        where
            E: de::Error,
        {
            u64::try_from(value)
                .map(Some)
                .map_err(|_| E::custom(format!("negative integer {value}")))
        }

        fn visit_str<E>(self, value: &str) -> Result<Self::Value, E>
        where
            E: de::Error,
        {
            let trimmed = value.trim();
            if trimmed.is_empty() {
                return Ok(None);
            }
            trimmed
                .parse::<u64>()
                .map(Some)
                .map_err(|e| E::custom(format!("invalid u64 string '{value}': {e}")))
        }
    }

    deserializer.deserialize_any(OptU64Visitor)
}

/// Encodes literal `|` characters in FunPlus CDN URLs as `%7C` without double-encoding.
pub fn normalize_funplus_cdn_url(raw: &str) -> String {
    raw.trim().replace('|', "%7C")
}

fn extract_safe_archive_filename(url: &str, md5: &str) -> String {
    let without_query = url.split('?').next().unwrap_or(url);
    let without_fragment = without_query.split('#').next().unwrap_or(without_query);
    let candidate = without_fragment.rsplit('/').next().unwrap_or("").trim();
    if !candidate.is_empty() && validate_safe_relative_path(candidate).is_ok() {
        candidate.to_string()
    } else {
        format!("{md5}.7z")
    }
}

async fn fetch_primitive_game_single(
    http: &reqwest::Client,
    endpoint_url: &str,
) -> Result<FunplusPrimitiveGame, BackendError> {
    let env: FunplusVersionListEnvelope = fetch_json_maybe_gzip(http, endpoint_url, &[]).await?;
    if env.code != 0 {
        return Err(BackendError::Network(format!(
            "FunPlus API error code {}: {}",
            env.code,
            env.msg.as_deref().unwrap_or("unknown")
        )));
    }
    let game = env
        .data
        .and_then(|d| d.primitive_game)
        .ok_or_else(|| BackendError::Network("FunPlus API missing data.primitive_game".to_string()))?;
    if game.version_number.trim().is_empty() {
        return Err(BackendError::Network(
            "FunPlus API returned empty version_number".to_string(),
        ));
    }
    Ok(game)
}

async fn fetch_primitive_game(
    http: &reqwest::Client,
    spec: &GameManifestSpec,
) -> Result<FunplusPrimitiveGame, BackendError> {
    let primary_err = match fetch_primitive_game_single(http, &spec.endpoint_url).await {
        Ok(game) => return Ok(game),
        Err(err) => err,
    };

    if let Some(secondary) = spec
        .secondary_endpoint_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return fetch_primitive_game_single(http, secondary).await;
    }

    Err(primary_err)
}

fn build_archive_release(game: FunplusPrimitiveGame) -> Result<Archive7zRelease, BackendError> {
    let version = game.version_number.trim().to_string();
    let md5 = game.md5.trim().to_ascii_lowercase();
    if md5.is_empty() {
        return Err(BackendError::Network(
            "FunPlus primitive_game missing md5".to_string(),
        ));
    }

    let mut urls = Vec::new();
    for raw in [&game.url, &game.back_url] {
        let norm = normalize_funplus_cdn_url(raw);
        if (norm.starts_with("https://") || norm.starts_with("http://"))
            && !urls.iter().any(|u| u == &norm)
        {
            urls.push(norm);
        }
    }
    if urls.is_empty() {
        return Err(BackendError::Network(
            "FunPlus primitive_game returned no valid HTTP(S) archive URLs".to_string(),
        ));
    }

    let download_size_bytes = game
        .ext
        .as_ref()
        .and_then(|e| e.seven_z_file_size)
        .unwrap_or(0);
    if download_size_bytes == 0 {
        return Err(BackendError::Network(
            "FunPlus primitive_game missing or zero ext.7z_file_size".to_string(),
        ));
    }

    let package_size = game.package_file_size.unwrap_or(0);
    let disk_space = game
        .ext
        .as_ref()
        .and_then(|e| e.disk_space)
        .or(game.disk_space)
        .unwrap_or(0);
    let unpacked_size_bytes = download_size_bytes.saturating_mul(UNPACKED_ESTIMATE_MULTIPLIER);
    let required_disk_bytes = package_size
        .max(disk_space)
        .max(unpacked_size_bytes)
        .saturating_add(download_size_bytes)
        .saturating_add(REQUIRED_DISK_HEADROOM_BYTES);

    let filename = extract_safe_archive_filename(&urls[0], &md5);

    Ok(Archive7zRelease {
        version,
        filename,
        urls,
        md5,
        download_size_bytes,
        unpacked_size_bytes,
        required_disk_bytes,
    })
}

pub async fn resolve_funplus_preflight(
    http: &reqwest::Client,
    spec: &GameManifestSpec,
) -> Result<UnifiedPreflightMetadata, BackendError> {
    let release = resolve_funplus_release(http, spec).await?;
    Ok(UnifiedPreflightMetadata {
        latest_version: release.version,
        download_size_bytes: release.download_size_bytes,
        required_disk_bytes: release.required_disk_bytes,
        optional_packages: Vec::new(),
    })
}

pub async fn resolve_funplus_release(
    http: &reqwest::Client,
    spec: &GameManifestSpec,
) -> Result<Archive7zRelease, BackendError> {
    let game = fetch_primitive_game(http, spec).await?;
    build_archive_release(game)
}

pub async fn resolve_funplus_latest_version(
    http: &reqwest::Client,
    spec: &GameManifestSpec,
) -> Result<String, BackendError> {
    let game = fetch_primitive_game(http, spec).await?;
    Ok(game.version_number.trim().to_string())
}

pub async fn fetch_funplus_media(spec: &GameManifestSpec) -> Result<MediaAssetInfo, BackendError> {
    Ok(MediaAssetInfo {
        image_url: spec.media_image_url.clone(),
        icon_url: None,
    })
}

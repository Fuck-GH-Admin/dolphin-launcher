//! Sunborn / Darkwinter PC launcher CDN resolver (Girls' Frontline 2: Exilium).

use dolphin_domain::{BackendError, GameManifestSpec, MediaAssetInfo};
use serde::Deserialize;

use crate::{SplitZipPart, SplitZipRelease, UnifiedPreflightMetadata};

pub const DEFAULT_SUNBORN_ORIGIN_ZIP_FILENAME: &str = "GF2_Exilium_Origin.zip";

#[derive(Debug, Deserialize)]
struct SunbornFlexibleConfigEnvelope {
    code: i64,
    #[serde(default)]
    msg: String,
    data: Option<SunbornFlexibleConfigData>,
}

#[derive(Debug, Deserialize)]
struct SunbornFlexibleConfigData {
    flexible_config: Option<SunbornFlexibleConfigInner>,
}

#[derive(Debug, Deserialize)]
struct SunbornFlexibleConfigInner {
    nexon_plug: Option<String>,
}

#[derive(Debug, Deserialize)]
struct SunbornNexonPlugConfig {
    #[serde(default)]
    game_client_version: String,
    #[serde(default)]
    game_download_addr: String,
    #[serde(default)]
    head_pic: Option<SunbornHeadPic>,
}

#[derive(Debug, Deserialize)]
struct SunbornHeadPic {
    #[serde(default)]
    pic_url: String,
}

#[derive(Debug, Deserialize)]
struct SunbornCheckUpdateEnvelope {
    code: i64,
    #[serde(default)]
    msg: String,
    data: Option<SunbornCheckUpdateData>,
}

#[derive(Debug, Deserialize)]
struct SunbornCheckUpdateData {
    #[serde(default)]
    max_game_client_version: String,
}

fn origin_zip_filename(spec: &GameManifestSpec) -> &str {
    spec.extra_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_SUNBORN_ORIGIN_ZIP_FILENAME)
}

async fn fetch_nexon_plug_config(
    http: &reqwest::Client,
    spec: &GameManifestSpec,
) -> Result<SunbornNexonPlugConfig, BackendError> {
    let url = spec.endpoint_url.trim();
    if url.is_empty() {
        return Err(BackendError::Validation(format!(
            "SunbornCdn endpoint_url is empty for '{}'",
            spec.game_id
        )));
    }

    let resp = http
        .get(url)
        .send()
        .await
        .map_err(|e| BackendError::Network(format!("Sunborn flexible_config request failed: {e}")))?;

    if !resp.status().is_success() {
        return Err(BackendError::Network(format!(
            "Sunborn flexible_config returned HTTP {}",
            resp.status()
        )));
    }

    let envelope: SunbornFlexibleConfigEnvelope = resp.json().await.map_err(|e| {
        BackendError::Validation(format!("Invalid Sunborn flexible_config JSON: {e}"))
    })?;

    if envelope.code != 0 {
        return Err(BackendError::Network(format!(
            "Sunborn flexible_config error (code {}): {}",
            envelope.code, envelope.msg
        )));
    }

    let raw_plug = envelope
        .data
        .and_then(|d| d.flexible_config)
        .and_then(|f| f.nexon_plug)
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| {
            BackendError::Validation(
                "Sunborn flexible_config missing data.flexible_config.nexon_plug".to_string(),
            )
        })?;

    let plug: SunbornNexonPlugConfig = serde_json::from_str(&raw_plug).map_err(|e| {
        BackendError::Validation(format!("Invalid Sunborn nexon_plug JSON payload: {e}"))
    })?;

    if plug.game_client_version.trim().is_empty() {
        return Err(BackendError::Validation(
            "Sunborn nexon_plug missing game_client_version".to_string(),
        ));
    }
    if plug.game_download_addr.trim().is_empty() {
        return Err(BackendError::Validation(
            "Sunborn nexon_plug missing game_download_addr".to_string(),
        ));
    }

    Ok(plug)
}

fn build_package_url(download_addr: &str, version: &str, filename: &str) -> String {
    format!(
        "{}/{}/{}",
        download_addr.trim_end_matches('/'),
        version.trim().trim_matches('/'),
        filename.trim_start_matches('/')
    )
}

async fn head_content_length(http: &reqwest::Client, url: &str) -> Result<u64, BackendError> {
    let resp = http
        .head(url)
        .send()
        .await
        .map_err(|e| BackendError::Network(format!("HEAD {url} failed: {e}")))?;
    if !resp.status().is_success() {
        return Err(BackendError::Network(format!(
            "HEAD {url} returned HTTP {}",
            resp.status()
        )));
    }
    let len = resp
        .headers()
        .get(reqwest::header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.trim().parse::<u64>().ok())
        .filter(|&n| n > 0)
        .ok_or_else(|| {
            BackendError::Validation(format!(
                "Sunborn package HEAD response missing valid Content-Length for {url}"
            ))
        })?;
    Ok(len)
}

pub async fn resolve_sunborn_release(
    http: &reqwest::Client,
    spec: &GameManifestSpec,
) -> Result<SplitZipRelease, BackendError> {
    let plug = fetch_nexon_plug_config(http, spec).await?;
    let version = plug.game_client_version.trim().to_string();
    let filename = origin_zip_filename(spec).to_string();
    let url = build_package_url(&plug.game_download_addr, &version, &filename);
    let zip_size = head_content_length(http, &url).await?;
    let unpacked_size_bytes = zip_size.saturating_mul(2);
    let required_disk_bytes = zip_size.saturating_mul(3);

    Ok(SplitZipRelease {
        version,
        download_size_bytes: zip_size,
        unpacked_size_bytes,
        required_disk_bytes,
        parts: vec![SplitZipPart {
            filename,
            url,
            md5: String::new(),
            size: zip_size,
        }],
    })
}

pub async fn resolve_sunborn_preflight(
    http: &reqwest::Client,
    spec: &GameManifestSpec,
) -> Result<UnifiedPreflightMetadata, BackendError> {
    let rel = resolve_sunborn_release(http, spec).await?;
    Ok(UnifiedPreflightMetadata {
        latest_version: rel.version,
        download_size_bytes: rel.download_size_bytes,
        required_disk_bytes: rel.required_disk_bytes,
        optional_packages: Vec::new(),
    })
}

pub async fn resolve_sunborn_latest_version(
    http: &reqwest::Client,
    spec: &GameManifestSpec,
) -> Result<String, BackendError> {
    if let Some(check_url) = spec
        .secondary_endpoint_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let resp = http.get(check_url).send().await.map_err(|e| {
            BackendError::Network(format!("Sunborn check_update request failed: {e}"))
        })?;
        if !resp.status().is_success() {
            return Err(BackendError::Network(format!(
                "Sunborn check_update returned HTTP {}",
                resp.status()
            )));
        }
        let envelope: SunbornCheckUpdateEnvelope = resp.json().await.map_err(|e| {
            BackendError::Validation(format!("Invalid Sunborn check_update JSON: {e}"))
        })?;
        if envelope.code != 0 {
            return Err(BackendError::Network(format!(
                "Sunborn check_update error (code {}): {}",
                envelope.code, envelope.msg
            )));
        }
        let ver = envelope
            .data
            .map(|d| d.max_game_client_version.trim().to_string())
            .filter(|v| !v.is_empty())
            .ok_or_else(|| {
                BackendError::Validation(
                    "Sunborn check_update missing data.max_game_client_version".to_string(),
                )
            })?;
        return Ok(ver);
    }

    let plug = fetch_nexon_plug_config(http, spec).await?;
    Ok(plug.game_client_version.trim().to_string())
}

pub async fn fetch_sunborn_media(
    http: &reqwest::Client,
    spec: &GameManifestSpec,
) -> Result<MediaAssetInfo, BackendError> {
    let dynamic_image = fetch_nexon_plug_config(http, spec)
        .await
        .ok()
        .and_then(|plug| plug.head_pic)
        .map(|hp| hp.pic_url.trim().to_string())
        .filter(|u| !u.is_empty());

    Ok(MediaAssetInfo {
        image_url: dynamic_image.or_else(|| spec.media_image_url.clone()),
        icon_url: spec.icon_url.clone(),
    })
}

//! Elementa Games / Happy Elements (`Silver Palace`) native CDN resolver and `LysCrypto` client.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use aes::Aes192;
use aes::cipher::{BlockDecryptMut, KeyIvInit, block_padding::Pkcs7};
use aes_gcm::aead::Aead;
use aes_gcm::{Aes256Gcm, KeyInit as AeadKeyInit, Nonce};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use dolphin_domain::{BackendError, GameManifestSpec, MediaAssetInfo};
use dolphin_storage::validate_safe_relative_path;
use hmac::{Hmac, Mac};
use md5::Md5;
use p256::PublicKey;
use p256::ecdh::EphemeralSecret;
use p256::pkcs8::{DecodePublicKey, EncodePublicKey};
use rand_core::{OsRng, RngCore};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tokio::sync::OnceCell;

use crate::{DirectFileEntry, DirectFileRelease, UnifiedPreflightMetadata};

type HmacSha256 = Hmac<Sha256>;
type Aes192CbcDec = cbc::Decryptor<Aes192>;

pub const SERVER_PUB_KEY_SPKI_B64: &str = "MFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAEQ8VBykKJbU402qE1GM6+3Z7D4P+PDhuzi9ibuJzpNXCtsThy+I4c5DQhzA9OkjWq3QU+4TFoXU3f4lluzsACPg==";
pub const SIGN_KEY: &[u8] = b"dnMwVTlKbzFJejNUcEVmblRPUkhtN0Vo";
pub const LYS_SERVICE: &str = "launch-server";

const MANIFEST_AES_KEY: &[u8; 24] = b"vs0U9Jo1Iz3TpEfnTORHm7Eh";
const MANIFEST_AES_IV: &[u8; 16] = b"1aORFg5tC2AT5MBM";
const DEFAULT_LAUNCH_VERSION: &str = "1.2.8.2345";
const LAUNCHER_REDIRECT_PROBE_URL: &str =
    "https://hestore.elementagames.com/api/he/download?appId=sdk_launchen_prod&source=KHNpZ21vYnx8KQ&platform=global_prod";
const GET_GAME_DATA_PATH: &str = "/api/v2/launch/getGameDataV7";
const GET_TEMPLATE_VERSION_PATH: &str = "/api/v2/template/getCurrentVersionV2";
const ELEMENTA_VERSION_REL_PATH: &str = "SilverPalace/Saved/Version/Version.txt";
const REQUIRED_DISK_HEADROOM_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const PROBE_TIMEOUT_SECS: u64 = 3;

static CACHED_LAUNCH_VERSION: OnceCell<String> = OnceCell::const_new();

#[derive(Debug, Clone)]
pub struct LysSignedRequest {
    pub client_pub_b64: String,
    pub sign_hex: String,
    pub timestamp: String,
    pub nonce: String,
    pub body_b64: String,
    pub aes_key: [u8; 32],
}

#[derive(Debug, Deserialize)]
struct LysEnvelope {
    code: i64,
    #[serde(default)]
    message: Option<String>,
    #[serde(default)]
    data: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ElementaGameDataResponse {
    #[serde(default)]
    version: Option<ElementaVersionInfo>,
    #[serde(default)]
    file_list_manifest: Option<ElementaManifestRef>,
    #[serde(default)]
    main_package_cdn_nodes: Vec<String>,
    #[serde(default)]
    open_cdn_auth: bool,
    #[serde(default)]
    cdn_auth_map: HashMap<String, bool>,
}

#[derive(Debug, Deserialize)]
struct ElementaVersionInfo {
    #[serde(default)]
    current: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ElementaManifestRef {
    #[serde(default)]
    manifest_file_md5: String,
    #[serde(default)]
    manifest_file_url: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ElementaManifestEnvelope {
    encrypt_data: String,
}

#[derive(Debug, Deserialize)]
struct ElementaFileListManifest {
    #[serde(default)]
    version: String,
    #[serde(default)]
    files: Vec<ElementaFileListEntry>,
}

#[derive(Debug, Deserialize)]
struct ElementaFileListEntry {
    file_path: String,
    size: u64,
    full_md5: String,
    url: String,
}

pub fn lys_encrypt_and_sign_with_key(
    server_pub_spki_b64: &str,
    plaintext: &[u8],
) -> Result<LysSignedRequest, BackendError> {
    let server_der = B64
        .decode(server_pub_spki_b64.trim())
        .map_err(|e| BackendError::Network(format!("Invalid Elementa server public key b64: {e}")))?;
    let server_pub = PublicKey::from_public_key_der(&server_der).map_err(|e| {
        BackendError::Network(format!("Invalid Elementa server public key DER: {e}"))
    })?;

    let ephemeral = EphemeralSecret::random(&mut OsRng);
    let client_pub = PublicKey::from(&ephemeral);
    let client_pub_der = client_pub.to_public_key_der().map_err(|e| {
        BackendError::Network(format!("Failed to encode ephemeral P-256 public key: {e}"))
    })?;
    let client_pub_b64 = B64.encode(client_pub_der.as_bytes());

    let shared = ephemeral.diffie_hellman(&server_pub);
    let aes_key: [u8; 32] = Sha256::digest(shared.raw_secret_bytes()).into();

    let mut iv = [0u8; 12];
    OsRng.fill_bytes(&mut iv);
    let cipher = Aes256Gcm::new_from_slice(&aes_key)
        .map_err(|e| BackendError::Network(format!("AES-256-GCM init failed: {e}")))?;
    let ct_and_tag = cipher
        .encrypt(Nonce::from_slice(&iv), plaintext)
        .map_err(|e| BackendError::Network(format!("LysCrypto encrypt failed: {e}")))?;

    let mut raw_enc = Vec::with_capacity(iv.len() + ct_and_tag.len());
    raw_enc.extend_from_slice(&iv);
    raw_enc.extend_from_slice(&ct_and_tag);
    let body_b64 = B64.encode(&raw_enc);

    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| BackendError::Network(format!("System clock error: {e}")))?
        .as_secs()
        .to_string();

    let mut nonce_bytes = [0u8; 16];
    OsRng.fill_bytes(&mut nonce_bytes);
    let nonce = hex::encode(nonce_bytes);

    let body_hash = hex::encode(Sha256::digest(&raw_enc));
    let sign_msg = format!("{LYS_SERVICE}\n{ts}\n{nonce}\n{body_hash}");
    let mut mac = <HmacSha256 as Mac>::new_from_slice(SIGN_KEY)
        .map_err(|e| BackendError::Network(format!("HMAC init failed: {e}")))?;
    mac.update(sign_msg.as_bytes());
    let sign_hex = hex::encode(mac.finalize().into_bytes());

    Ok(LysSignedRequest {
        client_pub_b64,
        sign_hex,
        timestamp: ts,
        nonce,
        body_b64,
        aes_key,
    })
}

pub fn lys_decrypt_response_data(
    aes_key: &[u8; 32],
    data_b64: &str,
) -> Result<Vec<u8>, BackendError> {
    let raw = B64
        .decode(data_b64.trim())
        .map_err(|e| BackendError::Network(format!("Invalid LysCrypto response base64: {e}")))?;
    if raw.len() < 12 + 16 {
        return Err(BackendError::Network(
            "LysCrypto response payload too short for AES-256-GCM".to_string(),
        ));
    }
    let cipher = Aes256Gcm::new_from_slice(aes_key)
        .map_err(|e| BackendError::Network(format!("AES-256-GCM init failed: {e}")))?;
    cipher
        .decrypt(Nonce::from_slice(&raw[..12]), &raw[12..])
        .map_err(|e| BackendError::Network(format!("LysCrypto response decrypt failed: {e}")))
}

pub fn decrypt_elementa_manifest_envelope(
    raw_bytes: &[u8],
    expected_md5: Option<&str>,
) -> Result<String, BackendError> {
    if let Some(expected) = expected_md5.map(str::trim).filter(|s| !s.is_empty()) {
        let actual = hex::encode(Md5::digest(raw_bytes));
        if !actual.eq_ignore_ascii_case(expected) {
            return Err(BackendError::Network(format!(
                "Elementa manifest MD5 mismatch: expected {expected}, got {actual}"
            )));
        }
    }

    let envelope: ElementaManifestEnvelope = serde_json::from_slice(raw_bytes).map_err(|e| {
        BackendError::Network(format!("Invalid Elementa manifest envelope JSON: {e}"))
    })?;
    let mut ct = B64
        .decode(envelope.encrypt_data.trim())
        .map_err(|e| BackendError::Network(format!("Invalid Elementa manifest base64: {e}")))?;
    let pt = Aes192CbcDec::new(MANIFEST_AES_KEY.into(), MANIFEST_AES_IV.into())
        .decrypt_padded_mut::<Pkcs7>(&mut ct)
        .map_err(|e| BackendError::Network(format!("Elementa manifest AES-192-CBC decrypt failed: {e}")))?;

    String::from_utf8(pt.to_vec()).map_err(|e| {
        BackendError::Network(format!("Elementa decrypted manifest is not valid UTF-8: {e}"))
    })
}

pub fn parse_launcher_version_from_location(location: &str) -> Option<String> {
    let without_query = location.split('?').next().unwrap_or(location);
    let filename = without_query.rsplit('/').next()?;
    let stem = filename
        .strip_suffix(".exe")
        .or_else(|| filename.strip_suffix(".EXE"))?;
    let after_prefix = stem.split_once('_')?.1;
    let normalized = after_prefix.replace('_', ".");
    let mut parts = normalized.split('.');
    let first = parts.next()?;
    if first.is_empty() || !first.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let mut count = 1usize;
    for part in parts {
        if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        count += 1;
    }
    if count >= 2 {
        Some(normalized)
    } else {
        None
    }
}

async fn probe_launch_version() -> &'static str {
    CACHED_LAUNCH_VERSION
        .get_or_init(|| async {
            let Ok(client) = reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(Duration::from_secs(PROBE_TIMEOUT_SECS))
                .build()
            else {
                return DEFAULT_LAUNCH_VERSION.to_string();
            };

            let Ok(resp) = client.head(LAUNCHER_REDIRECT_PROBE_URL).send().await else {
                return DEFAULT_LAUNCH_VERSION.to_string();
            };

            resp.headers()
                .get(reqwest::header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .and_then(parse_launcher_version_from_location)
                .unwrap_or_else(|| DEFAULT_LAUNCH_VERSION.to_string())
        })
        .await
        .as_str()
}

fn parse_extra_id(extra_id: Option<&str>) -> (&str, &str, &str) {
    let mut parts = extra_id.unwrap_or("").split(':');
    let env = parts
        .next()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Release");
    let region = parts
        .next()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("glb_release");
    let launch_platform = parts
        .next()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("official");
    (env, region, launch_platform)
}

fn anonymous_udid_hex36() -> String {
    let mut bytes = [0u8; 18];
    OsRng.fill_bytes(&mut bytes);
    hex::encode(bytes)
}

async fn post_lys_json<T: for<'de> Deserialize<'de>>(
    http: &reqwest::Client,
    base_url: &str,
    api_path: &str,
    payload: &[u8],
    server_pub_spki_b64: &str,
    launch_version: &str,
) -> Result<T, BackendError> {
    let signed = lys_encrypt_and_sign_with_key(server_pub_spki_b64, payload)?;
    let url = format!("{}{}", base_url.trim_end_matches('/'), api_path);

    let resp = http
        .post(&url)
        .header("Content-Type", "application/json")
        .header("Lys-Client-Pub", &signed.client_pub_b64)
        .header("Lys-Sign", &signed.sign_hex)
        .header("Lys-Timestamp", &signed.timestamp)
        .header("Lys-Nonce", &signed.nonce)
        .header("Lys-Service", LYS_SERVICE)
        .header("lys-request-base64encoded", "true")
        .header("X-Launch-Version", launch_version)
        .body(signed.body_b64)
        .send()
        .await
        .map_err(|e| BackendError::Network(format!("Elementa request to {url} failed: {e}")))?;

    let status = resp.status();
    if !status.is_success() {
        return Err(BackendError::Network(format!(
            "Elementa API {url} returned HTTP {status}"
        )));
    }

    let envelope: LysEnvelope = resp.json().await.map_err(|e| {
        BackendError::Network(format!("Elementa API {url} returned invalid JSON: {e}"))
    })?;
    if envelope.code != 0 {
        return Err(BackendError::Network(format!(
            "Elementa API error code {}: {}",
            envelope.code,
            envelope.message.as_deref().unwrap_or("unknown")
        )));
    }

    let data_b64 = envelope.data.as_deref().ok_or_else(|| {
        BackendError::Network("Elementa API response missing encrypted data field".to_string())
    })?;
    let plain = lys_decrypt_response_data(&signed.aes_key, data_b64)?;
    serde_json::from_slice(&plain).map_err(|e| {
        BackendError::Network(format!(
            "Elementa decrypted {api_path} JSON parse failed: {e}"
        ))
    })
}

async fn post_lys_with_failover<T: for<'de> Deserialize<'de>>(
    http: &reqwest::Client,
    spec: &GameManifestSpec,
    api_path: &str,
    payload: &[u8],
    server_pub_spki_b64: &str,
) -> Result<T, BackendError> {
    let launch_version = if spec.endpoint_url.starts_with("http://127.0.0.1")
        || spec.endpoint_url.starts_with("http://localhost")
    {
        DEFAULT_LAUNCH_VERSION
    } else {
        probe_launch_version().await
    };

    let primary_err = match post_lys_json(
        http,
        &spec.endpoint_url,
        api_path,
        payload,
        server_pub_spki_b64,
        launch_version,
    )
    .await
    {
        Ok(data) => return Ok(data),
        Err(err) => err,
    };

    if let Some(secondary) = spec
        .secondary_endpoint_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return post_lys_json(
            http,
            secondary,
            api_path,
            payload,
            server_pub_spki_b64,
            launch_version,
        )
        .await;
    }

    Err(primary_err)
}

async fn fetch_game_data(
    http: &reqwest::Client,
    spec: &GameManifestSpec,
    server_pub_spki_b64: &str,
) -> Result<ElementaGameDataResponse, BackendError> {
    let (env, region, launch_platform) = parse_extra_id(spec.extra_id.as_deref());
    let payload = serde_json::json!({
        "appId": spec.global_app_id,
        "baseVersion": "",
        "clientIp": "",
        "env": env,
        "launchPlatform": launch_platform,
        "region": region,
        "udid": anonymous_udid_hex36(),
    })
    .to_string();

    post_lys_with_failover(
        http,
        spec,
        GET_GAME_DATA_PATH,
        payload.as_bytes(),
        server_pub_spki_b64,
    )
    .await
}

fn filter_public_cdn_nodes(data: &ElementaGameDataResponse) -> Result<Vec<String>, BackendError> {
    let mut nodes = Vec::new();
    for raw in &data.main_package_cdn_nodes {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let no_slash = trimmed.trim_end_matches('/');
        let with_slash = format!("{no_slash}/");

        if data.open_cdn_auth {
            let requires_auth = data
                .cdn_auth_map
                .get(no_slash)
                .or_else(|| data.cdn_auth_map.get(&with_slash))
                .copied()
                .unwrap_or(true);
            if requires_auth {
                continue;
            }
        }

        if !nodes.iter().any(|existing: &String| existing == &with_slash) {
            nodes.push(with_slash);
        }
    }

    if nodes.is_empty() {
        return Err(BackendError::Network(
            "Elementa CDN requires authentication on all package nodes; no public CDN node available"
                .to_string(),
        ));
    }

    Ok(nodes)
}

async fn fetch_manifest_bytes_from_nodes(
    http: &reqwest::Client,
    cdn_nodes: &[String],
    manifest_rel_url: &str,
) -> Result<Vec<u8>, BackendError> {
    let rel = manifest_rel_url.trim().trim_start_matches('/');
    if rel.is_empty() {
        return Err(BackendError::Network(
            "Elementa fileListManifest missing manifestFileUrl".to_string(),
        ));
    }

    let mut last_err = None;
    for node in cdn_nodes {
        let url = format!("{node}{rel}");
        match http.get(&url).send().await {
            Ok(resp) if resp.status().is_success() => match resp.bytes().await {
                Ok(bytes) => return Ok(bytes.to_vec()),
                Err(e) => {
                    last_err = Some(format!("Failed reading Elementa manifest from {url}: {e}"));
                }
            },
            Ok(resp) => {
                last_err = Some(format!(
                    "Elementa manifest {url} returned HTTP {}",
                    resp.status()
                ));
            }
            Err(e) => {
                last_err = Some(format!("Elementa manifest request {url} failed: {e}"));
            }
        }
    }

    Err(BackendError::Network(last_err.unwrap_or_else(|| {
        "Failed to download Elementa fileListManifest from any CDN node".to_string()
    })))
}

pub async fn resolve_elementa_preflight(
    http: &reqwest::Client,
    spec: &GameManifestSpec,
) -> Result<UnifiedPreflightMetadata, BackendError> {
    let release = resolve_elementa_release(http, spec).await?;
    Ok(UnifiedPreflightMetadata {
        latest_version: release.version,
        download_size_bytes: release.total_size_bytes,
        required_disk_bytes: release
            .total_size_bytes
            .saturating_add(REQUIRED_DISK_HEADROOM_BYTES),
        optional_packages: Vec::new(),
    })
}

pub async fn resolve_elementa_release(
    http: &reqwest::Client,
    spec: &GameManifestSpec,
) -> Result<DirectFileRelease, BackendError> {
    resolve_elementa_release_with_pub_key(http, spec, SERVER_PUB_KEY_SPKI_B64).await
}

pub async fn resolve_elementa_release_with_pub_key(
    http: &reqwest::Client,
    spec: &GameManifestSpec,
    server_pub_spki_b64: &str,
) -> Result<DirectFileRelease, BackendError> {
    let data = fetch_game_data(http, spec, server_pub_spki_b64).await?;
    let cdn_base_urls = filter_public_cdn_nodes(&data)?;
    let manifest_ref = data.file_list_manifest.as_ref().ok_or_else(|| {
        BackendError::Network("Elementa getGameDataV7 missing fileListManifest".to_string())
    })?;

    let raw_manifest =
        fetch_manifest_bytes_from_nodes(http, &cdn_base_urls, &manifest_ref.manifest_file_url)
            .await?;
    let expected_md5 = (!manifest_ref.manifest_file_md5.trim().is_empty())
        .then_some(manifest_ref.manifest_file_md5.as_str());
    let plain_json = decrypt_elementa_manifest_envelope(&raw_manifest, expected_md5)?;
    let manifest: ElementaFileListManifest = serde_json::from_str(&plain_json).map_err(|e| {
        BackendError::Network(format!("Elementa fileListManifest JSON parse failed: {e}"))
    })?;

    let api_version = data
        .version
        .as_ref()
        .map(|v| v.current.trim().to_string())
        .filter(|s| !s.is_empty());
    let version = api_version
        .or_else(|| {
            let v = manifest.version.trim();
            (!v.is_empty()).then(|| v.to_string())
        })
        .ok_or_else(|| {
            BackendError::Network("Elementa release returned empty version".to_string())
        })?;

    if manifest.files.is_empty() {
        return Err(BackendError::Network(
            "Elementa fileListManifest returned empty file list".to_string(),
        ));
    }

    let mut files = Vec::with_capacity(manifest.files.len());
    let mut seen_dests = HashSet::with_capacity(manifest.files.len());
    let mut total_size_bytes = 0u64;
    for entry in manifest.files {
        let dest = entry.file_path.replace('\\', "/");
        validate_safe_relative_path(&dest)?;
        if !seen_dests.insert(dest.clone()) {
            continue;
        }

        let md5 = entry.full_md5.trim().to_ascii_lowercase();
        if md5.is_empty() {
            return Err(BackendError::Network(format!(
                "Elementa manifest entry '{dest}' missing full_md5"
            )));
        }

        let url_rel_path = entry.url.trim().trim_start_matches('/').to_string();
        if url_rel_path.is_empty() {
            return Err(BackendError::Network(format!(
                "Elementa manifest entry '{dest}' missing url"
            )));
        }

        total_size_bytes = total_size_bytes.saturating_add(entry.size);
        files.push(DirectFileEntry {
            dest,
            url_rel_path,
            source_offset: None,
            md5,
            size: entry.size,
        });
    }

    Ok(DirectFileRelease {
        version,
        cdn_base_urls,
        total_size_bytes,
        headers: Vec::new(),
        files,
    })
}

pub async fn resolve_elementa_latest_version(
    http: &reqwest::Client,
    spec: &GameManifestSpec,
) -> Result<String, BackendError> {
    resolve_elementa_latest_version_with_pub_key(http, spec, SERVER_PUB_KEY_SPKI_B64).await
}

pub async fn resolve_elementa_latest_version_with_pub_key(
    http: &reqwest::Client,
    spec: &GameManifestSpec,
    server_pub_spki_b64: &str,
) -> Result<String, BackendError> {
    let data = fetch_game_data(http, spec, server_pub_spki_b64).await?;
    let version = data
        .version
        .map(|v| v.current.trim().to_string())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            BackendError::Network("Elementa getGameDataV7 returned empty version".to_string())
        })?;
    Ok(version)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ElementaTemplateVersionResponse {
    #[serde(default)]
    cdn_path: String,
}

#[derive(Debug, Deserialize)]
struct ElementaTemplateManifest {
    #[serde(default)]
    modules: Option<ElementaTemplateModules>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ElementaTemplateModules {
    #[serde(default)]
    main_thumbnail: Vec<ElementaMainThumbnailEntry>,
}

#[derive(Debug, Deserialize)]
struct ElementaMainThumbnailEntry {
    #[serde(default)]
    langs: HashMap<String, ElementaThumbnailLang>,
}

#[derive(Debug, Deserialize)]
struct ElementaThumbnailLang {
    #[serde(default)]
    cdn: String,
}

fn percent_encode_non_ascii_url(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for byte in raw.as_bytes() {
        if *byte <= 0x20 || *byte >= 0x7f {
            out.push_str(&format!("%{:02X}", byte));
        } else {
            out.push(*byte as char);
        }
    }
    out
}

fn read_le_u16(buf: &[u8], off: usize) -> Option<u16> {
    Some(u16::from_le_bytes(buf.get(off..off + 2)?.try_into().ok()?))
}

fn read_le_u32(buf: &[u8], off: usize) -> Option<u32> {
    Some(u32::from_le_bytes(buf.get(off..off + 4)?.try_into().ok()?))
}

/// Fetches a single entry ending with `entry_suffix` from a remote ZIP using HTTP Range requests
/// (~64 KiB central directory tail + exact compressed entry bytes) without downloading the full
/// archive.
async fn fetch_zip_entry_via_range(
    http: &reqwest::Client,
    zip_url: &str,
    entry_suffix: &str,
) -> Result<Vec<u8>, BackendError> {
    use std::io::Read as _;

    let head = http
        .head(zip_url)
        .send()
        .await
        .map_err(|e| BackendError::Network(format!("HEAD {zip_url} failed: {e}")))?;
    if !head.status().is_success() {
        return Err(BackendError::Network(format!(
            "HEAD {zip_url} returned HTTP {}",
            head.status()
        )));
    }
    let total_size = head
        .headers()
        .get(reqwest::header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.trim().parse::<u64>().ok())
        .filter(|&n| n >= 22)
        .ok_or_else(|| {
            BackendError::Validation(format!("Missing Content-Length for template ZIP {zip_url}"))
        })?;

    let tail_len = total_size.min(65_536);
    let tail_start = total_size - tail_len;
    let tail_resp = http
        .get(zip_url)
        .header(
            reqwest::header::RANGE,
            format!("bytes={tail_start}-{}", total_size - 1),
        )
        .send()
        .await
        .map_err(|e| BackendError::Network(format!("Range tail GET {zip_url} failed: {e}")))?;
    if !tail_resp.status().is_success() {
        return Err(BackendError::Network(format!(
            "Range tail GET {zip_url} returned HTTP {}",
            tail_resp.status()
        )));
    }
    let is_partial_tail = tail_resp.status() == reqwest::StatusCode::PARTIAL_CONTENT;
    let tail = tail_resp
        .bytes()
        .await
        .map_err(|e| BackendError::Network(format!("Failed reading template ZIP tail: {e}")))?;
    let base_off = if is_partial_tail { tail_start } else { 0 };

    let eocd_pos = tail
        .windows(4)
        .rposition(|w| w == b"PK\x05\x06")
        .ok_or_else(|| BackendError::Validation("Template ZIP missing EOCD record".to_string()))?;
    let cd_size = u64::from(read_le_u32(&tail, eocd_pos + 12).ok_or_else(|| {
        BackendError::Validation("Template ZIP truncated EOCD cd_size".to_string())
    })?);
    let cd_off = u64::from(read_le_u32(&tail, eocd_pos + 16).ok_or_else(|| {
        BackendError::Validation("Template ZIP truncated EOCD cd_off".to_string())
    })?);

    let cd_slice: Vec<u8> = if cd_off >= base_off
        && (cd_off - base_off).saturating_add(cd_size) <= tail.len() as u64
    {
        let start = (cd_off - base_off) as usize;
        tail[start..start + cd_size as usize].to_vec()
    } else {
        let cd_resp = http
            .get(zip_url)
            .header(
                reqwest::header::RANGE,
                format!("bytes={cd_off}-{}", cd_off + cd_size - 1),
            )
            .send()
            .await
            .map_err(|e| BackendError::Network(format!("Range CD GET {zip_url} failed: {e}")))?;
        if !cd_resp.status().is_success() {
            return Err(BackendError::Network(format!(
                "Range CD GET {zip_url} returned HTTP {}",
                cd_resp.status()
            )));
        }
        cd_resp
            .bytes()
            .await
            .map_err(|e| BackendError::Network(format!("Failed reading template ZIP CD: {e}")))?
            .to_vec()
    };

    let mut pos = 0usize;
    let mut found: Option<(u16, u64, u64, u16)> = None;
    while pos + 46 <= cd_slice.len() {
        if &cd_slice[pos..pos + 4] != b"PK\x01\x02" {
            break;
        }
        let comp_method = read_le_u16(&cd_slice, pos + 10).unwrap_or(0);
        let comp_size = u64::from(read_le_u32(&cd_slice, pos + 20).unwrap_or(0));
        let name_len = usize::from(read_le_u16(&cd_slice, pos + 28).unwrap_or(0));
        let extra_len = usize::from(read_le_u16(&cd_slice, pos + 30).unwrap_or(0));
        let comment_len = usize::from(read_le_u16(&cd_slice, pos + 32).unwrap_or(0));
        let lh_off = u64::from(read_le_u32(&cd_slice, pos + 42).unwrap_or(0));
        let name_end = pos + 46 + name_len;
        if name_end > cd_slice.len() {
            break;
        }
        let name = String::from_utf8_lossy(&cd_slice[pos + 46..name_end]);
        pos = name_end + extra_len + comment_len;
        if name.ends_with(entry_suffix) {
            found = Some((comp_method, comp_size, lh_off, name_len as u16));
            break;
        }
    }

    let (comp_method, comp_size, lh_off, name_len) = found.ok_or_else(|| {
        BackendError::NotFound(format!(
            "Entry '{entry_suffix}' not found in Elementa template ZIP"
        ))
    })?;

    let fetch_end = (lh_off + 30 + u64::from(name_len) + 512 + comp_size).min(total_size - 1);
    let entry_resp = http
        .get(zip_url)
        .header(reqwest::header::RANGE, format!("bytes={lh_off}-{fetch_end}"))
        .send()
        .await
        .map_err(|e| BackendError::Network(format!("Range entry GET {zip_url} failed: {e}")))?;
    if !entry_resp.status().is_success() {
        return Err(BackendError::Network(format!(
            "Range entry GET {zip_url} returned HTTP {}",
            entry_resp.status()
        )));
    }
    let is_partial_entry = entry_resp.status() == reqwest::StatusCode::PARTIAL_CONTENT;
    let entry_bytes = entry_resp
        .bytes()
        .await
        .map_err(|e| BackendError::Network(format!("Failed reading template ZIP entry: {e}")))?;
    let local_slice = if is_partial_entry {
        &entry_bytes[..]
    } else {
        entry_bytes
            .get(lh_off as usize..)
            .ok_or_else(|| BackendError::Validation("Local header offset out of range".into()))?
    };

    if local_slice.len() < 30 || &local_slice[0..4] != b"PK\x03\x04" {
        return Err(BackendError::Validation(
            "Invalid local file header in template ZIP".to_string(),
        ));
    }
    let ln = usize::from(read_le_u16(local_slice, 26).unwrap_or(0));
    let le = usize::from(read_le_u16(local_slice, 28).unwrap_or(0));
    let payload_start = 30 + ln + le;
    let payload_end = payload_start + comp_size as usize;
    let payload = local_slice.get(payload_start..payload_end).ok_or_else(|| {
        BackendError::Validation("Template ZIP entry payload truncated".to_string())
    })?;

    match comp_method {
        0 => Ok(payload.to_vec()),
        8 => {
            let mut decoder = flate2::read::DeflateDecoder::new(payload);
            let mut out = Vec::new();
            decoder.read_to_end(&mut out).map_err(|e| {
                BackendError::Validation(format!("Deflate decompression failed: {e}"))
            })?;
            Ok(out)
        }
        other => Err(BackendError::Validation(format!(
            "Unsupported ZIP compression method {other} in template ZIP"
        ))),
    }
}

fn extract_main_thumbnail_url(manifest_json: &[u8]) -> Option<String> {
    let manifest: ElementaTemplateManifest = serde_json::from_slice(manifest_json).ok()?;
    let thumbs = manifest.modules?.main_thumbnail;
    for item in thumbs {
        for preferred in ["en_US", "id_ID"] {
            if let Some(lang) = item.langs.get(preferred) {
                let trimmed = lang.cdn.trim();
                if !trimmed.is_empty() {
                    return Some(percent_encode_non_ascii_url(trimmed));
                }
            }
        }
        for lang in item.langs.values() {
            let trimmed = lang.cdn.trim();
            if !trimmed.is_empty() {
                return Some(percent_encode_non_ascii_url(trimmed));
            }
        }
    }
    None
}

pub async fn fetch_elementa_media_with_pub_key(
    http: &reqwest::Client,
    spec: &GameManifestSpec,
    server_pub_spki_b64: &str,
) -> Result<MediaAssetInfo, BackendError> {
    let (env, region, launch_platform) = parse_extra_id(spec.extra_id.as_deref());
    let payload = serde_json::json!({
        "appId": spec.global_app_id,
        "env": env,
        "launchPlatform": launch_platform,
        "region": region,
        "udid": anonymous_udid_hex36(),
        "language": "en",
    })
    .to_string();

    let dynamic_image = match post_lys_with_failover::<ElementaTemplateVersionResponse>(
        http,
        spec,
        GET_TEMPLATE_VERSION_PATH,
        payload.as_bytes(),
        server_pub_spki_b64,
    )
    .await
    {
        Ok(tpl) if !tpl.cdn_path.trim().is_empty() => {
            fetch_zip_entry_via_range(http, tpl.cdn_path.trim(), "/manifest.json")
                .await
                .ok()
                .and_then(|bytes| extract_main_thumbnail_url(&bytes))
        }
        _ => None,
    };

    Ok(MediaAssetInfo {
        image_url: dynamic_image.or_else(|| spec.media_image_url.clone()),
        icon_url: None,
    })
}

pub async fn fetch_elementa_media(
    http: &reqwest::Client,
    spec: &GameManifestSpec,
) -> Result<MediaAssetInfo, BackendError> {
    fetch_elementa_media_with_pub_key(http, spec, SERVER_PUB_KEY_SPKI_B64).await
}

pub fn detect_elementa_local_version(install_dir: &Path) -> Option<String> {
    let path = install_dir.join(ELEMENTA_VERSION_REL_PATH);
    let raw = std::fs::read_to_string(path).ok()?;
    let trimmed = raw.trim_start_matches('\u{feff}').trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

pub fn write_elementa_local_version(install_dir: &Path, version: &str) -> Result<(), BackendError> {
    let path = install_dir.join(ELEMENTA_VERSION_REL_PATH);
    // Version.txt can itself be a verified CDN file. Preserve its exact bytes.
    let version = version.trim();
    if detect_elementa_local_version(install_dir).as_deref() == Some(version) {
        return Ok(());
    }
    dolphin_storage::atomic_write_bytes(&path, version.as_bytes()).map_err(|e| {
        BackendError::Io(format!(
            "Failed to write Elementa version file '{}': {e}",
            path.display()
        ))
    })
}

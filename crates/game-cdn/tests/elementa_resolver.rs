use aes::Aes192;
use aes::cipher::{BlockEncryptMut, KeyIvInit, block_padding::Pkcs7};
use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use dolphin_domain::{BackendError, GameManifestSpec, ManifestProviderKind};
use dolphin_game_cdn::elementa::{
    LYS_SERVICE, SIGN_KEY, decrypt_elementa_manifest_envelope, detect_elementa_local_version,
    fetch_elementa_media_with_pub_key, lys_decrypt_response_data, lys_encrypt_and_sign_with_key,
    parse_launcher_version_from_location, resolve_elementa_latest_version_with_pub_key,
    resolve_elementa_release_with_pub_key, write_elementa_local_version,
};
use hmac::{Hmac, Mac};
use md5::Md5;
use p256::SecretKey;
use p256::ecdh::diffie_hellman;
use p256::pkcs8::{DecodePublicKey, EncodePublicKey};
use rand_core::{OsRng, RngCore};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

type HmacSha256 = Hmac<Sha256>;
type Aes192CbcEnc = cbc::Encryptor<Aes192>;

const TEST_MANIFEST_KEY: &[u8; 24] = b"vs0U9Jo1Iz3TpEfnTORHm7Eh";
const TEST_MANIFEST_IV: &[u8; 16] = b"1aORFg5tC2AT5MBM";

fn encrypt_manifest_envelope(plain_json: &str) -> (Vec<u8>, String) {
    let pt = plain_json.as_bytes();
    let mut buf = vec![0u8; pt.len() + 16];
    buf[..pt.len()].copy_from_slice(pt);
    let ct = Aes192CbcEnc::new(TEST_MANIFEST_KEY.into(), TEST_MANIFEST_IV.into())
        .encrypt_padded_mut::<Pkcs7>(&mut buf, pt.len())
        .expect("aes192 encrypt");
    let env = serde_json::json!({ "encryptData": B64.encode(ct) }).to_string();
    let raw = env.into_bytes();
    let md5 = hex::encode(Md5::digest(&raw));
    (raw, md5)
}

fn server_decrypt_and_encrypt(
    server_secret: &SecretKey,
    headers: &std::collections::HashMap<String, String>,
    body_b64: &str,
    response_plain: &str,
) -> (serde_json::Value, String) {
    let cli_pub_b64 = headers.get("lys-client-pub").expect("Lys-Client-Pub");
    let cli_pub_der = B64.decode(cli_pub_b64.trim()).expect("decode cli pub");
    assert_eq!(cli_pub_der.len(), 91, "P-256 SPKI DER must be 91 bytes");
    let cli_pub = p256::PublicKey::from_public_key_der(&cli_pub_der).expect("parse cli pub");

    let shared = diffie_hellman(server_secret.to_nonzero_scalar(), cli_pub.as_affine());
    let aes_key: [u8; 32] = Sha256::digest(shared.raw_secret_bytes()).into();

    let raw_enc = B64.decode(body_b64.trim()).expect("decode body_b64");
    let ts = headers.get("lys-timestamp").expect("Lys-Timestamp");
    let nonce = headers.get("lys-nonce").expect("Lys-Nonce");
    let svc = headers.get("lys-service").expect("Lys-Service");
    assert_eq!(svc, LYS_SERVICE);

    let body_hash = hex::encode(Sha256::digest(&raw_enc));
    let sign_msg = format!("{svc}\n{ts}\n{nonce}\n{body_hash}");
    let mut mac = <HmacSha256 as Mac>::new_from_slice(SIGN_KEY).expect("hmac");
    mac.update(sign_msg.as_bytes());
    let expected_sig = hex::encode(mac.finalize().into_bytes());
    assert_eq!(
        headers.get("lys-sign").map(String::as_str),
        Some(expected_sig.as_str()),
        "Lys-Sign mismatch"
    );

    let cipher = Aes256Gcm::new_from_slice(&aes_key).unwrap();
    let pt = cipher
        .decrypt(Nonce::from_slice(&raw_enc[..12]), &raw_enc[12..])
        .expect("decrypt req");
    let req_json: serde_json::Value = serde_json::from_slice(&pt).expect("req json");

    let mut resp_iv = [0u8; 12];
    OsRng.fill_bytes(&mut resp_iv);
    let resp_ct = cipher
        .encrypt(Nonce::from_slice(&resp_iv), response_plain.as_bytes())
        .expect("encrypt resp");
    let mut resp_raw = Vec::with_capacity(12 + resp_ct.len());
    resp_raw.extend_from_slice(&resp_iv);
    resp_raw.extend_from_slice(&resp_ct);
    let env = serde_json::json!({
        "code": 0,
        "message": null,
        "data": B64.encode(resp_raw),
    })
    .to_string();
    (req_json, env)
}

async fn spawn_http_mock<F>(handler: F) -> String
where
    F: Fn(String, std::collections::HashMap<String, String>, String) -> (u16, &'static str, Vec<u8>)
        + Send
        + Sync
        + 'static,
{
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handler = std::sync::Arc::new(handler);

    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            let handler = handler.clone();
            tokio::spawn(async move {
                let mut raw = Vec::new();
                let mut buf = [0u8; 4096];
                let mut header_end = None;
                let mut content_len = 0usize;
                loop {
                    let n = socket.read(&mut buf).await.unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    raw.extend_from_slice(&buf[..n]);
                    if header_end.is_none()
                        && let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n")
                    {
                        header_end = Some(pos + 4);
                        let hdr_str = String::from_utf8_lossy(&raw[..pos]);
                        for line in hdr_str.lines().skip(1) {
                            if let Some((k, v)) = line.split_once(':')
                                && k.trim().eq_ignore_ascii_case("content-length")
                            {
                                content_len = v.trim().parse().unwrap_or(0);
                            }
                        }
                    }
                    if let Some(end) = header_end
                        && raw.len() >= end + content_len
                    {
                        break;
                    }
                }
                let Some(end) = header_end else { return };
                let hdr_str = String::from_utf8_lossy(&raw[..end - 4]).to_string();
                let mut lines = hdr_str.lines();
                let first_line = lines.next().unwrap_or("").to_string();
                let mut headers = std::collections::HashMap::new();
                for line in lines {
                    if let Some((k, v)) = line.split_once(':') {
                        headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
                    }
                }
                let body = String::from_utf8_lossy(&raw[end..end + content_len]).to_string();
                let (status, reason, resp_body) = handler(first_line, headers, body);
                let head = format!(
                    "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    resp_body.len()
                );
                let _ = socket.write_all(head.as_bytes()).await;
                let _ = socket.write_all(&resp_body).await;
            });
        }
    });

    format!("http://{addr}")
}

fn sample_elementa_spec(primary: &str, secondary: Option<&str>) -> GameManifestSpec {
    let mut spec = dolphin_game_manifest::builtin_game_manifests()
        .into_iter()
        .next()
        .expect("builtin manifests");
    spec.game_id = "silver_palace".to_string();
    spec.title = "Silver Palace".to_string();
    spec.provider = ManifestProviderKind::ElementaCdn;
    spec.global_app_id = "silver".to_string();
    spec.endpoint_url = primary.to_string();
    spec.secondary_endpoint_url = secondary.map(str::to_string);
    spec.extra_id = Some("Release:glb_release:official".to_string());
    spec
}

#[test]
fn lys_crypto_roundtrip_and_hmac_verification() {
    let server_secret = SecretKey::random(&mut OsRng);
    let server_pub_b64 = B64.encode(server_secret.public_key().to_public_key_der().unwrap().as_bytes());

    let signed = lys_encrypt_and_sign_with_key(&server_pub_b64, br#"{"appId":"silver"}"#)
        .expect("encrypt and sign");
    let mut hdrs = std::collections::HashMap::new();
    hdrs.insert("lys-client-pub".to_string(), signed.client_pub_b64.clone());
    hdrs.insert("lys-sign".to_string(), signed.sign_hex.clone());
    hdrs.insert("lys-timestamp".to_string(), signed.timestamp.clone());
    hdrs.insert("lys-nonce".to_string(), signed.nonce.clone());
    hdrs.insert("lys-service".to_string(), LYS_SERVICE.to_string());

    let (req_json, env_str) =
        server_decrypt_and_encrypt(&server_secret, &hdrs, &signed.body_b64, r#"{"ok":true}"#);
    assert_eq!(req_json["appId"], "silver");

    let env: serde_json::Value = serde_json::from_str(&env_str).unwrap();
    let dec = lys_decrypt_response_data(&signed.aes_key, env["data"].as_str().unwrap())
        .expect("decrypt resp");
    assert_eq!(dec, br#"{"ok":true}"#);
}

#[tokio::test]
async fn resolve_elementa_release_parses_file_list_preserves_percent_encoding_and_cdn_nodes() {
    let server_secret = SecretKey::random(&mut OsRng);
    let server_pub_b64 = B64.encode(server_secret.public_key().to_public_key_der().unwrap().as_bytes());

    let file_list_json = serde_json::json!({
        "version": "1.0.1.0",
        "files": [
            {
                "file_path": "Engine/CEF3/128.4.13+ge76af7e/af.pak",
                "size": 538998u64,
                "full_md5": "87df432f593db6dae10bad6ac458f25d",
                "url": "cli/app/base/Engine/CEF3/128.4.13%2Bge76af7e/af.pak"
            },
            {
                "file_path": "SilverPalaceClient.exe",
                "size": 318264u64,
                "full_md5": "6bf26cbab880d3866df21b74986d29c0",
                "url": "cli/app/base/SilverPalaceClient.exe"
            }
        ]
    })
    .to_string();
    let (mf_raw, mf_md5) = encrypt_manifest_envelope(&file_list_json);

    let mf_raw_clone = mf_raw.clone();
    let cdn_url = spawn_http_mock(move |req_line, _, _| {
        if req_line.contains("zip_manifest_61_encrypt.json") {
            (200, "OK", mf_raw_clone.clone())
        } else {
            (404, "Not Found", b"{}".to_vec())
        }
    })
    .await;

    let cdn1 = format!("{cdn_url}/");
    let cdn2 = "https://sppkgob.elementagames.com/".to_string();
    let cdn3 = "https://sppkgob.silverpalacegame.com/".to_string();
    let api_resp = serde_json::json!({
        "appId": "silver",
        "version": { "current": "1.0.1.0" },
        "fileListManifest": {
            "manifestFileMd5": mf_md5,
            "manifestFileUrl": "glb_release/files/zip_manifest_61_encrypt.json"
        },
        "mainPackageCdnNodes": [cdn1, cdn2, cdn3],
        "openCdnAuth": false,
        "cdnAuthMap": {}
    })
    .to_string();

    let api_url = spawn_http_mock(move |req_line, headers, body| {
        if req_line.starts_with("POST /api/v2/launch/getGameDataV7") {
            let (_, env) = server_decrypt_and_encrypt(&server_secret, &headers, &body, &api_resp);
            (200, "OK", env.into_bytes())
        } else {
            (404, "Not Found", b"{}".to_vec())
        }
    })
    .await;

    let http = reqwest::Client::new();
    let spec = sample_elementa_spec(&api_url, None);
    let rel = resolve_elementa_release_with_pub_key(&http, &spec, &server_pub_b64)
        .await
        .expect("resolve release");

    assert_eq!(rel.version, "1.0.1.0");
    assert_eq!(rel.total_size_bytes, 538_998 + 318_264);
    assert_eq!(rel.cdn_base_urls.len(), 3);
    assert_eq!(rel.files.len(), 2);
    assert_eq!(rel.files[0].dest, "Engine/CEF3/128.4.13+ge76af7e/af.pak");
    assert_eq!(
        rel.files[0].url_rel_path,
        "cli/app/base/Engine/CEF3/128.4.13%2Bge76af7e/af.pak"
    );
}

#[tokio::test]
async fn resolve_elementa_fails_over_from_primary_to_secondary_endpoint() {
    let server_secret = SecretKey::random(&mut OsRng);
    let server_pub_b64 = B64.encode(server_secret.public_key().to_public_key_der().unwrap().as_bytes());

    let primary = spawn_http_mock(|_, _, _| (503, "Service Unavailable", b"down".to_vec())).await;
    let secondary = spawn_http_mock(move |_, headers, body| {
        let plain = r#"{"version":{"current":"1.0.2.0"}}"#;
        let (_, env) = server_decrypt_and_encrypt(&server_secret, &headers, &body, plain);
        (200, "OK", env.into_bytes())
    })
    .await;

    let http = reqwest::Client::new();
    let spec = sample_elementa_spec(&primary, Some(&secondary));
    let ver = resolve_elementa_latest_version_with_pub_key(&http, &spec, &server_pub_b64)
        .await
        .expect("secondary failover");
    assert_eq!(ver, "1.0.2.0");
}

#[test]
fn decrypt_elementa_manifest_rejects_md5_mismatch() {
    let (raw, _) = encrypt_manifest_envelope(r#"{"version":"1.0.1.0","files":[]}"#);
    let err = decrypt_elementa_manifest_envelope(&raw, Some("00000000000000000000000000000000"))
        .expect_err("must reject md5 mismatch");
    assert!(matches!(err, BackendError::Network(_)));
}

#[tokio::test]
async fn resolve_elementa_rejects_when_all_cdn_nodes_require_auth() {
    let server_secret = SecretKey::random(&mut OsRng);
    let server_pub_b64 = B64.encode(server_secret.public_key().to_public_key_der().unwrap().as_bytes());

    let api_resp = serde_json::json!({
        "appId": "silver",
        "version": { "current": "1.0.1.0" },
        "fileListManifest": {
            "manifestFileMd5": "abc",
            "manifestFileUrl": "glb_release/files/zip_manifest_61_encrypt.json"
        },
        "mainPackageCdnNodes": ["https://sppkgprod.silverpalacegame.com/"],
        "openCdnAuth": true,
        "cdnAuthMap": {
            "https://sppkgprod.silverpalacegame.com": true
        }
    })
    .to_string();

    let api_url = spawn_http_mock(move |_, headers, body| {
        let (_, env) = server_decrypt_and_encrypt(&server_secret, &headers, &body, &api_resp);
        (200, "OK", env.into_bytes())
    })
    .await;

    let http = reqwest::Client::new();
    let spec = sample_elementa_spec(&api_url, None);
    let err = resolve_elementa_release_with_pub_key(&http, &spec, &server_pub_b64)
        .await
        .expect_err("must reject when all cdn nodes require auth");
    assert!(matches!(err, BackendError::Network(_)));
}

#[test]
fn detect_and_write_elementa_local_version_handles_bom_and_crlf() {
    let tmp = tempfile::tempdir().unwrap();
    assert_eq!(detect_elementa_local_version(tmp.path()), None);

    let ver_path = tmp.path().join("SilverPalace/Saved/Version/Version.txt");
    std::fs::create_dir_all(ver_path.parent().unwrap()).unwrap();
    std::fs::write(&ver_path, "\u{feff}1.0.1.0\r\n").unwrap();

    assert_eq!(
        detect_elementa_local_version(tmp.path()).as_deref(),
        Some("1.0.1.0")
    );
    assert_eq!(
        dolphin_game_cdn::detect_local_version(None, tmp.path()).as_deref(),
        Some("1.0.1.0")
    );

    write_elementa_local_version(tmp.path(), "1.0.1.0").expect("retain downloaded marker");
    assert_eq!(std::fs::read(&ver_path).unwrap(), "\u{feff}1.0.1.0\r\n".as_bytes());

    write_elementa_local_version(tmp.path(), "1.0.2.0").expect("write version");
    assert_eq!(std::fs::read(&ver_path).unwrap(), b"1.0.2.0");
    assert_eq!(
        detect_elementa_local_version(tmp.path()).as_deref(),
        Some("1.0.2.0")
    );
}

#[test]
fn elementa_install_preserves_cn_manifest_version_bytes() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("SilverPalace/Saved/Version/Version.txt");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, b"1.0.0.0").unwrap();
    write_elementa_local_version(tmp.path(), "1.0.0.0").unwrap();
    assert_eq!(std::fs::read(path).unwrap(), b"1.0.0.0");
}

#[tokio::test]
async fn resolve_elementa_rejects_empty_file_list() {
    let server_secret = SecretKey::random(&mut OsRng);
    let server_pub_b64 =
        B64.encode(server_secret.public_key().to_public_key_der().unwrap().as_bytes());

    let (mf_raw, mf_md5) = encrypt_manifest_envelope(r#"{"version":"1.0.1.0","files":[]}"#);
    let cdn_url = spawn_http_mock(move |_, _, _| (200, "OK", mf_raw.clone())).await;

    let api_resp = serde_json::json!({
        "appId": "silver",
        "version": { "current": "1.0.1.0" },
        "fileListManifest": {
            "manifestFileMd5": mf_md5,
            "manifestFileUrl": "glb_release/files/zip_manifest_61_encrypt.json"
        },
        "mainPackageCdnNodes": [format!("{cdn_url}/")],
        "openCdnAuth": false,
        "cdnAuthMap": {}
    })
    .to_string();

    let api_url = spawn_http_mock(move |_, headers, body| {
        let (_, env) = server_decrypt_and_encrypt(&server_secret, &headers, &body, &api_resp);
        (200, "OK", env.into_bytes())
    })
    .await;

    let http = reqwest::Client::new();
    let spec = sample_elementa_spec(&api_url, None);
    let err = resolve_elementa_release_with_pub_key(&http, &spec, &server_pub_b64)
        .await
        .expect_err("empty fileListManifest must fail");
    assert!(matches!(err, BackendError::Network(_)));
}

#[test]
fn parse_launcher_version_from_location_extracts_dotted_version() {
    assert_eq!(
        parse_launcher_version_from_location(
            "https://p7m2vn8h.elementagames.com/lch/9fd4/SilverPalace_1.2.8_2345.exe"
        )
        .as_deref(),
        Some("1.2.8.2345")
    );
    assert_eq!(parse_launcher_version_from_location("https://example.com/nope"), None);
}

#[tokio::test]
#[ignore = "requires live network access to Elementa CDN"]
async fn live_elementa_cdn_api_smoke_test() {
    let reg = dolphin_game_manifest::GameManifestRegistry::from_builtin();
    let spec = reg.get("silver_palace").expect("silver_palace spec");
    let http = reqwest::Client::new();

    let latest = dolphin_game_cdn::resolve_latest_version(&http, spec)
        .await
        .expect("live resolve_latest_version");
    println!("LIVE latest_version = {latest}");
    assert!(!latest.is_empty());

    let preflight = dolphin_game_cdn::resolve_preflight(&http, spec)
        .await
        .expect("live resolve_preflight");
    println!(
        "LIVE preflight: version={}, download={} bytes ({:.2} GiB), required_disk={} bytes",
        preflight.latest_version,
        preflight.download_size_bytes,
        preflight.download_size_bytes as f64 / (1024.0 * 1024.0 * 1024.0),
        preflight.required_disk_bytes
    );
    assert!(preflight.download_size_bytes > 40 * 1024 * 1024 * 1024);
    assert!(preflight.required_disk_bytes > preflight.download_size_bytes);

    let release = dolphin_game_cdn::resolve_release(&http, spec, &[])
        .await
        .expect("live resolve_release");
    match release {
        dolphin_game_cdn::UnifiedResolvedRelease::DirectFiles(df) => {
            println!(
                "LIVE release: version={}, files={}, cdn_nodes={:?}",
                df.version,
                df.files.len(),
                df.cdn_base_urls
            );
            assert!(df.files.len() >= 2000);
            assert!(!df.cdn_base_urls.is_empty());
        }
        other => panic!("expected DirectFiles, got {other:?}"),
    }
}

#[tokio::test]
async fn fetch_elementa_media_resolves_dynamic_main_thumbnail_via_http_range_zip() {
    use std::io::Write as _;

    // Build an in-memory template ZIP containing template/manifest.json with CJK hero URL.
    let manifest_json = serde_json::json!({
        "modules": {
            "mainThumbnail": [{
                "langs": {
                    "en_US": {
                        "cdn": "https://p7m2vn8h.elementagames.com/lch/0b50/OB启动器底图-2560X1440_EN.jpg"
                    }
                }
            }]
        }
    })
    .to_string();

    let mut zip_buf = std::io::Cursor::new(Vec::new());
    {
        let mut zw = zip::ZipWriter::new(&mut zip_buf);
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        zw.start_file("template_v2/manifest.json", opts)
            .expect("start_file");
        zw.write_all(manifest_json.as_bytes()).expect("write_all");
        zw.finish().expect("finish zip");
    }
    let zip_bytes = std::sync::Arc::new(zip_buf.into_inner());

    let server_secret = SecretKey::random(&mut OsRng);
    let server_pub_b64 = B64.encode(
        server_secret
            .public_key()
            .to_public_key_der()
            .expect("pub der")
            .as_bytes(),
    );

    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let base_url = format!("http://{addr}");
    let zip_url = format!("{base_url}/template_v2.zip");
    let zip_bytes_srv = std::sync::Arc::clone(&zip_bytes);

    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            let secret = server_secret.clone();
            let zip_bytes = std::sync::Arc::clone(&zip_bytes_srv);
            let zip_url = zip_url.clone();
            tokio::spawn(async move {
                let mut buf = vec![0u8; 16384];
                let Ok(n) = socket.read(&mut buf).await else {
                    return;
                };
                let req = String::from_utf8_lossy(&buf[..n]);
                let mut first = req.lines().next().unwrap_or_default().split_whitespace();
                let method = first.next().unwrap_or("GET");
                let path = first.next().unwrap_or("/");

                let mut headers = std::collections::HashMap::new();
                for line in req.lines().skip(1) {
                    if let Some((k, v)) = line.split_once(':') {
                        headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
                    }
                }

                if path == "/api/v2/template/getCurrentVersionV2" && method == "POST" {
                    let body = req.split("\r\n\r\n").nth(1).unwrap_or_default();
                    let resp_plain = serde_json::json!({
                        "templateVersion": "v20261216001",
                        "cdnPath": zip_url,
                    })
                    .to_string();
                    let (_, env_json) =
                        server_decrypt_and_encrypt(&secret, &headers, body, &resp_plain);
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{env_json}",
                        env_json.len()
                    );
                    let _ = socket.write_all(resp.as_bytes()).await;
                } else if path == "/template_v2.zip" && method == "HEAD" {
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nAccept-Ranges: bytes\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        zip_bytes.len()
                    );
                    let _ = socket.write_all(resp.as_bytes()).await;
                } else if path == "/template_v2.zip" && method == "GET" {
                    if let Some(range) = headers.get("range").and_then(|r| r.strip_prefix("bytes="))
                        && let Some((s, e)) = range.split_once('-')
                        && let (Ok(start), Ok(end)) = (s.parse::<usize>(), e.parse::<usize>())
                    {
                        let end = end.min(zip_bytes.len() - 1);
                        let slice = &zip_bytes[start..=end];
                        let header = format!(
                            "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {start}-{end}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            zip_bytes.len(),
                            slice.len()
                        );
                        let _ = socket.write_all(header.as_bytes()).await;
                        let _ = socket.write_all(slice).await;
                    } else {
                        let header = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            zip_bytes.len()
                        );
                        let _ = socket.write_all(header.as_bytes()).await;
                        let _ = socket.write_all(&zip_bytes).await;
                    }
                }
            });
        }
    });

    let spec = GameManifestSpec {
        game_id: "silver_palace".to_string(),
        title: "Silver Palace".to_string(),
        description: None,
        icon_url: None,
        provider: ManifestProviderKind::ElementaCdn,
        global_app_id: "silver".to_string(),
        launcher_id: None,
        endpoint_url: base_url,
        secondary_endpoint_url: None,
        media_endpoint_url: None,
        extra_id: Some("Release:glb_release:official".to_string()),
        executable_rel_path: "SilverPalace/Binaries/Win64/SilverPalaceClient-Win64-Shipping.exe"
            .to_string(),
        default_preset_id: "silver_palace".to_string(),
        minimal_components: Vec::new(),
        exclude_prefixes: Vec::new(),
        version_marker_file: None,
        latest_version: None,
        pack_index_urls: Vec::new(),
        media_image_url: None,
        overview: dolphin_domain::GameOverviewMetadata::default(),
    };

    let http = reqwest::Client::new();
    let media = fetch_elementa_media_with_pub_key(&http, &spec, &server_pub_b64)
        .await
        .expect("fetch_elementa_media");
    assert_eq!(
        media.image_url.as_deref(),
        Some("https://p7m2vn8h.elementagames.com/lch/0b50/OB%E5%90%AF%E5%8A%A8%E5%99%A8%E5%BA%95%E5%9B%BE-2560X1440_EN.jpg")
    );
}

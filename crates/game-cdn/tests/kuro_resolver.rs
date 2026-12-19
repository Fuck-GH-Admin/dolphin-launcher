use std::io::Write;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use dolphin_domain::BackendError;
use dolphin_game_cdn::kuro::{
    detect_kuro_local_version, fetch_kuro_latest_patch_date, fetch_kuro_media,
    resolve_kuro_latest_version, resolve_kuro_pack_only, resolve_kuro_preflight,
    resolve_kuro_release,
};
use dolphin_game_manifest::builtin_game_manifests;
use dolphin_storage::default_http_client;
use flate2::Compression;
use flate2::write::GzEncoder;
use tempfile::tempdir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

fn gzip_bytes(data: &[u8]) -> Vec<u8> {
    let mut enc = GzEncoder::new(Vec::new(), Compression::default());
    enc.write_all(data).unwrap();
    enc.finish().unwrap()
}

#[tokio::test]
async fn test_kuro_v2_cdn_priority_gzip_and_fallback() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base = format!("http://{addr}");

    let index_json = serde_json::to_vec(&serde_json::json!({
        "cdnList": [
            { "P": 100, "url": format!("{base}/cdn_backup/") },
            { "P": 7276, "url": format!("{base}/cdn_primary/") }
        ],
        "resourcePacks": {
            "common": {
                "version": "3.8.0",
                "indexFile": "resource/indexFile.json",
                "baseUrl": "game/3.8.0/zip/",
                "size": 123456
            }
        }
    }))
    .unwrap();
    let index_gz = Arc::new(gzip_bytes(&index_json));

    let resource_json = Arc::new(
        serde_json::to_vec(&serde_json::json!({
            "resource": [
                { "dest": "Wuthering Waves.exe", "md5": "abc123", "size": 1000 },
                { "dest": "Client/Binaries/Win64/Client-Win64-Shipping.exe", "md5": "def456", "size": 2000 }
            ]
        }))
        .unwrap(),
    );

    let srv = tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            let index_gz = Arc::clone(&index_gz);
            let resource_json = Arc::clone(&resource_json);
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let path = req
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .unwrap_or("/");
                if path == "/index.json" {
                    let hdr = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        index_gz.len()
                    );
                    let _ = sock.write_all(hdr.as_bytes()).await;
                    let _ = sock.write_all(&index_gz).await;
                } else if path == "/cdn_primary/resource/indexFile.json" {
                    let _ = sock
                        .write_all(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                        .await;
                } else if path == "/cdn_backup/resource/indexFile.json" {
                    let hdr = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        resource_json.len()
                    );
                    let _ = sock.write_all(hdr.as_bytes()).await;
                    let _ = sock.write_all(&resource_json).await;
                } else {
                    let _ = sock
                        .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                        .await;
                }
            });
        }
    });

    let mut spec = builtin_game_manifests()
        .into_iter()
        .find(|s| s.game_id == "wuwa")
        .unwrap();
    spec.endpoint_url = format!("{base}/index.json");

    let http = default_http_client();
    let pre = resolve_kuro_preflight(&http, &spec).await.unwrap();
    assert_eq!(pre.latest_version, "3.8.0");
    assert_eq!(pre.total_size_bytes, 123456);

    let rel = resolve_kuro_release(&http, &spec, &[]).await.unwrap();
    assert_eq!(rel.version, "3.8.0");
    assert_eq!(rel.cdn_base_urls[0], format!("{base}/cdn_primary"));
    assert_eq!(rel.cdn_base_urls[1], format!("{base}/cdn_backup"));
    assert_eq!(rel.files.len(), 2);
    assert_eq!(rel.total_size_bytes, 3000);
    assert_eq!(rel.files[0].url_rel_path, "game/3.8.0/zip/Wuthering Waves.exe");

    srv.abort();
}

#[tokio::test]
async fn test_kuro_v2_rejects_legacy_only_schema_and_empty_version() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base = format!("http://{addr}");

    let legacy_json = Arc::new(
        serde_json::to_vec(&serde_json::json!({
            "default": {
                "version": "4.9.0",
                "cdnList": [{ "P": 100, "url": format!("{base}/cdn/") }],
                "config": { "indexFile": "indexFile.json", "size": 100 }
            }
        }))
        .unwrap(),
    );
    let empty_ver_json = Arc::new(
        serde_json::to_vec(&serde_json::json!({
            "cdnList": [{ "P": 100, "url": format!("{base}/cdn/") }],
            "resourcePacks": {
                "default": {
                    "version": "",
                    "indexFile": "indexFile.json",
                    "baseUrl": "zip/",
                    "size": 100
                }
            }
        }))
        .unwrap(),
    );

    let srv = tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            let legacy_json = Arc::clone(&legacy_json);
            let empty_ver_json = Arc::clone(&empty_ver_json);
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let path = req
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .unwrap_or("/");
                let body = if path == "/legacy.json" {
                    &legacy_json
                } else {
                    &empty_ver_json
                };
                let hdr = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = sock.write_all(hdr.as_bytes()).await;
                let _ = sock.write_all(body).await;
            });
        }
    });

    let http = default_http_client();
    let mut spec = builtin_game_manifests()
        .into_iter()
        .find(|s| s.game_id == "pgr")
        .unwrap();
    spec.endpoint_url = format!("{base}/legacy.json");
    let err = resolve_kuro_latest_version(&http, &spec).await.unwrap_err();
    assert!(matches!(err, BackendError::Validation(_)));

    spec.endpoint_url = format!("{base}/empty_ver.json");
    let err = resolve_kuro_latest_version(&http, &spec).await.unwrap_err();
    assert!(matches!(err, BackendError::Validation(_)));

    srv.abort();
}

#[tokio::test]
async fn test_kuro_v2_rejects_path_traversal_dest() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base = format!("http://{addr}");

    let index_json = Arc::new(
        serde_json::to_vec(&serde_json::json!({
            "cdnList": [{ "P": 100, "url": format!("{base}/cdn/") }],
            "resourcePacks": {
                "common": {
                    "version": "3.8.0",
                    "indexFile": "indexFile.json",
                    "baseUrl": "game/3.8.0/zip/",
                    "size": 10
                }
            }
        }))
        .unwrap(),
    );
    let bad_res = Arc::new(
        serde_json::to_vec(&serde_json::json!({
            "resource": [{ "dest": "../../escape.exe", "md5": "000", "size": 10 }]
        }))
        .unwrap(),
    );

    let srv = tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            let index_json = Arc::clone(&index_json);
            let bad_res = Arc::clone(&bad_res);
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let path = req
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .unwrap_or("/");
                let body = if path == "/index.json" {
                    &index_json
                } else {
                    &bad_res
                };
                let hdr = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = sock.write_all(hdr.as_bytes()).await;
                let _ = sock.write_all(body).await;
            });
        }
    });

    let mut spec = builtin_game_manifests()
        .into_iter()
        .find(|s| s.game_id == "wuwa")
        .unwrap();
    spec.endpoint_url = format!("{base}/index.json");

    let err = resolve_kuro_release(&default_http_client(), &spec, &[])
        .await
        .unwrap_err();
    assert!(matches!(err, BackendError::Validation(_)));
    srv.abort();
}

#[tokio::test]
async fn test_kuro_v2_media_extracts_first_frame_and_local_version() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base = format!("http://{addr}");

    let launcher_idx = Arc::new(
        serde_json::to_vec(&serde_json::json!({
            "config": { "functionCode": { "background": "abcHASH" } }
        }))
        .unwrap(),
    );
    let bg_json = Arc::new(
        serde_json::to_vec(&serde_json::json!({
            "functionSwitch": 1,
            "backgroundFile": format!("{base}/bg.mp4"),
            "backgroundFileType": 2,
            "firstFrameImage": format!("{base}/bg.webp")
        }))
        .unwrap(),
    );

    let srv = tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            let launcher_idx = Arc::clone(&launcher_idx);
            let bg_json = Arc::clone(&bg_json);
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let path = req
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .unwrap_or("/");
                if path == "/launcher/game/50004_key/G153/official/index.json" {
                    let hdr = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        launcher_idx.len()
                    );
                    let _ = sock.write_all(hdr.as_bytes()).await;
                    let _ = sock.write_all(&launcher_idx).await;
                } else if path == "/launcher/game/50004_key/G153/official/background/abcHASH/en.json"
                {
                    let hdr = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        bg_json.len()
                    );
                    let _ = sock.write_all(hdr.as_bytes()).await;
                    let _ = sock.write_all(&bg_json).await;
                } else {
                    let _ = sock
                        .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                        .await;
                }
            });
        }
    });

    let mut spec = builtin_game_manifests()
        .into_iter()
        .find(|s| s.game_id == "wuwa")
        .unwrap();
    spec.media_endpoint_url = Some(format!(
        "{base}/launcher/game/50004_key/G153/official/index.json"
    ));
    spec.media_image_url = None;

    let media = fetch_kuro_media(&default_http_client(), &spec)
        .await
        .unwrap();
    assert_eq!(
        media.image_url.as_deref(),
        Some(format!("{base}/bg.webp").as_str())
    );

    spec.media_image_url = Some("https://cdn.example.com/override.webp".into());
    let dynamic_media = fetch_kuro_media(&default_http_client(), &spec)
        .await
        .unwrap();
    assert_eq!(
        dynamic_media.image_url.as_deref(),
        Some(format!("{base}/bg.webp").as_str())
    );

    spec.media_endpoint_url = None;
    let fallback_media = fetch_kuro_media(&default_http_client(), &spec)
        .await
        .unwrap();
    assert_eq!(
        fallback_media.image_url.as_deref(),
        Some("https://cdn.example.com/override.webp")
    );

    let tmp = tempdir().unwrap();
    std::fs::write(
        tmp.path().join(".dolphin-manifest.json"),
        r#"{"game_id":"wuwa","version":"3.8.0","selected_components":[],"managed_files":[]}"#,
    )
    .unwrap();
    assert_eq!(
        detect_kuro_local_version(tmp.path()).as_deref(),
        Some("3.8.0")
    );

    srv.abort();
}

#[tokio::test]
async fn test_kuro_v2_media_uses_background_file_when_type_is_static_image() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base = format!("http://{addr}");

    let launcher_idx = Arc::new(
        serde_json::to_vec(&serde_json::json!({
            "config": { "functionCode": { "background": "imgHASH" } }
        }))
        .unwrap(),
    );
    let bg_json = Arc::new(
        serde_json::to_vec(&serde_json::json!({
            "firstFrameImage": "",
            "backgroundFile": format!("{base}/static_bg.webp"),
            "backgroundFileType": 1
        }))
        .unwrap(),
    );

    let srv = tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            let launcher_idx = Arc::clone(&launcher_idx);
            let bg_json = Arc::clone(&bg_json);
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let path = req
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .unwrap_or("/");
                if path == "/launcher/game/50004_key/G153/official/index.json" {
                    let hdr = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        launcher_idx.len()
                    );
                    let _ = sock.write_all(hdr.as_bytes()).await;
                    let _ = sock.write_all(&launcher_idx).await;
                } else if path == "/launcher/game/50004_key/G153/official/background/imgHASH/en.json"
                {
                    let hdr = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        bg_json.len()
                    );
                    let _ = sock.write_all(hdr.as_bytes()).await;
                    let _ = sock.write_all(&bg_json).await;
                } else {
                    let _ = sock
                        .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                        .await;
                }
            });
        }
    });

    let mut spec = builtin_game_manifests()
        .into_iter()
        .find(|s| s.game_id == "wuwa")
        .unwrap();
    spec.media_endpoint_url = Some(format!(
        "{base}/launcher/game/50004_key/G153/official/index.json"
    ));
    spec.media_image_url = None;

    let media = fetch_kuro_media(&default_http_client(), &spec)
        .await
        .unwrap();
    assert_eq!(
        media.image_url.as_deref(),
        Some(format!("{base}/static_bg.webp").as_str())
    );

    srv.abort();
}

#[tokio::test]
async fn test_kuro_v2_multipack_combines_and_deduplicates_quality_packs() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base = format!("http://{addr}");

    let v2_index = Arc::new(
        serde_json::to_vec(&serde_json::json!({
            "cdnList": [{ "P": 7276, "url": format!("{base}/cdn/") }],
            "resourcePacks": {
                "common": {
                    "version": "3.8.0",
                    "indexFile": "common/indexFile.json",
                    "baseUrl": "zip_common/",
                    "size": 1000
                },
                "hd": {
                    "version": "3.8.0",
                    "indexFile": "hd/indexFile.json",
                    "baseUrl": "zip_hd/",
                    "size": 2500
                },
                "uhd": {
                    "version": "3.8.0",
                    "indexFile": "uhd/indexFile.json",
                    "baseUrl": "zip_uhd/",
                    "size": 4500
                }
            }
        }))
        .unwrap(),
    );
    let common_json = Arc::new(
        serde_json::to_vec(&serde_json::json!({
            "resource": [
                { "dest": "Client/Binaries/Win64/Wuthering Waves.exe", "md5": "c1", "size": 1000 }
            ]
        }))
        .unwrap(),
    );
    let hd_json = Arc::new(
        serde_json::to_vec(&serde_json::json!({
            "resource": [
                { "dest": "Client/Content/Paks/pakchunk_shared.pak", "md5": "hd_shared", "size": 2000 },
                { "dest": "Client/Content/Paks/pakchunk_hd.pak", "md5": "hd_only", "size": 500 }
            ]
        }))
        .unwrap(),
    );
    let uhd_json = Arc::new(
        serde_json::to_vec(&serde_json::json!({
            "resource": [
                { "dest": "Client/Content/Paks/pakchunk_shared.pak", "md5": "uhd_shared", "size": 3000 },
                { "dest": "Client/Content/Paks/pakchunk_uhd.pak", "md5": "uhd_only", "size": 1500 }
            ]
        }))
        .unwrap(),
    );

    let srv = tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            let v2_index = Arc::clone(&v2_index);
            let common_json = Arc::clone(&common_json);
            let hd_json = Arc::clone(&hd_json);
            let uhd_json = Arc::clone(&uhd_json);
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let path = req
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .unwrap_or("/");
                let body: &[u8] = if path == "/index.json" {
                    &v2_index
                } else if path == "/cdn/common/indexFile.json" {
                    &common_json
                } else if path == "/cdn/hd/indexFile.json" {
                    &hd_json
                } else if path == "/cdn/uhd/indexFile.json" {
                    &uhd_json
                } else {
                    b""
                };
                let resp = if body.is_empty() {
                    "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        .to_string()
                } else {
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    )
                };
                let _ = stream.write_all(resp.as_bytes()).await;
                let _ = stream.write_all(body).await;
            });
        }
    });

    let mut spec = builtin_game_manifests()
        .into_iter()
        .find(|s| s.game_id == "wuwa")
        .unwrap();
    spec.endpoint_url = format!("{base}/index.json");

    let http = default_http_client();
    let preflight = resolve_kuro_preflight(&http, &spec).await.unwrap();
    assert_eq!(preflight.latest_version, "3.8.0");
    assert_eq!(preflight.total_size_bytes, 1000);
    assert_eq!(
        preflight
            .optional_packages
            .iter()
            .map(|p| p.id.as_str())
            .collect::<Vec<_>>(),
        vec!["hd", "uhd"]
    );

    let release = resolve_kuro_release(&http, &spec, &["hd".to_string(), "uhd".to_string()])
        .await
        .unwrap();
    // common (1000) + hd_only (500) + uhd_shared (3000, replacing hd_shared 2000) + uhd_only (1500) = 6000
    assert_eq!(release.files.len(), 4);
    assert_eq!(release.total_size_bytes, 6000);
    let shared = release
        .files
        .iter()
        .find(|f| f.dest == "Client/Content/Paks/pakchunk_shared.pak")
        .unwrap();
    assert_eq!(shared.md5, "uhd_shared");
    assert_eq!(shared.size, 3000);
    assert_eq!(
        shared.url_rel_path,
        "zip_uhd/Client/Content/Paks/pakchunk_shared.pak"
    );
    srv.abort();
}

#[tokio::test]
async fn test_kuro_v2_preflight_retries_transient_500_and_sends_no_cache_headers() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base = format!("http://{addr}");

    let index_json = Arc::new(
        serde_json::to_vec(&serde_json::json!({
            "cdnList": [{ "P": 100, "url": format!("{base}/cdn/") }],
            "resourcePacks": {
                "common": {
                    "version": "3.9.0",
                    "indexFile": "resource/indexFile.json",
                    "baseUrl": "game/3.9.0/zip/",
                    "size": 99999
                }
            }
        }))
        .unwrap(),
    );
    let attempts = Arc::new(AtomicUsize::new(0));
    let captured_req = Arc::new(Mutex::new(String::new()));

    let srv = tokio::spawn({
        let attempts = Arc::clone(&attempts);
        let captured_req = Arc::clone(&captured_req);
        async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let index_json = Arc::clone(&index_json);
                let attempts = Arc::clone(&attempts);
                let captured_req = Arc::clone(&captured_req);
                tokio::spawn(async move {
                    let mut buf = [0u8; 4096];
                    let n = sock.read(&mut buf).await.unwrap_or(0);
                    *captured_req.lock().unwrap() =
                        String::from_utf8_lossy(&buf[..n]).to_ascii_lowercase();
                    let attempt = attempts.fetch_add(1, Ordering::SeqCst);
                    if attempt == 0 {
                        let _ = sock
                            .write_all(
                                b"HTTP/1.1 500 Internal Server Error\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                            )
                            .await;
                    } else {
                        let hdr = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            index_json.len()
                        );
                        let _ = sock.write_all(hdr.as_bytes()).await;
                        let _ = sock.write_all(&index_json).await;
                    }
                });
            }
        }
    });

    let mut spec = builtin_game_manifests()
        .into_iter()
        .find(|s| s.game_id == "wuwa")
        .unwrap();
    spec.endpoint_url = format!("{base}/index.json");

    let http = default_http_client();
    let pre = resolve_kuro_preflight(&http, &spec).await.unwrap();
    assert_eq!(pre.latest_version, "3.9.0");
    assert_eq!(pre.total_size_bytes, 99999);
    assert!(attempts.load(Ordering::SeqCst) >= 2);

    let raw = captured_req.lock().unwrap().clone();
    assert!(
        raw.contains("cache-control: no-cache, no-store, max-age=0"),
        "expected no-cache Cache-Control header, got: {raw}"
    );
    assert!(
        raw.contains("pragma: no-cache"),
        "expected Pragma: no-cache header, got: {raw}"
    );

    srv.abort();
}

#[tokio::test]
async fn test_kuro_v2_single_pack_normalizes_leading_slash_and_rejects_optional_pack() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base = format!("http://{addr}");

    let v2_index = Arc::new(
        serde_json::to_vec(&serde_json::json!({
            "cdnList": [
                { "P": 100, "url": format!("{base}/cdn_backup/") },
                { "P": 2177, "url": format!("{base}/cdn_primary/") }
            ],
            "resourcePacks": {
                "default": {
                    "version": "7.0.0",
                    "indexFile": "/launcher/game/G143/50004/7.0.0/hash_index/default/indexFile.json",
                    "baseUrl": "launcher/game/G143/50004/7.0.0/hash_zip/zip/",
                    "size": 73039152231u64
                }
            },
            "config": {}
        }))
        .unwrap(),
    );
    let pgr_res = Arc::new(
        serde_json::to_vec(&serde_json::json!({
            "resource": [
                { "dest": "/PGR.exe", "md5": "pgr700", "size": 465336 }
            ]
        }))
        .unwrap(),
    );

    let srv = tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            let v2_index = Arc::clone(&v2_index);
            let pgr_res = Arc::clone(&pgr_res);
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let first_line = req.lines().next().unwrap_or("");
                let mut parts = first_line.split_whitespace();
                let method = parts.next().unwrap_or("");
                let path = parts.next().unwrap_or("/");
                if path == "/v2/G143/en/index.json" {
                    let body = if method == "HEAD" {
                        &[][..]
                    } else {
                        v2_index.as_slice()
                    };
                    let hdr = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nLast-Modified: Thu, 17 Dec 2026 00:00:03 GMT\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        v2_index.len()
                    );
                    let _ = sock.write_all(hdr.as_bytes()).await;
                    let _ = sock.write_all(body).await;
                } else if path == "/cdn_primary/launcher/game/G143/50004/7.0.0/hash_index/default/indexFile.json" {
                    let _ = sock
                        .write_all(b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                        .await;
                } else if path == "/cdn_backup/launcher/game/G143/50004/7.0.0/hash_index/default/indexFile.json" {
                    let hdr = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        pgr_res.len()
                    );
                    let _ = sock.write_all(hdr.as_bytes()).await;
                    let _ = sock.write_all(&pgr_res).await;
                } else {
                    let _ = sock
                        .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                        .await;
                }
            });
        }
    });

    let mut spec = builtin_game_manifests()
        .into_iter()
        .find(|s| s.game_id == "pgr")
        .unwrap();
    spec.endpoint_url = format!("{base}/v2/G143/en/index.json");
    spec.media_endpoint_url = Some(format!("{base}/v2/G143/en/index.json"));
    spec.media_image_url = Some("https://fallback.example/pgr.jpg".to_string());

    let http = default_http_client();
    let ver = resolve_kuro_latest_version(&http, &spec).await.unwrap();
    assert_eq!(ver, "7.0.0");

    let pre = resolve_kuro_preflight(&http, &spec).await.unwrap();
    assert_eq!(pre.latest_version, "7.0.0");
    assert_eq!(pre.total_size_bytes, 73039152231);
    assert!(pre.optional_packages.is_empty());

    let rel = resolve_kuro_release(&http, &spec, &[]).await.unwrap();
    assert_eq!(rel.version, "7.0.0");
    assert_eq!(rel.cdn_base_urls[0], format!("{base}/cdn_primary"));
    assert_eq!(rel.cdn_base_urls[1], format!("{base}/cdn_backup"));
    assert_eq!(rel.files.len(), 1);
    assert_eq!(rel.files[0].dest, "PGR.exe");
    assert_eq!(
        rel.files[0].url_rel_path,
        "launcher/game/G143/50004/7.0.0/hash_zip/zip/PGR.exe",
        "must use pack.baseUrl hash instead of deriving from indexFile hash"
    );

    let err_pack = resolve_kuro_pack_only(&http, &spec, "hd").await.unwrap_err();
    assert!(matches!(err_pack, BackendError::Validation(_)));

    let media = fetch_kuro_media(&http, &spec).await.unwrap();
    assert_eq!(
        media.image_url.as_deref(),
        Some("https://fallback.example/pgr.jpg")
    );

    let patch_date = fetch_kuro_latest_patch_date(&http, &spec).await;
    assert_eq!(patch_date.as_deref(), Some("2026-12-17"));

    srv.abort();
}

#[tokio::test]
async fn test_kuro_v2_pure_dynamic_multipack_resolves_pack_only_and_errors() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base = format!("http://{addr}");

    let v2_index = Arc::new(
        serde_json::to_vec(&serde_json::json!({
            "cdnList": [
                { "P": 100, "url": format!("{base}/cdn_backup/") },
                { "P": 7276, "url": format!("{base}/cdn_primary/") }
            ],
            "resourcePacks": {
                "common": {
                    "version": "4.0.0",
                    "indexFile": "launcher/game/G153/50004/4.0.0/idx_common/common/indexFile.json",
                    "baseUrl": "launcher/game/G153/50004/4.0.0/zip_common/zip/",
                    "size": 42000
                },
                "sd": {
                    "version": "4.0.0",
                    "indexFile": "launcher/game/G153/50004/4.0.0/idx_sd/sd/indexFile.json",
                    "baseUrl": "launcher/game/G153/50004/4.0.0/zip_sd/zip/",
                    "size": 21000
                },
                "hd": {
                    "version": "4.0.0",
                    "indexFile": "launcher/game/G153/50004/4.0.0/idx_hd/hd/indexFile.json",
                    "baseUrl": "launcher/game/G153/50004/4.0.0/zip_hd/zip/",
                    "size": 45000
                },
                "uhd": {
                    "version": "4.0.0",
                    "indexFile": "launcher/game/G153/50004/4.0.0/idx_uhd/uhd/indexFile.json",
                    "baseUrl": "launcher/game/G153/50004/4.0.0/zip_uhd/zip/",
                    "size": 66000
                }
            }
        }))
        .unwrap(),
    );
    let common_res = Arc::new(
        serde_json::to_vec(&serde_json::json!({
            "resource": [
                { "dest": "Client/Common.pak", "md5": "c400", "size": 1000 }
            ]
        }))
        .unwrap(),
    );
    let hd_res = Arc::new(
        serde_json::to_vec(&serde_json::json!({
            "resource": [
                { "dest": "Client/HD.pak", "md5": "hd400", "size": 2500 }
            ]
        }))
        .unwrap(),
    );

    let srv = tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            let v2_index = Arc::clone(&v2_index);
            let common_res = Arc::clone(&common_res);
            let hd_res = Arc::clone(&hd_res);
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let first_line = req.lines().next().unwrap_or("");
                let mut parts = first_line.split_whitespace();
                let method = parts.next().unwrap_or("");
                let path = parts.next().unwrap_or("/");
                if path == "/v2/G153/official/index.json" {
                    let body = if method == "HEAD" {
                        &[][..]
                    } else {
                        v2_index.as_slice()
                    };
                    let hdr = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nLast-Modified: Sat, 19 Dec 2026 04:00:00 GMT\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        v2_index.len()
                    );
                    let _ = sock.write_all(hdr.as_bytes()).await;
                    let _ = sock.write_all(body).await;
                } else if path == "/cdn_primary/launcher/game/G153/50004/4.0.0/idx_common/common/indexFile.json" {
                    let hdr = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        common_res.len()
                    );
                    let _ = sock.write_all(hdr.as_bytes()).await;
                    let _ = sock.write_all(&common_res).await;
                } else if path == "/cdn_primary/launcher/game/G153/50004/4.0.0/idx_hd/hd/indexFile.json" {
                    let hdr = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        hd_res.len()
                    );
                    let _ = sock.write_all(hdr.as_bytes()).await;
                    let _ = sock.write_all(&hd_res).await;
                } else {
                    let _ = sock
                        .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                        .await;
                }
            });
        }
    });

    let mut spec = builtin_game_manifests()
        .into_iter()
        .find(|s| s.game_id == "wuwa")
        .unwrap();
    spec.endpoint_url = format!("{base}/v2/G153/official/index.json");

    let http = default_http_client();
    let ver = resolve_kuro_latest_version(&http, &spec).await.unwrap();
    assert_eq!(ver, "4.0.0");

    let pre = resolve_kuro_preflight(&http, &spec).await.unwrap();
    assert_eq!(pre.latest_version, "4.0.0");
    assert_eq!(pre.total_size_bytes, 42000);
    assert_eq!(
        pre.optional_packages
            .iter()
            .map(|p| p.id.as_str())
            .collect::<Vec<_>>(),
        vec!["sd", "hd", "uhd"]
    );

    let rel = resolve_kuro_release(&http, &spec, &["hd".to_string()])
        .await
        .unwrap();
    assert_eq!(rel.version, "4.0.0");
    assert_eq!(rel.cdn_base_urls[0], format!("{base}/cdn_primary"));
    assert_eq!(rel.files.len(), 2);
    assert_eq!(
        rel.files[0].url_rel_path,
        "launcher/game/G153/50004/4.0.0/zip_common/zip/Client/Common.pak"
    );
    assert_eq!(
        rel.files[1].url_rel_path,
        "launcher/game/G153/50004/4.0.0/zip_hd/zip/Client/HD.pak"
    );

    let hd_only = resolve_kuro_pack_only(&http, &spec, "hd").await.unwrap();
    assert_eq!(hd_only.version, "4.0.0");
    assert_eq!(
        hd_only.resources_base_path,
        "launcher/game/G153/50004/4.0.0/zip_hd/zip"
    );
    assert_eq!(hd_only.files.len(), 1);
    assert_eq!(hd_only.files[0].dest, "Client/HD.pak");

    let unknown_err = resolve_kuro_pack_only(&http, &spec, "unknown")
        .await
        .unwrap_err();
    assert!(matches!(unknown_err, BackendError::NotFound(_)));

    let patch_date = fetch_kuro_latest_patch_date(&http, &spec).await;
    assert_eq!(patch_date.as_deref(), Some("2026-12-19"));

    srv.abort();
}

#[tokio::test]
#[ignore = "requires live network access to Kuro unified launcher v2 CDN"]
async fn live_kuro_v2_cdn_api_smoke_test() {
    let http = default_http_client();
    let specs = builtin_game_manifests();

    let pgr = specs.iter().find(|s| s.game_id == "pgr").unwrap();
    let pgr_ver = resolve_kuro_latest_version(&http, pgr).await.unwrap();
    assert!(!pgr_ver.trim().is_empty());
    let pgr_pre = resolve_kuro_preflight(&http, pgr).await.unwrap();
    assert_eq!(pgr_pre.latest_version, pgr_ver);
    assert!(pgr_pre.total_size_bytes > 0);
    assert!(pgr_pre.optional_packages.is_empty());
    assert!(fetch_kuro_latest_patch_date(&http, pgr).await.is_some());
    let pgr_media = fetch_kuro_media(&http, pgr).await.unwrap();
    assert!(
        pgr_media
            .image_url
            .as_deref()
            .is_some_and(|u| u.starts_with("https://"))
    );

    let wuwa = specs.iter().find(|s| s.game_id == "wuwa").unwrap();
    let wuwa_ver = resolve_kuro_latest_version(&http, wuwa).await.unwrap();
    assert!(!wuwa_ver.trim().is_empty());
    let wuwa_pre = resolve_kuro_preflight(&http, wuwa).await.unwrap();
    assert_eq!(wuwa_pre.latest_version, wuwa_ver);
    assert!(wuwa_pre.total_size_bytes > 0);
    assert_eq!(
        wuwa_pre
            .optional_packages
            .iter()
            .map(|p| p.id.as_str())
            .collect::<Vec<_>>(),
        vec!["sd", "hd", "uhd"]
    );
    assert!(wuwa_pre.optional_packages.iter().all(|p| p.download_size_bytes > 0));
    assert!(fetch_kuro_latest_patch_date(&http, wuwa).await.is_some());
    let wuwa_media = fetch_kuro_media(&http, wuwa).await.unwrap();
    assert!(
        wuwa_media
            .image_url
            .as_deref()
            .is_some_and(|u| u.starts_with("https://"))
    );
    let wuwa_hd_only = resolve_kuro_pack_only(&http, wuwa, "hd").await.unwrap();
    assert_eq!(wuwa_hd_only.version, wuwa_ver);
    assert!(!wuwa_hd_only.files.is_empty());
}

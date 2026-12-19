use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use dolphin_domain::{GameManifestSpec, GameOverviewMetadata, ManifestProviderKind};
use dolphin_game_cdn::{
    resolve_latest_version, resolve_media, resolve_pack_only, resolve_preflight, resolve_release,
    UnifiedResolvedRelease,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

async fn spawn_mock_sunborn_server(
    get_routes: HashMap<String, String>,
    head_sizes: HashMap<String, u64>,
) -> (String, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("local_addr");
    let get_routes = Arc::new(get_routes);
    let head_sizes = Arc::new(head_sizes);
    let head_hits = Arc::new(AtomicUsize::new(0));
    let head_hits_srv = Arc::clone(&head_hits);

    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            let get_routes = Arc::clone(&get_routes);
            let head_sizes = Arc::clone(&head_sizes);
            let head_hits = Arc::clone(&head_hits_srv);
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let Ok(n) = socket.read(&mut buf).await else {
                    return;
                };
                let req = String::from_utf8_lossy(&buf[..n]);
                let mut parts = req.lines().next().unwrap_or_default().split_whitespace();
                let method = parts.next().unwrap_or("GET");
                let path = parts.next().unwrap_or("/");

                let response = if method == "HEAD" {
                    head_hits.fetch_add(1, Ordering::Relaxed);
                    if let Some(&len) = head_sizes.get(path) {
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/zip\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n"
                        )
                    } else {
                        "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                            .to_string()
                    }
                } else if let Some(body) = get_routes.get(path) {
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    )
                } else {
                    let body = format!(r#"{{"missing":"{path}"}}"#);
                    format!(
                        "HTTP/1.1 404 Not Found\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    )
                };
                let _ = socket.write_all(response.as_bytes()).await;
            });
        }
    });

    (format!("http://{addr}"), head_hits)
}

fn sample_gfl2_spec(base_url: &str) -> GameManifestSpec {
    GameManifestSpec {
        game_id: "gfl2".to_string(),
        title: "Girls' Frontline 2: Exilium".to_string(),
        description: None,
        icon_url: Some("game_icons/gfl2.png".to_string()),
        provider: ManifestProviderKind::SunbornCdn,
        global_app_id: "gfl2_us".to_string(),
        launcher_id: None,
        endpoint_url: format!("{base_url}/flexible_config"),
        secondary_endpoint_url: Some(format!("{base_url}/check_update")),
        media_endpoint_url: None,
        extra_id: None,
        executable_rel_path: "GF2_Exilium.exe".to_string(),
        default_preset_id: "gfl2".to_string(),
        minimal_components: Vec::new(),
        exclude_prefixes: Vec::new(),
        version_marker_file: None,
        latest_version: Some("3.0.5400".to_string()),
        pack_index_urls: Vec::new(),
        media_image_url: Some("https://cdn.example/fallback-hero.png".to_string()),
        overview: GameOverviewMetadata::default(),
    }
}

#[tokio::test]
async fn sunborn_preflight_release_version_and_media_resolve_cleanly() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = listener.local_addr().expect("addr").port();
    drop(listener);
    let _ = port;

    let mut head_sizes = HashMap::new();
    head_sizes.insert(
        "/prod/package/PCClient/3.0.5400/GF2_Exilium_Origin.zip".to_string(),
        345_318_031,
    );

    let (base_url, head_hits) = {
        // First spin up server with placeholder, then use a dedicated server that knows its own URL.
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("local_addr");
        let base_url = format!("http://{addr}");
        let nexon_plug = serde_json::json!({
            "nexon_plug_version": "1.0.3",
            "game_client_version": "3.0.5400",
            "game_download_addr": format!("{base_url}/prod/package/PCClient/"),
            "head_pic": {
                "pic_url": "https://cdn.example/dynamic-hero.png",
                "jump_url": ""
            }
        })
        .to_string();
        let flexible_body = serde_json::json!({
            "code": 0,
            "msg": "OK",
            "data": {
                "flexible_config": {
                    "nexon_plug": nexon_plug
                }
            }
        })
        .to_string();
        let check_body = serde_json::json!({
            "code": 0,
            "msg": "OK",
            "data": {
                "max_game_client_version": "3.0.5400",
                "max_ab_resource_version": "3.0.5400.15706.30356"
            }
        })
        .to_string();

        let mut routes = HashMap::new();
        routes.insert("/flexible_config".to_string(), flexible_body);
        routes.insert("/check_update".to_string(), check_body);
        let routes = Arc::new(routes);
        let head_sizes = Arc::new(head_sizes);
        let head_hits = Arc::new(AtomicUsize::new(0));
        let head_hits_srv = Arc::clone(&head_hits);

        tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    break;
                };
                let routes = Arc::clone(&routes);
                let head_sizes = Arc::clone(&head_sizes);
                let head_hits = Arc::clone(&head_hits_srv);
                tokio::spawn(async move {
                    let mut buf = [0u8; 4096];
                    let Ok(n) = socket.read(&mut buf).await else {
                        return;
                    };
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let mut parts = req.lines().next().unwrap_or_default().split_whitespace();
                    let method = parts.next().unwrap_or("GET");
                    let path = parts.next().unwrap_or("/");
                    let response = if method == "HEAD" {
                        head_hits.fetch_add(1, Ordering::Relaxed);
                        if let Some(&len) = head_sizes.get(path) {
                            format!(
                                "HTTP/1.1 200 OK\r\nContent-Type: application/zip\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n"
                            )
                        } else {
                            "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                                .to_string()
                        }
                    } else if let Some(body) = routes.get(path) {
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        )
                    } else {
                        "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                            .to_string()
                    };
                    let _ = socket.write_all(response.as_bytes()).await;
                });
            }
        });

        (base_url, head_hits)
    };

    let http = reqwest::Client::new();
    let spec = sample_gfl2_spec(&base_url);

    // Lightweight check_update must not hit HEAD.
    let latest = resolve_latest_version(&http, &spec).await.expect("latest");
    assert_eq!(latest, "3.0.5400");
    assert_eq!(head_hits.load(Ordering::Relaxed), 0);

    let preflight = resolve_preflight(&http, &spec).await.expect("preflight");
    assert_eq!(preflight.latest_version, "3.0.5400");
    assert_eq!(preflight.download_size_bytes, 345_318_031);
    assert_eq!(preflight.required_disk_bytes, 345_318_031 * 3);
    assert!(preflight.optional_packages.is_empty());

    let release = resolve_release(&http, &spec, &[]).await.expect("release");
    match release {
        UnifiedResolvedRelease::SplitZip(sz) => {
            assert_eq!(sz.version, "3.0.5400");
            assert_eq!(sz.parts.len(), 1);
            assert_eq!(sz.parts[0].filename, "GF2_Exilium_Origin.zip");
            assert_eq!(sz.parts[0].size, 345_318_031);
            assert!(sz.parts[0].md5.is_empty());
            assert!(sz.parts[0]
                .url
                .ends_with("/prod/package/PCClient/3.0.5400/GF2_Exilium_Origin.zip"));
        }
        other => panic!("expected SplitZip, got {other:?}"),
    }

    let media = resolve_media(&http, &spec).await.expect("media");
    assert_eq!(
        media.image_url.as_deref(),
        Some("https://cdn.example/dynamic-hero.png")
    );
    assert_eq!(media.icon_url.as_deref(), Some("game_icons/gfl2.png"));

    resolve_pack_only(&http, &spec, "en")
        .await
        .expect_err("SunbornCdn must reject resolve_pack_only");
}

#[tokio::test]
async fn sunborn_handles_malformed_nexon_plug_and_empty_head_pic_fallback() {
    let mut routes = HashMap::new();
    routes.insert(
        "/flexible_config".to_string(),
        serde_json::json!({
            "code": 0,
            "msg": "OK",
            "data": {
                "flexible_config": {
                    "nexon_plug": "{not-valid-json"
                }
            }
        })
        .to_string(),
    );
    let (base_url, _) = spawn_mock_sunborn_server(routes, HashMap::new()).await;
    let http = reqwest::Client::new();
    let spec = sample_gfl2_spec(&base_url);

    let err = resolve_preflight(&http, &spec)
        .await
        .expect_err("invalid nexon_plug must fail");
    assert!(
        err.to_string().contains("nexon_plug"),
        "unexpected error: {err}"
    );

    // Media must gracefully fall back to spec.media_image_url on broken config.
    let media = resolve_media(&http, &spec).await.expect("media fallback");
    assert_eq!(
        media.image_url.as_deref(),
        Some("https://cdn.example/fallback-hero.png")
    );
}

#[tokio::test]
#[ignore = "requires live network access to Sunborn CDN"]
async fn live_sunborn_cdn_api_smoke_test() {
    let http = dolphin_storage::default_http_client();
    let specs = dolphin_game_manifest::builtin_game_manifests();
    let spec = specs.iter().find(|s| s.game_id == "gfl2").unwrap();

    let ver = dolphin_game_cdn::sunborn::resolve_sunborn_latest_version(&http, spec)
        .await
        .expect("gfl2 latest_version failed");
    assert!(!ver.trim().is_empty());

    let pre = dolphin_game_cdn::sunborn::resolve_sunborn_preflight(&http, spec)
        .await
        .expect("gfl2 preflight failed");
    assert_eq!(pre.latest_version, ver);

    let media = dolphin_game_cdn::sunborn::fetch_sunborn_media(&http, spec)
        .await
        .expect("gfl2 media failed");
    if let Some(url) = media.image_url.as_deref() {
        assert!(
            url.starts_with("https://"),
            "gfl2 media image_url must be https: {url}"
        );
    }
}

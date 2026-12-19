use std::collections::HashMap;
use std::sync::Arc;

use dolphin_domain::{GameManifestSpec, GameOverviewMetadata, ManifestProviderKind};
use dolphin_game_cdn::yostar::{build_yostar_auth_header, percent_encode_url_path, YOSTAR_USER_AGENT};
use dolphin_game_cdn::{
    resolve_latest_version, resolve_media, resolve_preflight, resolve_release,
    UnifiedResolvedRelease,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

async fn spawn_mock_yostar_server(routes: HashMap<String, String>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("local_addr");
    let routes = Arc::new(routes);

    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            let routes = Arc::clone(&routes);
            tokio::spawn(async move {
                let mut buf = [0u8; 8192];
                let Ok(n) = socket.read(&mut buf).await else {
                    return;
                };
                let req = String::from_utf8_lossy(&buf[..n]);
                let first_line = req.lines().next().unwrap_or_default();
                let path = first_line.split_whitespace().nth(1).unwrap_or("/");
                let has_ua = req.to_ascii_lowercase().contains("user-agent: yostarlauncher/1.8.1");
                let has_auth = req.to_ascii_lowercase().contains("authorization: {\"head\":");

                let (status, body) = if !has_ua {
                    ("403 Forbidden", r#"{"error":"missing ua"}"#.to_string())
                } else if path.starts_with("/api/") && !has_auth {
                    ("401 Unauthorized", r#"{"error":"missing auth"}"#.to_string())
                } else if let Some(resp) = routes.get(path) {
                    ("200 OK", resp.clone())
                } else {
                    ("404 Not Found", format!(r#"{{"missing":"{path}"}}"#))
                };

                let response = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = socket.write_all(response.as_bytes()).await;
            });
        }
    });

    format!("http://{addr}")
}

fn sample_arknights_spec(base_url: &str) -> GameManifestSpec {
    GameManifestSpec {
        game_id: "arknights".to_string(),
        title: "Arknights".to_string(),
        description: None,
        icon_url: None,
        provider: ManifestProviderKind::YostarCdn,
        global_app_id: "Arknights_EN".to_string(),
        launcher_id: None,
        endpoint_url: base_url.to_string(),
        secondary_endpoint_url: None,
        media_endpoint_url: None,
        extra_id: None,
        executable_rel_path: "Arknights.exe".to_string(),
        default_preset_id: "arknights".to_string(),
        minimal_components: Vec::new(),
        exclude_prefixes: Vec::new(),
        version_marker_file: None,
        latest_version: None,
        pack_index_urls: Vec::new(),
        media_image_url: Some("https://cdn.example/arknights-hero.jpg".to_string()),
        overview: GameOverviewMetadata::default(),
    }
}

#[test]
fn yostar_auth_header_and_url_encoding_match_protocol() {
    let header = build_yostar_auth_header("Arknights_EN", 1_700_000_000);
    assert!(header.contains(r#""head":{"game_tag":"Arknights_EN","time":1700000000,"version":"1.8.1"}"#));
    assert!(header.contains(r#""sign":""#));

    assert_eq!(
        percent_encode_url_path("Arknights_EN-042.0.0-game/battle/[uc]env systems.ab"),
        "Arknights_EN-042.0.0-game/battle/%5Buc%5Denv%20systems.ab"
    );
}

#[tokio::test]
async fn yostar_resolver_resolves_version_preflight_release_and_media() {
    let mut routes = HashMap::new();
    let base_placeholder = "PLACEHOLDER";
    routes.insert(
        "/api/launcher/game/config".to_string(),
        r#"{
            "code": 200,
            "msg": "OK",
            "data": {
                "game_latest_version": "042.0.0",
                "game_latest_file_path": "prod/Arknights_EN-042.0.0-game.zip",
                "decompression_size": "22GB"
            }
        }"#
        .to_string(),
    );
    routes.insert(
        "/api/launcher/advanced/game/download/cdn".to_string(),
        r#"{
            "code": 200,
            "msg": "OK",
            "data": {
                "primary_cdn": "https://launcher-pkg-ark-en.yo-star.com/",
                "back_up_cdn": "https://launcher-pkg-ark-en-bk.yo-star.com/"
            }
        }"#
        .to_string(),
    );
    routes.insert(
        "/manifest/042.json".to_string(),
        r#"{
            "source": "/Arknights_EN-042.0.0-game",
            "file": [
                {"path": "/Arknights.exe", "hash": "1726476550168236827", "size": "675304"},
                {"path": "/Arknights_Data/[uc]envsystems.ab", "hash": "123456789", "size": 4096}
            ]
        }"#
        .to_string(),
    );

    // Two-step bind so config/json can reference the live mock server URL.
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    drop(listener);
    let _ = base_placeholder;
    let _ = addr;

    let base_url = spawn_mock_yostar_server(routes).await;
    // Also spawn a second server that embeds the manifest URL cleanly.
    let mut full_routes = HashMap::new();
    full_routes.insert(
        "/api/launcher/game/config".to_string(),
        r#"{
            "code": 200,
            "msg": "OK",
            "data": {
                "game_latest_version": "042.0.0",
                "game_latest_file_path": "prod/Arknights_EN-042.0.0-game.zip",
                "decompression_size": "22GB"
            }
        }"#
        .to_string(),
    );
    full_routes.insert(
        "/api/launcher/game/config/json?version=042.0.0&file_path=prod%2FArknights_EN-042.0.0-game.zip"
            .to_string(),
        format!(r#"{{"code":200,"msg":"OK","data":{{"url":"{base_url}/manifest/042.json"}}}}"#),
    );
    full_routes.insert(
        "/api/launcher/advanced/game/download/cdn".to_string(),
        r#"{
            "code": 200,
            "msg": "OK",
            "data": {
                "primary_cdn": "https://launcher-pkg-ark-en.yo-star.com/",
                "back_up_cdn": "https://launcher-pkg-ark-en-bk.yo-star.com/"
            }
        }"#
        .to_string(),
    );
    let api_url = spawn_mock_yostar_server(full_routes).await;

    let http = reqwest::Client::new();
    let spec = sample_arknights_spec(&api_url);

    let ver = resolve_latest_version(&http, &spec).await.expect("version");
    assert_eq!(ver, "042.0.0");

    let preflight = resolve_preflight(&http, &spec).await.expect("preflight");
    assert_eq!(preflight.latest_version, "042.0.0");
    assert_eq!(preflight.download_size_bytes, 675_304 + 4_096);
    assert_eq!(preflight.required_disk_bytes, 22 * 1024 * 1024 * 1024);

    let UnifiedResolvedRelease::DirectFiles(rel) =
        resolve_release(&http, &spec, &[]).await.expect("release")
    else {
        panic!("expected DirectFiles release");
    };
    assert_eq!(rel.version, "042.0.0");
    assert_eq!(
        rel.cdn_base_urls,
        vec![
            "https://launcher-pkg-ark-en.yo-star.com",
            "https://launcher-pkg-ark-en-bk.yo-star.com"
        ]
    );
    assert_eq!(
        rel.headers,
        vec![("user-agent".to_string(), YOSTAR_USER_AGENT.to_string())]
    );
    assert_eq!(rel.files.len(), 2);
    assert_eq!(rel.files[0].dest, "Arknights.exe");
    assert_eq!(rel.files[0].url_rel_path, "Arknights_EN-042.0.0-game/Arknights.exe");
    assert_eq!(rel.files[0].md5, "crc64:1726476550168236827");
    assert_eq!(
        rel.files[1].url_rel_path,
        "Arknights_EN-042.0.0-game/Arknights_Data/%5Buc%5Denvsystems.ab"
    );
    assert_eq!(rel.files[1].md5, "crc64:123456789");

    let media = resolve_media(&http, &spec).await.expect("media");
    assert_eq!(
        media.image_url.as_deref(),
        Some("https://cdn.example/arknights-hero.jpg")
    );

    // When /api/launcher/base/config returns launcher_background_img, prefer it dynamically.
    let mut base_cfg_routes = HashMap::new();
    base_cfg_routes.insert(
        "/api/launcher/base/config".to_string(),
        r#"{"code":200,"data":{"launcher_background_img":"https://launcher-pkg-ss-en.yo-star.com/prod/StellaSora_EN/launcher_background_img/dynamic.png"},"msg":"OK"}"#
            .to_string(),
    );
    let dyn_api_url = spawn_mock_yostar_server(base_cfg_routes).await;
    let dyn_spec = sample_arknights_spec(&dyn_api_url);
    let dyn_media = resolve_media(&http, &dyn_spec)
        .await
        .expect("dynamic media");
    assert_eq!(
        dyn_media.image_url.as_deref(),
        Some("https://launcher-pkg-ss-en.yo-star.com/prod/StellaSora_EN/launcher_background_img/dynamic.png")
    );
}

#[tokio::test]
#[ignore = "requires live network access to Yostar CDN"]
async fn live_yostar_cdn_api_smoke_test() {
    let http = dolphin_storage::default_http_client();
    let specs = dolphin_game_manifest::builtin_game_manifests();

    for game_id in ["arknights", "stella_sora"] {
        let spec = specs.iter().find(|s| s.game_id == game_id).unwrap();
        let ver = dolphin_game_cdn::yostar::resolve_yostar_latest_version(&http, spec)
            .await
            .unwrap_or_else(|e| panic!("{game_id} latest_version failed: {e}"));
        assert!(!ver.trim().is_empty(), "{game_id} returned empty version");

        let pre = dolphin_game_cdn::yostar::resolve_yostar_preflight(&http, spec)
            .await
            .unwrap_or_else(|e| panic!("{game_id} preflight failed: {e}"));
        assert_eq!(pre.latest_version, ver, "{game_id} version mismatch");
        assert!(
            pre.download_size_bytes > 0,
            "{game_id} returned zero download_size_bytes"
        );

        let media = dolphin_game_cdn::yostar::fetch_yostar_media(&http, spec)
            .await
            .unwrap_or_else(|e| panic!("{game_id} media failed: {e}"));
        if let Some(url) = media.image_url.as_deref() {
            assert!(
                url.starts_with("https://"),
                "{game_id} media image_url must be https: {url}"
            );
        }
    }
}

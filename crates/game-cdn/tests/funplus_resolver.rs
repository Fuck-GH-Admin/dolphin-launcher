use std::sync::Arc;

use dolphin_domain::{BackendError, GameManifestSpec, ManifestProviderKind};
use dolphin_game_cdn::funplus::normalize_funplus_cdn_url;
use dolphin_game_cdn::{
    UnifiedResolvedRelease, detect_local_version, resolve_latest_version, resolve_media,
    resolve_pack_only, resolve_preflight, resolve_release, write_local_version,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

async fn spawn_http_mock<F>(handler: F) -> String
where
    F: Fn(&str) -> (u16, &'static str, Vec<u8>) + Send + Sync + 'static,
{
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handler = Arc::new(handler);

    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            let handler = Arc::clone(&handler);
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let n = socket.read(&mut buf).await.unwrap_or(0);
                if n == 0 {
                    return;
                }
                let req = String::from_utf8_lossy(&buf[..n]);
                let first_line = req.lines().next().unwrap_or("");
                let (status, reason, body) = handler(first_line);
                let head = format!(
                    "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = socket.write_all(head.as_bytes()).await;
                let _ = socket.write_all(&body).await;
            });
        }
    });

    format!("http://{addr}")
}

fn sample_funplus_spec(primary: &str, secondary: Option<&str>) -> GameManifestSpec {
    let mut spec = dolphin_game_manifest::builtin_game_manifests()
        .into_iter()
        .next()
        .expect("builtin manifests");
    spec.game_id = "aniimo".to_string();
    spec.title = "Aniimo".to_string();
    spec.provider = ManifestProviderKind::FunplusCdn;
    spec.global_app_id = "worldx.global.prod".to_string();
    spec.endpoint_url = primary.to_string();
    spec.secondary_endpoint_url = secondary.map(str::to_string);
    spec.extra_id = Some("worldx_global".to_string());
    spec.executable_rel_path = "Aniimo.exe".to_string();
    spec.media_image_url = Some("https://example.invalid/aniimo-hero.webp".to_string());
    spec
}

#[test]
fn normalize_funplus_cdn_url_encodes_pipe_without_double_encoding() {
    let raw = "https://worldx-global-pc-cdn.kingsgroupgames.com/pc-client-launcher/worldx_global|primitive/prod/package_new/f65a824189d76f08bd3f6e076e5dd99d.7z";
    let expected = "https://worldx-global-pc-cdn.kingsgroupgames.com/pc-client-launcher/worldx_global%7Cprimitive/prod/package_new/f65a824189d76f08bd3f6e076e5dd99d.7z";
    assert_eq!(normalize_funplus_cdn_url(raw), expected);
    assert_eq!(normalize_funplus_cdn_url(expected), expected);
}

#[tokio::test]
async fn resolve_funplus_release_and_preflight_parses_primitive_game_and_mirrors() {
    let payload = serde_json::json!({
        "code": 0,
        "msg": "SUCCESS",
        "data": {
            "primitive_game": {
                "id": 2542,
                "md5": "F65A824189D76F08BD3F6E076E5DD99D",
                "version_number": "1.2.0.0",
                "url": "https://worldx-global-pc-cdn.kingsgroupgames.com/pc-client-launcher/worldx_global|primitive/prod/package_new/f65a824189d76f08bd3f6e076e5dd99d.7z",
                "back_url": "https://worldx-global-pc-cdn-backup.kingsgroupgames.com/pc-client-launcher/worldx_global|primitive/prod/package_new/f65a824189d76f08bd3f6e076e5dd99d.7z",
                "package_file_size": "41136423202",
                "exe_start_name": "Aniimo.exe",
                "ext": {
                    "7z_file_size": 510681128u64,
                    "disk_space": "16336814080"
                },
                "disk_space": "16336814080"
            }
        }
    })
    .to_string();

    let server = spawn_http_mock(move |_| (200, "OK", payload.as_bytes().to_vec())).await;
    let http = reqwest::Client::new();
    let spec = sample_funplus_spec(&format!("{server}/api/version/list"), None);

    let preflight = resolve_preflight(&http, &spec).await.expect("preflight");
    assert_eq!(preflight.latest_version, "1.2.0.0");
    assert_eq!(preflight.download_size_bytes, 510_681_128);
    assert!(preflight.required_disk_bytes > 41_136_423_202);
    assert!(preflight.optional_packages.is_empty());

    let rel = resolve_release(&http, &spec, &[]).await.expect("release");
    match rel {
        UnifiedResolvedRelease::Archive7z(a) => {
            assert_eq!(a.version, "1.2.0.0");
            assert_eq!(a.md5, "f65a824189d76f08bd3f6e076e5dd99d");
            assert_eq!(a.filename, "f65a824189d76f08bd3f6e076e5dd99d.7z");
            assert_eq!(a.download_size_bytes, 510_681_128);
            assert_eq!(a.urls.len(), 2);
            assert!(a.urls[0].contains("worldx_global%7Cprimitive"));
            assert!(a.urls[1].contains("worldx_global%7Cprimitive"));
        }
        other => panic!("expected Archive7z, got {other:?}"),
    }

    let media = resolve_media(&http, &spec).await.expect("media");
    assert_eq!(
        media.image_url.as_deref(),
        Some("https://example.invalid/aniimo-hero.webp")
    );
}

#[tokio::test]
async fn resolve_funplus_fails_over_from_primary_to_secondary_endpoint() {
    let primary = spawn_http_mock(|_| (503, "Service Unavailable", b"down".to_vec())).await;
    let secondary_body = serde_json::json!({
        "code": 0,
        "msg": "SUCCESS",
        "data": {
            "primitive_game": {
                "md5": "f65a824189d76f08bd3f6e076e5dd99d",
                "version_number": "1.2.1.0",
                "url": "https://cdn.example/a.7z",
                "ext": { "7z_file_size": 1024u64 }
            }
        }
    })
    .to_string();
    let secondary = spawn_http_mock(move |_| (200, "OK", secondary_body.as_bytes().to_vec())).await;

    let http = reqwest::Client::new();
    let spec = sample_funplus_spec(
        &format!("{primary}/api/version/list"),
        Some(&format!("{secondary}/api/version/list")),
    );
    let ver = resolve_latest_version(&http, &spec)
        .await
        .expect("secondary failover");
    assert_eq!(ver, "1.2.1.0");
}

#[tokio::test]
async fn resolve_funplus_rejects_nonzero_code_missing_md5_or_zero_size() {
    let http = reqwest::Client::new();

    for bad_body in [
        r#"{"code":500,"msg":"err","data":{}}"#,
        r#"{"code":0,"data":{"primitive_game":{"version_number":"1.2.0.0","md5":"","url":"https://a/b.7z","ext":{"7z_file_size":100}}}}"#,
        r#"{"code":0,"data":{"primitive_game":{"version_number":"1.2.0.0","md5":"abc","url":"","ext":{"7z_file_size":100}}}}"#,
        r#"{"code":0,"data":{"primitive_game":{"version_number":"1.2.0.0","md5":"abc","url":"https://a/b.7z","ext":{"7z_file_size":0}}}}"#,
    ] {
        let body = bad_body.to_string();
        let server = spawn_http_mock(move |_| (200, "OK", body.as_bytes().to_vec())).await;
        let spec = sample_funplus_spec(&format!("{server}/api/version/list"), None);
        let err = resolve_release(&http, &spec, &[])
            .await
            .expect_err("must reject invalid response");
        assert!(matches!(err, BackendError::Network(_)));
    }
}

#[tokio::test]
async fn resolve_funplus_pack_only_and_local_version_contract() {
    let http = reqwest::Client::new();
    let spec = sample_funplus_spec("http://127.0.0.1:1/unused", None);

    let err = resolve_pack_only(&http, &spec, "en-us")
        .await
        .expect_err("FunplusCdn must reject pack_only");
    assert!(matches!(err, BackendError::Validation(_)));

    let tmp = tempfile::tempdir().unwrap();
    assert_eq!(detect_local_version(Some(&spec), tmp.path()), None);
    assert!(write_local_version(&spec, tmp.path(), "1.2.0.0").is_ok());
}

#[tokio::test]
#[ignore = "requires live network access to FunPlus CDN"]
async fn live_funplus_cdn_api_smoke_test() {
    let spec = dolphin_game_manifest::builtin_game_manifests()
        .into_iter()
        .find(|m| m.game_id == "aniimo")
        .expect("aniimo built-in manifest must exist");
    let http = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(20))
        .build()
        .expect("http client");

    let preflight = resolve_preflight(&http, &spec)
        .await
        .expect("live FunPlus preflight must succeed");
    assert!(!preflight.latest_version.is_empty());
    assert!(preflight.download_size_bytes > 100_000_000);
    assert!(preflight.required_disk_bytes > 40 * 1024 * 1024 * 1024);

    let rel = resolve_release(&http, &spec, &[])
        .await
        .expect("live FunPlus release must succeed");
    match rel {
        UnifiedResolvedRelease::Archive7z(a) => {
            eprintln!(
                "Live FunPlus Aniimo: version={} size={} md5={} mirrors={}",
                a.version,
                a.download_size_bytes,
                a.md5,
                a.urls.len()
            );
            assert_eq!(a.version, preflight.latest_version);
            assert_eq!(a.md5.len(), 32);
            assert!(a.urls.len() >= 2, "expected primary + backup mirrors");
            assert!(a.filename.ends_with(".7z"));
            for u in &a.urls {
                assert!(
                    !u.contains('|'),
                    "CDN URL must not contain unencoded '|': {u}"
                );
            }
        }
        other => panic!("expected Archive7z, got {other:?}"),
    }
}

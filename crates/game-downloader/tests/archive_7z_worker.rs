use std::collections::HashMap;
use std::io::Cursor;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use dolphin_domain::BackendError;
use dolphin_game_cdn::Archive7zRelease;
use dolphin_game_downloader::{
    DownloadJobOutcome, DownloadPlan, GameDownloadMode, load_managed_manifest,
    run_game_download_job,
};
use dolphin_queue_engine::JobControl;
use md5::{Digest, Md5};
use sevenz_rust2::{ArchiveEntry, ArchiveWriter};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

fn build_7z_bytes(entries: &[(&str, &[u8])]) -> (Vec<u8>, String) {
    let mut out = Cursor::new(Vec::new());
    let mut writer = ArchiveWriter::new(&mut out).expect("ArchiveWriter::new");
    for &(name, content) in entries {
        let entry = ArchiveEntry::new_file(name);
        writer
            .push_archive_entry(entry, Some(Cursor::new(content)))
            .expect("push_archive_entry");
    }
    writer.finish().expect("finish 7z");
    let bytes = out.into_inner();
    let md5 = hex::encode(Md5::digest(&bytes));
    (bytes, md5)
}

async fn spawn_range_server(
    files: HashMap<String, Vec<u8>>,
    fail_with_503: bool,
    truncate_first_request_at: Option<usize>,
) -> (String, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let files = Arc::new(files);
    let hits = Arc::new(AtomicUsize::new(0));
    let hits_c = Arc::clone(&hits);

    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            let files = Arc::clone(&files);
            let hits = Arc::clone(&hits_c);
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let n = socket.read(&mut buf).await.unwrap_or(0);
                if n == 0 {
                    return;
                }
                let hit = hits.fetch_add(1, Ordering::SeqCst);
                if fail_with_503 {
                    let _ = socket
                        .write_all(b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 4\r\nConnection: close\r\n\r\ndown")
                        .await;
                    return;
                }
                let req = String::from_utf8_lossy(&buf[..n]);
                let path = req
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .unwrap_or("/")
                    .to_string();
                let range_start = req.lines().find_map(|line| {
                    let (k, v) = line.split_once(':')?;
                    if k.trim().eq_ignore_ascii_case("range") {
                        v.trim()
                            .strip_prefix("bytes=")?
                            .strip_suffix('-')?
                            .parse::<usize>()
                            .ok()
                    } else {
                        None
                    }
                });

                let Some(data) = files.get(&path) else {
                    let _ = socket
                        .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                        .await;
                    return;
                };

                if let Some(start) = range_start {
                    let slice = &data[start.min(data.len())..];
                    let hdr = format!(
                        "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: bytes {}-{}/{}\r\nConnection: close\r\n\r\n",
                        slice.len(),
                        start,
                        data.len().saturating_sub(1),
                        data.len()
                    );
                    let _ = socket.write_all(hdr.as_bytes()).await;
                    let _ = socket.write_all(slice).await;
                } else {
                    let hdr = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        data.len()
                    );
                    let _ = socket.write_all(hdr.as_bytes()).await;
                    if hit == 0
                        && let Some(cut) = truncate_first_request_at
                    {
                        let cut = cut.min(data.len());
                        let _ = socket.write_all(&data[..cut]).await;
                        return;
                    }
                    let _ = socket.write_all(data).await;
                }
            });
        }
    });

    (format!("http://{addr}"), hits)
}

#[tokio::test]
async fn archive_7z_fresh_install_downloads_verifies_md5_extracts_and_cleans_staging() {
    let (archive_bytes, md5) = build_7z_bytes(&[
        ("Aniimo.exe", b"MZ-aniimo-1.2.0.0"),
        ("Aniimo_Data/app.info", b"Aniimo\nAniimo\n"),
        ("verlist.txt", b"4157649,abc,10"),
    ]);
    let mut files = HashMap::new();
    files.insert("/aniimo.7z".to_string(), archive_bytes.clone());
    let (base, _) = spawn_range_server(files, false, None).await;

    let tmp = tempfile::tempdir().unwrap();
    let state_dir = tmp.path().join("state");
    let install_dir = tmp.path().join("game");
    std::fs::create_dir_all(&state_dir).unwrap();
    std::fs::create_dir_all(&install_dir).unwrap();

    let rel = Archive7zRelease {
        version: "1.2.0.0".to_string(),
        filename: "aniimo.7z".to_string(),
        urls: vec![format!("{base}/aniimo.7z")],
        md5,
        download_size_bytes: archive_bytes.len() as u64,
        unpacked_size_bytes: 1024,
        required_disk_bytes: 4096,
    };

    let outcome = run_game_download_job(
        reqwest::Client::new(),
        &state_dir,
        DownloadPlan::Archive7z(rel),
        GameDownloadMode::FreshInstall,
        "inst-aniimo",
        "aniimo",
        &[],
        &install_dir,
        "job-1",
        2,
        0,
        Arc::new(JobControl::default()),
        |_| {},
    )
    .await
    .expect("fresh install");

    match outcome {
        DownloadJobOutcome::Completed {
            version,
            managed_files,
        } => {
            assert_eq!(version, "1.2.0.0");
            assert_eq!(managed_files.len(), 3);
        }
        other => panic!("expected Completed, got {other:?}"),
    }

    assert_eq!(
        std::fs::read(install_dir.join("Aniimo.exe")).unwrap(),
        b"MZ-aniimo-1.2.0.0"
    );
    assert_eq!(
        std::fs::read(install_dir.join("Aniimo_Data/app.info")).unwrap(),
        b"Aniimo\nAniimo\n"
    );
    assert!(!install_dir.join(".dolphin-7z-staging").exists());
    let mf = load_managed_manifest(&install_dir).expect("managed manifest");
    assert_eq!(mf.version, "1.2.0.0");
    assert_eq!(mf.managed_files.len(), 3);
}

#[tokio::test]
async fn archive_7z_resumes_with_http_range_and_fails_over_to_backup_mirror() {
    let big_payload = vec![0x5Au8; 256 * 1024];
    let (archive_bytes, md5) = build_7z_bytes(&[("Aniimo.exe", &big_payload)]);
    let mut files = HashMap::new();
    files.insert("/aniimo.7z".to_string(), archive_bytes.clone());

    let (primary_down, _) = spawn_range_server(HashMap::new(), true, None).await;
    let (backup_ok, backup_hits) = spawn_range_server(files, false, None).await;

    let tmp = tempfile::tempdir().unwrap();
    let state_dir = tmp.path().join("state");
    let install_dir = tmp.path().join("game");
    std::fs::create_dir_all(&state_dir).unwrap();
    std::fs::create_dir_all(&install_dir).unwrap();

    // Seed partial .hxpart file to verify HTTP Range 206 resume on backup mirror
    let staging = install_dir.join(".dolphin-7z-staging");
    std::fs::create_dir_all(&staging).unwrap();
    let half = archive_bytes.len() / 2;
    std::fs::write(staging.join("aniimo.7z.hxpart"), &archive_bytes[..half]).unwrap();

    let rel = Archive7zRelease {
        version: "1.2.0.0".to_string(),
        filename: "aniimo.7z".to_string(),
        urls: vec![
            format!("{primary_down}/aniimo.7z"),
            format!("{backup_ok}/aniimo.7z"),
        ],
        md5,
        download_size_bytes: archive_bytes.len() as u64,
        unpacked_size_bytes: big_payload.len() as u64,
        required_disk_bytes: 1024 * 1024,
    };

    let outcome = run_game_download_job(
        reqwest::Client::new(),
        &state_dir,
        DownloadPlan::Archive7z(rel),
        GameDownloadMode::FreshInstall,
        "inst-aniimo",
        "aniimo",
        &[],
        &install_dir,
        "job-2",
        2,
        0,
        Arc::new(JobControl::default()),
        |_| {},
    )
    .await
    .expect("failover + range resume");

    assert!(matches!(outcome, DownloadJobOutcome::Completed { .. }));
    assert!(backup_hits.load(Ordering::SeqCst) >= 1);
    assert_eq!(
        std::fs::read(install_dir.join("Aniimo.exe")).unwrap(),
        big_payload
    );
}

#[tokio::test]
async fn archive_7z_rejects_md5_mismatch_and_path_traversal() {
    let (good_bytes, _) = build_7z_bytes(&[("Aniimo.exe", b"MZ")]);
    let mut files = HashMap::new();
    files.insert("/bad_md5.7z".to_string(), good_bytes.clone());

    let (evil_bytes, evil_md5) = build_7z_bytes(&[("../escape.txt", b"pwned")]);
    files.insert("/evil.7z".to_string(), evil_bytes.clone());

    let (base, _) = spawn_range_server(files, false, None).await;

    let tmp = tempfile::tempdir().unwrap();
    let state_dir = tmp.path().join("state");
    let install_dir = tmp.path().join("game");
    std::fs::create_dir_all(&state_dir).unwrap();
    std::fs::create_dir_all(&install_dir).unwrap();

    let bad_md5_rel = Archive7zRelease {
        version: "1.2.0.0".to_string(),
        filename: "bad_md5.7z".to_string(),
        urls: vec![format!("{base}/bad_md5.7z")],
        md5: "00000000000000000000000000000000".to_string(),
        download_size_bytes: good_bytes.len() as u64,
        unpacked_size_bytes: 128,
        required_disk_bytes: 1024,
    };
    let err = run_game_download_job(
        reqwest::Client::new(),
        &state_dir,
        DownloadPlan::Archive7z(bad_md5_rel),
        GameDownloadMode::FreshInstall,
        "inst-bad",
        "aniimo",
        &[],
        &install_dir,
        "job-bad",
        2,
        0,
        Arc::new(JobControl::default()),
        |_| {},
    )
    .await
    .expect_err("must reject md5 mismatch");
    assert!(matches!(err, BackendError::Network(_) | BackendError::Validation(_)));

    let evil_rel = Archive7zRelease {
        version: "1.2.0.0".to_string(),
        filename: "evil.7z".to_string(),
        urls: vec![format!("{base}/evil.7z")],
        md5: evil_md5,
        download_size_bytes: evil_bytes.len() as u64,
        unpacked_size_bytes: 128,
        required_disk_bytes: 1024,
    };
    let err = run_game_download_job(
        reqwest::Client::new(),
        &state_dir,
        DownloadPlan::Archive7z(evil_rel),
        GameDownloadMode::FreshInstall,
        "inst-evil",
        "aniimo",
        &[],
        &install_dir,
        "job-evil",
        2,
        0,
        Arc::new(JobControl::default()),
        |_| {},
    )
    .await
    .expect_err("must reject path traversal");
    assert!(matches!(err, BackendError::Validation(_)));
    assert!(!tmp.path().join("escape.txt").exists());
}

#[tokio::test]
async fn archive_7z_update_and_verify_core_only_preserve_untracked_ingame_assets_and_upgrade_imported() {
    let (v1_bytes, v1_md5) = build_7z_bytes(&[
        ("Aniimo.exe", b"MZ-GOOD-1200"),
        ("old_base.dll", b"old-dll-bytes"),
    ]);
    let (v2_bytes, v2_md5) = build_7z_bytes(&[("Aniimo.exe", b"MZ-GOOD-1300")]);
    let mut files = HashMap::new();
    files.insert("/v1.7z".to_string(), v1_bytes.clone());
    files.insert("/v2.7z".to_string(), v2_bytes.clone());
    let (base, _) = spawn_range_server(files, false, None).await;

    let tmp = tempfile::tempdir().unwrap();
    let state_dir = tmp.path().join("state");
    let install_dir = tmp.path().join("game");
    std::fs::create_dir_all(&state_dir).unwrap();
    std::fs::create_dir_all(install_dir.join("Aniimo_Data/StreamingAssets")).unwrap();

    // Simulate imported install (no .dolphin-manifest.json) with same-size corrupted Aniimo.exe
    // and untracked 41 GB in-game asset file.
    std::fs::write(install_dir.join("Aniimo.exe"), b"MZ-CORR-1200").unwrap();
    let ingame_asset = install_dir.join("Aniimo_Data/StreamingAssets/huge_ingame_asset.uab");
    std::fs::write(&ingame_asset, b"UNTRACKED-41GB-ASSET").unwrap();

    // 1. VerifyCoreOnly ("Repair Game Files Only") repairs same-size corruption,
    //    writes .dolphin-manifest.json ("1.2.0.0"), and preserves untracked in-game asset!
    let rel_v1 = Archive7zRelease {
        version: "1.2.0.0".to_string(),
        filename: "v1.7z".to_string(),
        urls: vec![format!("{base}/v1.7z")],
        md5: v1_md5,
        download_size_bytes: v1_bytes.len() as u64,
        unpacked_size_bytes: 256,
        required_disk_bytes: 1024,
    };
    let saw_progress = Arc::new(AtomicBool::new(false));
    let saw_progress_c = Arc::clone(&saw_progress);
    let out1 = run_game_download_job(
        reqwest::Client::new(),
        &state_dir,
        DownloadPlan::Archive7z(rel_v1),
        GameDownloadMode::VerifyCoreOnly,
        "inst-aniimo",
        "aniimo",
        &[],
        &install_dir,
        "job-repair",
        2,
        0,
        Arc::new(JobControl::default()),
        move |_| {
            saw_progress_c.store(true, Ordering::Relaxed);
        },
    )
    .await
    .expect("VerifyCoreOnly on imported install");
    assert!(matches!(out1, DownloadJobOutcome::Completed { .. }));
    assert!(saw_progress.load(Ordering::Relaxed));
    assert_eq!(
        std::fs::read(install_dir.join("Aniimo.exe")).unwrap(),
        b"MZ-GOOD-1200"
    );
    assert!(install_dir.join("old_base.dll").is_file());
    assert_eq!(
        std::fs::read(&ingame_asset).unwrap(),
        b"UNTRACKED-41GB-ASSET"
    );
    let mf1 = load_managed_manifest(&install_dir).expect("manifest created on repair");
    assert_eq!(mf1.version, "1.2.0.0");

    // 2. Update to 1.3.0.0 prunes obsolete base file old_base.dll, updates Aniimo.exe,
    //    and leaves untracked huge_ingame_asset.uab 100% untouched!
    let rel_v2 = Archive7zRelease {
        version: "1.3.0.0".to_string(),
        filename: "v2.7z".to_string(),
        urls: vec![format!("{base}/v2.7z")],
        md5: v2_md5,
        download_size_bytes: v2_bytes.len() as u64,
        unpacked_size_bytes: 256,
        required_disk_bytes: 1024,
    };
    let out2 = run_game_download_job(
        reqwest::Client::new(),
        &state_dir,
        DownloadPlan::Archive7z(rel_v2),
        GameDownloadMode::Update,
        "inst-aniimo",
        "aniimo",
        &[],
        &install_dir,
        "job-update",
        2,
        0,
        Arc::new(JobControl::default()),
        |_| {},
    )
    .await
    .expect("Update to 1.3.0.0");
    assert!(matches!(out2, DownloadJobOutcome::Completed { .. }));
    assert_eq!(
        std::fs::read(install_dir.join("Aniimo.exe")).unwrap(),
        b"MZ-GOOD-1300"
    );
    assert!(!install_dir.join("old_base.dll").exists());
    assert_eq!(
        std::fs::read(&ingame_asset).unwrap(),
        b"UNTRACKED-41GB-ASSET"
    );
    let mf2 = load_managed_manifest(&install_dir).expect("manifest updated");
    assert_eq!(mf2.version, "1.3.0.0");
    assert_eq!(mf2.managed_files, vec!["Aniimo.exe".to_string()]);
}

#[tokio::test]
async fn archive_7z_prevalidates_prefix_then_traversal_symlink_and_empty_archive_without_clobbering()
{
    // 1. Archive with a valid file followed by ../escape.txt must NOT overwrite prior Aniimo.exe
    let (mixed_bytes, mixed_md5) = build_7z_bytes(&[
        ("Aniimo.exe", b"SHOULD-NOT-WRITE"),
        ("../escape.txt", b"pwned"),
    ]);

    // 2. Archive containing a Unix symlink entry (S_IFLNK = 0o120000 << 16)
    let mut sym_out = Cursor::new(Vec::new());
    {
        let mut w = ArchiveWriter::new(&mut sym_out).unwrap();
        let mut sym_entry = ArchiveEntry::new_file("link_to_etc");
        sym_entry.has_windows_attributes = true;
        sym_entry.windows_attributes = 0o120777u32 << 16;
        w.push_archive_entry(sym_entry, Some(Cursor::new(b"/etc/passwd".as_slice())))
            .unwrap();
        w.finish().unwrap();
    }
    let sym_bytes = sym_out.into_inner();
    let sym_md5 = hex::encode(Md5::digest(&sym_bytes));

    // 3. Empty (directory-only) archive must fail without wiping prior install or manifest
    let mut empty_out = Cursor::new(Vec::new());
    {
        let mut w = ArchiveWriter::new(&mut empty_out).unwrap();
        let dir_entry = ArchiveEntry::new_directory("Aniimo_Data");
        w.push_archive_entry::<Cursor<&[u8]>>(dir_entry, None)
            .unwrap();
        w.finish().unwrap();
    }
    let empty_bytes = empty_out.into_inner();
    let empty_md5 = hex::encode(Md5::digest(&empty_bytes));

    let mut files = HashMap::new();
    files.insert("/mixed.7z".to_string(), mixed_bytes.clone());
    files.insert("/sym.7z".to_string(), sym_bytes.clone());
    files.insert("/empty.7z".to_string(), empty_bytes.clone());
    let (base, _) = spawn_range_server(files, false, None).await;

    let tmp = tempfile::tempdir().unwrap();
    let state_dir = tmp.path().join("state");
    let install_dir = tmp.path().join("game");
    std::fs::create_dir_all(&state_dir).unwrap();
    std::fs::create_dir_all(&install_dir).unwrap();
    std::fs::write(install_dir.join("Aniimo.exe"), b"ORIGINAL-INTACT").unwrap();

    for (name, bytes, md5) in [
        ("mixed.7z", &mixed_bytes, mixed_md5),
        ("sym.7z", &sym_bytes, sym_md5),
        ("empty.7z", &empty_bytes, empty_md5),
    ] {
        let rel = Archive7zRelease {
            version: "1.2.0.0".to_string(),
            filename: name.to_string(),
            urls: vec![format!("{base}/{name}")],
            md5,
            download_size_bytes: bytes.len() as u64,
            unpacked_size_bytes: 128,
            required_disk_bytes: 1024,
        };
        let err = run_game_download_job(
            reqwest::Client::new(),
            &state_dir,
            DownloadPlan::Archive7z(rel),
            GameDownloadMode::Update,
            "inst-safe",
            "aniimo",
            &[],
            &install_dir,
            "job-safe",
            2,
            0,
            Arc::new(JobControl::default()),
            |_| {},
        )
        .await
        .expect_err("malicious or empty 7z must be rejected");
        assert!(
            matches!(err, BackendError::Validation(_)),
            "expected Validation error for {name}, got {err:?}"
        );
    }

    assert_eq!(
        std::fs::read(install_dir.join("Aniimo.exe")).unwrap(),
        b"ORIGINAL-INTACT"
    );
    assert!(!tmp.path().join("escape.txt").exists());
    assert!(!install_dir.join("link_to_etc").exists());
}

#[tokio::test]
async fn archive_7z_cancel_cleans_up_staging_directory() {
    let (bytes, md5) = build_7z_bytes(&[("Aniimo.exe", b"MZ")]);
    let mut files = HashMap::new();
    files.insert("/cancel.7z".to_string(), bytes.clone());
    let (base, _) = spawn_range_server(files, false, None).await;

    let tmp = tempfile::tempdir().unwrap();
    let state_dir = tmp.path().join("state");
    let install_dir = tmp.path().join("game");
    std::fs::create_dir_all(&state_dir).unwrap();
    std::fs::create_dir_all(&install_dir).unwrap();

    let ctrl = Arc::new(JobControl::default());
    ctrl.cancel();

    let rel = Archive7zRelease {
        version: "1.2.0.0".to_string(),
        filename: "cancel.7z".to_string(),
        urls: vec![format!("{base}/cancel.7z")],
        md5,
        download_size_bytes: bytes.len() as u64,
        unpacked_size_bytes: 64,
        required_disk_bytes: 1024,
    };
    let outcome = run_game_download_job(
        reqwest::Client::new(),
        &state_dir,
        DownloadPlan::Archive7z(rel),
        GameDownloadMode::FreshInstall,
        "inst-cancel",
        "aniimo",
        &[],
        &install_dir,
        "job-cancel",
        2,
        0,
        ctrl,
        |_| {},
    )
    .await
    .expect("cancelled job returns Cancelled outcome");

    assert!(matches!(outcome, DownloadJobOutcome::Cancelled));
    assert!(
        !install_dir.join(".dolphin-7z-staging").exists(),
        ".dolphin-7z-staging must be deleted on cancel"
    );
}

#[tokio::test]
#[ignore = "requires local real 510MB Aniimo .7z archive"]
async fn live_extract_real_aniimo_7z_smoke_test() {
    let archive_path = std::env::var("ANIIMO_REAL_7Z_PATH").unwrap_or_else(|_| {
        "/mnt/HDD_Data/games/Aniimo/Aniimo/game/Aniimo-1.2.0.0-f65a824189d76f08bd3f6e076e5dd99d.7z"
            .to_string()
    });
    let archive_path = std::path::PathBuf::from(archive_path);
    assert!(
        archive_path.is_file(),
        "real Aniimo 7z archive not found at {}",
        archive_path.display()
    );
    let archive_size = std::fs::metadata(&archive_path).unwrap().len();
    assert_eq!(archive_size, 510_681_128);

    let tmp = tempfile::tempdir().unwrap();
    let state_dir = tmp.path().join("state");
    let install_dir = tmp.path().join("game");
    let staging_dir = install_dir.join(".dolphin-7z-staging");
    std::fs::create_dir_all(&state_dir).unwrap();
    std::fs::create_dir_all(&staging_dir).unwrap();

    let filename = "f65a824189d76f08bd3f6e076e5dd99d.7z";
    std::fs::copy(&archive_path, staging_dir.join(filename))
        .expect("copy real 7z into staging");

    let rel = Archive7zRelease {
        version: "1.2.0.0".to_string(),
        filename: filename.to_string(),
        urls: vec!["http://127.0.0.1:1/unused.7z".to_string()],
        md5: "f65a824189d76f08bd3f6e076e5dd99d".to_string(),
        download_size_bytes: archive_size,
        unpacked_size_bytes: 1_500_000_000,
        required_disk_bytes: 2_000_000_000,
    };

    let outcome = run_game_download_job(
        reqwest::Client::new(),
        &state_dir,
        DownloadPlan::Archive7z(rel),
        GameDownloadMode::FreshInstall,
        "inst-aniimo-real",
        "aniimo",
        &[],
        &install_dir,
        "job-real-7z",
        2,
        0,
        Arc::new(JobControl::default()),
        |_| {},
    )
    .await
    .expect("real 510MB Aniimo 7z extraction must succeed");

    match outcome {
        DownloadJobOutcome::Completed {
            version,
            managed_files,
        } => {
            eprintln!(
                "Real Aniimo 7z extracted: version={} files={}",
                version,
                managed_files.len()
            );
            assert_eq!(version, "1.2.0.0");
            assert!(managed_files.len() >= 100);
        }
        other => panic!("expected Completed, got {other:?}"),
    }

    for required in ["Aniimo.exe", "UnityPlayer.dll", "GameAssembly.dll", "NEP2.dll"] {
        let p = install_dir.join(required);
        assert!(
            p.is_file() && std::fs::metadata(&p).unwrap().len() > 0,
            "missing or empty extracted core file: {required}"
        );
    }
    assert!(
        !staging_dir.exists(),
        "staging directory must be cleaned up after extraction"
    );
}

use dolphin_domain::ManifestProviderKind;
use dolphin_game_manifest::{builtin_game_manifests, GameManifestRegistry};

#[test]
fn test_builtin_manifests_cover_14_global_games_without_static_versions() {
    let specs = builtin_game_manifests();
    assert_eq!(specs.len(), 14);

    for spec in &specs {
        assert!(
            spec.latest_version.is_none(),
            "{} must resolve live version from API, not static version",
            spec.game_id
        );
    }

    let reg = GameManifestRegistry::from_builtin();

    let genshin = reg.get("genshin").expect("genshin manifest");
    assert_eq!(genshin.provider, ManifestProviderKind::HoyoverseSophon);
    assert_eq!(genshin.global_app_id, "gopR6Cufr3");
    assert_eq!(genshin.executable_rel_path, "GenshinImpact.exe");

    let hsr = reg.get("hsr").expect("hsr manifest");
    assert_eq!(hsr.provider, ManifestProviderKind::HoyoverseSophon);
    assert_eq!(hsr.global_app_id, "4ziysqXOQ8");
    assert_eq!(hsr.executable_rel_path, "StarRail.exe");

    let zzz = reg.get("zzz").expect("zzz manifest");
    assert_eq!(zzz.provider, ManifestProviderKind::HoyoverseSophon);
    assert_eq!(zzz.global_app_id, "U5hbdsT9W7");
    assert_eq!(zzz.executable_rel_path, "ZenlessZoneZero.exe");

    let wuwa = reg.get("wuwa").expect("wuwa manifest");
    assert_eq!(wuwa.provider, ManifestProviderKind::KuroCdn);
    assert_eq!(wuwa.global_app_id, "G153");
    assert_eq!(
        wuwa.executable_rel_path,
        "Client/Binaries/Win64/Client-Win64-Shipping.exe"
    );
    assert!(
        wuwa.endpoint_url
            .contains("/launcher/game/50004_P7xcUZnEr1AXIGON25E6KjpOgTlVrg6e/G153/official/index.json"),
        "wuwa must use unified launcher v2 index.json endpoint directly"
    );
    assert!(
        !wuwa.endpoint_url.contains("3.8.0"),
        "wuwa endpoint_url must not hardcode a static game version"
    );
    assert!(
        wuwa.secondary_endpoint_url.is_none(),
        "wuwa must not need a separate secondary index endpoint once endpoint_url is v2"
    );
    assert!(
        wuwa.pack_index_urls.is_empty(),
        "wuwa must resolve SD/HD/UHD quality packs dynamically from v2 resourcePacks"
    );

    let hi3 = reg.get("hi3").expect("hi3 manifest");
    assert_eq!(hi3.provider, ManifestProviderKind::HoyoverseSophon);
    assert_eq!(hi3.global_app_id, "5TIVvvcwtM");
    assert_eq!(hi3.executable_rel_path, "BH3.exe");

    let pgr = reg.get("pgr").expect("pgr manifest");
    assert_eq!(pgr.provider, ManifestProviderKind::KuroCdn);
    assert_eq!(pgr.global_app_id, "G143");
    assert_eq!(pgr.executable_rel_path, "PGR.exe");
    assert!(
        pgr.endpoint_url
            .contains("/launcher/game/50004_P7xcUZnEr1AXIGON25E6KjpOgTlVrg6e/G143/en/index.json"),
        "pgr must use unified launcher v2 index.json endpoint for live version checks"
    );

    let endfield = reg.get("endfield").expect("endfield manifest missing");
    assert_eq!(endfield.provider, ManifestProviderKind::GryphlineCdn);
    assert_eq!(endfield.global_app_id, "YDUTE5gscDZ229CW");
    assert_eq!(endfield.executable_rel_path, "Endfield.exe");

    let nte = reg.get("nte").expect("nte manifest missing");
    assert_eq!(nte.provider, ManifestProviderKind::PerfectWorldCdn);
    assert_eq!(nte.global_app_id, "3000001");
    assert_eq!(
        nte.executable_rel_path,
        "Client/WindowsNoEditor/HT/Binaries/Win64/HTGame.exe"
    );

    let sp = reg.get("silver_palace").expect("silver_palace manifest missing");
    assert_eq!(sp.provider, ManifestProviderKind::ElementaCdn);
    assert_eq!(sp.global_app_id, "silver");
    assert_eq!(
        sp.executable_rel_path,
        "SilverPalace/Binaries/Win64/SilverPalaceClient-Win64-Shipping.exe"
    );
    assert_eq!(
        sp.version_marker_file.as_deref(),
        Some("SilverPalace/Saved/Version/Version.txt")
    );

    let aniimo = reg.get("aniimo").expect("aniimo manifest missing");
    assert_eq!(aniimo.provider, ManifestProviderKind::FunplusCdn);
    assert_eq!(aniimo.global_app_id, "worldx.global.prod");
    assert_eq!(aniimo.executable_rel_path, "Aniimo.exe");
    assert!(aniimo.version_marker_file.is_none());

    let pp = reg
        .get("petit_planet")
        .expect("petit_planet manifest missing");
    assert_eq!(pp.provider, ManifestProviderKind::HoyoverseSophon);
    assert_eq!(pp.global_app_id, "viiywh5G2H");
    assert_eq!(pp.executable_rel_path, "PetitPlanet.exe");
    assert_eq!(pp.version_marker_file.as_deref(), Some("config.ini"));

    let ak = reg.get("arknights").expect("arknights manifest missing");
    assert_eq!(ak.provider, ManifestProviderKind::YostarCdn);
    assert_eq!(ak.global_app_id, "Arknights_EN");
    assert_eq!(ak.executable_rel_path, "Arknights.exe");
    assert!(ak.version_marker_file.is_none());

    let ss = reg
        .get("stella_sora")
        .expect("stella_sora manifest missing");
    assert_eq!(ss.provider, ManifestProviderKind::YostarCdn);
    assert_eq!(ss.global_app_id, "StellaSora_EN");
    assert_eq!(ss.executable_rel_path, "StellaSora.exe");
    assert!(ss.version_marker_file.is_none());

    let gfl2 = reg.get("gfl2").expect("gfl2 manifest missing");
    assert_eq!(gfl2.provider, ManifestProviderKind::SunbornCdn);
    assert_eq!(gfl2.executable_rel_path, "GF2_Exilium.exe");
    assert_eq!(
        gfl2.endpoint_url,
        "https://gf2-launcher-us.sunborngame.com/flexible_config"
    );
    assert_eq!(
        gfl2.secondary_endpoint_url.as_deref(),
        Some("https://gf2-launcher-us.sunborngame.com/check_update")
    );
    assert!(gfl2.version_marker_file.is_none());
}

#[test]
fn test_from_specs_builds_registry() {
    let mut specs = builtin_game_manifests();
    specs.truncate(2);
    let reg = GameManifestRegistry::from_specs(specs);
    assert_eq!(reg.all().len(), 2);
    assert!(reg.get("genshin").is_some());
    assert!(reg.get("hsr").is_some());
    assert!(reg.get("zzz").is_none());
}

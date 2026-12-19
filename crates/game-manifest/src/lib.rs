//! Built-in game API endpoint registry.
//!
//! No local `manifests/*.json` files or static version strings are stored here;
//! live versions are always resolved directly from each official game API.

use std::collections::HashMap;

use dolphin_domain::{
    GameManifestSpec, GameOfficialLinks, GameOverviewMetadata, ManifestProviderKind,
};

const KURO_WUWA_DYNAMIC_INDEX_URL: &str = "https://prod-alicdn-gamestarter.kurogame.com/launcher/game/G153/50004_obOHXFrFanqsaIEOmuKroCcbZkQRBC7c/index.json";

fn str_vec(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| (*s).to_string()).collect()
}

/// Returns the built-in API endpoint specs for supported games and regions.
///
/// Every spec intentionally sets `latest_version: None` so update checks always
/// query the official live API instead of falling back to stale hardcoded versions.
pub fn builtin_game_manifests() -> Vec<GameManifestSpec> {
    let mut manifests = vec![
        GameManifestSpec {
            game_id: "genshin".to_string(),
            title: "Genshin Impact".to_string(),
            description: None,
            icon_url: None,
            provider: ManifestProviderKind::HoyoverseSophon,
            global_app_id: "gopR6Cufr3".to_string(),
            launcher_id: Some("VYTpXlbWo8".to_string()),
            endpoint_url: "https://sg-hyp-api.hoyoverse.com/hyp/hyp-connect/api/getGameBranches"
                .to_string(),
            secondary_endpoint_url: Some(
                "https://sg-public-api.hoyoverse.com/downloader/sophon_chunk/api/getBuild"
                    .to_string(),
            ),
            media_endpoint_url: Some(
                "https://sg-hyp-api.hoyoverse.com/hyp/hyp-connect/api/getAllGameBasicInfo"
                    .to_string(),
            ),
            extra_id: Some("main".to_string()),
            executable_rel_path: "GenshinImpact.exe".to_string(),
            default_preset_id: "genshin".to_string(),
            minimal_components: str_vec(&["game"]),
            exclude_prefixes: Vec::new(),
            version_marker_file: Some("config.ini".to_string()),
            latest_version: None,
            pack_index_urls: Vec::new(),
            media_image_url: None,
            overview: GameOverviewMetadata {
                publisher: Some("HoYoverse".to_string()),
                release_date: Some("2020-09-28".to_string()),
                latest_update: Some("2026-10-23".to_string()),
                text_languages: str_vec(&[
                    "English",
                    "Indonesian",
                    "Japanese",
                    "Korean",
                    "Chinese (Simplified)",
                    "Chinese (Traditional)",
                    "Spanish",
                    "French",
                    "German",
                    "Portuguese",
                    "Russian",
                    "Thai",
                    "Vietnamese",
                    "Italian",
                    "Turkish",
                ]),
                audio_languages: str_vec(&["English", "Japanese", "Korean", "Chinese"]),
                links: GameOfficialLinks {
                    website: Some("https://genshin.hoyoverse.com".to_string()),
                    youtube: Some("https://www.youtube.com/@GenshinImpact".to_string()),
                    discord: Some("https://discord.com/invite/genshinimpact".to_string()),
                    instagram: Some("https://www.instagram.com/genshinimpact".to_string()),
                },
            },
        },
        GameManifestSpec {
            game_id: "hsr".to_string(),
            title: "Honkai: Star Rail".to_string(),
            description: None,
            icon_url: None,
            provider: ManifestProviderKind::HoyoverseSophon,
            global_app_id: "4ziysqXOQ8".to_string(),
            launcher_id: Some("VYTpXlbWo8".to_string()),
            endpoint_url: "https://sg-hyp-api.hoyoverse.com/hyp/hyp-connect/api/getGameBranches"
                .to_string(),
            secondary_endpoint_url: Some(
                "https://sg-public-api.hoyoverse.com/downloader/sophon_chunk/api/getBuild"
                    .to_string(),
            ),
            media_endpoint_url: Some(
                "https://sg-hyp-api.hoyoverse.com/hyp/hyp-connect/api/getAllGameBasicInfo"
                    .to_string(),
            ),
            extra_id: Some("main".to_string()),
            executable_rel_path: "StarRail.exe".to_string(),
            default_preset_id: "hsr".to_string(),
            minimal_components: str_vec(&["game"]),
            exclude_prefixes: Vec::new(),
            version_marker_file: Some("config.ini".to_string()),
            latest_version: None,
            pack_index_urls: Vec::new(),
            media_image_url: None,
            overview: GameOverviewMetadata {
                publisher: Some("HoYoverse".to_string()),
                release_date: Some("2023-04-26".to_string()),
                latest_update: Some("2026-10-29".to_string()),
                text_languages: str_vec(&[
                    "English",
                    "Indonesian",
                    "Japanese",
                    "Korean",
                    "Chinese (Simplified)",
                    "Chinese (Traditional)",
                    "Spanish",
                    "French",
                    "German",
                    "Portuguese",
                    "Russian",
                    "Thai",
                    "Vietnamese",
                ]),
                audio_languages: str_vec(&["English", "Japanese", "Korean", "Chinese"]),
                links: GameOfficialLinks {
                    website: Some("https://hsr.hoyoverse.com".to_string()),
                    youtube: Some("https://www.youtube.com/@HonkaiStarRail".to_string()),
                    discord: Some("https://discord.com/invite/honkaistarrail".to_string()),
                    instagram: Some("https://www.instagram.com/honkaistarrail".to_string()),
                },
            },
        },
        GameManifestSpec {
            game_id: "zzz".to_string(),
            title: "Zenless Zone Zero".to_string(),
            description: None,
            icon_url: None,
            provider: ManifestProviderKind::HoyoverseSophon,
            global_app_id: "U5hbdsT9W7".to_string(),
            launcher_id: Some("VYTpXlbWo8".to_string()),
            endpoint_url: "https://sg-hyp-api.hoyoverse.com/hyp/hyp-connect/api/getGameBranches"
                .to_string(),
            secondary_endpoint_url: Some(
                "https://sg-public-api.hoyoverse.com/downloader/sophon_chunk/api/getBuild"
                    .to_string(),
            ),
            media_endpoint_url: Some(
                "https://sg-hyp-api.hoyoverse.com/hyp/hyp-connect/api/getAllGameBasicInfo"
                    .to_string(),
            ),
            extra_id: Some("main".to_string()),
            executable_rel_path: "ZenlessZoneZero.exe".to_string(),
            default_preset_id: "zzz".to_string(),
            minimal_components: str_vec(&["game"]),
            exclude_prefixes: Vec::new(),
            version_marker_file: Some("config.ini".to_string()),
            latest_version: None,
            pack_index_urls: Vec::new(),
            media_image_url: None,
            overview: GameOverviewMetadata {
                publisher: Some("HoYoverse".to_string()),
                release_date: Some("2024-07-04".to_string()),
                latest_update: Some("2026-09-28".to_string()),
                text_languages: str_vec(&[
                    "English",
                    "Indonesian",
                    "Japanese",
                    "Korean",
                    "Chinese (Simplified)",
                    "Chinese (Traditional)",
                    "Spanish",
                    "French",
                    "German",
                    "Portuguese",
                    "Russian",
                    "Thai",
                    "Vietnamese",
                ]),
                audio_languages: str_vec(&["English", "Japanese", "Korean", "Chinese"]),
                links: GameOfficialLinks {
                    website: Some("https://zenless.hoyoverse.com".to_string()),
                    youtube: Some("https://www.youtube.com/@ZZZ_Official".to_string()),
                    discord: Some("https://discord.com/invite/zenlesszonezero".to_string()),
                    instagram: Some("https://www.instagram.com/zzz.official.en".to_string()),
                },
            },
        },
        GameManifestSpec {
            game_id: "wuwa".to_string(),
            title: "Wuthering Waves".to_string(),
            description: None,
            icon_url: None,
            provider: ManifestProviderKind::KuroCdn,
            global_app_id: "G153".to_string(),
            launcher_id: None,
            endpoint_url: "https://hw-pcdownload-aws.aki-game.net/launcher/game/G153/50004/3.8.0/e79ed48f23f548028517adf8749ba73d/zip"
                .to_string(),
            secondary_endpoint_url: Some(KURO_WUWA_DYNAMIC_INDEX_URL.to_string()),
            media_endpoint_url: Some(
                "https://prod-alicdn-gamestarter.kurogame.com/launcher/game/50004_P7xcUZnEr1AXIGON25E6KjpOgTlVrg6e/G153/official/index.json"
                    .to_string(),
            ),
            extra_id: Some("50004_obOHXFrFanqsaIEOmuKroCcbZkQRBC7c".to_string()),
            executable_rel_path: "Client/Binaries/Win64/Client-Win64-Shipping.exe".to_string(),
            default_preset_id: "wuwa".to_string(),
            minimal_components: Vec::new(),
            exclude_prefixes: Vec::new(),
            version_marker_file: None,
            latest_version: None,
            pack_index_urls: str_vec(&[
                "https://hw-pcdownload-aws.aki-game.net/launcher/game/G153/50004/3.8.0/e79ed48f23f548028517adf8749ba73d/common/indexFile.json",
            ]),
            media_image_url: None,
            overview: GameOverviewMetadata {
                publisher: Some("Kuro Games".to_string()),
                release_date: Some("2024-05-23".to_string()),
                latest_update: Some("2026-10-16".to_string()),
                text_languages: str_vec(&[
                    "English",
                    "Japanese",
                    "Korean",
                    "Chinese (Simplified)",
                    "Chinese (Traditional)",
                    "Spanish",
                    "French",
                    "German",
                ]),
                audio_languages: str_vec(&["English", "Japanese", "Korean", "Chinese"]),
                links: GameOfficialLinks {
                    website: Some("https://wutheringwaves.kurogames.com".to_string()),
                    youtube: Some("https://www.youtube.com/@WutheringWaves".to_string()),
                    discord: Some("https://discord.com/invite/wutheringwaves".to_string()),
                    instagram: Some("https://www.instagram.com/wuthering_waves".to_string()),
                },
            },
        },
        GameManifestSpec {
            game_id: "hi3".to_string(),
            title: "Honkai Impact 3rd".to_string(),
            description: None,
            icon_url: None,
            provider: ManifestProviderKind::HoyoverseSophon,
            global_app_id: "5TIVvvcwtM".to_string(),
            launcher_id: Some("VYTpXlbWo8".to_string()),
            endpoint_url: "https://sg-hyp-api.hoyoverse.com/hyp/hyp-connect/api/getGameBranches"
                .to_string(),
            secondary_endpoint_url: Some(
                "https://sg-public-api.hoyoverse.com/downloader/sophon_chunk/api/getBuild"
                    .to_string(),
            ),
            media_endpoint_url: Some(
                "https://sg-hyp-api.hoyoverse.com/hyp/hyp-connect/api/getAllGameBasicInfo"
                    .to_string(),
            ),
            extra_id: Some("main".to_string()),
            executable_rel_path: "BH3.exe".to_string(),
            default_preset_id: "hi3".to_string(),
            minimal_components: str_vec(&["game", "asb"]),
            exclude_prefixes: Vec::new(),
            version_marker_file: Some("config.ini".to_string()),
            latest_version: None,
            pack_index_urls: Vec::new(),
            media_image_url: Some(
                "https://launcher-webstatic.hoyoverse.com/launcher-public/2026/10/19/3109441a7f86bd6d0421dd9617292ac7_3664536778922094228.webp"
                    .to_string(),
            ),
            overview: GameOverviewMetadata {
                publisher: Some("HoYoverse".to_string()),
                release_date: Some("2016-10-14".to_string()),
                latest_update: Some("2026-10-19".to_string()),
                text_languages: str_vec(&[
                    "English",
                    "Indonesian",
                    "Japanese",
                    "Korean",
                    "Chinese (Simplified)",
                    "Chinese (Traditional)",
                    "French",
                    "German",
                    "Thai",
                    "Vietnamese",
                ]),
                audio_languages: str_vec(&["Japanese", "Chinese"]),
                links: GameOfficialLinks {
                    website: Some("https://honkaiimpact3.hoyoverse.com".to_string()),
                    youtube: Some("https://www.youtube.com/@HonkaiImpact3rd".to_string()),
                    discord: Some("https://discord.com/invite/hi3".to_string()),
                    instagram: Some("https://www.instagram.com/honkaiimpact3rd".to_string()),
                },
            },
        },
        GameManifestSpec {
            game_id: "pgr".to_string(),
            title: "Punishing: Gray Raven".to_string(),
            description: None,
            icon_url: None,
            provider: ManifestProviderKind::KuroCdn,
            global_app_id: "G143".to_string(),
            launcher_id: None,
            endpoint_url: "https://prod-alicdn-gamestarter.kurogame.com/launcher/game/G143/50015_LWdk9D2Ep9mpJmqBZZkcPBU2YNraEWBQ/index.json"
                .to_string(),
            secondary_endpoint_url: None,
            media_endpoint_url: Some(
                "https://prod-alicdn-gamestarter.kurogame.com/launcher/game/50004_P7xcUZnEr1AXIGON25E6KjpOgTlVrg6e/G143/en/index.json"
                    .to_string(),
            ),
            extra_id: Some("50015_LWdk9D2Ep9mpJmqBZZkcPBU2YNraEWBQ".to_string()),
            executable_rel_path: "PGR.exe".to_string(),
            default_preset_id: "pgr".to_string(),
            minimal_components: Vec::new(),
            exclude_prefixes: Vec::new(),
            version_marker_file: None,
            latest_version: None,
            pack_index_urls: Vec::new(),
            media_image_url: None,
            overview: GameOverviewMetadata {
                publisher: Some("Kuro Games".to_string()),
                release_date: Some("2021-07-16".to_string()),
                latest_update: Some("2026-10-15".to_string()),
                text_languages: str_vec(&[
                    "English",
                    "Japanese",
                    "Korean",
                    "Chinese (Simplified)",
                    "Chinese (Traditional)",
                ]),
                audio_languages: str_vec(&["English", "Japanese", "Chinese"]),
                links: GameOfficialLinks {
                    website: Some("https://pgr.kurogame.net".to_string()),
                    youtube: Some("https://www.youtube.com/@PunishingGrayRaven".to_string()),
                    discord: Some("https://discord.com/invite/pgr".to_string()),
                    instagram: None,
                },
            },
        },
        GameManifestSpec {
            game_id: "endfield".to_string(),
            title: "Arknights: Endfield".to_string(),
            description: Some(
                "3D real-time strategy RPG set on the frontier moon of Talos-II, combining squad combat with automated industrial base building."
                    .to_string(),
            ),
            icon_url: None,
            provider: ManifestProviderKind::GryphlineCdn,
            global_app_id: "YDUTE5gscDZ229CW".to_string(),
            launcher_id: None,
            endpoint_url: "https://launcher.gryphline.com/api/game/get_latest?appcode=YDUTE5gscDZ229CW&channel=6&sub_channel=6"
                .to_string(),
            secondary_endpoint_url: None,
            media_endpoint_url: Some(
                "https://launcher.gryphline.com/api/proxy/web/batch_proxy".to_string(),
            ),
            extra_id: None,
            executable_rel_path: "Endfield.exe".to_string(),
            default_preset_id: "endfield".to_string(),
            minimal_components: Vec::new(),
            exclude_prefixes: Vec::new(),
            version_marker_file: None,
            latest_version: None,
            pack_index_urls: Vec::new(),
            media_image_url: Some(
                "https://gl-utils-public.hg-cdn.com/hg-utils/prod/eppcsuwqpaueijqk/YDUTE5gscDZ229CW/b7/c2/b7c23b1626958a976a6140fe27a3621b.webp"
                    .to_string(),
            ),
            overview: GameOverviewMetadata {
                publisher: Some("GRYPHLINE".to_string()),
                release_date: Some("2026-01-22".to_string()),
                latest_update: Some("2026-11-18".to_string()),
                text_languages: str_vec(&[
                    "English",
                    "Japanese",
                    "Korean",
                    "Chinese (Simplified)",
                    "Chinese (Traditional)",
                    "Spanish",
                    "French",
                    "German",
                    "Portuguese",
                    "Russian",
                    "Indonesian",
                    "Thai",
                    "Vietnamese",
                ]),
                audio_languages: str_vec(&["English", "Japanese", "Korean", "Chinese"]),
                links: GameOfficialLinks {
                    website: Some("https://endfield.gryphline.com/".to_string()),
                    youtube: Some("https://www.youtube.com/@ArknightsEndfield".to_string()),
                    discord: Some("https://discord.gg/akendfield".to_string()),
                    instagram: None,
                },
            },
        },
        GameManifestSpec {
            game_id: "nte".to_string(),
            title: "Neverness to Everness".to_string(),
            description: Some(
                "Supernatural urban open-world RPG set in Hethereau, blending anomaly investigations with fast-paced Esper combat."
                    .to_string(),
            ),
            icon_url: None,
            provider: ManifestProviderKind::PerfectWorldCdn,
            global_app_id: "3000001".to_string(),
            launcher_id: None,
            endpoint_url: "https://ntecdn1.perfectworld.com/clientRes".to_string(),
            secondary_endpoint_url: Some(
                "https://ntecdn2.perfectworld.com/clientRes".to_string(),
            ),
            media_endpoint_url: None,
            extra_id: Some("PC_140".to_string()),
            executable_rel_path: "Client/WindowsNoEditor/HT/Binaries/Win64/HTGame.exe".to_string(),
            default_preset_id: "nte".to_string(),
            minimal_components: Vec::new(),
            exclude_prefixes: Vec::new(),
            version_marker_file: None,
            latest_version: None,
            pack_index_urls: Vec::new(),
            media_image_url: Some(
                "https://ntecdn2.perfectworld.com/hd/publish_PC/launcher/1.0.8.1102_4/ResFilesM/3000001/bgimgs/bg_0.png.zip"
                    .to_string(),
            ),
            overview: GameOverviewMetadata {
                publisher: Some("Perfect World Games / Hotta Studio".to_string()),
                release_date: Some("2026-04-29".to_string()),
                latest_update: Some("2026-11-20".to_string()),
                text_languages: str_vec(&[
                    "English",
                    "Japanese",
                    "Korean",
                    "Chinese (Simplified)",
                    "Chinese (Traditional)",
                    "Spanish",
                    "French",
                    "German",
                    "Portuguese",
                    "Russian",
                    "Indonesian",
                    "Thai",
                    "Vietnamese",
                ]),
                audio_languages: str_vec(&["English", "Japanese", "Korean", "Chinese"]),
                links: GameOfficialLinks {
                    website: Some("https://nte.perfectworld.com/".to_string()),
                    youtube: Some("https://www.youtube.com/@NevernesstoEverness".to_string()),
                    discord: Some("https://discord.com/invite/ntegame".to_string()),
                    instagram: None,
                },
            },
        },
        GameManifestSpec {
            game_id: "silver_palace".to_string(),
            title: "Silver Palace".to_string(),
            description: Some(
                "Victorian fantasy open-world detective action RPG set in the metropolis of Silvernia, blending mystery investigations with stylish squad combat."
                    .to_string(),
            ),
            icon_url: None,
            provider: ManifestProviderKind::ElementaCdn,
            global_app_id: "silver".to_string(),
            launcher_id: None,
            endpoint_url: "https://launch-server-ob.silverpalacegame.com".to_string(),
            secondary_endpoint_url: Some(
                "https://launch-server-ob.elementagames.com".to_string(),
            ),
            media_endpoint_url: None,
            extra_id: Some("Release:glb_release:official".to_string()),
            executable_rel_path:
                "SilverPalace/Binaries/Win64/SilverPalaceClient-Win64-Shipping.exe".to_string(),
            default_preset_id: "silver_palace".to_string(),
            minimal_components: Vec::new(),
            exclude_prefixes: Vec::new(),
            version_marker_file: Some("SilverPalace/Saved/Version/Version.txt".to_string()),
            latest_version: None,
            pack_index_urls: Vec::new(),
            media_image_url: None,
            overview: GameOverviewMetadata {
                publisher: Some("Elementa Games".to_string()),
                release_date: Some("2026-12-14".to_string()),
                latest_update: Some("2026-12-14".to_string()),
                text_languages: str_vec(&[
                    "English",
                    "Japanese",
                    "Korean",
                    "Chinese (Simplified)",
                    "Chinese (Traditional)",
                    "Spanish",
                    "French",
                    "German",
                    "Portuguese",
                    "Russian",
                    "Indonesian",
                    "Thai",
                ]),
                audio_languages: str_vec(&["English", "Japanese", "Korean", "Chinese"]),
                links: GameOfficialLinks {
                    website: Some("https://silverpalace.elementagames.com/en-us".to_string()),
                    youtube: Some("https://www.youtube.com/@SilverPalace-Official".to_string()),
                    discord: Some("https://discord.gg/silverpalace".to_string()),
                    instagram: Some("https://www.instagram.com/silverpalace_official/".to_string()),
                },
            },
        },
        GameManifestSpec {
            game_id: "aniimo".to_string(),
            title: "Aniimo".to_string(),
            description: Some(
                "Open-world creature-catching action RPG set in the vibrant world of Idyll, where you befriend, transform into, and battle alongside magical Aniimo."
                    .to_string(),
            ),
            icon_url: None,
            provider: ManifestProviderKind::FunplusCdn,
            global_app_id: "worldx.global.prod".to_string(),
            launcher_id: None,
            endpoint_url: "https://pc-client-api.funplus.com/api/version/list?game_project=worldx_global&primitive_game_id=worldx.global.prod&d=1"
                .to_string(),
            secondary_endpoint_url: Some(
                "https://pc-client-api-backup.funplus.com/api/version/list?game_project=worldx_global&primitive_game_id=worldx.global.prod&d=1"
                    .to_string(),
            ),
            media_endpoint_url: None,
            extra_id: Some("worldx_global".to_string()),
            executable_rel_path: "Aniimo.exe".to_string(),
            default_preset_id: "aniimo".to_string(),
            minimal_components: Vec::new(),
            exclude_prefixes: Vec::new(),
            version_marker_file: None,
            latest_version: None,
            pack_index_urls: Vec::new(),
            media_image_url: Some(
                "https://kg-web-cdn.akamaized.net/master/official-website/worldx_office_frontend/images/version-reservation/hero-s2/pc/background-20261130.webp"
                    .to_string(),
            ),
            overview: GameOverviewMetadata {
                publisher: Some("Pawprint Studio / KingsGroup".to_string()),
                release_date: Some("2026-10-16".to_string()),
                latest_update: Some("2026-12-09".to_string()),
                text_languages: str_vec(&[
                    "English",
                    "Indonesian",
                    "Japanese",
                    "Korean",
                    "Chinese (Simplified)",
                    "Chinese (Traditional)",
                    "German",
                    "Spanish",
                    "French",
                    "Portuguese",
                    "Russian",
                    "Thai",
                ]),
                audio_languages: str_vec(&["English", "Japanese", "Korean", "Chinese"]),
                links: GameOfficialLinks {
                    website: Some("https://www.aniimo.com/".to_string()),
                    youtube: Some("https://www.youtube.com/@Aniimo_EN".to_string()),
                    discord: Some("https://discord.com/invite/aniimo".to_string()),
                    instagram: Some("https://www.instagram.com/aniimo_en".to_string()),
                },
            },
        },
        GameManifestSpec {
            game_id: "petit_planet".to_string(),
            title: "Petit Planet".to_string(),
            description: None,
            icon_url: None,
            provider: ManifestProviderKind::HoyoverseSophon,
            global_app_id: "viiywh5G2H".to_string(),
            launcher_id: Some("VYTpXlbWo8".to_string()),
            endpoint_url: "https://sg-hyp-api.hoyoverse.com/hyp/hyp-connect/api/getGameBranches"
                .to_string(),
            secondary_endpoint_url: Some(
                "https://sg-public-api.hoyoverse.com/downloader/sophon_chunk/api/getBuild"
                    .to_string(),
            ),
            media_endpoint_url: Some(
                "https://sg-hyp-api.hoyoverse.com/hyp/hyp-connect/api/getAllGameBasicInfo"
                    .to_string(),
            ),
            extra_id: Some("main".to_string()),
            executable_rel_path: "PetitPlanet.exe".to_string(),
            default_preset_id: "petit_planet".to_string(),
            minimal_components: str_vec(&["game"]),
            exclude_prefixes: Vec::new(),
            version_marker_file: Some("config.ini".to_string()),
            latest_version: None,
            pack_index_urls: Vec::new(),
            media_image_url: None,
            overview: GameOverviewMetadata {
                publisher: Some("HoYoverse".to_string()),
                release_date: Some("2026-12-04".to_string()),
                latest_update: Some("2026-12-04".to_string()),
                text_languages: str_vec(&[
                    "English",
                    "Indonesian",
                    "Japanese",
                    "Korean",
                    "Chinese (Simplified)",
                    "Chinese (Traditional)",
                    "Spanish",
                    "French",
                    "German",
                    "Portuguese",
                    "Russian",
                    "Thai",
                    "Vietnamese",
                    "Italian",
                    "Turkish",
                ]),
                audio_languages: str_vec(&["English", "Japanese", "Korean", "Chinese"]),
                links: GameOfficialLinks {
                    website: Some("https://planet.hoyoverse.com".to_string()),
                    youtube: Some("https://www.youtube.com/@PetitPlanetGame".to_string()),
                    discord: Some("https://discord.com/invite/petitplanetofficial".to_string()),
                    instagram: Some("https://www.instagram.com/petitplanetgame".to_string()),
                },
            },
        },
        GameManifestSpec {
            game_id: "arknights".to_string(),
            title: "Arknights".to_string(),
            description: None,
            icon_url: None,
            provider: ManifestProviderKind::YostarCdn,
            global_app_id: "Arknights_EN".to_string(),
            launcher_id: None,
            endpoint_url: "https://api-launcher-en.yo-star.com".to_string(),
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
            media_image_url: None,
            overview: GameOverviewMetadata {
                publisher: Some("Yostar Games / Hypergryph".to_string()),
                release_date: Some("2020-01-16".to_string()),
                latest_update: Some("2026-08-13".to_string()),
                text_languages: str_vec(&["English", "Japanese", "Korean", "Chinese (Simplified)"]),
                audio_languages: str_vec(&["English", "Japanese", "Korean", "Chinese"]),
                links: GameOfficialLinks {
                    website: Some("https://www.arknights.global/".to_string()),
                    youtube: Some("https://www.youtube.com/@ArknightsOfficialYostar".to_string()),
                    discord: Some("https://discord.com/invite/arknights".to_string()),
                    instagram: Some("https://www.instagram.com/arknights_messenger_official".to_string()),
                },
            },
        },
        GameManifestSpec {
            game_id: "stella_sora".to_string(),
            title: "Stella Sora".to_string(),
            description: None,
            icon_url: None,
            provider: ManifestProviderKind::YostarCdn,
            global_app_id: "StellaSora_EN".to_string(),
            launcher_id: None,
            endpoint_url: "https://api-launcher-en.yo-star.com".to_string(),
            secondary_endpoint_url: None,
            media_endpoint_url: None,
            extra_id: None,
            executable_rel_path: "StellaSora.exe".to_string(),
            default_preset_id: "stella_sora".to_string(),
            minimal_components: Vec::new(),
            exclude_prefixes: Vec::new(),
            version_marker_file: None,
            latest_version: None,
            pack_index_urls: Vec::new(),
            media_image_url: None,
            overview: GameOverviewMetadata {
                publisher: Some("Yostar Games".to_string()),
                release_date: Some("2025-10-19".to_string()),
                latest_update: Some("2026-12-01".to_string()),
                text_languages: str_vec(&[
                    "English",
                    "Japanese",
                    "Korean",
                    "Chinese (Simplified)",
                    "Chinese (Traditional)",
                ]),
                audio_languages: str_vec(&["Japanese"]),
                links: GameOfficialLinks {
                    website: Some("https://stellasora.global/".to_string()),
                    youtube: Some("https://www.youtube.com/@StellaSoraEN".to_string()),
                    discord: Some("https://discord.com/invite/stellasoraofficial".to_string()),
                    instagram: None,
                },
            },
        },
        GameManifestSpec {
            game_id: "gfl2".to_string(),
            title: "Girls' Frontline 2: Exilium".to_string(),
            description: None,
            icon_url: None,
            provider: ManifestProviderKind::SunbornCdn,
            global_app_id: "gfl2_us".to_string(),
            launcher_id: None,
            endpoint_url: "https://gf2-launcher-us.sunborngame.com/flexible_config".to_string(),
            secondary_endpoint_url: Some(
                "https://gf2-launcher-us.sunborngame.com/check_update".to_string(),
            ),
            media_endpoint_url: None,
            extra_id: None,
            executable_rel_path: "GF2_Exilium.exe".to_string(),
            default_preset_id: "gfl2".to_string(),
            minimal_components: Vec::new(),
            exclude_prefixes: Vec::new(),
            version_marker_file: None,
            latest_version: None,
            pack_index_urls: Vec::new(),
            media_image_url: None,
            overview: GameOverviewMetadata {
                publisher: Some("Darkwinter / Sunborn".to_string()),
                release_date: Some("2024-12-03".to_string()),
                latest_update: Some("2026-10-20".to_string()),
                text_languages: str_vec(&["English", "Chinese (Simplified)", "Chinese (Traditional)", "Japanese", "Korean"]),
                audio_languages: str_vec(&["Japanese", "Chinese", "Korean"]),
                links: GameOfficialLinks {
                    website: Some("https://gf2exilium.sunborngame.com/".to_string()),
                    youtube: Some("https://www.youtube.com/@GFL2EXILIUM".to_string()),
                    discord: Some("https://discord.gg/gfl2".to_string()),
                    instagram: None,
                },
            },
        },
    ];
    let silver_palace = manifests
        .iter()
        .find(|spec| spec.game_id == "silver_palace")
        .expect("built-in Silver Palace manifest");
    manifests.push(GameManifestSpec {
        game_id: "silver_palace_cn".to_string(),
        title: "白银之城 (Silver Palace CN)".to_string(),
        endpoint_url: "https://launch-server-ob.leyuansu.com".to_string(),
        secondary_endpoint_url: None,
        extra_id: Some("Release:cn_release:official".to_string()),
        overview: GameOverviewMetadata {
            publisher: Some("乐元素".to_string()),
            release_date: Some("2026-12-14".to_string()),
            text_languages: str_vec(&["Chinese (Simplified)"]),
            audio_languages: silver_palace.overview.audio_languages.clone(),
            links: GameOfficialLinks {
                website: Some("https://www.silverpalace.cn/zh-cn/entrance".to_string()),
                ..Default::default()
            },
            ..Default::default()
        },
        ..silver_palace.clone()
    });
    manifests
}

/// Registry of built-in and custom game API endpoint specifications.
#[derive(Debug, Clone, Default)]
pub struct GameManifestRegistry {
    specs: HashMap<String, GameManifestSpec>,
    order: Vec<String>,
}

impl GameManifestRegistry {
    pub fn from_builtin() -> Self {
        let mut reg = Self::default();
        for spec in builtin_game_manifests() {
            reg.insert(spec);
        }
        reg
    }

    pub fn from_specs(specs: Vec<GameManifestSpec>) -> Self {
        let mut reg = Self::default();
        for spec in specs {
            reg.insert(spec);
        }
        reg
    }

    fn insert(&mut self, spec: GameManifestSpec) {
        if !self.specs.contains_key(&spec.game_id) {
            self.order.push(spec.game_id.clone());
        }
        self.specs.insert(spec.game_id.clone(), spec);
    }

    pub fn get(&self, game_id: &str) -> Option<&GameManifestSpec> {
        self.specs.get(game_id)
    }

    pub fn all(&self) -> Vec<&GameManifestSpec> {
        self.order
            .iter()
            .filter_map(|id| self.specs.get(id))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_builtin_manifests_include_overview_metadata_and_no_static_versions() {
        let manifests = builtin_game_manifests();
        assert_eq!(manifests.len(), 15);
        for spec in &manifests {
            assert!(
                spec.latest_version.is_none(),
                "{} must not hardcode static latest_version",
                spec.game_id
            );
            assert!(
                spec.overview.publisher.is_some(),
                "{} missing overview.publisher",
                spec.game_id
            );
            assert!(
                spec.overview.release_date.is_some(),
                "{} missing overview.release_date",
                spec.game_id
            );
            assert!(
                !spec.overview.text_languages.is_empty(),
                "{} missing overview.text_languages",
                spec.game_id
            );
            assert!(
                !spec.overview.audio_languages.is_empty(),
                "{} missing overview.audio_languages",
                spec.game_id
            );
            assert!(
                spec.overview.links.website.is_some(),
                "{} missing overview.links.website",
                spec.game_id
            );
        }
    }
}

//! Shared test helper (0.1.3): builds a small but fully valid `.rsmstage` pack.
//! Used by rsm-core `tests/fast_open.rs` and by rsm-manager unit tests via `#[path]`.
#![allow(dead_code, clippy::too_many_arguments)]

use std::fs;
use std::path::{Path, PathBuf};

use rsm_core::pack::PackSpec;
use rsm_registry::{LevelCard, LocationCard, MenuCard, TextureEntry, TrackCard, VariantCard};

pub fn build_test_rsmstage(
    work_dir: &Path,
    rally_id: &str,
    stage_id: &str,
    build_number: &str,
    rally_row: &str,
    rally_name: &str,
    track_row: &str,
    track_name: &str,
    legacy_replaces: Option<Vec<String>>,
    stage_payload_bytes: usize,
) -> PathBuf {
    let stage_dir = work_dir.join(format!("src_{rally_id}_{stage_id}_{build_number}"));
    fs::create_dir_all(&stage_dir).unwrap();

    let stem = format!("zz_rsm_{rally_id}_{stage_id}_P");
    let rel_path = format!("acr/Content/RSM/{rally_id}/{stage_id}/{track_row}.umap");
    let mut pkgs = vec![rsm_registry::PackageToPack {
        chunk_id_be: rsm_registry::ue_package_chunk_id_be(&rel_path),
        relative_path: rel_path,
        imported_packages: vec![],
        data: format!("STAGE_{stem}_{build_number}").into_bytes(),
    }];
    // Optional filler packages (each small, like real cooked chunks) so the .ucas spans
    // several 1 MiB read chunks of the pipelined hasher.
    let mut left = stage_payload_bytes;
    let mut k = 0usize;
    while left > 0 {
        let n = left.min(4_000); // non-Zen chunks above 4 KiB are refused by the sandbox
        let rel = format!("acr/Content/RSM/{rally_id}/{stage_id}/Filler/F{k}.uasset");
        pkgs.push(rsm_registry::PackageToPack {
            chunk_id_be: rsm_registry::ue_package_chunk_id_be(&rel),
            relative_path: rel,
            imported_packages: vec![],
            data: (0..n).map(|i| ((i + k) % 251) as u8).collect(),
        });
        left -= n;
        k += 1;
    }
    let (utoc, ucas, pak) =
        rsm_registry::write_uncompressed_registry_container(&stage_dir, &stem, &pkgs).unwrap();
    let cover = stage_dir.join("01_cover.png");
    let card_path = stage_dir.join("menu_card.json");
    fs::write(&cover, b"\x89PNG\r\n\x1a\nFAKE_COVER").unwrap();

    let variant_row = format!("{track_row}FullForward");
    let ui_root = format!("/Game/RSM/{rally_id}/{stage_id}/UI");
    let card = MenuCard {
        format_version: 1,
        channel: rsm_registry::StageChannel::Release,
        menu_art_approved: None,
        menu_art_approved_by: None,
        menu_art_approved_at_utc: None,
        surface: None,
        stage_order: None,
        level: LevelCard {
            row_name: track_row.to_string(),
            template_row: "WelesS4HafrenSouth".to_string(),
            package_path: format!("/Game/RSM/{rally_id}/{stage_id}/{track_row}"),
            asset_name: track_row.to_string(),
        },
        location: LocationCard {
            row_name: rally_row.to_string(),
            location_id: None,
            template_row: "Alsace".to_string(),
            surface: None,
            name: rally_name.to_string(),
            history_and_trivia: format!("Rally {rally_name}."),
            logo: Some(TextureEntry {
                row_name: rally_row.to_string(),
                template_row: "Alsace".to_string(),
                package_path: format!("{ui_root}/T_{rally_row}Logo"),
                asset_name: format!("T_{rally_row}Logo"),
            }),
            background: Some(TextureEntry {
                row_name: rally_row.to_string(),
                template_row: "Alsace".to_string(),
                package_path: format!("{ui_root}/T_{rally_row}Bg"),
                asset_name: format!("T_{rally_row}Bg"),
            }),
            country_row: None,
            custom_country: None,
        },
        track: TrackCard {
            row_name: track_row.to_string(),
            template_row: "WalesS4HafrenSouth".to_string(),
            name: track_name.to_string(),
            map_texture_row: Some(format!("{track_row}Track")),
            track_image_row: Some(format!("{track_row}Background")),
            lobby_track_image_row: Some(format!("{track_row}Background")),
        },
        variants: vec![VariantCard {
            row_name: variant_row.clone(),
            template_row: "WelesS4HafrenSouthFullForward".to_string(),
            surface_template_row: "AlsaceS2MunsterFullForward".to_string(),
            surface: None,
            name: stage_id.to_uppercase(),
            stage_name: track_name.to_string(),
            length_km: 10.3,
            average_road_width_m: 4.3,
            elevation_min_m: 355.2,
            elevation_max_m: 594.9,
            elevation_start_m: 576.8,
            start_lat: 44.4898,
            start_lon: 2.7112,
            sectors_km: vec![3.465, 3.5, 3.318],
            variant_image_row: Some(format!("{variant_row}_VariantImage")),
            lobby_variant_image_row: Some(format!("{variant_row}_Lobby")),
            map_small_row: Some(format!("{variant_row}_VariantMap")),
            elevation_map_row: Some(format!("{variant_row}_Elevation")),
            weather_config_row: None,
            surface_shares: None,
            sector_surfaces: None,
        }],
        tracks_textures: vec![
            TextureEntry {
                row_name: format!("{track_row}Track"),
                template_row: "HafrenSouthTrack".to_string(),
                package_path: format!("{ui_root}/T_{stage_id}StageMap"),
                asset_name: format!("T_{stage_id}StageMap"),
            },
            TextureEntry {
                row_name: format!("{track_row}Background"),
                template_row: "HafrenSouthBackground".to_string(),
                package_path: format!("{ui_root}/T_{stage_id}StageBackdrop"),
                asset_name: format!("T_{stage_id}StageBackdrop"),
            },
            TextureEntry {
                row_name: format!("{variant_row}_VariantImage"),
                template_row: "Wales_Severn".to_string(),
                package_path: format!("{ui_root}/T_{stage_id}StageBanner"),
                asset_name: format!("T_{stage_id}StageBanner"),
            },
            TextureEntry {
                row_name: format!("{variant_row}_Lobby"),
                template_row: "Afon_Lobby".to_string(),
                package_path: format!("{ui_root}/T_{stage_id}StageLobby"),
                asset_name: format!("T_{stage_id}StageLobby"),
            },
            TextureEntry {
                row_name: format!("{variant_row}_VariantMap"),
                template_row: "HafrenSouthFullForward_VariantMap".to_string(),
                package_path: format!("{ui_root}/T_{stage_id}StageMapSmall"),
                asset_name: format!("T_{stage_id}StageMapSmall"),
            },
            TextureEntry {
                row_name: format!("{variant_row}_Elevation"),
                template_row: "HafrenSouthFullForward_Elevation".to_string(),
                package_path: format!("{ui_root}/T_{stage_id}StageElevation"),
                asset_name: format!("T_{stage_id}StageElevation"),
            },
        ],
        loading_screen: None,
        terrain_accuracy: None,
    };
    fs::write(&card_path, serde_json::to_vec_pretty(&card).unwrap()).unwrap();

    let spec = PackSpec {
        stage_id: stage_id.to_string(),
        rally_id: rally_id.to_string(),
        stage_name: track_name.to_string(),
        rally_name: rally_name.to_string(),
        build_number: build_number.parse().unwrap(),
        display_label: Some("1.0".to_string()),
        rsm_version: "0.9.4".to_string(),
        game_build_id: "26756580".to_string(),
        maker_name: "Rally Studio Maker".to_string(),
        maker_url: Some("https://ko-fi.com/cortomaltess".to_string()),
        summary: Some("Integration test stage.".to_string()),
        legacy_replaces,
        files: vec![
            ("menu_card.json".to_string(), card_path),
            ("media/01_cover.png".to_string(), cover),
            (format!("stage/{stem}.pak"), pak),
            (format!("stage/{stem}.utoc"), utoc),
            (format!("stage/{stem}.ucas"), ucas),
        ],
    };

    let out_path = work_dir.join(format!("{rally_id}_{stage_id}_{build_number}.rsmstage"));
    rsm_core::pack::pack_stage_draft(&spec, &out_path).unwrap();
    out_path
}


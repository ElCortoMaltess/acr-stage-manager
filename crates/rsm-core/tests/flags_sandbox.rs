//! Custom flag texture sandbox, stock-path rejection, JSON compatibility, and `proptest` suites
//! for `rsm-core` (Stage Manager `0.1.4`).

use std::fs;
use std::path::PathBuf;

use proptest::prelude::*;
use rsm_core::game::scan_mods_dir;
use rsm_core::pack::{
    allowed_utoc_game_prefixes, is_stock_ui_package_path, pack_stage_draft,
    validate_flag_chunk_size, validate_menu_card_art, validate_menu_card_level_prefix,
    validate_rsmstage, validate_utoc_sandbox, PackSpec, MAX_FLAG_TEXTURE_CHUNK_BYTES,
    MIN_FLAG_TEXTURE_CHUNK_BYTES,
};
use rsm_core::RsmError;
use rsm_registry::zen_pkg::{EXPECTED_HASH_VERSION, PACKAGE_FILE_TAG};
use rsm_registry::{
    ue_package_chunk_id_be, write_uncompressed_registry_container, CustomCountryCard,
    FlagTextureCard, LevelCard, LocationCard, MenuCard, PackageToPack, StageChannel, TextureEntry,
    TrackCard, VariantCard,
};
use tempfile::TempDir;

/// Build a minimal valid UE5 Zen package (`bHasVersioningInfo=0`) containing `names` in its NameMap,
/// padded to `target_size` bytes (valid export body bytes before the trailing `PACKAGE_FILE_TAG`).
fn build_zen_package_sized(names: &[&str], target_size: usize) -> Vec<u8> {
    let mut str_bytes = Vec::new();
    let mut headers = Vec::new();
    let mut hashes = Vec::new();
    for &s in names {
        hashes.push(rsm_registry::cityhash::ue_name_hash(s));
        let len = s.len();
        let b0 = ((len >> 8) & 0x7f) as u8;
        let b1 = (len & 0xff) as u8;
        headers.push(u16::from_le_bytes([b0, b1]));
        str_bytes.extend_from_slice(s.as_bytes());
    }
    let mut namemap = Vec::new();
    namemap.extend_from_slice(&(names.len() as u32).to_le_bytes());
    namemap.extend_from_slice(&(str_bytes.len() as u32).to_le_bytes());
    namemap.extend_from_slice(&EXPECTED_HASH_VERSION.to_le_bytes());
    for h in hashes {
        namemap.extend_from_slice(&h.to_le_bytes());
    }
    for hdr in headers {
        namemap.extend_from_slice(&hdr.to_le_bytes());
    }
    namemap.extend_from_slice(&str_bytes);

    let imp_pub_off = (60 + namemap.len()) as u32;
    let header_size = imp_pub_off + 72;
    let export_len = target_size.saturating_sub(header_size as usize + 4);

    let mut summary = [0u32; 15];
    summary[0] = 0;
    summary[1] = header_size;
    summary[6] = imp_pub_off;
    summary[8] = imp_pub_off;
    summary[9] = header_size;

    let mut out = Vec::with_capacity(header_size as usize + export_len + 4);
    for v in summary {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&namemap);
    out.resize(header_size as usize, 0);
    // Write CookedSerialSize into ExportMap[0]
    let exp_off = imp_pub_off as usize;
    out[exp_off + 8..exp_off + 16].copy_from_slice(&(export_len as u64).to_le_bytes());
    out.resize(header_size as usize + export_len, 0xAA);
    out.extend_from_slice(&PACKAGE_FILE_TAG.to_le_bytes());
    out
}

fn make_card_with_country(
    rally_id: &str,
    stage_id: &str,
    track_row: &str,
    country_row: Option<&str>,
    custom_country: Option<CustomCountryCard>,
) -> MenuCard {
    let variant_row = format!("{track_row}FullForward");
    let ui_root = format!("/Game/RSM/{rally_id}/{stage_id}/UI");
    MenuCard {
        format_version: 1,
        channel: StageChannel::Release,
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
            row_name: "TourDeCorse".to_string(),
            location_id: Some("tour_de_corse".to_string()),
            template_row: "Alsace".to_string(),
            surface: None,
            name: "Tour de Corse".to_string(),
            history_and_trivia: "Custom regional flag test.".to_string(),
            logo: Some(TextureEntry {
                row_name: "TourDeCorse".to_string(),
                template_row: "Alsace".to_string(),
                package_path: format!("{ui_root}/T_Logo"),
                asset_name: "T_Logo".to_string(),
            }),
            background: Some(TextureEntry {
                row_name: "TourDeCorse".to_string(),
                template_row: "Alsace".to_string(),
                package_path: format!("{ui_root}/T_Bg"),
                asset_name: "T_Bg".to_string(),
            }),
            country_row: country_row.map(str::to_string),
            custom_country,
        },
        track: TrackCard {
            row_name: track_row.to_string(),
            template_row: "WalesS4HafrenSouth".to_string(),
            name: "SS1".to_string(),
            map_texture_row: Some(format!("{track_row}Track")),
            track_image_row: Some(format!("{track_row}Bg")),
            lobby_track_image_row: Some(format!("{track_row}Bg")),
        },
        variants: vec![VariantCard {
            row_name: variant_row.clone(),
            template_row: "WelesS4HafrenSouthFullForward".to_string(),
            surface_template_row: "AlsaceS2MunsterFullForward".to_string(),
            surface: None,
            name: "SS1".to_string(),
            stage_name: "SS1".to_string(),
            length_km: 5.0,
            average_road_width_m: 4.5,
            elevation_min_m: 100.0,
            elevation_max_m: 200.0,
            elevation_start_m: 150.0,
            start_lat: 42.0,
            start_lon: 9.0,
            sectors_km: vec![2.5, 2.5],
            variant_image_row: Some(format!("{variant_row}_Img")),
            lobby_variant_image_row: Some(format!("{variant_row}_Lobby")),
            map_small_row: Some(format!("{variant_row}_Map")),
            elevation_map_row: Some(format!("{variant_row}_Elev")),
            weather_config_row: None,
            surface_shares: None,
            sector_surfaces: None,
        }],
        tracks_textures: vec![
            TextureEntry {
                row_name: format!("{track_row}Track"),
                template_row: "HafrenSouthTrack".to_string(),
                package_path: format!("{ui_root}/T_Map"),
                asset_name: "T_Map".to_string(),
            },
            TextureEntry {
                row_name: format!("{track_row}Bg"),
                template_row: "HafrenSouthBackground".to_string(),
                package_path: format!("{ui_root}/T_Backdrop"),
                asset_name: "T_Backdrop".to_string(),
            },
            TextureEntry {
                row_name: format!("{variant_row}_Img"),
                template_row: "Wales_Severn".to_string(),
                package_path: format!("{ui_root}/T_Banner"),
                asset_name: "T_Banner".to_string(),
            },
            TextureEntry {
                row_name: format!("{variant_row}_Lobby"),
                template_row: "Afon_Lobby".to_string(),
                package_path: format!("{ui_root}/T_Lobby"),
                asset_name: "T_Lobby".to_string(),
            },
            TextureEntry {
                row_name: format!("{variant_row}_Map"),
                template_row: "HafrenSouthFullForward_VariantMap".to_string(),
                package_path: format!("{ui_root}/T_MapSmall"),
                asset_name: "T_MapSmall".to_string(),
            },
            TextureEntry {
                row_name: format!("{variant_row}_Elev"),
                template_row: "HafrenSouthFullForward_Elevation".to_string(),
                package_path: format!("{ui_root}/T_Elev"),
                asset_name: "T_Elev".to_string(),
            },
        ],
        loading_screen: None,
        terrain_accuracy: None,
    }
}

fn pack_with_packages(
    work: &TempDir,
    sub: &str,
    rally_id: &str,
    stage_id: &str,
    card: &MenuCard,
    pkgs: &[PackageToPack],
) -> rsm_core::Result<PathBuf> {
    let dir = work.path().join(sub);
    fs::create_dir_all(&dir).unwrap();
    let stem = format!("zz_rsm_{rally_id}_{stage_id}_P");
    let (utoc, ucas, pak) = write_uncompressed_registry_container(&dir, &stem, pkgs).unwrap();
    let card_path = dir.join("menu_card.json");
    fs::write(&card_path, serde_json::to_vec_pretty(card).unwrap()).unwrap();
    let cover = dir.join("01_cover.png");
    fs::write(&cover, b"\x89PNG\r\n\x1a\nCOVER").unwrap();

    let spec = PackSpec {
        stage_id: stage_id.to_string(),
        rally_id: rally_id.to_string(),
        stage_name: "SS1".to_string(),
        rally_name: "Tour de Corse".to_string(),
        build_number: "b1-20261219-1500".parse().unwrap(),
        display_label: Some("v1.0".to_string()),
        rsm_version: "0.13.0".to_string(),
        game_build_id: "26756580".to_string(),
        maker_name: "RSM".to_string(),
        maker_url: None,
        summary: Some("Flag test".to_string()),
        legacy_replaces: None,
        files: vec![
            (format!("stage/{stem}.utoc"), utoc),
            (format!("stage/{stem}.ucas"), ucas),
            (format!("stage/{stem}.pak"), pak),
            ("menu_card.json".to_string(), card_path),
            ("media/01_cover.png".to_string(), cover),
        ],
    };
    let out = dir.join(format!("{stage_id}.rsmstage"));
    pack_stage_draft(&spec, &out)?;
    Ok(out)
}

proptest! {
    #[test]
    fn flag_chunk_size_bounds_match_exact_interval(sz in any::<u64>()) {
        let expected = (MIN_FLAG_TEXTURE_CHUNK_BYTES..=MAX_FLAG_TEXTURE_CHUNK_BYTES).contains(&sz);
        prop_assert_eq!(validate_flag_chunk_size(sz).is_ok(), expected);
    }

    #[test]
    fn stock_uitextures_prefix_rejected_for_any_ascii_casing(
        case_mask in any::<u32>(),
        tail in "[A-Za-z0-9_/]{1,32}",
    ) {
        let prefix = "/Game/Data/UITextures/";
        let flipped: String = prefix
            .chars()
            .enumerate()
            .map(|(i, c)| {
                if ((case_mask >> (i % 32)) & 1) != 0 {
                    c.to_ascii_uppercase()
                } else {
                    c.to_ascii_lowercase()
                }
            })
            .collect();
        let path = format!("{flipped}{tail}");
        prop_assert!(is_stock_ui_package_path(&path));
    }
}

#[test]
fn flag_texture_card_json_accepts_minimal_and_legacy_shapes_without_weakening_texture_entry() {
    // Minimal JSON
    let cc_min: CustomCountryCard = serde_json::from_value(serde_json::json!({
        "row_name": "RsmCorsica",
        "name": "Corsica",
        "flag": {
            "package_path": "/Game/RSM/corsica/ss1/UI/T_Flag_RsmCorsica",
            "asset_name": "T_Flag_RsmCorsica"
        }
    }))
    .unwrap();
    assert!(!cc_min.available_to_player);

    // Extra row_name/template_row keys ignored cleanly by serde
    let cc_extra: CustomCountryCard = serde_json::from_value(serde_json::json!({
        "row_name": "RsmCorsica",
        "name": "Corsica",
        "available_to_player": true,
        "flag": {
            "row_name": "RsmCorsica",
            "template_row": "Wales",
            "package_path": "/Game/RSM/corsica/ss1/UI/T_Flag_RsmCorsica",
            "asset_name": "T_Flag_RsmCorsica"
        }
    }))
    .unwrap();
    assert!(cc_extra.available_to_player);

    // TextureEntry STILL requires row_name and template_row (not weakened!)
    assert!(serde_json::from_value::<TextureEntry>(serde_json::json!({
        "package_path": "/Game/RSM/corsica/ss1/UI/T_Logo",
        "asset_name": "T_Logo"
    }))
    .is_err());
}

#[test]
fn custom_flag_sandbox_accepts_valid_stage_and_shared_rally_flags_and_rejects_violations() {
    let tmp = TempDir::new().unwrap();
    let rally_id = "corsica";
    let stage_id = "ss1";
    let track_row = "RsmCorsicaSs1";
    let map_rel = format!("acr/Content/RSM/{rally_id}/{stage_id}/{track_row}.umap");
    let make_map_pkg = || PackageToPack {
        chunk_id_be: ue_package_chunk_id_be(&map_rel),
        relative_path: map_rel.clone(),
        imported_packages: vec![],
        data: build_zen_package_sized(&["World", "RsmCorsicaSs1"], 1024),
    };

    // 1. Valid 30,520 B Zen Texture2D flag under stage UI folder -> packs & validates cleanly!
    let flag_rel = format!("acr/Content/RSM/{rally_id}/{stage_id}/UI/T_Flag_RsmCorsica.uasset");
    let flag_pkg = PackageToPack {
        chunk_id_be: ue_package_chunk_id_be(&flag_rel),
        relative_path: flag_rel,
        imported_packages: vec![],
        data: build_zen_package_sized(&["Texture2D", "T_Flag_RsmCorsica", "PF_B8G8R8A8"], 30_520),
    };
    let card_ok = make_card_with_country(
        rally_id,
        stage_id,
        track_row,
        None,
        Some(CustomCountryCard {
            row_name: "RsmCorsica".to_string(),
            name: "Corsica".to_string(),
            flag: FlagTextureCard {
                package_path: format!("/Game/RSM/{rally_id}/{stage_id}/UI/T_Flag_RsmCorsica"),
                asset_name: "T_Flag_RsmCorsica".to_string(),
            },
            available_to_player: false,
        }),
    );
    let archive_ok =
        pack_with_packages(&tmp, "ok_stage", rally_id, stage_id, &card_ok, &[make_map_pkg(), flag_pkg])
            .expect("valid custom flag pack must succeed");
    validate_rsmstage(&archive_ok).expect("valid custom flag archive must verify");

    // 2. Valid shared rally UI flag (/Game/RSM/<rally>/UI/T_Flag_RsmCorsica)
    let shared_rel = format!("acr/Content/RSM/{rally_id}/UI/T_Flag_RsmCorsica.uasset");
    let shared_flag_pkg = PackageToPack {
        chunk_id_be: ue_package_chunk_id_be(&shared_rel),
        relative_path: shared_rel,
        imported_packages: vec![],
        data: build_zen_package_sized(&["Texture2D", "T_Flag_RsmCorsica"], 8_112),
    };
    let card_shared = make_card_with_country(
        rally_id,
        stage_id,
        track_row,
        None,
        Some(CustomCountryCard {
            row_name: "RsmCorsica".to_string(),
            name: "Corsica".to_string(),
            flag: FlagTextureCard {
                package_path: format!("/Game/RSM/{rally_id}/UI/T_Flag_RsmCorsica"),
                asset_name: "T_Flag_RsmCorsica".to_string(),
            },
            available_to_player: false,
        }),
    );
    let allowed = allowed_utoc_game_prefixes(rally_id, stage_id, Some(&card_shared));
    assert!(allowed.iter().any(|p| p == "rsm/corsica/ui/"));
    let archive_shared = pack_with_packages(
        &tmp,
        "ok_shared",
        rally_id,
        stage_id,
        &card_shared,
        &[make_map_pkg(), shared_flag_pkg],
    )
    .expect("valid shared rally UI custom flag must succeed");
    validate_rsmstage(&archive_shared).expect("shared rally UI flag archive must verify");

    // 3. Missing flag .uasset in .utoc -> rejected (SandboxViolation)
    let err_missing = pack_with_packages(&tmp, "err_missing", rally_id, stage_id, &card_ok, &[make_map_pkg()])
        .expect_err("missing custom flag .uasset must fail");
    assert!(matches!(err_missing, RsmError::SandboxViolation(_)), "got {err_missing:?}");

    // 4. Flag chunk too small (512 B < 1024 B) -> rejected (SandboxViolation)
    let flag_small_rel = format!("acr/Content/RSM/{rally_id}/{stage_id}/UI/T_Flag_RsmCorsica.uasset");
    let flag_small = PackageToPack {
        chunk_id_be: ue_package_chunk_id_be(&flag_small_rel),
        relative_path: flag_small_rel.clone(),
        imported_packages: vec![],
        data: build_zen_package_sized(&["Texture2D", "T_Flag_RsmCorsica"], 512),
    };
    let err_small = pack_with_packages(&tmp, "err_small", rally_id, stage_id, &card_ok, &[make_map_pkg(), flag_small])
        .expect_err("too-small custom flag chunk must fail");
    assert!(matches!(err_small, RsmError::SandboxViolation(_)), "got {err_small:?}");

    // 5. Flag chunk too large (300 KiB > 256 KiB) -> rejected (SandboxViolation)
    let flag_big = PackageToPack {
        chunk_id_be: ue_package_chunk_id_be(&flag_small_rel),
        relative_path: flag_small_rel.clone(),
        imported_packages: vec![],
        data: build_zen_package_sized(&["Texture2D", "T_Flag_RsmCorsica"], 300 * 1024),
    };
    let err_big = pack_with_packages(&tmp, "err_big", rally_id, stage_id, &card_ok, &[make_map_pkg(), flag_big])
        .expect_err("too-large custom flag chunk must fail");
    assert!(matches!(err_big, RsmError::SandboxViolation(_)), "got {err_big:?}");

    // 6. Flag chunk missing "Texture2D" in Zen NameMap (e.g. DataTable/Blueprint spoof) -> rejected!
    let flag_not_tex = PackageToPack {
        chunk_id_be: ue_package_chunk_id_be(&flag_small_rel),
        relative_path: flag_small_rel,
        imported_packages: vec![],
        data: build_zen_package_sized(&["DataTable", "T_Flag_RsmCorsica"], 8_192),
    };
    let err_not_tex = pack_with_packages(&tmp, "err_not_tex", rally_id, stage_id, &card_ok, &[make_map_pkg(), flag_not_tex])
        .expect_err("non-Texture2D Zen package masquerading as flag must fail");
    assert!(matches!(err_not_tex, RsmError::SandboxViolation(_)), "got {err_not_tex:?}");

    // 7. Sandbox-escaping flag path (/Game/OtherRally/UI/T_Flag_Evil) -> rejected!
    let card_escape = make_card_with_country(
        rally_id,
        stage_id,
        track_row,
        None,
        Some(CustomCountryCard {
            row_name: "RsmCorsica".to_string(),
            name: "Corsica".to_string(),
            flag: FlagTextureCard {
                package_path: "/Game/OtherRally/UI/T_Flag_Evil".to_string(),
                asset_name: "T_Flag_Evil".to_string(),
            },
            available_to_player: false,
        }),
    );
    assert!(matches!(
        validate_menu_card_level_prefix(rally_id, stage_id, &card_escape),
        Err(RsmError::SandboxViolation(_))
    ));

    // 8. Stock flag texture path (/Game/Data/UITextures/NationalityFlags/T_France) -> rejected!
    let card_stock_flag = make_card_with_country(
        rally_id,
        stage_id,
        track_row,
        None,
        Some(CustomCountryCard {
            row_name: "RsmCorsica".to_string(),
            name: "Corsica".to_string(),
            flag: FlagTextureCard {
                package_path: "/Game/Data/UITextures/NationalityFlags/T_France".to_string(),
                asset_name: "T_France".to_string(),
            },
            available_to_player: false,
        }),
    );
    let raw_stock_flag = serde_json::to_vec(&card_stock_flag).unwrap();
    assert!(matches!(
        validate_menu_card_art(&raw_stock_flag, false),
        Err(RsmError::InvalidManifest(_))
    ));

    // 9. Mutual exclusivity (country_row + custom_country) -> rejected!
    let card_both = make_card_with_country(
        rally_id,
        stage_id,
        track_row,
        Some("France"),
        card_ok.location.custom_country.clone(),
    );
    let raw_both = serde_json::to_vec(&card_both).unwrap();
    assert!(matches!(
        validate_menu_card_art(&raw_both, false),
        Err(RsmError::InvalidManifest(_))
    ));

    // 10. Direct validate_utoc_sandbox rejects missing flag .uasset when !dev_smoke
    let utoc_dir = tmp.path().join("direct_utoc");
    fs::create_dir_all(&utoc_dir).unwrap();
    let (utoc_p, _, _) =
        write_uncompressed_registry_container(&utoc_dir, "zz_rsm_corsica_ss1_P", &[make_map_pkg()]).unwrap();
    let utoc_bytes = fs::read(&utoc_p).unwrap();
    assert!(matches!(
        validate_utoc_sandbox("zz_rsm_corsica_ss1_P.utoc", &utoc_bytes, rally_id, stage_id, Some(&card_ok), false),
        Err(RsmError::SandboxViolation(_))
    ));
}

#[test]
fn menu_table_markers_detect_foreign_dt_countries_and_dt_country_flags() {
    let tmp = TempDir::new().unwrap();
    let mods = tmp.path().join("~mods");
    fs::create_dir_all(&mods).unwrap();
    fs::write(mods.join("pakchunk50-CustomFlags_P.utoc"), b"HEADER...DT_Countries...").unwrap();
    fs::write(mods.join("pakchunk51-OnlyFlags_P.utoc"), b"HEADER...DT_CountryFlags...").unwrap();

    let scan = scan_mods_dir(&mods).unwrap();
    let flagged: Vec<&str> = scan
        .foreign_mods
        .iter()
        .filter(|p| p.is_conflicting_registry)
        .map(|p| p.file_name.as_str())
        .collect();
    assert!(flagged.contains(&"pakchunk50-CustomFlags_P.utoc"), "got {flagged:?}");
    assert!(flagged.contains(&"pakchunk51-OnlyFlags_P.utoc"), "got {flagged:?}");
}

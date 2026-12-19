use std::path::{Path, PathBuf};

use rsm_registry::cityhash::ue_name_hash;
use rsm_registry::iostore::{make_package_chunk_id, IoStoreReader};
use rsm_registry::merger::{rebuild_registry_from_utoc, STOCK_TABLES};
use rsm_registry::unversioned::{DataTableExport, PropValue};
use rsm_registry::zen_pkg::ZenDataTablePackage;
use rsm_registry::{
    LevelCard, LocationCard, MenuCard, RegistryError, StageMenuInput, SurfacePreset, TextureEntry,
    TrackCard, VariantCard,
};
use tempfile::TempDir;

const REAL_PAKCHUNK1: &str =
    r"G:\SteamLibrary\steamapps\common\Assetto Corsa Rally\acr\Content\Paks\pakchunk1-Windows.utoc";

fn stock_utoc_path() -> Option<PathBuf> {
    let p = std::env::var("RSM_TEST_STOCK_UTOC")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(REAL_PAKCHUNK1));
    p.exists().then_some(p)
}

fn sample_stage(
    stage_id: &str,
    build_counter: u64,
    rally_row: &str,
    rally_name: &str,
    track_row: &str,
    track_name: &str,
    with_logo: bool,
) -> StageMenuInput {
    let variant_row = format!("{track_row}FullForward");
    let map_row = format!("{track_row}Track");
    let bg_row = format!("{track_row}Background");
    let banner_row = format!("{variant_row}_VariantImage");
    let lobby_row = format!("{variant_row}_Lobby");
    let mapsmall_row = format!("{variant_row}_VariantMap");
    let elev_row = format!("{variant_row}_Elevation");
    let ui_root = format!("/Game/RSM/{rally_row}/{stage_id}/UI");

    StageMenuInput {
        stage_id: stage_id.to_string(),
        rally_id: Some(rally_row.to_ascii_lowercase()),
        stage_order: None,
        build_sort_key: (build_counter, 2026, 12, 1, 20, 0),
        card: MenuCard {
            format_version: 1,
            channel: rsm_registry::StageChannel::Release,
            menu_art_approved: None,
            menu_art_approved_by: None,
            menu_art_approved_at_utc: None,
            surface: Some(SurfacePreset::Tarmac),
            stage_order: None,
            level: LevelCard {
                row_name: track_row.to_string(),
                template_row: "WelesS4HafrenSouth".to_string(),
                package_path: format!("/Game/RSM/{rally_row}/{stage_id}/{track_row}"),
                asset_name: track_row.to_string(),
            },
            location: LocationCard {
                row_name: rally_row.to_string(),
                location_id: None,
                template_row: "Alsace".to_string(),
                surface: None,
                name: rally_name.to_string(),
                history_and_trivia: format!("Custom rally {rally_name} built with RSM."),
                logo: if with_logo {
                    Some(TextureEntry {
                        row_name: rally_row.to_string(),
                        template_row: "Alsace".to_string(),
                        package_path: format!("{ui_root}/T_{rally_row}Logo"),
                        asset_name: format!("T_{rally_row}Logo"),
                    })
                } else {
                    None
                },
                background: if with_logo {
                    Some(TextureEntry {
                        row_name: rally_row.to_string(),
                        template_row: "Alsace".to_string(),
                        package_path: format!("{ui_root}/T_{rally_row}Bg"),
                        asset_name: format!("T_{rally_row}Bg"),
                    })
                } else {
                    None
                },
                country_row: None,
                custom_country: None,
            },
            track: TrackCard {
                row_name: track_row.to_string(),
                template_row: "WalesS4HafrenSouth".to_string(),
                name: track_name.to_string(),
                map_texture_row: Some(map_row.clone()),
                track_image_row: Some(bg_row.clone()),
                lobby_track_image_row: Some(bg_row.clone()),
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
                variant_image_row: Some(banner_row.clone()),
                lobby_variant_image_row: Some(lobby_row.clone()),
                map_small_row: Some(mapsmall_row.clone()),
                elevation_map_row: Some(elev_row.clone()),
                weather_config_row: None,
                surface_shares: None,
                sector_surfaces: None,
            }],
            tracks_textures: vec![
                TextureEntry {
                    row_name: map_row,
                    template_row: "HafrenSouthTrack".to_string(),
                    package_path: format!("{ui_root}/T_{stage_id}Map"),
                    asset_name: format!("T_{stage_id}Map"),
                },
                TextureEntry {
                    row_name: bg_row,
                    template_row: "HafrenSouthBackground".to_string(),
                    package_path: format!("{ui_root}/T_{stage_id}Backdrop"),
                    asset_name: format!("T_{stage_id}Backdrop"),
                },
                TextureEntry {
                    row_name: banner_row,
                    template_row: "Wales_Severn".to_string(),
                    package_path: format!("{ui_root}/T_{stage_id}Banner"),
                    asset_name: format!("T_{stage_id}Banner"),
                },
                TextureEntry {
                    row_name: lobby_row,
                    template_row: "Afon_Lobby".to_string(),
                    package_path: format!("{ui_root}/T_{stage_id}Lobby"),
                    asset_name: format!("T_{stage_id}Lobby"),
                },
                TextureEntry {
                    row_name: mapsmall_row,
                    template_row: "HafrenSouthFullForward_VariantMap".to_string(),
                    package_path: format!("{ui_root}/T_{stage_id}MapSmall"),
                    asset_name: format!("T_{stage_id}MapSmall"),
                },
                TextureEntry {
                    row_name: elev_row,
                    template_row: "HafrenSouthFullForward_Elevation".to_string(),
                    package_path: format!("{ui_root}/T_{stage_id}Elevation"),
                    asset_name: format!("T_{stage_id}Elevation"),
                },
            ],
            loading_screen: None,
            terrain_accuracy: None,
        },
    }
}

#[test]
fn stock_eleven_tables_decompress_parse_and_roundtrip_losslessly() {
    let Some(stock_utoc) = stock_utoc_path() else {
        return;
    };
    assert_eq!(STOCK_TABLES.len(), 11);
    let reader = IoStoreReader::open(&stock_utoc).expect("open stock pakchunk1-Windows.utoc");

    for spec in STOCK_TABLES {
        let cid = make_package_chunk_id(spec.chunk_id_be);
        let raw = reader
            .read_chunk(&cid)
            .unwrap_or_else(|e| panic!("read stock {}: {e}", spec.name));
        let pkg = ZenDataTablePackage::parse(&raw)
            .unwrap_or_else(|e| panic!("parse Zen package {}: {e}", spec.name));

        // Verify CityHash64 matches every stock NameMap hash verbatim!
        let cnt = pkg.names.len();
        for (i, name) in pkg.names.iter().enumerate() {
            let stored = u64::from_le_bytes(raw[76 + i * 8..76 + (i + 1) * 8].try_into().unwrap());
            let computed = ue_name_hash(name);
            assert_eq!(
                computed, stored,
                "CityHash64 mismatch in {} for name[{i}] = '{name}'",
                spec.name
            );
        }
        assert!(cnt > 0);

        // Parse & round-trip DataTable export bytes
        let dt = DataTableExport::parse(&pkg.export_data, spec.schema)
            .unwrap_or_else(|e| panic!("parse DataTable {}: {e}", spec.name));
        let re_exp = dt.serialize();
        assert_eq!(
            re_exp, pkg.export_data,
            "export_data roundtrip mismatch in {}",
            spec.name
        );

        let re_pkg = pkg.serialize().unwrap();
        assert_eq!(re_pkg, raw, "full Zen package roundtrip mismatch in {}", spec.name);
    }
}

#[test]
fn merge_1_2_and_3_stages_across_2_rallies_is_order_independent() {
    let Some(stock_utoc_buf) = stock_utoc_path() else {
        return;
    };
    let stock_utoc = stock_utoc_buf.as_path();

    let s1 = sample_stage(
        "es5bozouls",
        18,
        "RivesDOlt",
        "Rives d\u{2019}Olt",
        "RdoEs5Bozouls",
        "ES5 Bozouls - Bessuejouls",
        true,
    );
    let s2 = sample_stage(
        "es6estaing",
        19,
        "RivesDOlt",
        "Rives d\u{2019}Olt",
        "RdoEs6Estaing",
        "ES6 Estaing - Nayrac",
        true,
    );
    let s3 = sample_stage(
        "test3",
        1,
        "TestRally",
        "Test Rally",
        "TrlTest3",
        "TEST 3 Stage",
        true,
    );

    let tmp = TempDir::new().unwrap();

    // 1 stage
    let out1 = tmp.path().join("m1");
    let (u1, _, p1) =
        rebuild_registry_from_utoc(stock_utoc, &[s1.clone()], &out1, "zz_rsm_registry_P").unwrap();
    assert!(u1.exists());
    assert_eq!(std::fs::metadata(&p1).unwrap().len(), 347);

    // 2 stages (same rally)
    let out2 = tmp.path().join("m2");
    rebuild_registry_from_utoc(
        stock_utoc,
        &[s1.clone(), s2.clone()],
        &out2,
        "zz_rsm_registry_P",
    )
    .unwrap();

    // 3 stages across 2 rallies in two different input orders -> MUST be byte-for-byte identical!
    let out3a = tmp.path().join("m3a");
    let out3b = tmp.path().join("m3b");
    let (u3a, c3a, _) = rebuild_registry_from_utoc(
        stock_utoc,
        &[s1.clone(), s2.clone(), s3.clone()],
        &out3a,
        "zz_rsm_registry_P",
    )
    .unwrap();
    let (u3b, c3b, _) = rebuild_registry_from_utoc(
        stock_utoc,
        &[s3.clone(), s2.clone(), s1.clone()],
        &out3b,
        "zz_rsm_registry_P",
    )
    .unwrap();

    assert_eq!(std::fs::read(&u3a).unwrap(), std::fs::read(&u3b).unwrap());
    assert_eq!(std::fs::read(&c3a).unwrap(), std::fs::read(&c3b).unwrap());

    // Optional external oracle output when RSM_TEST_ORACLE_DIR is set.
    if let Some(oracle_dir) = std::env::var_os("RSM_TEST_ORACLE_DIR").map(std::path::PathBuf::from) {
        rebuild_registry_from_utoc(
            stock_utoc,
            &[s1, s2, s3],
            &oracle_dir,
            "zz_rsm_registry_P",
        )
        .unwrap();
    }
}

#[test]
fn detects_unsupported_corrupt_utoc_cleanly() {
    let tmp = TempDir::new().unwrap();
    let bad = tmp.path().join("pakchunk1-Windows.utoc");
    std::fs::write(&bad, b"NOT_A_VALID_UTOC_FILE").unwrap();
    let err = IoStoreReader::open(&bad)
        .err()
        .expect("bad utoc must fail cleanly");
    assert!(matches!(err, RegistryError::UnsupportedGameVersion(_)));
}

#[test]
fn multi_stage_tarmac_and_gravel_generates_weekend_calendars_race_events_and_loading_screens() {
    let Some(stock_utoc_buf) = stock_utoc_path() else {
        return;
    };
    let stock_utoc = stock_utoc_buf.as_path();

    // 2 tarmac stages under RivesDOlt + 1 gravel stage under TerreDesCausses using first-class surface preset
    let s_tarmac_1 = sample_stage(
        "es5bozouls",
        18,
        "RivesDOlt",
        "Rives d\u{2019}Olt",
        "RsmRivesDOltEs5Bozouls",
        "ES5 Bozouls - Bessuejouls",
        true,
    );
    let s_tarmac_2 = sample_stage(
        "es6estaing",
        19,
        "RivesDOlt",
        "Rives d\u{2019}Olt",
        "RsmRivesDOltEs6Estaing",
        "ES6 Estaing - Nayrac",
        true,
    );

    // Gravel stage constructed with first-class `surface: Some(Gravel)` and omitted template_row/surface_template_row
    let mut s_gravel = sample_stage(
        "shakedown",
        4,
        "TerreDesCausses",
        "Terre des Causses",
        "RsmCaussesShakedown",
        "Shakedown Villeneuve",
        true,
    );
    s_gravel.card.surface = Some(SurfacePreset::Gravel);
    s_gravel.card.location.template_row.clear();
    s_gravel.card.variants[0].surface_template_row.clear();

    let tmp = TempDir::new().unwrap();
    let out_dir = tmp.path().join("reg");
    let (utoc, _, _) = rebuild_registry_from_utoc(
        stock_utoc,
        &[s_tarmac_1, s_tarmac_2, s_gravel],
        &out_dir,
        "zz_rsm_registry_P",
    )
    .expect("11-table tarmac + gravel rebuild must succeed");

    let reg_reader = IoStoreReader::open(&utoc).expect("open generated zz_rsm_registry_P.utoc");

    // Verify all 11 DataTables exist and parse cleanly
    for spec in STOCK_TABLES {
        assert!(
            reg_reader.has_chunk(&make_package_chunk_id(spec.chunk_id_be)),
            "missing table {} in generated registry",
            spec.name
        );
    }

    // Helper to extract (Table, Row) names from a DBReference PropValue
    let db_ref_names = |pkg: &ZenDataTablePackage, val: &PropValue| -> (String, String) {
        match val {
            PropValue::Struct(st) => {
                let t = match st.get(0).unwrap() {
                    PropValue::Name(mn) => pkg.get_name(mn.index).unwrap().to_string(),
                    other => panic!("expected Name for Table, got {other:?}"),
                };
                let r = match st.get(1).unwrap() {
                    PropValue::Name(mn) => pkg.get_name(mn.index).unwrap().to_string(),
                    other => panic!("expected Name for Row, got {other:?}"),
                };
                (t, r)
            }
            other => panic!("expected DBReference Struct, got {other:?}"),
        }
    };

    // 1. Verify DT_Tracks.RaceEventTypes explicitly includes FreePractice, Rally, TimeAttack on all RSM tracks
    {
        let spec = &STOCK_TABLES[1]; // DT_Tracks
        let raw = reg_reader
            .read_chunk(&make_package_chunk_id(spec.chunk_id_be))
            .unwrap();
        let pkg = ZenDataTablePackage::parse(&raw).unwrap();
        let dt = DataTableExport::parse(&pkg.export_data, spec.schema).unwrap();

        for track_row in [
            "RsmRivesDOltEs5Bozouls",
            "RsmRivesDOltEs6Estaing",
            "RsmCaussesShakedown",
        ] {
            let (_, row) = dt
                .rows
                .iter()
                .find(|(mn, _)| pkg.get_name(mn.index).unwrap() == track_row)
                .unwrap_or_else(|| panic!("missing track row {track_row}"));
            let ev_set = match row.get(7).expect("RaceEventTypes field 7 must be present") {
                PropValue::Set { elements, .. } => elements,
                other => panic!("expected Set for RaceEventTypes, got {other:?}"),
            };
            let ev_rows: Vec<(String, String)> =
                ev_set.iter().map(|v| db_ref_names(&pkg, v)).collect();
            assert!(ev_rows.contains(&("RaceEventTypes".to_string(), "FreePractice".to_string())));
            assert!(ev_rows.contains(&("RaceEventTypes".to_string(), "Rally".to_string())));
            assert!(ev_rows.contains(&("RaceEventTypes".to_string(), "TimeAttack".to_string())));
        }
    }

    // 2. Verify DT_TracksVariants surface resolution: gravel stage gets Gravel + GravelOnly tyres!
    {
        let spec = &STOCK_TABLES[2]; // DT_TracksVariants
        let raw = reg_reader
            .read_chunk(&make_package_chunk_id(spec.chunk_id_be))
            .unwrap();
        let pkg = ZenDataTablePackage::parse(&raw).unwrap();
        let dt = DataTableExport::parse(&pkg.export_data, spec.schema).unwrap();

        let (_, gravel_var) = dt
            .rows
            .iter()
            .find(|(mn, _)| pkg.get_name(mn.index).unwrap() == "RsmCaussesShakedownFullForward")
            .expect("missing gravel variant");
        assert_eq!(
            db_ref_names(&pkg, gravel_var.get(4).unwrap()),
            ("SurfaceTypes".to_string(), "Gravel".to_string())
        );
        assert_eq!(
            db_ref_names(&pkg, gravel_var.get(5).unwrap()),
            ("TireCompoundsSets".to_string(), "GravelOnly".to_string())
        );
    }

    // 3. Verify DT_RallyWeekendCalendarPreset generates Short/Medium/Long per custom location
    //    referencing ONLY that location's installed variants (never stock Alsace/Wales variants!)
    {
        let spec = &STOCK_TABLES[7]; // DT_RallyWeekendCalendarPreset
        let raw = reg_reader
            .read_chunk(&make_package_chunk_id(spec.chunk_id_be))
            .unwrap();
        let pkg = ZenDataTablePackage::parse(&raw).unwrap();
        let dt = DataTableExport::parse(&pkg.export_data, spec.schema).unwrap();

        let checks = [
            (
                "RivesDOlt",
                vec![
                    "RsmRivesDOltEs5BozoulsFullForward",
                    "RsmRivesDOltEs6EstaingFullForward",
                ],
            ),
            ("TerreDesCausses", vec!["RsmCaussesShakedownFullForward"]),
        ];

        for (loc_row, allowed_variants) in checks {
            for suffix in ["Short", "Medium", "Long"] {
                let cal_name = format!("{loc_row}Weekend{suffix}");
                let (_, cal_row) = dt
                    .rows
                    .iter()
                    .find(|(mn, _)| pkg.get_name(mn.index).unwrap() == cal_name)
                    .unwrap_or_else(|| panic!("missing calendar preset {cal_name}"));

                assert_eq!(
                    db_ref_names(&pkg, cal_row.get(1).unwrap()),
                    ("TracksLocations".to_string(), loc_row.to_string())
                );

                let days = match cal_row.get(2).unwrap() {
                    PropValue::Array(d) => d,
                    other => panic!("expected Array for CalendarDays, got {other:?}"),
                };
                assert!(!days.is_empty());

                let mut seen_variants = Vec::new();
                for day in days {
                    let PropValue::Struct(day_st) = day else {
                        panic!("expected day struct");
                    };
                    let PropValue::Array(entries) = day_st.get(1).unwrap() else {
                        panic!("expected entries array");
                    };
                    for entry in entries {
                        let PropValue::Struct(entry_st) = entry else {
                            panic!("expected entry struct");
                        };
                        let (tbl, var_row) = db_ref_names(&pkg, entry_st.get(1).unwrap());
                        assert_eq!(tbl, "TracksVariants");
                        assert!(
                            allowed_variants.contains(&var_row.as_str()),
                            "{cal_name} referenced foreign variant '{var_row}' (allowed: {allowed_variants:?})"
                        );
                        seen_variants.push(var_row);
                    }
                }
                for expected_v in &allowed_variants {
                    assert!(
                        seen_variants.iter().any(|v| v == expected_v),
                        "{cal_name} did not include installed variant '{expected_v}'"
                    );
                }
            }
        }
    }

    // 4. Verify DT_LoadingScreen has rows for all 3 custom stages
    {
        let spec = &STOCK_TABLES[8]; // DT_LoadingScreen
        let raw = reg_reader
            .read_chunk(&make_package_chunk_id(spec.chunk_id_be))
            .unwrap();
        let pkg = ZenDataTablePackage::parse(&raw).unwrap();
        let dt = DataTableExport::parse(&pkg.export_data, spec.schema).unwrap();

        for track_row in [
            "RsmRivesDOltEs5Bozouls",
            "RsmRivesDOltEs6Estaing",
            "RsmCaussesShakedown",
        ] {
            let (_, row) = dt
                .rows
                .iter()
                .find(|(mn, _)| pkg.get_name(mn.index).unwrap() == track_row)
                .unwrap_or_else(|| panic!("missing DT_LoadingScreen row {track_row}"));
            match row.get(0).unwrap() {
                PropValue::Name(mn) => assert_eq!(pkg.get_name(mn.index).unwrap(), track_row),
                other => panic!("expected Name for MapName, got {other:?}"),
            }
        }
    }
}

#[test]
fn menu_card_json_backward_compatible_and_supports_surface_presets() {
    // Legacy v1 JSON without `surface` or `loading_screen` must deserialize cleanly
    let legacy_json = r#"{
        "format_version": 1,
        "level": { "row_name": "RdoEs5", "template_row": "WelesS4HafrenSouth", "package_path": "/Game/RSM/Rdo/Es5/RdoEs5", "asset_name": "RdoEs5" },
        "location": { "row_name": "RivesDOlt", "template_row": "Alsace", "name": "Rives d'Olt", "history_and_trivia": "Desc" },
        "track": { "row_name": "RdoEs5", "template_row": "WalesS4HafrenSouth", "name": "ES5" },
        "variants": [{
            "row_name": "RdoEs5FullForward",
            "template_row": "WelesS4HafrenSouthFullForward",
            "surface_template_row": "AlsaceS2MunsterFullForward",
            "name": "ES5",
            "stage_name": "ES5",
            "length_km": 10.0,
            "average_road_width_m": 4.5,
            "elevation_min_m": 300.0,
            "elevation_max_m": 500.0,
            "elevation_start_m": 400.0,
            "start_lat": 44.5,
            "start_lon": 2.7,
            "sectors_km": [5.0, 5.0]
        }]
    }"#;
    let legacy: MenuCard = serde_json::from_str(legacy_json).expect("legacy menu_card must parse");
    assert_eq!(legacy.surface, None);
    assert_eq!(legacy.loading_screen, None);

    // New v1 JSON using first-class `"surface": "gravel"` without template boilerplate
    let gravel_json = r#"{
        "format_version": 1,
        "surface": "gravel",
        "level": { "row_name": "CaussesSd", "template_row": "WelesS4HafrenSouth", "package_path": "/Game/RSM/Causses/Sd/CaussesSd", "asset_name": "CaussesSd" },
        "location": { "row_name": "TerreDesCausses", "name": "Terre des Causses", "history_and_trivia": "Gravel rally." },
        "track": { "row_name": "CaussesSd", "template_row": "WalesS4HafrenSouth", "name": "Shakedown" },
        "variants": [{
            "row_name": "CaussesSdFullForward",
            "template_row": "WelesS4HafrenSouthFullForward",
            "name": "SD",
            "stage_name": "Shakedown",
            "length_km": 4.2,
            "average_road_width_m": 4.2,
            "elevation_min_m": 380.0,
            "elevation_max_m": 450.0,
            "elevation_start_m": 400.0,
            "start_lat": 44.4,
            "start_lon": 2.0,
            "sectors_km": [2.1, 2.1]
        }]
    }"#;
    let gravel: MenuCard = serde_json::from_str(gravel_json).expect("gravel menu_card must parse");
    assert_eq!(gravel.surface, Some(SurfacePreset::Gravel));
    assert!(gravel.location.template_row.is_empty());
    assert!(gravel.variants[0].surface_template_row.is_empty());
}

#[test]
fn generated_pak_stub_and_container_header_match_ue5_mount_requirements() {
    use rsm_registry::iostore::{
        make_chunk_id, CHUNK_TYPE_CONTAINER_HEADER, CONTAINER_HEADER_SIGNATURE, EMPTY_PAK_STUB_347,
    };

    // 1. Verify FPakInfo::PakFile_Magic (0x5A6F12E1) is at exact offset 143 (EOF - 204) and Version == 11
    assert_eq!(EMPTY_PAK_STUB_347.len(), 347);
    let magic_off = EMPTY_PAK_STUB_347.len() - 204;
    assert_eq!(magic_off, 143);
    let magic = u32::from_le_bytes(
        EMPTY_PAK_STUB_347[magic_off..magic_off + 4]
            .try_into()
            .unwrap(),
    );
    let version = u32::from_le_bytes(
        EMPTY_PAK_STUB_347[magic_off + 4..magic_off + 8]
            .try_into()
            .unwrap(),
    );
    assert_eq!(
        magic, 0x5A6F_12E1,
        "FPakInfo magic must be at exact offset EOF - 204 (143)"
    );
    assert_eq!(version, 11, "FPakInfo version must be 11");

    // If a reference pak stub is provided via RSM_TEST_REF_PAK, assert byte-for-byte identity
    if let Some(working_pak) = std::env::var_os("RSM_TEST_REF_PAK").map(std::path::PathBuf::from) {
        if working_pak.exists() {
            let ref_bytes = std::fs::read(&working_pak).unwrap();
            assert_eq!(
                EMPTY_PAK_STUB_347.as_slice(),
                ref_bytes.as_slice(),
                "EMPTY_PAK_STUB_347 must match proven working UE5 Pak v11 stub byte-for-byte"
            );
        }
    }

    // 2. Verify generated ContainerHeader.PackageIds are strictly sorted ascending (required for UE5 BinarySearch)
    let Some(stock_utoc_buf) = stock_utoc_path() else {
        return;
    };
    let stock_utoc = stock_utoc_buf.as_path();

    let s1 = sample_stage(
        "es5bozouls",
        18,
        "RivesDOlt",
        "Rives d\u{2019}Olt",
        "RsmRivesDOltEs5Bozouls",
        "ES5 Bozouls",
        true,
    );
    let tmp = TempDir::new().unwrap();
    let (utoc, _, pak) = rebuild_registry_from_utoc(
        stock_utoc,
        &[s1],
        tmp.path(),
        "zz_rsm_registry_P",
    )
    .unwrap();

    assert_eq!(std::fs::read(&pak).unwrap(), EMPTY_PAK_STUB_347);

    let reader = IoStoreReader::open(&utoc).unwrap();
    let ch_cid = make_chunk_id(reader.container_id, 0, CHUNK_TYPE_CONTAINER_HEADER);
    let ch = reader.read_chunk(&ch_cid).unwrap();
    assert_eq!(
        ch.len() % 16,
        0,
        "ContainerHeader must be 16-byte aligned (matching retoc UE5.6 output), got {} bytes",
        ch.len()
    );
    let sig = u32::from_le_bytes(ch[0..4].try_into().unwrap());
    assert_eq!(sig, CONTAINER_HEADER_SIGNATURE);
    let pkg_cnt = u32::from_le_bytes(ch[16..20].try_into().unwrap()) as usize;
    assert_eq!(pkg_cnt, 11);

    let mut pids = Vec::with_capacity(pkg_cnt);
    for i in 0..pkg_cnt {
        pids.push(u64::from_le_bytes(
            ch[20 + i * 8..20 + (i + 1) * 8].try_into().unwrap(),
        ));
    }
    let mut sorted = pids.clone();
    sorted.sort_unstable();
    assert_eq!(
        pids, sorted,
        "ContainerHeader.PackageIds must be strictly sorted ascending u64 for UE5 BinarySearch"
    );

    // Also verify read_package_imports parses all 11 sorted StoreEntries cleanly
    let imports = reader.read_package_imports().unwrap();
    assert_eq!(imports.len(), 11);
}

#[test]
fn ue5_container_id_and_iohash_match_stock_and_retoc_verbatim() {
    use rsm_registry::cityhash::ue_container_id;

    // Exact bit-for-bit parity with UE5 FIoContainerId::FromName (UTF-16LE CityHash64)
    assert_eq!(ue_container_id("zz_rsm_registry_P"), 0x67f3_2366_f119_3565);
    assert_eq!(ue_container_id("pakchunk0-Windows"), 0x81e4_dd3d_9595_e447);
    assert_eq!(ue_container_id("pakchunk1-Windows"), 0x2fe6_543b_6477_1299);
    assert_eq!(ue_container_id("zz_rsm_aveyron_es5_P"), 0x35db_04ff_19f3_f7d4);
    assert_eq!(
        ue_container_id("zz_rsm_tdc_causses917_P"),
        0xe9d7_232d_63e3_5dbc
    );

    // Also verify generated zz_rsm_registry_P.utoc writes exact 0x67f32366f1193565 ContainerId
    let Some(stock_utoc_buf) = stock_utoc_path() else {
        return;
    };
    let stock_utoc = stock_utoc_buf.as_path();
    let s1 = sample_stage(
        "es5bozouls",
        18,
        "RivesDOlt",
        "Rives d\u{2019}Olt",
        "RsmRivesDOltEs5Bozouls",
        "ES5 Bozouls",
        true,
    );
    let tmp = TempDir::new().unwrap();
    let (utoc, _, _) =
        rebuild_registry_from_utoc(stock_utoc, &[s1], tmp.path(), "zz_rsm_registry_P").unwrap();
    let reader = IoStoreReader::open(&utoc).unwrap();
    assert_eq!(reader.container_id, 0x67f3_2366_f119_3565);
}

#[test]
fn multistage_rally_2_and_3_stage_grouping_stage_order_and_uninstall_lifecycle() {
    let Some(stock_utoc_buf) = stock_utoc_path() else {
        return;
    };
    let stock_utoc = stock_utoc_buf.as_path();

    // Build 3 stages of ONE rally ("causses") with deliberately non-alphabetical track names
    // so ONLY `stage_order` (1, 2, 3) orders them SS1 -> SS2 -> SS3, plus varying row_name casing
    // unified via shared `rally_id` + `location_id`.
    let mut ss1 = sample_stage(
        "ss1_zebra",
        10,
        "TerreDesCausses",
        "Terre des Causses",
        "RsmCaussesZebra",
        "SS1 Zebra Limestone",
        true,
    );
    ss1.rally_id = Some("causses".to_string());
    ss1.stage_order = Some(1);
    ss1.card.stage_order = Some(1);
    ss1.card.surface = Some(SurfacePreset::Gravel);
    ss1.card.location.location_id = Some("terre_des_causses".to_string());
    ss1.card.location.template_row = "Wales".to_string();
    ss1.card.variants[0].surface_template_row = "WelesS4HafrenSouthFullForward".to_string();

    let mut ss2 = sample_stage(
        "ss2_alpha",
        12,
        "terredescausses", // different casing -> must merge cleanly into ONE Location card!
        "Terre des Causses",
        "RsmCaussesAlpha",
        "SS2 Alpha Ridge",
        true,
    );
    ss2.rally_id = Some("causses".to_string());
    ss2.stage_order = Some(2);
    ss2.card.stage_order = Some(2);
    ss2.card.surface = Some(SurfacePreset::Gravel);
    ss2.card.location.location_id = Some("terre_des_causses".to_string());
    ss2.card.location.template_row = "Wales".to_string();
    ss2.card.variants[0].surface_template_row = "WelesS4HafrenSouthFullForward".to_string();

    let mut ss3 = sample_stage(
        "ss3_midway",
        15, // highest build_sort_key -> deterministic shared logo/background owner while present
        "TerreDesCausses",
        "Terre des Causses",
        "RsmCaussesMidway",
        "SS3 Midway Valley",
        true,
    );
    ss3.rally_id = Some("causses".to_string());
    ss3.stage_order = Some(3);
    ss3.card.stage_order = Some(3);
    ss3.card.surface = Some(SurfacePreset::Gravel);
    ss3.card.location.location_id = Some("terre_des_causses".to_string());
    ss3.card.location.template_row = "Wales".to_string();
    ss3.card.variants[0].surface_template_row = "WelesS4HafrenSouthFullForward".to_string();

    // Independent second rally to prove full uninstall of Rally A leaves Rally B intact
    let mut other_rally = sample_stage(
        "es1_other",
        5,
        "RallyeAveyron",
        "Rallye Aveyron",
        "RsmAveyronEs1",
        "ES1 Aveyron",
        true,
    );
    other_rally.rally_id = Some("aveyron_other".to_string());
    other_rally.stage_order = Some(1);
    other_rally.card.location.location_id = Some("rallye_aveyron".to_string());

    let tmp = TempDir::new().unwrap();

    let read_table = |utoc_path: &Path, table_idx: usize| -> (ZenDataTablePackage, DataTableExport) {
        let r = IoStoreReader::open(utoc_path).unwrap();
        let spec = &STOCK_TABLES[table_idx];
        let raw = r.read_chunk(&make_package_chunk_id(spec.chunk_id_be)).unwrap();
        let pkg = ZenDataTablePackage::parse(&raw).unwrap();
        let dt = DataTableExport::parse(&pkg.export_data, spec.schema).unwrap();
        (pkg, dt)
    };
    let db_ref_names = |pkg: &ZenDataTablePackage, val: &PropValue| -> (String, String) {
        match val {
            PropValue::Struct(st) => {
                let PropValue::Name(t_mn) = st.get(0).unwrap() else { panic!("expected Table Name") };
                let PropValue::Name(r_mn) = st.get(1).unwrap() else { panic!("expected Row Name") };
                (
                    pkg.get_name(t_mn.index).unwrap().to_string(),
                    pkg.get_name(r_mn.index).unwrap().to_string(),
                )
            }
            other => panic!("expected DBReference Struct, got {other:?}"),
        }
    };
    let soft_obj_pkg = |pkg: &ZenDataTablePackage, val: &PropValue| -> String {
        match val {
            PropValue::SoftObjectPath { package_name, .. } => {
                pkg.get_name(package_name.index).unwrap().to_string()
            }
            other => panic!("expected SoftObjectPath, got {other:?}"),
        }
    };

    // 1. 3-stage rally merge in two reversed input orders -> byte-for-byte identical!
    let dir_3a = tmp.path().join("r3a");
    let dir_3b = tmp.path().join("r3b");
    let (u3a, c3a, _) = rebuild_registry_from_utoc(
        stock_utoc,
        &[ss3.clone(), ss1.clone(), ss2.clone(), other_rally.clone()],
        &dir_3a,
        "zz_rsm_registry_P",
    )
    .expect("3-stage rally merge must succeed");
    let (u3b, c3b, _) = rebuild_registry_from_utoc(
        stock_utoc,
        &[other_rally.clone(), ss2.clone(), ss3.clone(), ss1.clone()],
        &dir_3b,
        "zz_rsm_registry_P",
    )
    .expect("3-stage rally merge reversed order must succeed");
    assert_eq!(std::fs::read(&u3a).unwrap(), std::fs::read(&u3b).unwrap());
    assert_eq!(std::fs::read(&c3a).unwrap(), std::fs::read(&c3b).unwrap());

    // Verify DT_TracksLocations: EXACTLY ONE row for TerreDesCausses, tracks ordered SS1 -> SS2 -> SS3,
    // DefaultVariant == SS1!
    {
        let (pkg, dt) = read_table(&u3a, 3); // DT_TracksLocations
        let causses_rows: Vec<_> = dt
            .rows
            .iter()
            .filter(|(mn, _)| {
                pkg.get_name(mn.index)
                    .unwrap()
                    .eq_ignore_ascii_case("TerreDesCausses")
            })
            .collect();
        assert_eq!(causses_rows.len(), 1, "must have exactly ONE Location row for shared rally");
        let (_, loc_row) = causses_rows[0];
        let PropValue::Set { elements, .. } = loc_row.get(6).unwrap() else {
            panic!("expected Tracks Set");
        };
        let track_order: Vec<String> = elements
            .iter()
            .map(|e| db_ref_names(&pkg, e).1)
            .collect();
        assert_eq!(
            track_order,
            vec!["RsmCaussesZebra", "RsmCaussesAlpha", "RsmCaussesMidway"],
            "DT_TracksLocations.Tracks must be strictly ordered by stage_order (SS1, SS2, SS3)"
        );
        assert_eq!(
            db_ref_names(&pkg, loc_row.get(7).unwrap()),
            (
                "TracksVariants".to_string(),
                "RsmCaussesZebraFullForward".to_string()
            ),
            "DefaultVariant must pick SS1"
        );
    }

    // Verify DT_Tracks: all 3 tracks reference the exact same canonical Location row
    {
        let (pkg, dt) = read_table(&u3a, 1); // DT_Tracks
        for track in ["RsmCaussesZebra", "RsmCaussesAlpha", "RsmCaussesMidway"] {
            let (_, row) = dt
                .rows
                .iter()
                .find(|(mn, _)| pkg.get_name(mn.index).unwrap() == track)
                .unwrap();
            assert_eq!(
                db_ref_names(&pkg, row.get(5).unwrap()),
                ("TracksLocations".to_string(), "TerreDesCausses".to_string())
            );
        }
    }

    // Verify DT_TracksLocationsLogos & Backgrounds: EXACTLY ONE row for TerreDesCausses, owned by winner (ss3_midway)
    for tbl_idx in [5usize, 6] {
        let (pkg, dt) = read_table(&u3a, tbl_idx);
        let matches: Vec<_> = dt
            .rows
            .iter()
            .filter(|(mn, _)| {
                pkg.get_name(mn.index)
                    .unwrap()
                    .eq_ignore_ascii_case("TerreDesCausses")
            })
            .collect();
        assert_eq!(matches.len(), 1, "must have exactly ONE shared logo/bg row");
        let target_pkg = soft_obj_pkg(&pkg, matches[0].1.get(0).unwrap());
        assert!(
            target_pkg.contains("ss3_midway"),
            "winner (highest build_sort_key) must own shared logo/bg, got {target_pkg}"
        );
    }

    // Verify DT_Levels, DT_TracksVariants, DT_LoadingScreen, DT_TracksTextures all contain all 3 stages
    for (tbl_idx, expected) in [
        (0usize, vec!["RsmCaussesZebra", "RsmCaussesAlpha", "RsmCaussesMidway"]),
        (
            2usize,
            vec![
                "RsmCaussesZebraFullForward",
                "RsmCaussesAlphaFullForward",
                "RsmCaussesMidwayFullForward",
            ],
        ),
        (8usize, vec!["RsmCaussesZebra", "RsmCaussesAlpha", "RsmCaussesMidway"]),
    ] {
        let (pkg, dt) = read_table(&u3a, tbl_idx);
        for row_name in expected {
            assert!(
                dt.rows
                    .iter()
                    .any(|(mn, _)| pkg.get_name(mn.index).unwrap() == row_name),
                "missing row {row_name} in table {}",
                STOCK_TABLES[tbl_idx].name
            );
        }
    }

    // 2. Partial uninstall: remove SS3 (the previous logo/bg owner!) -> 2-stage rally [SS1, SS2]
    let dir_2 = tmp.path().join("r2");
    let (u2, _, _) = rebuild_registry_from_utoc(
        stock_utoc,
        &[ss2.clone(), ss1.clone(), other_rally.clone()],
        &dir_2,
        "zz_rsm_registry_P",
    )
    .expect("2-stage partial uninstall rebuild must succeed");

    {
        let (pkg, dt) = read_table(&u2, 3); // DT_TracksLocations
        let (_, loc_row) = dt
            .rows
            .iter()
            .find(|(mn, _)| pkg.get_name(mn.index).unwrap().eq_ignore_ascii_case("TerreDesCausses"))
            .expect("TerreDesCausses Location row must remain after removing SS3");
        let PropValue::Set { elements, .. } = loc_row.get(6).unwrap() else {
            panic!("expected Tracks Set");
        };
        let track_order: Vec<String> = elements.iter().map(|e| db_ref_names(&pkg, e).1).collect();
        assert_eq!(track_order, vec!["RsmCaussesZebra", "RsmCaussesAlpha"]);
    }
    // Logo/bg ownership must cleanly transfer from uninstalled ss3_midway to remaining winner ss2_alpha!
    for tbl_idx in [5usize, 6] {
        let (pkg, dt) = read_table(&u2, tbl_idx);
        let (_, row) = dt
            .rows
            .iter()
            .find(|(mn, _)| pkg.get_name(mn.index).unwrap().eq_ignore_ascii_case("TerreDesCausses"))
            .unwrap();
        let target_pkg = soft_obj_pkg(&pkg, row.get(0).unwrap());
        assert!(
            target_pkg.contains("ss2_alpha"),
            "shared logo/bg must transfer to ss2_alpha after ss3_midway is removed, got {target_pkg}"
        );
    }

    // 3. Partial uninstall: remove SS2 -> 1-stage rally [SS1] keeps Location row & logo/bg intact!
    let dir_1 = tmp.path().join("r1");
    let (u1, _, _) = rebuild_registry_from_utoc(
        stock_utoc,
        &[ss1.clone(), other_rally.clone()],
        &dir_1,
        "zz_rsm_registry_P",
    )
    .expect("1-stage partial uninstall rebuild must succeed");
    {
        let (pkg, dt) = read_table(&u1, 3); // DT_TracksLocations
        let (_, loc_row) = dt
            .rows
            .iter()
            .find(|(mn, _)| pkg.get_name(mn.index).unwrap().eq_ignore_ascii_case("TerreDesCausses"))
            .expect("TerreDesCausses Location row must remain while SS1 is installed");
        let PropValue::Set { elements, .. } = loc_row.get(6).unwrap() else {
            panic!("expected Tracks Set");
        };
        let track_order: Vec<String> = elements.iter().map(|e| db_ref_names(&pkg, e).1).collect();
        assert_eq!(track_order, vec!["RsmCaussesZebra"]);
    }
    {
        let (pkg, dt) = read_table(&u1, 5); // DT_TracksLocationsLogos
        let (_, row) = dt
            .rows
            .iter()
            .find(|(mn, _)| pkg.get_name(mn.index).unwrap().eq_ignore_ascii_case("TerreDesCausses"))
            .unwrap();
        assert!(soft_obj_pkg(&pkg, row.get(0).unwrap()).contains("ss1_zebra"));
    }

    // 4. Full uninstall of TerreDesCausses (leaving only RallyeAveyron):
    //    TerreDesCausses MUST be completely gone from all 11 DataTables while RallyeAveyron stays intact!
    let dir_0 = tmp.path().join("r0");
    let (u0, _, _) = rebuild_registry_from_utoc(
        stock_utoc,
        &[other_rally],
        &dir_0,
        "zz_rsm_registry_P",
    )
    .expect("full rally uninstall rebuild must succeed");

    for tbl_idx in 0..STOCK_TABLES.len() {
        let (pkg, dt) = read_table(&u0, tbl_idx);
        let leaked: Vec<String> = dt
            .rows
            .iter()
            .filter_map(|(mn, _)| pkg.get_name(mn.index).ok())
            .filter(|name| {
                let l = name.to_ascii_lowercase();
                l.contains("terredescausses") || l.contains("rsmcausses")
            })
            .map(str::to_string)
            .collect();
        assert!(
            leaked.is_empty(),
            "table {} leaked rows after removing last stage of rally: {:?}",
            STOCK_TABLES[tbl_idx].name,
            leaked
        );
    }
    // RallyeAveyron must remain intact
    let (pkg_loc, dt_loc) = read_table(&u0, 3);
    assert!(dt_loc
        .rows
        .iter()
        .any(|(mn, _)| pkg_loc.get_name(mn.index).unwrap() == "RallyeAveyron"));
}

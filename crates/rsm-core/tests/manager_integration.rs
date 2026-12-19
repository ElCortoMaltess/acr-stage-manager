use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use rsm_core::journal::OperationKind;
use rsm_core::manager::StageManager;
use rsm_core::pack::{hash_file, PackSpec};
use rsm_core::RsmError;
use rsm_registry::{LevelCard, LocationCard, MenuCard, TextureEntry, TrackCard, VariantCard};
use tempfile::TempDir;

const REAL_PAKS_DIR: &str =
    r"G:\SteamLibrary\steamapps\common\Assetto Corsa Rally\acr\Content\Paks";

fn snapshot_dir_hashes(dir: &Path) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    if !dir.exists() {
        return map;
    }
    for entry in fs::read_dir(dir).unwrap() {
        let entry = entry.unwrap();
        let path = entry.path();
        if path.is_file() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let (_, sha) = hash_file(&path).unwrap();
            map.insert(name, sha);
        }
    }
    map
}

fn build_test_rsmstage(
    work_dir: &Path,
    rally_id: &str,
    stage_id: &str,
    build_number: &str,
    rally_row: &str,
    rally_name: &str,
    track_row: &str,
    track_name: &str,
    legacy_replaces: Option<Vec<String>>,
) -> PathBuf {
    let stage_dir = work_dir.join(format!("src_{rally_id}_{stage_id}_{build_number}"));
    fs::create_dir_all(&stage_dir).unwrap();

    let stem = format!("zz_rsm_{rally_id}_{stage_id}_P");
    let rel_path = format!("acr/Content/RSM/{rally_id}/{stage_id}/{track_row}.umap");
    let pkg = rsm_registry::PackageToPack {
        chunk_id_be: rsm_registry::ue_package_chunk_id_be(&rel_path),
        relative_path: rel_path,
        imported_packages: vec![],
        data: format!("STAGE_{stem}_{build_number}").into_bytes(),
    };
    let (utoc, ucas, pak) =
        rsm_registry::write_uncompressed_registry_container(&stage_dir, &stem, &[pkg]).unwrap();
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

#[test]
fn install_update_remove_3_stages_and_zero_stage_checksum_proof() {
    let paks_dir = Path::new(REAL_PAKS_DIR);
    if !paks_dir.join("pakchunk1-Windows.utoc").exists() {
        return;
    }

    let tmp = TempDir::new().unwrap();
    let mods_dir = tmp.path().join("~mods");
    let state_dir = tmp.path().join("state");
    fs::create_dir_all(&mods_dir).unwrap();

    // Pre-existing benign non-RSM mod in ~mods
    fs::write(mods_dir.join("custom_livery_P.pak"), b"BENIGN_CAR_LIVERY").unwrap();
    let initial_snapshot = snapshot_dir_hashes(&mods_dir);

    let mgr = StageManager::new(paks_dir.to_path_buf(), mods_dir.clone(), state_dir)
        .without_live_game_lock();

    let p1 = build_test_rsmstage(
        tmp.path(),
        "rivesdolt",
        "es5bozouls",
        "b1-20261201-1000",
        "RivesDOlt",
        "Rives d'Olt",
        "RdoEs5Bozouls",
        "ES5 Bozouls",
        None,
    );
    let p1_v2 = build_test_rsmstage(
        tmp.path(),
        "rivesdolt",
        "es5bozouls",
        "b2-20261201-1200",
        "RivesDOlt",
        "Rives d'Olt",
        "RdoEs5Bozouls",
        "ES5 Bozouls v2",
        None,
    );
    let p2 = build_test_rsmstage(
        tmp.path(),
        "rivesdolt",
        "es6estaing",
        "b1-20261201-1100",
        "RivesDOlt",
        "Rives d'Olt",
        "RdoEs6Estaing",
        "ES6 Estaing",
        None,
    );
    let p3 = build_test_rsmstage(
        tmp.path(),
        "testrally",
        "test3",
        "b1-20261201-1130",
        "TestRally",
        "Test Rally",
        "TrlTest3",
        "Test Stage 3",
        None,
    );

    // Preview & install stage 1
    let prev1 = mgr.preview_install(&p1).unwrap();
    assert_eq!(prev1.operation, OperationKind::Install);
    assert!(prev1.has_enough_space);
    assert_eq!(prev1.files_to_add.len(), 6); // 3 stage files + 3 registry files
    mgr.install_stage(&p1).unwrap();

    // Install stage 2 (same rally) & stage 3 (second rally)
    mgr.install_stage(&p2).unwrap();
    mgr.install_stage(&p3).unwrap();
    assert_eq!(mgr.list_installed().unwrap().len(), 3);

    // Verify ~mods has ONLY .pak/.utoc/.ucas files (no stray JSONs!)
    for entry in fs::read_dir(&mods_dir).unwrap() {
        let name = entry.unwrap().file_name().to_string_lossy().into_owned();
        assert!(
            name.ends_with(".pak") || name.ends_with(".utoc") || name.ends_with(".ucas"),
            "unexpected non-pak file in ~mods: {name}"
        );
    }

    // Preview & update stage 1 to b2
    let prev_upd = mgr.preview_update(&p1_v2).unwrap();
    assert_eq!(prev_upd.operation, OperationKind::Update);
    assert_eq!(prev_upd.files_to_replace.len(), 6);
    mgr.install_stage(&p1_v2).unwrap();

    // Remove stage 2 -> registry still present
    let rem2 = mgr.remove_stage("es6estaing").unwrap();
    assert!(!rem2.registry_removed);
    assert_eq!(rem2.remaining_stages, 2);
    assert!(mods_dir.join("zz_rsm_registry_P.utoc").exists());

    // Remove stage 3 -> registry still present
    let rem3 = mgr.remove_stage("test3").unwrap();
    assert!(!rem3.registry_removed);
    assert_eq!(rem3.remaining_stages, 1);

    // Preview & remove last stage (es5bozouls) -> registry deleted!
    let prev_rem1 = mgr.preview_remove("es5bozouls").unwrap();
    assert_eq!(prev_rem1.files_to_delete.len(), 6); // 3 stage + 3 registry
    let rem1 = mgr.remove_stage("es5bozouls").unwrap();
    assert!(rem1.registry_removed);
    assert_eq!(rem1.remaining_stages, 0);

    // CHECKSUM PROOF: ~mods is byte-for-byte identical to starting state!
    let final_snapshot = snapshot_dir_hashes(&mods_dir);
    assert_eq!(
        final_snapshot, initial_snapshot,
        "~mods after removing last stage must match starting state byte-for-byte"
    );
}

#[test]
fn legacy_es5_coexistence_refused_and_migration_succeeds() {
    let paks_dir = Path::new(REAL_PAKS_DIR);
    if !paks_dir.join("pakchunk1-Windows.utoc").exists() {
        return;
    }

    let tmp = TempDir::new().unwrap();
    let mods_dir = tmp.path().join("~mods");
    let state_dir = tmp.path().join("state");
    fs::create_dir_all(&mods_dir).unwrap();

    // Seed legacy single-stage ES5 files
    for ext in ["pak", "utoc", "ucas"] {
        fs::write(mods_dir.join(format!("zz_aveyron_s_es5bozouls_P.{ext}")), b"LEGACY_STAGE")
            .unwrap();
        fs::write(mods_dir.join(format!("zz_aveyron_registry_P.{ext}")), b"LEGACY_REG").unwrap();
    }

    let mgr = StageManager::new(paks_dir.to_path_buf(), mods_dir.clone(), state_dir)
        .without_live_game_lock();

    // Unrelated stage must be refused while legacy ES5 registry is present
    let unrelated = build_test_rsmstage(
        tmp.path(),
        "testrally",
        "test3",
        "b1-20261201-1130",
        "TestRally",
        "Test Rally",
        "TrlTest3",
        "Test Stage 3",
        None,
    );
    let err = mgr
        .install_stage(&unrelated)
        .expect_err("unrelated stage must refuse while legacy registry is installed");
    assert!(matches!(err, RsmError::LegacyRegistryConflict(_)));

    // New ES5 pack declaring legacy_replaces migrates cleanly!
    let es5_mig = build_test_rsmstage(
        tmp.path(),
        "rivesdolt",
        "es5bozouls",
        "b18-20261201-2015",
        "RivesDOlt",
        "Rives d'Olt",
        "RdoEs5Bozouls",
        "ES5 Bozouls",
        Some(vec![
            "zz_aveyron_s_es5bozouls_P".to_string(),
            "zz_aveyron_registry_P".to_string(),
        ]),
    );

    let prev = mgr.preview_install(&es5_mig).unwrap();
    assert!(prev.is_legacy_migration);
    assert_eq!(prev.files_to_delete.len(), 6);

    let rep = mgr.install_stage(&es5_mig).unwrap();
    assert_eq!(rep.migrated_legacy_files.len(), 6);
    assert!(!mods_dir.join("zz_aveyron_registry_P.utoc").exists());
    assert!(!mods_dir.join("zz_aveyron_s_es5bozouls_P.pak").exists());
    assert!(mods_dir.join("zz_rsm_rivesdolt_es5bozouls_P.pak").exists());
    assert!(mods_dir.join("zz_rsm_registry_P.utoc").exists());
}

#[test]
fn foreign_conflicting_registry_is_refused() {
    let paks_dir = Path::new(REAL_PAKS_DIR);
    if !paks_dir.join("pakchunk1-Windows.utoc").exists() {
        return;
    }

    let tmp = TempDir::new().unwrap();
    let mods_dir = tmp.path().join("~mods");
    let state_dir = tmp.path().join("state");
    fs::create_dir_all(&mods_dir).unwrap();

    fs::write(mods_dir.join("zz_acrxs_registry_P.utoc"), b"FOREIGN_REG").unwrap();
    let mgr = StageManager::new(paks_dir.to_path_buf(), mods_dir, state_dir)
        .without_live_game_lock();

    let p1 = build_test_rsmstage(
        tmp.path(),
        "testrally",
        "test3",
        "b1-20261201-1130",
        "TestRally",
        "Test Rally",
        "TrlTest3",
        "Test Stage 3",
        None,
    );
    let err = mgr
        .install_stage(&p1)
        .expect_err("foreign registry must be refused");
    assert!(matches!(err, RsmError::ForeignRegistryConflict(_)));
}

#[test]
fn acr_daily_cooperates_without_blocking_or_deletion() {
    let paks_dir = Path::new(REAL_PAKS_DIR);
    if !paks_dir.join("pakchunk1-Windows.utoc").exists() {
        return;
    }

    let tmp = TempDir::new().unwrap();
    let mods_dir = tmp.path().join("~mods");
    let state_dir = tmp.path().join("state");
    fs::create_dir_all(&mods_dir).unwrap();

    // Seed ACR Daily's cooperative higher-priority merger (with DT_Tracks bytes inside .utoc)
    fs::write(mods_dir.join("zz_acrdaily_stagelist_9_P.pak"), b"ACRDAILY_PAK").unwrap();
    fs::write(
        mods_dir.join("zz_acrdaily_stagelist_9_P.utoc"),
        b"ACRDAILY_UTOC_DT_Tracks_DT_RallyWeekendCalendarPreset",
    )
    .unwrap();
    fs::write(mods_dir.join("zz_acrdaily_stagelist_9_P.ucas"), b"ACRDAILY_UCAS").unwrap();
    let start_hashes = snapshot_dir_hashes(&mods_dir);

    let mgr = StageManager::new(paks_dir.to_path_buf(), mods_dir.clone(), state_dir)
        .without_live_game_lock();
    let p1 = build_test_rsmstage(
        tmp.path(),
        "testrally",
        "test3",
        "b1-20261201-1130",
        "TestRally",
        "Test Rally",
        "TrlTest3",
        "Test Stage 3",
        None,
    );

    // Preview must NOT block, must have zero conflict warnings, and must surface ACR Daily notice
    let prev = mgr.preview_install(&p1).unwrap();
    assert!(prev.warnings.is_empty(), "ACR Daily must not emit conflict warnings");
    assert!(
        prev.acr_daily_notice
            .as_deref()
            .map(|n| n.contains("zz_acrdaily_stagelist_9_P"))
            .unwrap_or(false),
        "ACR Daily notice must be surfaced in ActionPreview"
    );

    // Install succeeds and leaves ACR Daily untouched
    mgr.install_stage(&p1).unwrap();
    assert!(mods_dir.join("zz_rsm_registry_P.utoc").exists());
    assert!(mods_dir.join("zz_acrdaily_stagelist_9_P.utoc").exists());

    // Remove last stage deletes zz_rsm_registry_P.* and leaves ACR Daily byte-for-byte untouched
    let rem_prev = mgr.preview_remove("test3").unwrap();
    assert!(rem_prev.acr_daily_notice.is_some());
    mgr.remove_stage("test3").unwrap();
    assert!(!mods_dir.join("zz_rsm_registry_P.utoc").exists());
    assert_eq!(snapshot_dir_hashes(&mods_dir), start_hashes);
}

#[test]
fn backup_legacy_files_moves_to_legacy_backup_and_unblocks_install() {
    let paks_dir = Path::new(REAL_PAKS_DIR);
    if !paks_dir.join("pakchunk1-Windows.utoc").exists() {
        return;
    }

    let tmp = TempDir::new().unwrap();
    let mods_dir = tmp.path().join("~mods");
    let state_dir = tmp.path().join("state");
    fs::create_dir_all(&mods_dir).unwrap();

    for ext in ["pak", "utoc", "ucas"] {
        fs::write(
            mods_dir.join(format!("zz_aveyron_registry_P.{ext}")),
            b"LEGACY_REG",
        )
        .unwrap();
    }

    let mgr = StageManager::new(paks_dir.to_path_buf(), mods_dir.clone(), state_dir)
        .without_live_game_lock();
    let causses = build_test_rsmstage(
        tmp.path(),
        "causses",
        "shakedown",
        "b1-20261202-1200",
        "TerreDesCausses",
        "Terre des Causses",
        "RsmCaussesShakedown",
        "Shakedown Villeneuve",
        None,
    );

    // Before backup, unrelated install returns LegacyRegistryConflict
    assert!(matches!(
        mgr.install_stage(&causses),
        Err(RsmError::LegacyRegistryConflict(_))
    ));

    // 1-click backup moves legacy files into ~mods\_legacy_backup\*.bak
    let moved = mgr.backup_legacy_files().unwrap();
    assert_eq!(moved.len(), 3);
    for (_, dst) in &moved {
        assert!(dst.exists());
        assert_eq!(
            dst.parent().and_then(|p| p.file_name()).and_then(|n| n.to_str()),
            Some("_legacy_backup")
        );
        assert!(dst.to_string_lossy().ends_with(".bak"));
    }

    // Install now succeeds cleanly!
    mgr.install_stage(&causses).unwrap();
    assert!(mods_dir.join("zz_rsm_causses_shakedown_P.pak").exists());
    assert!(mods_dir.join("zz_rsm_registry_P.utoc").exists());
}

#[test]
fn foreign_stage_co_management_park_enable_merge_and_priority_3() {
    let paks_dir = Path::new(REAL_PAKS_DIR);
    if !paks_dir.join("pakchunk1-Windows.utoc").exists() {
        return;
    }

    let tmp = TempDir::new().unwrap();
    let mods_dir = tmp.path().join("~mods");
    let state_dir = tmp.path().join("state");
    fs::create_dir_all(&mods_dir).unwrap();

    // 1. Create a real synthetic foreign registry (`pakchunk99-SandoRegistry_2_P.{pak,utoc,ucas}`)
    // containing a genuine foreign stage row ("ForeignSandoTrack") built via rsm_registry!
    let foreign_work = tmp.path().join("foreign_gen");
    let foreign_stage_pack = build_test_rsmstage(
        &foreign_work,
        "sando",
        "sando1",
        "b1-20261202-1000",
        "SandoRally",
        "Sando Rally",
        "ForeignSandoTrack",
        "Sando Special Stage",
        None,
    );
    let foreign_card = rsm_core::pack::read_menu_card_from_rsmstage(&foreign_stage_pack)
        .unwrap()
        .unwrap();
    let foreign_input = rsm_registry::StageMenuInput {
        stage_id: "sando1".to_string(),
        rally_id: Some("sando".to_string()),
        stage_order: None,
        build_sort_key: (1, 2026, 12, 2, 10, 0),
        card: foreign_card,
    };
    rsm_registry::rebuild_registry_with_foreign(
        paks_dir,
        &[foreign_input],
        &[],
        &mods_dir,
        "pakchunk99-SandoRegistry_2_P",
    )
    .unwrap();

    // Also drop a corrupt foreign registry (`zz_acrxs_registry_P.utoc`) to test graceful warning/skip
    fs::write(mods_dir.join("zz_acrxs_registry_P.utoc"), b"CORRUPT_UTOC_DATA").unwrap();

    let scan = rsm_core::game::scan_mods_dir(&mods_dir).unwrap();
    assert_eq!(scan.foreign_stage_packs.len(), 2);
    let sando = scan
        .foreign_stage_packs
        .iter()
        .find(|p| p.stem == "pakchunk99-SandoRegistry_2_P")
        .expect("SandoRegistry_2_P must be detected");
    assert!(sando.has_menu_tables);
    assert!(sando.requires_priority_3);
    assert!(!sando.is_parked);

    let mgr = StageManager::new(paks_dir.to_path_buf(), mods_dir.clone(), state_dir)
        .without_live_game_lock();

    // 2. Non-destructive Park (.rsm-off) & Enable toggle on zz_acrxs_registry_P
    let parked = mgr
        .set_foreign_pack_parked("zz_acrxs_registry_P", true)
        .unwrap();
    assert_eq!(parked.len(), 1);
    assert!(mods_dir.join("zz_acrxs_registry_P.utoc.rsm-off").exists());
    assert!(!mods_dir.join("zz_acrxs_registry_P.utoc").exists());

    let scan_after_park = rsm_core::game::scan_mods_dir(&mods_dir).unwrap();
    let acrxs = scan_after_park
        .foreign_stage_packs
        .iter()
        .find(|p| p.stem == "zz_acrxs_registry_P")
        .unwrap();
    assert!(acrxs.is_parked);
    assert!(
        !scan_after_park
            .foreign_mods
            .iter()
            .any(|m| m.file_name.contains("acrxs")),
        "parked .rsm-off mod must not be an active conflict"
    );

    // 3. Install an RSM stage while co-merging active `pakchunk99-SandoRegistry_2_P`:
    // MUST emit `zz_rsm_registry_3_P.{pak,utoc,ucas}` containing BOTH the RSM stage AND ForeignSandoTrack!
    let rsm_pack = build_test_rsmstage(
        tmp.path(),
        "causses",
        "shakedown",
        "b1-20261202-1200",
        "TerreDesCausses",
        "Terre des Causses",
        "RsmCaussesShakedown",
        "Shakedown Villeneuve",
        None,
    );
    let report = mgr
        .install_stage_with_foreign(&rsm_pack, &["pakchunk99-SandoRegistry_2_P".to_string()])
        .unwrap();
    assert_eq!(report.registry_base_name, "zz_rsm_registry_3_P");
    assert!(mods_dir.join("zz_rsm_registry_3_P.utoc").exists());
    assert!(!mods_dir.join("zz_rsm_registry_P.utoc").exists());

    // Verify merged DT_Tracks inside zz_rsm_registry_3_P.utoc contains BOTH ForeignSandoTrack & RsmCaussesShakedown!
    let reader =
        rsm_registry::IoStoreReader::open(&mods_dir.join("zz_rsm_registry_3_P.utoc")).unwrap();
    let dt_tracks_cid = rsm_registry::iostore::make_package_chunk_id(0x5968_3ba0_8e4d_e735);
    let dt_tracks_bytes = reader.read_chunk(&dt_tracks_cid).unwrap();
    let dt_pkg = rsm_registry::zen_pkg::ZenDataTablePackage::parse(&dt_tracks_bytes).unwrap();
    let dt_export = rsm_registry::unversioned::DataTableExport::parse(
        &dt_pkg.export_data,
        rsm_registry::unversioned::SCHEMA_DT_TRACKS,
    )
    .unwrap();
    let row_names: Vec<String> = dt_export
        .rows
        .iter()
        .map(|(rn, _)| dt_pkg.get_name(rn.index).unwrap().to_string())
        .collect();
    assert!(row_names.iter().any(|n| n == "RsmCaussesShakedown"));
    assert!(row_names.iter().any(|n| n == "ForeignSandoTrack"));

    // 4. Re-enable corrupt zz_acrxs_registry_P and call rebuild_merged_registry including both:
    // corrupt foreign .utoc must produce a non-fatal warning and NOT crash rebuild!
    mgr.set_foreign_pack_parked("zz_acrxs_registry_P", false)
        .unwrap();
    assert!(mods_dir.join("zz_acrxs_registry_P.utoc").exists());
    let rebuild = mgr
        .rebuild_merged_registry(&[
            "pakchunk99-SandoRegistry_2_P".to_string(),
            "zz_acrxs_registry_P".to_string(),
        ])
        .unwrap();
    assert_eq!(rebuild.registry_base_name, "zz_rsm_registry_3_P");
    assert!(!rebuild.warnings.is_empty());

    // 5. Park SandoRegistry_2_P and rebuild -> falls back to plain `zz_rsm_registry_P` and cleans up `_3_P`!
    mgr.set_foreign_pack_parked("pakchunk99-SandoRegistry_2_P", true)
        .unwrap();
    let rebuild_plain = mgr.rebuild_merged_registry(&[]).unwrap();
    assert_eq!(rebuild_plain.registry_base_name, "zz_rsm_registry_P");
    assert!(mods_dir.join("zz_rsm_registry_P.utoc").exists());
    assert!(!mods_dir.join("zz_rsm_registry_3_P.utoc").exists());
}

#[test]
fn clean_room_recipe_pack_guides_missing_tools_and_installs_cleanly() {
    let paks_dir = Path::new(REAL_PAKS_DIR);
    if !paks_dir.join("pakchunk1-Windows.utoc").exists() {
        return;
    }

    let tmp = TempDir::new().unwrap();
    let mods_dir = tmp.path().join("~mods");
    let state_dir = tmp.path().join("state");
    fs::create_dir_all(&mods_dir).unwrap();

    let build_recipe_pack = |stage_id: &str, requires_retoc: bool, requires_usmap: bool| -> PathBuf {
        let src = tmp.path().join(format!("recipe_src_{stage_id}_{requires_retoc}"));
        fs::create_dir_all(&src).unwrap();
        let card_path = src.join("menu_card.json");
        let recipe_json = src.join("recipe.json");
        let spline_json = src.join("spline.json");
        let track_row = format!("RsmRecipe{stage_id}");
        let variant_row = format!("{track_row}FullForward");
        let ui_root = format!("/Game/RSM/causses/{stage_id}/UI");

        let card = MenuCard {
            format_version: 1,
            channel: rsm_registry::StageChannel::Release,
            menu_art_approved: None,
            menu_art_approved_by: None,
            menu_art_approved_at_utc: None,
            surface: Some(rsm_registry::SurfacePreset::Gravel),
            stage_order: Some(1),
            level: LevelCard {
                row_name: track_row.clone(),
                template_row: "WelesS4HafrenSouth".to_string(),
                package_path: format!("/Game/RSM/causses/{stage_id}/{track_row}"),
                asset_name: track_row.clone(),
            },
            location: LocationCard {
                row_name: "TerreDesCausses".to_string(),
                location_id: Some("terre_des_causses".to_string()),
                template_row: "Wales".to_string(),
                surface: Some(rsm_registry::SurfacePreset::Gravel),
                name: "Terre des Causses".to_string(),
                history_and_trivia: "Clean-room gravel recipe.".to_string(),
                logo: Some(TextureEntry {
                    row_name: "TerreDesCausses".to_string(),
                    template_row: "Wales".to_string(),
                    package_path: format!("{ui_root}/T_Logo"),
                    asset_name: "T_Logo".to_string(),
                }),
                background: Some(TextureEntry {
                    row_name: "TerreDesCausses".to_string(),
                    template_row: "Wales".to_string(),
                    package_path: format!("{ui_root}/T_Bg"),
                    asset_name: "T_Bg".to_string(),
                }),
                country_row: None,
                custom_country: None,
            },
            track: TrackCard {
                row_name: track_row.clone(),
                template_row: "WalesS4HafrenSouth".to_string(),
                name: "SS1 Recipe Stage".to_string(),
                map_texture_row: Some(format!("{track_row}Track")),
                track_image_row: Some(format!("{track_row}Background")),
                lobby_track_image_row: Some(format!("{track_row}Background")),
            },
            variants: vec![VariantCard {
                row_name: variant_row.clone(),
                template_row: "WelesS4HafrenSouthFullForward".to_string(),
                surface_template_row: "WelesS4HafrenSouthFullForward".to_string(),
                surface: Some(rsm_registry::SurfacePreset::Gravel),
                name: "SS1".to_string(),
                stage_name: "SS1 Recipe Stage".to_string(),
                length_km: 4.5,
                average_road_width_m: 4.2,
                elevation_min_m: 380.0,
                elevation_max_m: 450.0,
                elevation_start_m: 400.0,
                start_lat: 44.4,
                start_lon: 2.0,
                sectors_km: vec![2.25, 2.25],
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
                    package_path: format!("{ui_root}/T_Map"),
                    asset_name: "T_Map".to_string(),
                },
                TextureEntry {
                    row_name: format!("{track_row}Background"),
                    template_row: "HafrenSouthBackground".to_string(),
                    package_path: format!("{ui_root}/T_Backdrop"),
                    asset_name: "T_Backdrop".to_string(),
                },
                TextureEntry {
                    row_name: format!("{variant_row}_VariantImage"),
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
                    row_name: format!("{variant_row}_VariantMap"),
                    template_row: "HafrenSouthFullForward_VariantMap".to_string(),
                    package_path: format!("{ui_root}/T_MapSmall"),
                    asset_name: "T_MapSmall".to_string(),
                },
                TextureEntry {
                    row_name: format!("{variant_row}_Elevation"),
                    template_row: "HafrenSouthFullForward_Elevation".to_string(),
                    package_path: format!("{ui_root}/T_Elev"),
                    asset_name: "T_Elev".to_string(),
                },
            ],
            loading_screen: None,
            terrain_accuracy: None,
        };
        fs::write(&card_path, serde_json::to_vec_pretty(&card).unwrap()).unwrap();
        let spec_meta = rsm_core::pack::RecipeSpec {
            schema: "rsm_recipe/1".to_string(),
            requires_retoc,
            requires_usmap,
            output_stem: None,
            notes: Some("Requires retoc and ACR Mappings.usmap for local cooking.".to_string()),
        };
        fs::write(&recipe_json, serde_json::to_vec_pretty(&spec_meta).unwrap()).unwrap();
        fs::write(&spline_json, br#"{"points":[[0,0,0],[100,0,2]]}"#).unwrap();

        let pack_spec = PackSpec {
            stage_id: stage_id.to_string(),
            rally_id: "causses".to_string(),
            stage_name: "SS1 Recipe Stage".to_string(),
            rally_name: "Terre des Causses".to_string(),
            build_number: "b1-20261211-1200".parse().unwrap(),
            display_label: Some("1.0".to_string()),
            rsm_version: "0.10.0".to_string(),
            game_build_id: "26756580".to_string(),
            maker_name: "Rally Studio Maker".to_string(),
            maker_url: None,
            summary: Some("Zero-game-byte recipe pack.".to_string()),
            legacy_replaces: None,
            files: vec![
                ("menu_card.json".to_string(), card_path),
                ("recipe/recipe.json".to_string(), recipe_json),
                ("recipe/spline.json".to_string(), spline_json),
            ],
        };
        let out_path = tmp.path().join(format!("recipe_{stage_id}_{requires_retoc}.rsmstage"));
        rsm_core::pack::pack_stage_with_options(
            &pack_spec,
            &out_path,
            &rsm_core::pack::PackOptions {
                channel: rsm_core::approval::StageChannel::Draft,
                pack_kind: rsm_core::pack::PackKind::Recipe,
                location_id: Some("terre_des_causses".to_string()),
                stage_order: Some(1),
                ..Default::default()
            },
        )
        .unwrap();
        out_path
    };

    let mgr = StageManager::new(paks_dir.to_path_buf(), mods_dir.clone(), state_dir.clone())
        .without_live_game_lock();

    // 1. Recipe pack requiring usmap when missing -> preview returns clear guidance & install returns RecipeToolsMissing
    let needs_tools_pack = build_recipe_pack("ss1tools", false, true);
    let preview = mgr.preview_install(&needs_tools_pack).unwrap();
    assert_eq!(preview.pack_kind, rsm_core::pack::PackKind::Recipe);
    assert!(
        preview
            .recipe_tools_guidance
            .as_deref()
            .is_some_and(|g| g.contains("usmap")),
        "preview must provide clear guidance when usmap is missing"
    );
    let err = mgr.install_stage(&needs_tools_pack).unwrap_err();
    assert!(matches!(err, RsmError::RecipeToolsMissing { .. }));

    // 2. Clean-room recipe pack with tools satisfied -> installs & registers & removes cleanly!
    let self_contained_recipe = build_recipe_pack("ss1clean", false, false);
    let report = mgr.install_stage(&self_contained_recipe).unwrap();
    assert!(report.manifest.is_recipe());
    assert!(mods_dir.join("zz_rsm_causses_ss1clean_P.utoc").exists());
    assert!(mods_dir.join("zz_rsm_registry_P.utoc").exists());
    assert!(mgr.recipe_dir("causses", "ss1clean").join("spline.json").exists());

    let rem = mgr.remove_stage("ss1clean").unwrap();
    assert!(rem.registry_removed);
    assert!(!mods_dir.join("zz_rsm_causses_ss1clean_P.utoc").exists());
    assert!(!mgr.recipe_dir("causses", "ss1clean").exists());
}

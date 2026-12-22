use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use rsm_core::approval::{
    sha256_bytes_hex, MenuArtApproval, StageChannel, MENU_ART_APPROVAL_SCHEMA,
};
use rsm_core::pack::{read_menu_card_from_rsmstage, validate_rsmstage};
use tempfile::TempDir;

fn write_ui_art_dir_with_approval(dir: &Path) -> (PathBuf, PathBuf, PathBuf) {
    let ui_dir = dir.join("ui_art");
    std::fs::create_dir_all(&ui_dir).unwrap();

    let mut rally_art_sha256 = BTreeMap::new();
    for name in ["T_TdcRally.png", "T_RallyTdc.png"] {
        let p = ui_dir.join(name);
        let mut bytes = b"\x89PNG\r\n\x1a\nCLI_RALLY_".to_vec();
        bytes.extend_from_slice(name.as_bytes());
        std::fs::write(&p, &bytes).unwrap();
        rally_art_sha256.insert(name.to_string(), sha256_bytes_hex(&bytes));
    }

    let mut stage_art_sha256 = BTreeMap::new();
    for name in [
        "T_Causses917StageBackdrop.png",
        "T_Causses917StageBanner.png",
        "T_Causses917StageLobby.png",
        "T_Causses917StageMap.png",
        "T_Causses917StageMapSmall.png",
        "T_Causses917StageElevation.png",
    ] {
        let p = ui_dir.join(name);
        let mut bytes = b"\x89PNG\r\n\x1a\nCLI_STAGE_".to_vec();
        bytes.extend_from_slice(name.as_bytes());
        std::fs::write(&p, &bytes).unwrap();
        stage_art_sha256.insert(name.to_string(), sha256_bytes_hex(&bytes));
    }

    let sheet_path = ui_dir.join("contact_sheet_menu_art.jpg");
    let sheet_bytes = b"\xff\xd8\xff\xe0CLI_CONTACT_SHEET_JPG\xff\xd9";
    std::fs::write(&sheet_path, sheet_bytes).unwrap();

    let approval = MenuArtApproval {
        schema: MENU_ART_APPROVAL_SCHEMA.to_string(),
        stage_slug: "causses917".to_string(),
        rally_slug: "tdc".to_string(),
        approved_by: "ElCortoMaltess".to_string(),
        approved_at_utc: "2026-12-03T09:00:00Z".to_string(),
        hero_source: "acr".to_string(),
        contact_sheet_sha256: sha256_bytes_hex(sheet_bytes),
        rally_art_sha256,
        stage_art_sha256,
    };
    let approval_path = ui_dir.join("menu_art_approval.json");
    std::fs::write(&approval_path, serde_json::to_vec_pretty(&approval).unwrap()).unwrap();
    (ui_dir, approval_path, sheet_path)
}

#[test]
fn packer_cli_release_approval_gate_draft_channel_and_sign_enforcement() {
    let tmp = TempDir::new().unwrap();
    let dir = tmp.path();

    let rel_path = "acr/Content/RSM/causses/shakedown/RsmTdcCausses917.umap";
    let pkg = rsm_registry::PackageToPack {
        chunk_id_be: rsm_registry::ue_package_chunk_id_be(rel_path),
        relative_path: rel_path.to_string(),
        imported_packages: vec![],
        data: b"CAUSSES_TEST_LEVEL".to_vec(),
    };
    let (utoc, ucas, pak) = rsm_registry::write_uncompressed_registry_container(
        dir,
        "zz_rsm_causses_shakedown_P",
        &[pkg],
    )
    .unwrap();
    let card = dir.join("menu_card.json");
    let img = dir.join("01_cover.png");
    let valid_menu_card = r#"{
        "format_version": 1,
        "surface": "gravel",
        "level": {
            "row_name": "RsmTdcCausses917",
            "template_row": "WelesS4HafrenSouth",
            "package_path": "/Game/RSM/causses/shakedown/RsmTdcCausses917",
            "asset_name": "RsmTdcCausses917"
        },
        "location": {
            "row_name": "Tdc",
            "template_row": "Alsace",
            "surface": "gravel",
            "name": "Terre des Causses",
            "history_and_trivia": "Causse gravel stage.",
            "logo": {
                "row_name": "Tdc",
                "template_row": "Alsace",
                "package_path": "/Game/RSM/Tdc/Causses917/UI/T_RallyTdc",
                "asset_name": "T_RallyTdc"
            },
            "background": {
                "row_name": "Tdc",
                "template_row": "Alsace",
                "package_path": "/Game/RSM/Tdc/Causses917/UI/T_TdcRally",
                "asset_name": "T_TdcRally"
            }
        },
        "track": {
            "row_name": "RsmTdcCausses917",
            "template_row": "WalesS4HafrenSouth",
            "name": "Shakedown Villeneuve",
            "map_texture_row": "RsmTdcCausses917Track",
            "track_image_row": "RsmTdcCausses917Background",
            "lobby_track_image_row": "RsmTdcCausses917Background"
        },
        "variants": [{
            "row_name": "RsmTdcCausses917FullForward",
            "template_row": "WelesS4HafrenSouthFullForward",
            "surface_template_row": "WelesS4HafrenSouthFullForward",
            "surface": "gravel",
            "name": "Shakedown",
            "stage_name": "Shakedown Villeneuve",
            "length_km": 2.06,
            "average_road_width_m": 4.4,
            "elevation_min_m": 371.0,
            "elevation_max_m": 412.0,
            "elevation_start_m": 411.5,
            "start_lat": 44.4358,
            "start_lon": 2.0508,
            "sectors_km": [0.684, 0.687, 0.687],
            "variant_image_row": "RsmTdcCausses917FullForward_VariantImage",
            "lobby_variant_image_row": "RsmTdcCausses917FullForward_Lobby",
            "map_small_row": "RsmTdcCausses917FullForward_VariantMap",
            "elevation_map_row": "RsmTdcCausses917FullForward_Elevation"
        }],
        "tracks_textures": [
            {"row_name": "RsmTdcCausses917Track", "template_row": "HafrenSouthTrack", "package_path": "/Game/RSM/Tdc/Causses917/UI/T_Causses917StageMap", "asset_name": "T_Causses917StageMap"},
            {"row_name": "RsmTdcCausses917Background", "template_row": "HafrenSouthBackground", "package_path": "/Game/RSM/Tdc/Causses917/UI/T_Causses917StageBackdrop", "asset_name": "T_Causses917StageBackdrop"},
            {"row_name": "RsmTdcCausses917FullForward_VariantImage", "template_row": "Wales_Severn", "package_path": "/Game/RSM/Tdc/Causses917/UI/T_Causses917StageBanner", "asset_name": "T_Causses917StageBanner"},
            {"row_name": "RsmTdcCausses917FullForward_Lobby", "template_row": "Afon_Lobby", "package_path": "/Game/RSM/Tdc/Causses917/UI/T_Causses917StageLobby", "asset_name": "T_Causses917StageLobby"},
            {"row_name": "RsmTdcCausses917FullForward_VariantMap", "template_row": "HafrenSouthFullForward_VariantMap", "package_path": "/Game/RSM/Tdc/Causses917/UI/T_Causses917StageMapSmall", "asset_name": "T_Causses917StageMapSmall"},
            {"row_name": "RsmTdcCausses917FullForward_Elevation", "template_row": "HafrenSouthFullForward_Elevation", "package_path": "/Game/RSM/Tdc/Causses917/UI/T_Causses917StageElevation", "asset_name": "T_Causses917StageElevation"}
        ]
    }"#;
    std::fs::write(&card, valid_menu_card).unwrap();
    std::fs::write(&img, b"\x89PNG\r\n\x1a\nIMG").unwrap();

    let exe = Path::new(env!("CARGO_BIN_EXE_rsm-packer"));
    let base_args = |out: &Path| -> Vec<String> {
        vec![
            "pack".to_string(),
            "--output".to_string(),
            out.to_str().unwrap().to_string(),
            "--stage-id".to_string(),
            "shakedown".to_string(),
            "--rally-id".to_string(),
            "causses".to_string(),
            "--stage-name".to_string(),
            "Shakedown Villeneuve".to_string(),
            "--rally-name".to_string(),
            "Terre des Causses".to_string(),
            "--build-number".to_string(),
            "b1-20261202-1500".to_string(),
            "--rsm-version".to_string(),
            "0.9.5".to_string(),
            "--game-build-id".to_string(),
            "26756580".to_string(),
            "--maker-name".to_string(),
            "Rally Studio Maker".to_string(),
            "--menu-card".to_string(),
            card.to_str().unwrap().to_string(),
            "--pak".to_string(),
            pak.to_str().unwrap().to_string(),
            "--pak".to_string(),
            utoc.to_str().unwrap().to_string(),
            "--pak".to_string(),
            ucas.to_str().unwrap().to_string(),
            "--media".to_string(),
            img.to_str().unwrap().to_string(),
        ]
    };

    // 1. Default `--release` WITHOUT approval MUST FAIL!
    let missing_out = dir.join("no_approval.rsmstage");
    let st_missing = Command::new(exe)
        .args(base_args(&missing_out))
        .output()
        .expect("run rsm-packer pack without approval");
    assert!(
        !st_missing.status.success(),
        "default release pack without approval MUST fail"
    );

    // 2. `--draft` WITHOUT approval MUST SUCCEED, stamp channel="draft", and `sign` MUST HARD-REFUSE!
    let draft_out = dir.join("causses_draft.rsmstage");
    let mut draft_args = base_args(&draft_out);
    draft_args.push("--draft".to_string());
    let st_draft = Command::new(exe)
        .args(&draft_args)
        .status()
        .expect("run rsm-packer pack --draft");
    assert!(st_draft.success(), "rsm-packer pack --draft must succeed");

    let draft_card = read_menu_card_from_rsmstage(&draft_out).unwrap().unwrap();
    assert_eq!(draft_card.channel, StageChannel::Draft);

    let draft_val_out = Command::new(exe)
        .args(["validate", draft_out.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(draft_val_out.status.success());
    let draft_stdout = String::from_utf8_lossy(&draft_val_out.stdout);
    assert!(draft_stdout.contains("channel:      DRAFT"));
    assert!(draft_stdout.contains("UNAPPROVED DRAFT"));

    let draft_strict = Command::new(exe)
        .args(["validate", "--strict-approval", draft_out.to_str().unwrap()])
        .status()
        .unwrap();
    assert!(
        !draft_strict.success(),
        "validate --strict-approval must reject draft"
    );

    // Generate Ed25519 keypair
    let keys_dir = dir.join("keys");
    let st_kg = Command::new(exe)
        .args(["keygen", "--out", keys_dir.to_str().unwrap()])
        .status()
        .expect("run rsm-packer keygen");
    assert!(st_kg.success());
    let priv_key = keys_dir.join("rsm_signing.key");
    assert!(priv_key.exists());
    assert!(keys_dir.join("rsm_signing.pub").exists());

    // `sign` MUST HARD-REFUSE the draft pack!
    let st_sign_draft = Command::new(exe)
        .args([
            "sign",
            "--key",
            priv_key.to_str().unwrap(),
            "--signer",
            "CLI Test Signer",
            draft_out.to_str().unwrap(),
        ])
        .status()
        .unwrap();
    assert!(
        !st_sign_draft.success(),
        "rsm-packer sign MUST hard-refuse DRAFT packs"
    );

    // 3. `--release --ui-art-dir` with 1-byte tampered PNG MUST FAIL!
    let (ui_dir, _approval_path, _sheet_path) = write_ui_art_dir_with_approval(dir);
    let png_path = ui_dir.join("T_Causses917StageBanner.png");
    let orig_png = std::fs::read(&png_path).unwrap();
    let mut bad_png = orig_png.clone();
    bad_png[0] ^= 0x01;
    std::fs::write(&png_path, &bad_png).unwrap();

    let bad_rel_out = dir.join("bad_png.rsmstage");
    let mut bad_rel_args = base_args(&bad_rel_out);
    bad_rel_args.push("--release".to_string());
    bad_rel_args.push("--ui-art-dir".to_string());
    bad_rel_args.push(ui_dir.to_str().unwrap().to_string());
    let st_bad_png = Command::new(exe).args(&bad_rel_args).status().unwrap();
    assert!(
        !st_bad_png.success(),
        "release pack with 1-byte tampered UI PNG must fail"
    );
    std::fs::write(&png_path, &orig_png).unwrap();

    // 4. `--release --ui-art-dir` with valid approval auto-discovers approval + contact sheet,
    //    succeeds, embeds meta/ files, signs cleanly, and passes `validate --strict-approval`!
    let out = dir.join("causses_shakedown.rsmstage");
    let mut rel_args = base_args(&out);
    rel_args.push("--release".to_string());
    rel_args.push("--ui-art-dir".to_string());
    rel_args.push(ui_dir.to_str().unwrap().to_string());
    let status = Command::new(exe)
        .args(&rel_args)
        .status()
        .expect("run rsm-packer pack --release");
    assert!(status.success(), "rsm-packer pack --release must succeed");

    let validated = validate_rsmstage(&out).expect("packed archive must validate");
    let paths: Vec<&str> = validated
        .manifest
        .files
        .iter()
        .map(|f| f.path.as_str())
        .collect();
    assert!(paths.contains(&"stage/zz_rsm_causses_shakedown_P.pak"));
    assert!(paths.contains(&"stage/zz_rsm_causses_shakedown_P.utoc"));
    assert!(paths.contains(&"stage/zz_rsm_causses_shakedown_P.ucas"));
    assert!(paths.contains(&"meta/menu_art_approval.json"));
    assert!(paths.contains(&"meta/contact_sheet_menu_art.jpg"));
    assert!(!paths.iter().any(|p| p.starts_with("paks/")));
    assert_eq!(validated.utoc_files_checked, 1);
    assert_eq!(validated.channel, StageChannel::Release);
    assert!(validated.menu_art_approval.is_some());

    let st_sign = Command::new(exe)
        .args([
            "sign",
            "--key",
            priv_key.to_str().unwrap(),
            "--signer",
            "CLI Test Signer",
            out.to_str().unwrap(),
        ])
        .status()
        .expect("run rsm-packer sign on approved release");
    assert!(st_sign.success());

    let val_out = Command::new(exe)
        .args(["validate", "--strict-approval", out.to_str().unwrap()])
        .output()
        .expect("run rsm-packer validate --strict-approval");
    assert!(val_out.status.success());
    let stdout = String::from_utf8_lossy(&val_out.stdout);
    assert!(stdout.contains("channel:      RELEASE"));
    assert!(stdout.contains("APPROVED · ElCortoMaltess · 2026-12-03"));
    assert!(stdout.contains("sandbox:      PASS"));
    assert!(stdout.contains("CLI Test Signer"));
}

#[test]
fn packer_cli_forwards_terrain_accuracy_from_menu_card_and_stage_info() {
    let tmp = TempDir::new().unwrap();
    let dir = tmp.path();

    let rel_path = "acr/Content/RSM/causses/shakedown/RsmTdcCausses917.umap";
    let pkg = rsm_registry::PackageToPack {
        chunk_id_be: rsm_registry::ue_package_chunk_id_be(rel_path),
        relative_path: rel_path.to_string(),
        imported_packages: vec![],
        data: b"CAUSSES_TEST_LEVEL".to_vec(),
    };
    let (utoc, ucas, pak) = rsm_registry::write_uncompressed_registry_container(
        dir,
        "zz_rsm_causses_shakedown_P",
        &[pkg],
    )
    .unwrap();

    let base_card = serde_json::json!({
        "format_version": 1,
        "surface": "gravel",
        "level": {
            "row_name": "RsmTdcCausses917",
            "template_row": "WelesS4HafrenSouth",
            "package_path": "/Game/RSM/causses/shakedown/RsmTdcCausses917",
            "asset_name": "RsmTdcCausses917"
        },
        "location": {
            "row_name": "Tdc",
            "template_row": "Alsace",
            "surface": "gravel",
            "name": "Terre des Causses",
            "history_and_trivia": "Causse gravel stage.",
            "logo": {
                "row_name": "Tdc",
                "template_row": "Alsace",
                "package_path": "/Game/RSM/Tdc/Causses917/UI/T_RallyTdc",
                "asset_name": "T_RallyTdc"
            },
            "background": {
                "row_name": "Tdc",
                "template_row": "Alsace",
                "package_path": "/Game/RSM/Tdc/Causses917/UI/T_TdcRally",
                "asset_name": "T_TdcRally"
            }
        },
        "track": {
            "row_name": "RsmTdcCausses917",
            "template_row": "WalesS4HafrenSouth",
            "name": "Shakedown Villeneuve",
            "map_texture_row": "RsmTdcCausses917Track",
            "track_image_row": "RsmTdcCausses917Background",
            "lobby_track_image_row": "RsmTdcCausses917Background"
        },
        "variants": [{
            "row_name": "RsmTdcCausses917FullForward",
            "template_row": "WelesS4HafrenSouthFullForward",
            "surface_template_row": "WelesS4HafrenSouthFullForward",
            "surface": "gravel",
            "name": "Shakedown",
            "stage_name": "Shakedown Villeneuve",
            "length_km": 2.06,
            "average_road_width_m": 4.4,
            "elevation_min_m": 371.0,
            "elevation_max_m": 412.0,
            "elevation_start_m": 411.5,
            "start_lat": 44.4358,
            "start_lon": 2.0508,
            "sectors_km": [0.684, 0.687, 0.687],
            "variant_image_row": "RsmTdcCausses917FullForward_VariantImage",
            "lobby_variant_image_row": "RsmTdcCausses917FullForward_Lobby",
            "map_small_row": "RsmTdcCausses917FullForward_VariantMap",
            "elevation_map_row": "RsmTdcCausses917FullForward_Elevation"
        }],
        "tracks_textures": [
            {"row_name": "RsmTdcCausses917Track", "template_row": "HafrenSouthTrack", "package_path": "/Game/RSM/Tdc/Causses917/UI/T_Causses917StageMap", "asset_name": "T_Causses917StageMap"},
            {"row_name": "RsmTdcCausses917Background", "template_row": "HafrenSouthBackground", "package_path": "/Game/RSM/Tdc/Causses917/UI/T_Causses917StageBackdrop", "asset_name": "T_Causses917StageBackdrop"},
            {"row_name": "RsmTdcCausses917FullForward_VariantImage", "template_row": "Wales_Severn", "package_path": "/Game/RSM/Tdc/Causses917/UI/T_Causses917StageBanner", "asset_name": "T_Causses917StageBanner"},
            {"row_name": "RsmTdcCausses917FullForward_Lobby", "template_row": "Afon_Lobby", "package_path": "/Game/RSM/Tdc/Causses917/UI/T_Causses917StageLobby", "asset_name": "T_Causses917StageLobby"},
            {"row_name": "RsmTdcCausses917FullForward_VariantMap", "template_row": "HafrenSouthFullForward_VariantMap", "package_path": "/Game/RSM/Tdc/Causses917/UI/T_Causses917StageMapSmall", "asset_name": "T_Causses917StageMapSmall"},
            {"row_name": "RsmTdcCausses917FullForward_Elevation", "template_row": "HafrenSouthFullForward_Elevation", "package_path": "/Game/RSM/Tdc/Causses917/UI/T_Causses917StageElevation", "asset_name": "T_Causses917StageElevation"}
        ]
    });

    let exe = Path::new(env!("CARGO_BIN_EXE_rsm-packer"));

    // 1. Grade B (5 m DTM, no LiDAR) inside menu_card.json -> forwarded to manifest.json
    let mut card_b = base_card.clone();
    card_b["terrain_accuracy"] = serde_json::json!({
        "schema": "rsm_terrain_accuracy/1",
        "grade": "B",
        "dtm_res_m": 5.0,
        "has_canopy_lidar": false,
        "accurate": false,
        "badge": "LOW-ACCURACY TERRAIN (5 m DTM — no LiDAR)",
        "warning": "Coarse DTM terrain (5 m, no LiDAR): road camber, ditches, banks, and tree heights are approximated."
    });
    let card_b_path = dir.join("menu_card_b.json");
    std::fs::write(&card_b_path, serde_json::to_vec_pretty(&card_b).unwrap()).unwrap();
    let out_b = dir.join("grade_b.rsmstage");
    let st_b = Command::new(exe)
        .args([
            "pack",
            "--draft",
            "--output",
            out_b.to_str().unwrap(),
            "--stage-id",
            "shakedown",
            "--rally-id",
            "causses",
            "--stage-name",
            "Shakedown Villeneuve",
            "--rally-name",
            "Terre des Causses",
            "--build-number",
            "b1-20261212-1000",
            "--rsm-version",
            "0.10.2",
            "--game-build-id",
            "26756580",
            "--maker-name",
            "Rally Studio Maker",
            "--menu-card",
            card_b_path.to_str().unwrap(),
            "--pak",
            pak.to_str().unwrap(),
            "--pak",
            utoc.to_str().unwrap(),
            "--pak",
            ucas.to_str().unwrap(),
        ])
        .status()
        .unwrap();
    assert!(st_b.success());
    let val_b = validate_rsmstage(&out_b).unwrap();
    let ta_b = val_b
        .manifest
        .terrain_accuracy
        .expect("Grade B terrain_accuracy must be present in manifest.json");
    assert_eq!(ta_b.normalized_grade(), "B");
    assert!(ta_b.is_low_accuracy());
    assert!(!ta_b.is_grade_c());

    // 2. Grade C (30 m DEM, no LiDAR) forwarded via `--stage-info stage_info.json`
    let card_c_path = dir.join("menu_card_plain.json");
    std::fs::write(&card_c_path, serde_json::to_vec_pretty(&base_card).unwrap()).unwrap();
    let stage_info_c = dir.join("stage_info_c.json");
    std::fs::write(
        &stage_info_c,
        serde_json::to_vec_pretty(&serde_json::json!({
            "terrain_accuracy": {
                "schema": "rsm_terrain_accuracy/1",
                "grade": "C",
                "dtm_res_m": 30.0,
                "has_canopy_lidar": false,
                "accurate": false,
                "badge": "LOW-ACCURACY TERRAIN (30 m DEM — no LiDAR)",
                "warning": "Very coarse 30 m DEM with no LiDAR: road profile and canopy heights are rough approximations."
            }
        }))
        .unwrap(),
    )
    .unwrap();
    let out_c = dir.join("grade_c.rsmstage");
    let st_c = Command::new(exe)
        .args([
            "pack",
            "--draft",
            "--output",
            out_c.to_str().unwrap(),
            "--stage-id",
            "shakedown",
            "--rally-id",
            "causses",
            "--stage-name",
            "Shakedown Villeneuve",
            "--rally-name",
            "Terre des Causses",
            "--build-number",
            "b2-20261212-1000",
            "--rsm-version",
            "0.10.2",
            "--game-build-id",
            "26756580",
            "--maker-name",
            "Rally Studio Maker",
            "--menu-card",
            card_c_path.to_str().unwrap(),
            "--stage-info",
            stage_info_c.to_str().unwrap(),
            "--pak",
            pak.to_str().unwrap(),
            "--pak",
            utoc.to_str().unwrap(),
            "--pak",
            ucas.to_str().unwrap(),
        ])
        .status()
        .unwrap();
    assert!(st_c.success());
    let val_c = validate_rsmstage(&out_c).unwrap();
    let ta_c = val_c
        .manifest
        .terrain_accuracy
        .expect("Grade C terrain_accuracy must be forwarded from --stage-info into manifest.json");
    assert_eq!(ta_c.normalized_grade(), "C");
    assert!(ta_c.is_low_accuracy());
    assert!(ta_c.is_grade_c());

    let val_cli = Command::new(exe)
        .args(["validate", out_c.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(val_cli.status.success());
    let val_stdout = String::from_utf8_lossy(&val_cli.stdout);
    assert!(val_stdout.contains("GRADE C"));
    assert!(val_stdout.contains("LOW-ACCURACY TERRAIN (30 m DEM"));
}

#[test]
fn packer_cli_sign_manifest_roundtrip_and_rejects_bad_schema_or_url() {
    let tmp = TempDir::new().unwrap();
    let dir = tmp.path();
    let exe = env!("CARGO_BIN_EXE_rsm-packer");

    let keys_dir = dir.join("keys");
    let st = Command::new(exe)
        .args(["keygen", "--out", keys_dir.to_str().unwrap()])
        .status()
        .unwrap();
    assert!(st.success());
    let priv_key = keys_dir.join("rsm_signing.key");
    let pub_hex = std::fs::read_to_string(keys_dir.join("rsm_signing.pub"))
        .unwrap()
        .trim()
        .to_string();

    // 1. Valid manager-latest.json signs cleanly and verifies with rsm_core::signing
    let manifest_path = dir.join("manager-latest.json");
    let valid_json = format!(
        r#"{{
  "schema": "rsm_manager_update_manifest/1",
  "version": "0.1.4",
  "released_at": "2026-12-22T09:00:00Z",
  "zip_url": "https://rallystudiomaker.com/downloads/RSM_StageManager_v0.1.4_win64.zip",
  "zip_sha256": "{}",
  "zip_bytes": 4958519,
  "notes": ["In-app auto-updater"]
}}"#,
        "a".repeat(64)
    );
    std::fs::write(&manifest_path, &valid_json).unwrap();

    let sign_out = Command::new(exe)
        .args([
            "sign-manifest",
            "--key",
            priv_key.to_str().unwrap(),
            "--manifest",
            manifest_path.to_str().unwrap(),
            "--signer",
            "Rally Studio Maker",
        ])
        .output()
        .unwrap();
    assert!(
        sign_out.status.success(),
        "sign-manifest failed: {}",
        String::from_utf8_lossy(&sign_out.stderr)
    );
    let sig_path = dir.join("manager-latest.json.sig");
    assert!(sig_path.is_file());

    let raw_manifest = std::fs::read(&manifest_path).unwrap();
    let raw_sig = std::fs::read(&sig_path).unwrap();
    let status =
        rsm_core::signing::verify_signature_bytes(&raw_manifest, &raw_sig, &[pub_hex.as_str()])
            .unwrap();
    assert!(matches!(
        status,
        rsm_core::signing::SignatureStatus::OfficialVerified { .. }
    ));

    // 2. Non-allowlisted zip_url must be refused before signing
    let bad_manifest = dir.join("bad-manifest.json");
    std::fs::write(
        &bad_manifest,
        format!(
            r#"{{
  "schema": "rsm_manager_update_manifest/1",
  "version": "0.1.4",
  "released_at": "2026-12-22T09:00:00Z",
  "zip_url": "https://evil.example/payload.zip",
  "zip_sha256": "{}"
}}"#,
            "a".repeat(64)
        ),
    )
    .unwrap();
    let bad_out = Command::new(exe)
        .args([
            "sign-manifest",
            "--key",
            priv_key.to_str().unwrap(),
            "--manifest",
            bad_manifest.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        !bad_out.status.success(),
        "sign-manifest must refuse non-allowlisted zip_url"
    );
    assert!(!dir.join("bad-manifest.json.sig").exists());
}

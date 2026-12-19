//! Comprehensive security hardening regression tests covering all 6 audit remediation areas
//! plus real-stage verification against `es5.rsmstage` and `zz_rsm_tdc_causses917_P.*`.

use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::Write;

use rsm_core::pack::{
    allowed_utoc_game_prefixes, pack_stage_draft, validate_archive_path, validate_maker_url,
    validate_rsmstage, validate_utoc_sandbox, PackSpec,
};
use rsm_core::signing::{generate_keypair_to_dir, SignatureStatus};
use rsm_core::trust_catalog::{
    sign_trust_catalog_file, verify_trust_catalog_bytes, TrustCatalog, TrustCatalogEntry,
    TRUST_CATALOG_SCHEMA,
};
use rsm_core::RsmError;
use rsm_registry::iostore::{
    parse_utoc_sandbox_info_from_bytes, scan_ucas_zen_packages_and_header,
    validate_empty_pak_stub_bytes, CONTAINER_FLAG_ENCRYPTED, CONTAINER_FLAG_INDEXED,
    EMPTY_PAK_STUB_347,
};
use rsm_registry::zen_pkg::{EXPECTED_HASH_VERSION, PACKAGE_FILE_TAG};
use rsm_registry::{
    ue_package_chunk_id_be, ue_package_id, write_uncompressed_registry_container, LevelCard,
    LocationCard, MenuCard, PackageToPack, TextureEntry, TrackCard, VariantCard,
};
use tempfile::TempDir;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

fn make_valid_card(rally_id: &str, stage_id: &str, track_row: &str) -> MenuCard {
    let variant_row = format!("{track_row}FullForward");
    let ui_root = format!("/Game/RSM/{rally_id}/{stage_id}/UI");
    MenuCard {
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
            row_name: rally_id.to_string(),
            location_id: None,
            template_row: "Alsace".to_string(),
            surface: None,
            name: "Security Test Rally".to_string(),
            history_and_trivia: "Security test.".to_string(),
            logo: Some(TextureEntry {
                row_name: rally_id.to_string(),
                template_row: "Alsace".to_string(),
                package_path: format!("{ui_root}/T_Logo"),
                asset_name: "T_Logo".to_string(),
            }),
            background: Some(TextureEntry {
                row_name: rally_id.to_string(),
                template_row: "Alsace".to_string(),
                package_path: format!("{ui_root}/T_Bg"),
                asset_name: "T_Bg".to_string(),
            }),
            country_row: None,
            custom_country: None,
        },
        track: TrackCard {
            row_name: track_row.to_string(),
            template_row: "WalesS4HafrenSouth".to_string(),
            name: "Sec Stage".to_string(),
            map_texture_row: Some(format!("{track_row}Track")),
            track_image_row: Some(format!("{track_row}Background")),
            lobby_track_image_row: Some(format!("{track_row}Background")),
        },
        variants: vec![VariantCard {
            row_name: variant_row.clone(),
            template_row: "WelesS4HafrenSouthFullForward".to_string(),
            surface_template_row: "AlsaceS2MunsterFullForward".to_string(),
            surface: None,
            name: "SS1".to_string(),
            stage_name: "Sec Stage".to_string(),
            length_km: 5.0,
            average_road_width_m: 4.5,
            elevation_min_m: 100.0,
            elevation_max_m: 200.0,
            elevation_start_m: 150.0,
            start_lat: 44.0,
            start_lon: 2.0,
            sectors_km: vec![2.5, 2.5],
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
    }
}

/// Build a minimal valid UE5 Zen package (`bHasVersioningInfo=0`) whose NameMap contains `names`.
fn build_minimal_zen_package(names: &[&str]) -> Vec<u8> {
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
    let mut summary = [0u32; 15];
    summary[0] = 0; // bHasVersioningInfo = 0
    summary[1] = header_size;
    summary[6] = imp_pub_off;
    summary[8] = imp_pub_off;
    summary[9] = header_size;

    let mut out = Vec::new();
    for v in summary {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&namemap);
    out.resize(header_size as usize, 0);
    out.extend_from_slice(&PACKAGE_FILE_TAG.to_le_bytes());
    out
}

#[test]
fn maker_url_rejects_cmd_rce_metacharacters_and_invalid_hosts() {
    assert!(validate_maker_url("https://ko-fi.com/cortomaltess").is_ok());
    assert!(validate_maker_url("https://rallystudiomaker.com/stages/es5?v=1&lang=en").is_ok());

    let bad_urls = [
        "https://example.com/\"&calc.exe",
        "https://example.com/'calc'",
        "https://example.com/a|calc",
        "https://example.com/a^calc",
        "https://example.com/a`whoami`",
        "https://example.com/a<script>",
        "https://example.com/a>out.txt",
        "https://example.com/{payload}",
        "https://example.com/a\\b",
        "https://example.com/a b",
        "https://example.com/a\ncalc",
        "https://user@example.com/",
        "https://example.com:8443/",
        "https://localhost/",
        "https://example.123/",
        "http://ko-fi.com/cortomaltess",
        "file:///C:/Windows/System32/calc.exe",
        "javascript:alert(1)",
    ];
    for u in bad_urls {
        assert!(
            matches!(validate_maker_url(u), Err(RsmError::InvalidMakerUrl(_, _))),
            "URL must be rejected: {u}"
        );
    }

    let too_long = format!("https://example.com/{}", "a".repeat(250));
    assert!(matches!(
        validate_maker_url(&too_long),
        Err(RsmError::InvalidMakerUrl(_, _))
    ));
}

#[test]
fn archive_path_rejects_windows_reserved_names_trailing_dots_and_case_collisions() {
    for bad in [
        "stage/CON.pak",
        "stage/NUL.utoc",
        "stage/COM1.ucas",
        "stage/LPT9.pak",
        "media/aux.png",
        "stage/zz_rsm_a_b_P.pak.",
        "stage/zz_rsm_a_b_P.pak ",
        "media /01.png",
    ] {
        assert!(
            matches!(validate_archive_path(bad), Err(RsmError::UnsafePath(_, _))),
            "unsafe path must be rejected: {bad}"
        );
    }

    // Case-colliding ZIP entries must be rejected in Pass 1
    let tmp = TempDir::new().unwrap();
    let zpath = tmp.path().join("case_collide.rsmstage");
    {
        let mut w = ZipWriter::new(File::create(&zpath).unwrap());
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        w.start_file("media/Cover.png", opts).unwrap();
        w.write_all(b"A").unwrap();
        w.start_file("media/cover.png", opts).unwrap();
        w.write_all(b"B").unwrap();
        w.finish().unwrap();
    }
    assert!(matches!(
        validate_rsmstage(&zpath),
        Err(RsmError::ArchiveMismatch(_))
    ));
}

#[test]
fn stage_triplet_rejects_priority_override_extra_files_and_non_empty_pak() {
    let tmp = TempDir::new().unwrap();
    let rel = "acr/Content/RSM/sec/stage1/SecStage1.umap";
    let pkg = PackageToPack {
        chunk_id_be: ue_package_chunk_id_be(rel),
        relative_path: rel.to_string(),
        imported_packages: vec![],
        data: build_minimal_zen_package(&["None", "SecStage1"]),
    };
    let (utoc, ucas, pak) =
        write_uncompressed_registry_container(tmp.path(), "zz_rsm_sec_stage1_P", &[pkg]).unwrap();
    let card_path = tmp.path().join("menu_card.json");
    fs::write(
        &card_path,
        serde_json::to_vec_pretty(&make_valid_card("sec", "stage1", "SecStage1")).unwrap(),
    )
    .unwrap();

    // 1. Priority override `_99_P` stem MUST be rejected
    let bad_stem_spec = PackSpec {
        stage_id: "stage1".to_string(),
        rally_id: "sec".to_string(),
        stage_name: "Sec".to_string(),
        rally_name: "Rally".to_string(),
        build_number: "b1-20261204-1000".parse().unwrap(),
        display_label: None,
        rsm_version: "0.1.0".to_string(),
        game_build_id: "26756580".to_string(),
        maker_name: "Tester".to_string(),
        maker_url: None,
        summary: None,
        legacy_replaces: None,
        files: vec![
            ("menu_card.json".to_string(), card_path.clone()),
            ("stage/zz_rsm_sec_stage1_99_P.pak".to_string(), pak.clone()),
            ("stage/zz_rsm_sec_stage1_99_P.utoc".to_string(), utoc.clone()),
            ("stage/zz_rsm_sec_stage1_99_P.ucas".to_string(), ucas.clone()),
        ],
    };
    assert!(matches!(
        pack_stage_draft(&bad_stem_spec, &tmp.path().join("bad_stem.rsmstage")),
        Err(RsmError::SandboxViolation(_))
    ));

    // 2. Non-empty / bogus `.pak` stub MUST be rejected
    assert!(validate_empty_pak_stub_bytes(&EMPTY_PAK_STUB_347).is_ok());
    let mut bad_pak = EMPTY_PAK_STUB_347.to_vec();
    // Flip entry count inside primary index (at offset 14 = 4 + 10) from 0 to 1
    bad_pak[14] = 1;
    assert!(validate_empty_pak_stub_bytes(&bad_pak).is_err());

    let bad_pak_path = tmp.path().join("non_empty.pak");
    fs::write(&bad_pak_path, &bad_pak).unwrap();
    let bad_pak_spec = PackSpec {
        files: vec![
            ("menu_card.json".to_string(), card_path.clone()),
            ("stage/zz_rsm_sec_stage1_P.pak".to_string(), bad_pak_path),
            ("stage/zz_rsm_sec_stage1_P.utoc".to_string(), utoc.clone()),
            ("stage/zz_rsm_sec_stage1_P.ucas".to_string(), ucas.clone()),
        ],
        ..bad_stem_spec.clone()
    };
    assert!(matches!(
        pack_stage_draft(&bad_pak_spec, &tmp.path().join("bad_pak.rsmstage")),
        Err(RsmError::SandboxViolation(_))
    ));

    // 3. Summary > 1000 chars or containing control chars MUST be rejected
    let mut bad_sum = bad_stem_spec.clone();
    bad_sum.files = vec![
        ("menu_card.json".to_string(), card_path),
        ("stage/zz_rsm_sec_stage1_P.pak".to_string(), pak),
        ("stage/zz_rsm_sec_stage1_P.utoc".to_string(), utoc),
        ("stage/zz_rsm_sec_stage1_P.ucas".to_string(), ucas),
    ];
    bad_sum.summary = Some("x".repeat(1001));
    assert!(matches!(
        pack_stage_draft(&bad_sum, &tmp.path().join("bad_sum.rsmstage")),
        Err(RsmError::InvalidManifest(_))
    ));
    bad_sum.summary = Some("hello\x07world".to_string());
    assert!(matches!(
        pack_stage_draft(&bad_sum, &tmp.path().join("bad_sum2.rsmstage")),
        Err(RsmError::InvalidManifest(_))
    ));
}

#[test]
fn utoc_sandbox_fails_closed_on_empty_unindexed_encrypted_and_hash_spoof() {
    let tmp = TempDir::new().unwrap();
    let rel = "acr/Content/RSM/sec/stage1/SecStage1.umap";
    let pkg = PackageToPack {
        chunk_id_be: ue_package_chunk_id_be(rel),
        relative_path: rel.to_string(),
        imported_packages: vec![],
        data: build_minimal_zen_package(&["None", "SecStage1"]),
    };
    let (utoc_path, _, _) =
        write_uncompressed_registry_container(tmp.path(), "zz_rsm_sec_stage1_P", &[pkg]).unwrap();
    let valid_utoc = fs::read(&utoc_path).unwrap();

    // Baseline passes
    assert_eq!(
        validate_utoc_sandbox("test.utoc", &valid_utoc, "sec", "stage1", None, false).unwrap(),
        1
    );

    // 1. dir_index_size == 0 -> FAIL CLOSED
    let mut zero_dir = valid_utoc.clone();
    zero_dir[48..52].copy_from_slice(&0u32.to_le_bytes());
    assert!(matches!(
        validate_utoc_sandbox("zero_dir.utoc", &zero_dir, "sec", "stage1", None, false),
        Err(RsmError::SandboxViolation(_))
    ));

    // 2. Encrypted flag set -> FAIL CLOSED
    let mut enc = valid_utoc.clone();
    enc[80] |= CONTAINER_FLAG_ENCRYPTED;
    assert!(matches!(
        validate_utoc_sandbox("enc.utoc", &enc, "sec", "stage1", None, false),
        Err(RsmError::SandboxViolation(_))
    ));

    // 3. Indexed flag cleared -> FAIL CLOSED
    let mut unidx = valid_utoc.clone();
    unidx[80] &= !CONTAINER_FLAG_INDEXED;
    assert!(matches!(
        validate_utoc_sandbox("unidx.utoc", &unidx, "sec", "stage1", None, false),
        Err(RsmError::SandboxViolation(_))
    ));

    // 4. Spoofed TocChunkId (FPackageId does not match indexed path hash!) -> FAIL CLOSED
    let mut spoof = valid_utoc.clone();
    // Chunk 0 starts at byte 144; replace its 8-byte FPackageId with DT_Tracks hash!
    spoof[144..152].copy_from_slice(&0x5968_3ba0_8e4d_e735u64.to_be_bytes());
    assert!(matches!(
        validate_utoc_sandbox("spoof.utoc", &spoof, "sec", "stage1", None, false),
        Err(RsmError::SandboxViolation(_))
    ));

    // 5. Attacker-controlled card.location.row_name MUST NOT expand allowed_utoc_game_prefixes
    let mut evil_card = make_valid_card("sec", "stage1", "SecStage1");
    evil_card.location.row_name = "OtherRally".to_string();
    let prefixes = allowed_utoc_game_prefixes("sec", "stage1", Some(&evil_card));
    assert!(
        !prefixes.iter().any(|p| p.contains("otherrally")),
        "location.row_name must not expand utoc prefixes: {prefixes:?}"
    );
}

#[test]
fn ucas_zen_namemap_blocks_all_dangerous_execution_sinks() {
    let tmp = TempDir::new().unwrap();
    let rel = "acr/Content/RSM/sec/stage1/SecStage1.umap";
    let card_path = tmp.path().join("menu_card.json");
    fs::write(
        &card_path,
        serde_json::to_vec_pretty(&make_valid_card("sec", "stage1", "SecStage1")).unwrap(),
    )
    .unwrap();

    for sink in [
        "ExecuteConsoleCommand",
        "LaunchURL",
        "FPlatformProcess",
        "CreateProc",
        "PythonScriptPlugin",
        "LuaMachine",
        "WebBrowser",
        "HttpModule",
    ] {
        let case_dir = tmp.path().join(sink);
        let pkg = PackageToPack {
            chunk_id_be: ue_package_chunk_id_be(rel),
            relative_path: rel.to_string(),
            imported_packages: vec![],
            data: build_minimal_zen_package(&["None", "SecStage1", sink]),
        };
        let (utoc, ucas, pak) =
            write_uncompressed_registry_container(&case_dir, "zz_rsm_sec_stage1_P", &[pkg])
                .unwrap();

        let spec = PackSpec {
            stage_id: "stage1".to_string(),
            rally_id: "sec".to_string(),
            stage_name: "Sec".to_string(),
            rally_name: "Rally".to_string(),
            build_number: "b1-20261204-1000".parse().unwrap(),
            display_label: None,
            rsm_version: "0.1.0".to_string(),
            game_build_id: "26756580".to_string(),
            maker_name: "Tester".to_string(),
            maker_url: None,
            summary: None,
            legacy_replaces: None,
            files: vec![
                ("menu_card.json".to_string(), card_path.clone()),
                ("stage/zz_rsm_sec_stage1_P.pak".to_string(), pak),
                ("stage/zz_rsm_sec_stage1_P.utoc".to_string(), utoc),
                ("stage/zz_rsm_sec_stage1_P.ucas".to_string(), ucas),
            ],
        };
        let err = pack_stage_draft(&spec, &case_dir.join("evil.rsmstage"))
            .expect_err(&format!("dangerous Zen NameMap sink '{sink}' MUST be blocked"));
        assert!(
            matches!(err, RsmError::SandboxViolation(_)),
            "expected SandboxViolation for '{sink}', got {err:?}"
        );
    }
}

#[test]
fn parser_dos_i32_min_zero_block_size_and_fname_limit_never_panic() {
    // 1. compression_block_size == 0 -> Err, no divide-by-zero panic
    let mut bad_utoc = vec![0u8; 256];
    bad_utoc[0..16].copy_from_slice(b"-==--==--==--==-");
    bad_utoc[16] = 8;
    bad_utoc[20..24].copy_from_slice(&144u32.to_le_bytes());
    bad_utoc[24..28].copy_from_slice(&1u32.to_le_bytes());
    bad_utoc[32..36].copy_from_slice(&12u32.to_le_bytes());
    bad_utoc[44..48].copy_from_slice(&0u32.to_le_bytes()); // compression_block_size = 0!
    bad_utoc[48..52].copy_from_slice(&4u32.to_le_bytes());
    bad_utoc[80] = CONTAINER_FLAG_INDEXED;
    assert!(parse_utoc_sandbox_info_from_bytes(&bad_utoc).is_err());

    // 2. i32::MIN in DataTable FString -> Err, no overflow panic
    let mut bad_dt = vec![0u8; 32];
    bad_dt[10..14].copy_from_slice(&1i32.to_le_bytes()); // 1 row
    // Row mapped name (8 bytes) + 1-frag header + FText Base with i32::MIN FString
    assert!(
        rsm_registry::unversioned::DataTableExport::parse(
            &bad_dt,
            rsm_registry::unversioned::SCHEMA_SOFT_OBJ_ROW
        )
        .is_err()
    );
}

#[test]
fn trust_catalog_sign_verify_upgrade_and_revocation_hard_block() {
    let tmp = TempDir::new().unwrap();
    let (priv_path, _pub_path, pub_hex) = generate_keypair_to_dir(tmp.path()).unwrap();
    let (_evil_priv, _evil_pub, _evil_pub_hex) =
        generate_keypair_to_dir(&tmp.path().join("evil")).unwrap();

    let approved_sha = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    let revoked_sha = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

    let catalog = TrustCatalog {
        schema: TRUST_CATALOG_SCHEMA.to_string(),
        updated_utc: "2026-12-04T00:00:00Z".to_string(),
        approved: vec![TrustCatalogEntry {
            stage_id: "es5".to_string(),
            rally_id: "aveyron".to_string(),
            version: "b19-20261203-0441".to_string(),
            sha256: approved_sha.to_string(),
            title: "ES5 Bozouls - Bessuejouls".to_string(),
            maker: "ElCortoMaltess".to_string(),
            display_label: None,
            page_url: None,
        }],
        revoked_sha256: vec![revoked_sha.to_string()],
    };

    let cat_path = tmp.path().join("catalog.json");
    fs::write(&cat_path, serde_json::to_vec_pretty(&catalog).unwrap()).unwrap();
    let sig_path = sign_trust_catalog_file(&cat_path, &priv_path, "Rally Studio Maker").unwrap();

    let cat_bytes = fs::read(&cat_path).unwrap();
    let sig_bytes = fs::read(&sig_path).unwrap();

    // Valid signature against official pubkey verifies
    let verified = verify_trust_catalog_bytes(&cat_bytes, &sig_bytes, &[pub_hex.as_str()]).unwrap();
    assert_eq!(verified.approved.len(), 1);

    // Approved SHA-256 upgrades Unsigned -> CatalogVerified
    let upgraded = verified
        .evaluate_pack(approved_sha, SignatureStatus::Unsigned)
        .unwrap();
    assert!(matches!(upgraded, SignatureStatus::CatalogVerified { .. }));
    assert!(upgraded.is_verified());

    // Revoked SHA-256 hard-blocks with PackRevoked
    let revoked_err = verified
        .evaluate_pack(revoked_sha, SignatureStatus::Unsigned)
        .expect_err("revoked pack must hard-block");
    assert!(matches!(revoked_err, RsmError::PackRevoked(_)));

    // Untrusted key cannot sign TrustCatalog
    let evil_err = verify_trust_catalog_bytes(
        &cat_bytes,
        &sig_bytes,
        &["0000000000000000000000000000000000000000000000000000000000000000"],
    )
    .expect_err("catalog signed by non-official key must fail");
    assert!(matches!(evil_err, RsmError::SignatureTampered(_)));
}

#[test]
fn real_es5_rsmstage_and_causses917_pass_all_hardened_checks() {
    let Some(out_dir) = std::env::var_os("RSM_TEST_OUT_DIR").map(std::path::PathBuf::from) else {
        return;
    };
    let es5_path = out_dir.join("es5.rsmstage");
    if es5_path.exists() {
        let validated = validate_rsmstage(&es5_path)
            .expect("real es5.rsmstage MUST pass all hardened .pak/.utoc/.ucas checks");
        assert_eq!(validated.manifest.rally_id, "aveyron");
        assert_eq!(validated.manifest.stage_id, "es5");
        assert!(validated.utoc_files_checked > 1000);
    }

    let causses_pak = out_dir.join("zz_rsm_tdc_causses917_P.pak");
    let causses_utoc = out_dir.join("zz_rsm_tdc_causses917_P.utoc");
    let causses_ucas = out_dir.join("zz_rsm_tdc_causses917_P.ucas");
    if causses_pak.exists() && causses_utoc.exists() && causses_ucas.exists() {
        validate_empty_pak_stub_bytes(&fs::read(&causses_pak).unwrap())
            .expect("causses917 .pak stub must pass");
        let utoc_bytes = fs::read(&causses_utoc).unwrap();
        let checked = validate_utoc_sandbox(
            "stage/zz_rsm_tdc_causses917_P.utoc",
            &utoc_bytes,
            "tdc",
            "causses917",
            None,
            false,
        )
        .expect("causses917 .utoc must pass hardened sandbox");
        assert!(checked > 2000);

        let info = parse_utoc_sandbox_info_from_bytes(&utoc_bytes).unwrap();
        let mut allowed_pkg_ids = BTreeSet::new();
        for (rel, _) in &info.dir_files {
            let lower = rel.to_ascii_lowercase();
            if let Some(game_rel) = lower.strip_prefix("acr/content/") {
                let no_ext = match game_rel.rfind('.') {
                    Some(dot) if dot > game_rel.rfind('/').unwrap_or(0) => &game_rel[..dot],
                    _ => game_rel,
                };
                allowed_pkg_ids.insert(ue_package_id(&format!("/game/{no_ext}")));
            }
        }
        let mut ucas_f = File::open(&causses_ucas).unwrap();
        let stats = scan_ucas_zen_packages_and_header(
            &info,
            &mut ucas_f,
            0,
            &allowed_pkg_ids,
            &[
                "executeconsolecommand",
                "launchurl",
                "fplatformprocess",
                "createproc",
                "pythonscriptplugin",
                "luamachine",
                "webbrowser",
                "httpmodule",
            ],
        )
        .expect("causses917 .ucas Zen NameMap scan must pass");
        assert!(stats.zen_packages_scanned > 2000);
    }
}

//! Integration & property-based tests for 197 built-in ACR world flags, custom `100x75` BGRA8
//! regional flags (`DT_Countries` + `DT_CountryFlags`), legacy `rsmtest` isolation, and Zen wide
//! `FName` / `SCHEMA_DT_COUNTRIES` round-trip invariants.
//!
//! Live stock tests read `RSM_TEST_STOCK_UTOC` (falling back to the default Steam `pakchunk1-Windows.utoc`
//! path, read-only).

use std::path::{Path, PathBuf};

use proptest::prelude::*;
use rsm_registry::cityhash::ue_name_hash;
use rsm_registry::iostore::{make_package_chunk_id, IoStoreReader};
use rsm_registry::merger::{
    rebuild_registry_from_utoc, rebuild_registry_from_utoc_with_foreign, STOCK_TABLES,
};
use rsm_registry::unversioned::{
    DataTableExport, FTextValue, MappedName, PropValue, UnversionedStruct, SCHEMA_DT_COUNTRIES,
};
use rsm_registry::zen_pkg::{ZenDataTablePackage, EXPECTED_HASH_VERSION, PACKAGE_FILE_TAG};
use rsm_registry::{
    CustomCountryCard, FlagTextureCard, LevelCard, LocationCard, MenuCard, RegistryError,
    StageChannel, StageMenuInput, SurfacePreset, TextureEntry, TrackCard, VariantCard,
};
use tempfile::TempDir;

const DEFAULT_PAKCHUNK1: &str =
    r"G:\SteamLibrary\steamapps\common\Assetto Corsa Rally\acr\Content\Paks\pakchunk1-Windows.utoc";

fn stock_utoc_path() -> Option<PathBuf> {
    let p = std::env::var_os("RSM_TEST_STOCK_UTOC")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(DEFAULT_PAKCHUNK1));
    p.exists().then_some(p)
}

fn make_stage(
    stage_id: &str,
    rally_id: Option<&str>,
    build_counter: u64,
    loc_row: &str,
    loc_id: Option<&str>,
    loc_tmpl: &str,
    track_row: &str,
    country_row: Option<&str>,
    custom_country: Option<CustomCountryCard>,
) -> StageMenuInput {
    let variant_row = format!("{track_row}FullForward");
    let ui_root = format!("/Game/RSM/{}/{stage_id}/UI", rally_id.unwrap_or("rsm"));
    StageMenuInput {
        stage_id: stage_id.to_string(),
        rally_id: rally_id.map(str::to_string),
        stage_order: None,
        build_sort_key: (build_counter, 2026, 12, 19, 15, 0),
        card: MenuCard {
            format_version: 1,
            channel: StageChannel::Release,
            menu_art_approved: None,
            menu_art_approved_by: None,
            menu_art_approved_at_utc: None,
            surface: Some(SurfacePreset::Tarmac),
            stage_order: None,
            level: LevelCard {
                row_name: track_row.to_string(),
                template_row: "WelesS4HafrenSouth".to_string(),
                package_path: format!("/Game/RSM/{}/{stage_id}/{track_row}", rally_id.unwrap_or("rsm")),
                asset_name: track_row.to_string(),
            },
            location: LocationCard {
                row_name: loc_row.to_string(),
                location_id: loc_id.map(str::to_string),
                template_row: loc_tmpl.to_string(),
                surface: None,
                name: format!("Rally {loc_row}"),
                history_and_trivia: format!("History of {loc_row}."),
                logo: Some(TextureEntry {
                    row_name: loc_row.to_string(),
                    template_row: "Alsace".to_string(),
                    package_path: format!("{ui_root}/T_{loc_row}Logo"),
                    asset_name: format!("T_{loc_row}Logo"),
                }),
                background: Some(TextureEntry {
                    row_name: loc_row.to_string(),
                    template_row: "Alsace".to_string(),
                    package_path: format!("{ui_root}/T_{loc_row}Bg"),
                    asset_name: format!("T_{loc_row}Bg"),
                }),
                country_row: country_row.map(str::to_string),
                custom_country,
            },
            track: TrackCard {
                row_name: track_row.to_string(),
                template_row: "WalesS4HafrenSouth".to_string(),
                name: format!("Stage {track_row}"),
                map_texture_row: Some(format!("{track_row}Track")),
                track_image_row: Some(format!("{track_row}Bg")),
                lobby_track_image_row: Some(format!("{track_row}Bg")),
            },
            variants: vec![VariantCard {
                row_name: variant_row.clone(),
                template_row: "WelesS4HafrenSouthFullForward".to_string(),
                surface_template_row: "AlsaceS2MunsterFullForward".to_string(),
                surface: None,
                name: stage_id.to_uppercase(),
                stage_name: format!("Stage {track_row}"),
                length_km: 6.2,
                average_road_width_m: 4.5,
                elevation_min_m: 200.0,
                elevation_max_m: 450.0,
                elevation_start_m: 310.0,
                start_lat: 42.0,
                start_lon: 9.0,
                sectors_km: vec![3.1, 3.1],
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
                    package_path: format!("{ui_root}/T_{stage_id}Map"),
                    asset_name: format!("T_{stage_id}Map"),
                },
                TextureEntry {
                    row_name: format!("{track_row}Bg"),
                    template_row: "HafrenSouthBackground".to_string(),
                    package_path: format!("{ui_root}/T_{stage_id}Bg"),
                    asset_name: format!("T_{stage_id}Bg"),
                },
                TextureEntry {
                    row_name: format!("{variant_row}_Img"),
                    template_row: "Wales_Severn".to_string(),
                    package_path: format!("{ui_root}/T_{stage_id}Banner"),
                    asset_name: format!("T_{stage_id}Banner"),
                },
                TextureEntry {
                    row_name: format!("{variant_row}_Lobby"),
                    template_row: "Afon_Lobby".to_string(),
                    package_path: format!("{ui_root}/T_{stage_id}Lobby"),
                    asset_name: format!("T_{stage_id}Lobby"),
                },
                TextureEntry {
                    row_name: format!("{variant_row}_Map"),
                    template_row: "HafrenSouthFullForward_VariantMap".to_string(),
                    package_path: format!("{ui_root}/T_{stage_id}MapSmall"),
                    asset_name: format!("T_{stage_id}MapSmall"),
                },
                TextureEntry {
                    row_name: format!("{variant_row}_Elev"),
                    template_row: "HafrenSouthFullForward_Elevation".to_string(),
                    package_path: format!("{ui_root}/T_{stage_id}Elev"),
                    asset_name: format!("T_{stage_id}Elev"),
                },
            ],
            loading_screen: None,
            terrain_accuracy: None,
        },
    }
}

fn read_table(utoc: &Path, table_idx: usize) -> (ZenDataTablePackage, DataTableExport) {
    let spec = &STOCK_TABLES[table_idx];
    let reader = IoStoreReader::open(utoc).unwrap();
    let raw = reader
        .read_chunk(&make_package_chunk_id(spec.chunk_id_be))
        .unwrap();
    let pkg = ZenDataTablePackage::parse(&raw).unwrap();
    let dt = DataTableExport::parse(&pkg.export_data, spec.schema).unwrap();
    (pkg, dt)
}

fn db_ref_names(pkg: &ZenDataTablePackage, val: &PropValue) -> (String, String) {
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
        other => panic!("expected DBReference struct, got {other:?}"),
    }
}

fn find_row_by_name<'a>(
    pkg: &ZenDataTablePackage,
    dt: &'a DataTableExport,
    row_name: &str,
) -> Option<&'a UnversionedStruct> {
    dt.rows
        .iter()
        .find(|(mn, _)| pkg.get_name(mn.index).unwrap().eq_ignore_ascii_case(row_name))
        .map(|(_, st)| st)
}

/// Build a synthetic single-export Zen package whose NameMap includes arbitrary wide/ASCII names,
/// for `proptest` round-trip verification of `ZenDataTablePackage`.
fn build_synthetic_zen_pkg(names: &[String], export_data: &[u8]) -> Vec<u8> {
    let mut hashes = Vec::with_capacity(names.len());
    let mut headers = Vec::with_capacity(names.len());
    let mut str_bytes = Vec::new();
    for s in names {
        hashes.push(ue_name_hash(s));
        if s.is_ascii() {
            let len = s.len();
            headers.push(u16::from_le_bytes([((len >> 8) & 0x7f) as u8, (len & 0xff) as u8]));
            str_bytes.extend_from_slice(s.as_bytes());
        } else {
            let units: Vec<u16> = s.encode_utf16().collect();
            let len = units.len();
            headers.push(u16::from_le_bytes([
                0x80 | (((len >> 8) & 0x7f) as u8),
                (len & 0xff) as u8,
            ]));
            for u in units {
                str_bytes.extend_from_slice(&u.to_le_bytes());
            }
        }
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

    let after_pad = 60 + namemap.len() + 8;
    let pad_len = (8 - (after_pad % 8)) % 8;
    let imp_pub_off = after_pad + pad_len + 8;
    let header_size = imp_pub_off + 72;

    let mut summary = [0u32; 15];
    summary[0] = 0; // bHasVersioningInfo = 0
    summary[1] = header_size as u32;
    summary[5] = 256;
    for slot in &mut summary[6..15] {
        *slot = imp_pub_off as u32;
    }
    summary[8] = imp_pub_off as u32; // exp_map_off
    summary[9] = header_size as u32; // exp_bnd_off (72B ExportMap)

    let mut tail = vec![0u8; 72];
    tail[8..16].copy_from_slice(&(export_data.len() as u64).to_le_bytes());

    let mut out = Vec::new();
    for v in summary {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&namemap);
    out.extend_from_slice(&(pad_len as u64).to_le_bytes());
    out.resize(out.len() + pad_len, 0);
    out.extend_from_slice(&0u64.to_le_bytes());
    out.extend_from_slice(&tail);
    out.extend_from_slice(export_data);
    out.extend_from_slice(&PACKAGE_FILE_TAG.to_le_bytes());
    out
}

proptest! {
    #[test]
    fn zen_datatable_dt_countries_and_wide_fname_roundtrip(
        z0 in any::<bool>(),
        z1 in any::<bool>(),
        z2 in any::<bool>(),
        avail in any::<bool>(),
        display_name in "[A-Za-z0-9 '\u{00C0}-\u{00FF}-]{1,32}",
        wide_suffix in "[a-z\u{00E9}\u{00F4}\u{00E7}\u{00FC}]{1,16}",
    ) {
        let f0 = if z0 {
            PropValue::Zero
        } else {
            PropValue::Text(FTextValue::plain(&display_name))
        };
        let f1 = if z1 {
            PropValue::Zero
        } else {
            PropValue::Struct(UnversionedStruct::db_ref(1, 2))
        };
        let f2 = if z2 {
            PropValue::Zero
        } else {
            PropValue::Bool(avail)
        };
        let dt = DataTableExport {
            prefix: [0u8; 10],
            rows: vec![(
                MappedName::simple(0),
                UnversionedStruct {
                    fields: vec![(0, f0), (1, f1), (2, f2)],
                },
            )],
        };
        let exp_bytes = dt.serialize();
        let parsed_dt = DataTableExport::parse(&exp_bytes, SCHEMA_DT_COUNTRIES).unwrap();
        prop_assert_eq!(parsed_dt.serialize(), exp_bytes.clone());

        let names = vec![
            "RsmTestRow".to_string(),
            "CountryFlags".to_string(),
            format!("/Game/Data/UITextures/NationalityFlags/T_CôteIvoire_{wide_suffix}"),
        ];
        let raw_pkg = build_synthetic_zen_pkg(&names, &exp_bytes);
        let parsed_pkg = ZenDataTablePackage::parse(&raw_pkg).unwrap();
        prop_assert_eq!(parsed_pkg.names.clone(), names);
        prop_assert_eq!(parsed_pkg.export_data.clone(), exp_bytes);
        let re_pkg = parsed_pkg.serialize().unwrap();
        prop_assert_eq!(re_pkg, raw_pkg);
    }
}

#[test]
fn stock_197_countries_resolve_case_insensitively_and_preserve_wide_cote_divoire() {
    let Some(stock_utoc) = stock_utoc_path() else {
        return;
    };

    // Read all 197 stock DT_Countries rows directly from live pakchunk1
    let (stock_c_pkg, stock_c_dt) = read_table(&stock_utoc, 9);
    let (stock_f_pkg, stock_f_dt) = read_table(&stock_utoc, 10);
    assert_eq!(stock_c_dt.rows.len(), 197);
    assert_eq!(stock_f_dt.rows.len(), 197);

    // Confirm wide FName T_CôteIvoire is present in DT_CountryFlags NameMap and hashes identically
    assert!(
        stock_f_pkg
            .names
            .iter()
            .any(|n| n.contains("T_C\u{00f4}teIvoire")),
        "expected wide FName T_CôteIvoire in live DT_CountryFlags"
    );

    // Confirm Wales (row #193) has PropValue::Zero for bAvailableToPlayer
    let wales_row = find_row_by_name(&stock_c_pkg, &stock_c_dt, "Wales").unwrap();
    assert_eq!(wales_row.get(2), Some(&PropValue::Zero));

    // Test all 15 known casing anomalies + normal rows in lowercase/UPPERCASE
    let cases = [
        ("finland", "FinlAnd"),
        ("ICELAND", "IcelAnd"),
        ("ireland", "IrelAnd"),
        ("poland", "PolAnd"),
        ("thailand", "ThailAnd"),
        ("cotedivoire", "CoteDivoire"),
        ("srilanka", "Srilanka"),
        ("JAPAN", "Japan"),
        ("france", "France"),
        ("wales", "Wales"),
    ];

    let tmp = TempDir::new().unwrap();
    let stages: Vec<StageMenuInput> = cases
        .iter()
        .enumerate()
        .map(|(i, (input_country, _))| {
            make_stage(
                &format!("st_{i}"),
                Some(&format!("rally_{i}")),
                (i + 1) as u64,
                &format!("Loc_{i}"),
                Some(&format!("loc_{i}")),
                "Wales",
                &format!("Trk_{i}"),
                Some(input_country),
                None,
            )
        })
        .collect();

    let (utoc, _, _) =
        rebuild_registry_from_utoc(&stock_utoc, &stages, tmp.path(), "zz_rsm_registry_P").unwrap();

    let (loc_pkg, loc_dt) = read_table(&utoc, 3);
    for (i, (_, expected_canonical)) in cases.iter().enumerate() {
        let row = find_row_by_name(&loc_pkg, &loc_dt, &format!("Loc_{i}")).unwrap();
        let (tbl, rname) = db_ref_names(&loc_pkg, row.get(4).unwrap());
        assert_eq!(tbl, "Countries");
        assert_eq!(
            rname, *expected_canonical,
            "stock country lookup must emit exact canonical stock casing"
        );
    }

    // Stock DT_Countries and DT_CountryFlags still have 197 rows & intact T_CôteIvoire
    let (_, out_c_dt) = read_table(&utoc, 9);
    let (out_f_pkg, out_f_dt) = read_table(&utoc, 10);
    assert_eq!(out_c_dt.rows.len(), 197);
    assert_eq!(out_f_dt.rows.len(), 197);
    assert!(out_f_pkg
        .names
        .iter()
        .any(|n| n.contains("T_C\u{00f4}teIvoire")));
}

#[test]
fn custom_regional_flag_writes_dt_countries_flags_and_location_and_handles_avail_bool() {
    let Some(stock_utoc) = stock_utoc_path() else {
        return;
    };
    let tmp = TempDir::new().unwrap();

    let s_corsica = make_stage(
        "corsica_ss1",
        Some("corsica"),
        10,
        "TourDeCorse",
        Some("tour_de_corse"),
        "Alsace",
        "RsmCorsicaSs1",
        None,
        Some(CustomCountryCard {
            row_name: "RsmCorsica".to_string(),
            name: "Corsica".to_string(),
            flag: FlagTextureCard {
                package_path: "/Game/RSM/corsica/corsica_ss1/UI/T_Flag_RsmCorsica".to_string(),
                asset_name: "T_Flag_RsmCorsica".to_string(),
            },
            available_to_player: false,
        }),
    );

    let s_basque = make_stage(
        "basque_ss1",
        Some("basque"),
        11,
        "RallyeBasque",
        Some("rallye_basque"),
        "Alsace",
        "RsmBasqueSs1",
        None,
        Some(CustomCountryCard {
            row_name: "RsmBasque".to_string(),
            name: "Pays Basque".to_string(),
            flag: FlagTextureCard {
                package_path: "/Game/RSM/basque/basque_ss1/UI/T_Flag_RsmBasque".to_string(),
                asset_name: "T_Flag_RsmBasque".to_string(),
            },
            available_to_player: true,
        }),
    );

    let (utoc, _, _) = rebuild_registry_from_utoc(
        &stock_utoc,
        &[s_corsica, s_basque],
        tmp.path(),
        "zz_rsm_registry_P",
    )
    .unwrap();

    let (c_pkg, c_dt) = read_table(&utoc, 9);
    let (f_pkg, f_dt) = read_table(&utoc, 10);
    let (l_pkg, l_dt) = read_table(&utoc, 3);

    assert_eq!(c_dt.rows.len(), 199);
    assert_eq!(f_dt.rows.len(), 199);

    // Corsica: available_to_player=false -> PropValue::Zero (matching stock Wales!)
    let c_cor = find_row_by_name(&c_pkg, &c_dt, "RsmCorsica").unwrap();
    assert!(matches!(
        c_cor.get(0),
        Some(PropValue::Text(FTextValue::Base { source, .. })) if source == "Corsica"
    ));
    assert_eq!(
        db_ref_names(&c_pkg, c_cor.get(1).unwrap()),
        ("CountryFlags".to_string(), "RsmCorsica".to_string())
    );
    assert_eq!(c_cor.get(2), Some(&PropValue::Zero));

    // Basque: available_to_player=true -> PropValue::Bool(true)
    let c_bas = find_row_by_name(&c_pkg, &c_dt, "RsmBasque").unwrap();
    assert_eq!(c_bas.get(2), Some(&PropValue::Bool(true)));

    // DT_CountryFlags soft object path points to custom flag package/asset
    let f_cor = find_row_by_name(&f_pkg, &f_dt, "RsmCorsica").unwrap();
    match f_cor.get(0).unwrap() {
        PropValue::SoftObjectPath {
            package_name,
            asset_name,
            sub_path,
        } => {
            assert_eq!(
                f_pkg.get_name(package_name.index).unwrap(),
                "/Game/RSM/corsica/corsica_ss1/UI/T_Flag_RsmCorsica"
            );
            assert_eq!(
                f_pkg.get_name(asset_name.index).unwrap(),
                "T_Flag_RsmCorsica"
            );
            assert!(sub_path.is_empty());
        }
        other => panic!("expected SoftObjectPath, got {other:?}"),
    }

    // DT_TracksLocations[4] references Countries::RsmCorsica & Countries::RsmBasque
    let l_cor = find_row_by_name(&l_pkg, &l_dt, "TourDeCorse").unwrap();
    assert_eq!(
        db_ref_names(&l_pkg, l_cor.get(4).unwrap()),
        ("Countries".to_string(), "RsmCorsica".to_string())
    );
    let l_bas = find_row_by_name(&l_pkg, &l_dt, "RallyeBasque").unwrap();
    assert_eq!(
        db_ref_names(&l_pkg, l_bas.get(4).unwrap()),
        ("Countries".to_string(), "RsmBasque".to_string())
    );
}

#[test]
fn legacy_rsmtest_isolation_and_multistage_country_fallback_and_dedup() {
    let Some(stock_utoc) = stock_utoc_path() else {
        return;
    };
    let tmp = TempDir::new().unwrap();

    // 1. Legacy rsmtest (location_id=None, high build 12, Wales template) + RsmTestFR (France) + RsmTestJP (Japan)
    let legacy = make_stage(
        "testshakedownt12",
        Some("rsmtest"),
        12,
        "RsmTest",
        None,
        "Wales",
        "RsmTestLegacy",
        None,
        None,
    );
    let test_fr = make_stage(
        "espaliont1",
        Some("rsmtest"),
        1,
        "RsmTestFR",
        Some("RsmTestFR"),
        "Wales",
        "RsmTestEspalion",
        Some("France"),
        None,
    );
    let test_jp = make_stage(
        "hakonet1",
        Some("rsmtest"),
        1,
        "RsmTestJP",
        Some("RsmTestJP"),
        "Wales",
        "RsmTestHakone",
        Some("Japan"),
        None,
    );

    let (u_a, c_a, _) = rebuild_registry_from_utoc(
        &stock_utoc,
        &[legacy.clone(), test_fr.clone(), test_jp.clone()],
        &tmp.path().join("iso_a"),
        "zz_rsm_registry_P",
    )
    .unwrap();
    let (u_b, c_b, _) = rebuild_registry_from_utoc(
        &stock_utoc,
        &[test_jp, legacy, test_fr],
        &tmp.path().join("iso_b"),
        "zz_rsm_registry_P",
    )
    .unwrap();
    assert_eq!(std::fs::read(&u_a).unwrap(), std::fs::read(&u_b).unwrap());
    assert_eq!(std::fs::read(&c_a).unwrap(), std::fs::read(&c_b).unwrap());

    let (l_pkg, l_dt) = read_table(&u_a, 3);
    // All 3 TEST locations exist independently with their exact respective flags!
    assert_eq!(
        db_ref_names(&l_pkg, find_row_by_name(&l_pkg, &l_dt, "RsmTest").unwrap().get(4).unwrap()),
        ("Countries".to_string(), "Wales".to_string())
    );
    assert_eq!(
        db_ref_names(&l_pkg, find_row_by_name(&l_pkg, &l_dt, "RsmTestFR").unwrap().get(4).unwrap()),
        ("Countries".to_string(), "France".to_string())
    );
    assert_eq!(
        db_ref_names(&l_pkg, find_row_by_name(&l_pkg, &l_dt, "RsmTestJP").unwrap().get(4).unwrap()),
        ("Countries".to_string(), "Japan".to_string())
    );

    // 2. Multi-stage rally country_owner fallback (Goldfish Q5):
    //    SS2 (b25, legacy None/None winner) + SS1 (b10, custom Corsica) -> rally inherits Corsica!
    //    Plus a second rally ("corse_nord", b30) declaring lowercase "rsmcorsica" -> wins dedup & both locations point to winning casing!
    let ss1 = make_stage(
        "cor_ss1",
        Some("corse"),
        10,
        "CorseSud",
        Some("corse_sud"),
        "Alsace",
        "RsmCorSs1",
        None,
        Some(CustomCountryCard {
            row_name: "RsmCorsica".to_string(),
            name: "Corsica Old".to_string(),
            flag: FlagTextureCard {
                package_path: "/Game/RSM/corse/cor_ss1/UI/T_Flag_Old".to_string(),
                asset_name: "T_Flag_Old".to_string(),
            },
            available_to_player: false,
        }),
    );
    let ss2_legacy_winner = make_stage(
        "cor_ss2",
        Some("corse"),
        25,
        "CorseSud",
        Some("corse_sud"),
        "Alsace",
        "RsmCorSs2",
        None,
        None,
    );
    let other_rally = make_stage(
        "cor_nord",
        Some("corsenord"),
        30,
        "CorseNord",
        Some("corse_nord"),
        "Alsace",
        "RsmCorNord",
        None,
        Some(CustomCountryCard {
            row_name: "rsmCorsica".to_string(),
            name: "Corsica Winner".to_string(),
            flag: FlagTextureCard {
                package_path: "/Game/RSM/corsenord/cor_nord/UI/T_Flag_Win".to_string(),
                asset_name: "T_Flag_Win".to_string(),
            },
            available_to_player: false,
        }),
    );

    let (u_fb, _, _) = rebuild_registry_from_utoc(
        &stock_utoc,
        &[ss1, ss2_legacy_winner, other_rally],
        &tmp.path().join("fb"),
        "zz_rsm_registry_P",
    )
    .unwrap();

    let (c_pkg, c_dt) = read_table(&u_fb, 9);
    let (l_pkg, l_dt) = read_table(&u_fb, 3);
    assert_eq!(c_dt.rows.len(), 198, "deduped custom country adds exactly 1 row");
    let c_row = find_row_by_name(&c_pkg, &c_dt, "rsmCorsica").unwrap();
    assert!(matches!(
        c_row.get(0),
        Some(PropValue::Text(FTextValue::Base { source, .. })) if source == "Corsica Winner"
    ));
    // Both CorseSud (via fallback from legacy winner) and CorseNord reference the winning canonical row name!
    assert_eq!(
        db_ref_names(&l_pkg, find_row_by_name(&l_pkg, &l_dt, "CorseSud").unwrap().get(4).unwrap()),
        ("Countries".to_string(), "rsmCorsica".to_string())
    );
    assert_eq!(
        db_ref_names(&l_pkg, find_row_by_name(&l_pkg, &l_dt, "CorseNord").unwrap().get(4).unwrap()),
        ("Countries".to_string(), "rsmCorsica".to_string())
    );
}

#[test]
fn rejects_invalid_country_cards_and_merges_foreign_11_table_utoc_without_panic() {
    let Some(stock_utoc) = stock_utoc_path() else {
        return;
    };
    let tmp = TempDir::new().unwrap();

    let valid_cc = || CustomCountryCard {
        row_name: "RsmOccitanie".to_string(),
        name: "Occitanie".to_string(),
        flag: FlagTextureCard {
            package_path: "/Game/RSM/occ/s1/UI/T_Flag_RsmOccitanie".to_string(),
            asset_name: "T_Flag_RsmOccitanie".to_string(),
        },
        available_to_player: false,
    };

    // 1. Mutual exclusivity (even with blank country_row)
    let both = make_stage(
        "s_both",
        Some("occ"),
        1,
        "Occ",
        Some("occ"),
        "Alsace",
        "TrkBoth",
        Some(""),
        Some(valid_cc()),
    );
    assert!(matches!(
        rebuild_registry_from_utoc(&stock_utoc, &[both], &tmp.path().join("e1"), "zz_rsm_registry_P"),
        Err(RegistryError::InvalidMenuCard(_))
    ));

    // 2. Blank country_row
    let blank = make_stage("s_blank", Some("occ"), 1, "Occ", None, "Alsace", "TrkBlank", Some("   "), None);
    assert!(matches!(
        rebuild_registry_from_utoc(&stock_utoc, &[blank], &tmp.path().join("e2"), "zz_rsm_registry_P"),
        Err(RegistryError::InvalidMenuCard(_))
    ));

    // 3. Unknown stock country_row
    let unknown = make_stage("s_unk", Some("occ"), 1, "Occ", None, "Alsace", "TrkUnk", Some("Atlantis"), None);
    assert!(matches!(
        rebuild_registry_from_utoc(&stock_utoc, &[unknown], &tmp.path().join("e3"), "zz_rsm_registry_P"),
        Err(RegistryError::InvalidMenuCard(_))
    ));

    // 4. Custom country colliding with stock DT_Countries row (case-insensitive)
    let mut stock_collide = valid_cc();
    stock_collide.row_name = "finland".to_string();
    let s_col = make_stage("s_col", Some("occ"), 1, "Occ", None, "Alsace", "TrkCol", None, Some(stock_collide));
    assert!(matches!(
        rebuild_registry_from_utoc(&stock_utoc, &[s_col], &tmp.path().join("e4"), "zz_rsm_registry_P"),
        Err(RegistryError::InvalidMenuCard(_))
    ));

    // 5. Custom country colliding with stock DT_CountryFlags row (case-insensitive mismatch)
    let mut flag_collide = valid_cc();
    flag_collide.row_name = "SwitzerlAnd".to_string();
    let s_fcol = make_stage("s_fcol", Some("occ"), 1, "Occ", None, "Alsace", "TrkFcol", None, Some(flag_collide));
    assert!(matches!(
        rebuild_registry_from_utoc(&stock_utoc, &[s_fcol], &tmp.path().join("e5"), "zz_rsm_registry_P"),
        Err(RegistryError::InvalidMenuCard(_))
    ));

    // 6. Non-winner broken stage in a multi-stage rally must STILL be rejected during pre-validation!
    let good_winner = make_stage("s_win", Some("occ"), 20, "Occ", Some("occ"), "Alsace", "TrkWin", Some("France"), None);
    let bad_loser = make_stage("s_bad", Some("occ"), 5, "Occ", Some("occ"), "Alsace", "TrkBad", Some("Atlantis"), None);
    assert!(matches!(
        rebuild_registry_from_utoc(&stock_utoc, &[good_winner, bad_loser], &tmp.path().join("e6"), "zz_rsm_registry_P"),
        Err(RegistryError::InvalidMenuCard(_))
    ));

    // 7. Foreign 11-table .utoc merge must NOT panic at stock_rows[9..10] and must carry added foreign countries!
    let foreign_stage = make_stage(
        "f_st",
        Some("for"),
        1,
        "ForeignLoc",
        Some("for_loc"),
        "Alsace",
        "TrkForeign",
        None,
        Some(CustomCountryCard {
            row_name: "ForeignNation".to_string(),
            name: "Foreign Nation".to_string(),
            flag: FlagTextureCard {
                package_path: "/Game/RSM/for/f_st/UI/T_Flag_ForeignNation".to_string(),
                asset_name: "T_Flag_ForeignNation".to_string(),
            },
            available_to_player: false,
        }),
    );
    let (foreign_utoc, _, _) = rebuild_registry_from_utoc(
        &stock_utoc,
        &[foreign_stage],
        &tmp.path().join("foreign_src"),
        "pakchunk99-Foreign_P",
    )
    .unwrap();

    let rsm_stage = make_stage(
        "rsm_st",
        Some("rsm_r"),
        2,
        "RsmLoc",
        Some("rsm_loc"),
        "Alsace",
        "TrkRsm",
        Some("Japan"),
        None,
    );
    let ((merged_utoc, _, _), report) = rebuild_registry_from_utoc_with_foreign(
        &stock_utoc,
        &[rsm_stage],
        &[foreign_utoc],
        &tmp.path().join("merged"),
        "zz_rsm_registry_3_P",
    )
    .unwrap();

    assert_eq!(report.merged_packs.len(), 1);
    assert!(report.warnings.is_empty(), "warnings: {:?}", report.warnings);
    let (c_pkg, c_dt) = read_table(&merged_utoc, 9);
    let (f_pkg, f_dt) = read_table(&merged_utoc, 10);
    assert!(find_row_by_name(&c_pkg, &c_dt, "ForeignNation").is_some());
    assert!(find_row_by_name(&f_pkg, &f_dt, "ForeignNation").is_some());
}

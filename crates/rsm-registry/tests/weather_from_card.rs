//! WeatherConfig (field 20) and mixed-surface fields (3, 18) of DT_TracksVariants, on the game's real
//! stock tables. The stock `pakchunk1-Windows.utoc` (+ `.ucas`) is read only; set `RSM_TEST_STOCK_UTOC`
//! to a copy of it. Without it the tests say so on stderr and do nothing.

use std::path::{Path, PathBuf};

use rsm_registry::iostore::{make_package_chunk_id, IoStoreReader};
use rsm_registry::merger::{rebuild_registry_from_utoc, STOCK_TABLES};
use rsm_registry::unversioned::{DataTableExport, PropValue};
use rsm_registry::zen_pkg::ZenDataTablePackage;
use rsm_registry::{MenuCard, RegistryError, StageMenuInput};
use tempfile::TempDir;

fn stock_utoc() -> Option<PathBuf> {
    let p = std::env::var_os("RSM_TEST_STOCK_UTOC").map(PathBuf::from)?;
    if p.exists() {
        Some(p)
    } else {
        eprintln!("NOT RUN: RSM_TEST_STOCK_UTOC {} does not exist", p.display());
        None
    }
}

fn fixture_card() -> MenuCard {
    serde_json::from_str(include_str!("fixtures/card_tarmac_on_gravel_host.json")).unwrap()
}

fn input(card: MenuCard) -> StageMenuInput {
    StageMenuInput {
        stage_id: "fixture".into(),
        rally_id: None,
        stage_order: None,
        build_sort_key: (1, 2026, 12, 16, 0, 0),
        card,
    }
}

/// Field values of one DT_TracksVariants row as plain words: (surface shares, setup, tyres, sector surfaces, weather).
#[derive(Debug, PartialEq)]
struct Words {
    shares: Vec<(String, f32)>,
    setup: String,
    tyres: String,
    sectors: Vec<String>,
    weather: String,
}

fn row_name(v: &PropValue, p: &ZenDataTablePackage) -> String {
    match v {
        PropValue::Struct(st) => match st.get(1) {
            Some(PropValue::Name(mn)) => p.get_name(mn.index).unwrap().to_string(),
            _ => "?".into(),
        },
        _ => "?".into(),
    }
}

fn variant_words(utoc: &Path, row: &str) -> Words {
    let spec = &STOCK_TABLES[2];
    assert_eq!(spec.name, "DT_TracksVariants");
    let r = IoStoreReader::open(utoc).unwrap();
    let raw = r.read_chunk(&make_package_chunk_id(spec.chunk_id_be)).unwrap();
    let pkg = ZenDataTablePackage::parse(&raw).unwrap();
    let dt = DataTableExport::parse(&pkg.export_data, spec.schema).unwrap();
    let (_, st) = dt
        .rows
        .iter()
        .find(|(mn, _)| pkg.get_name(mn.index).unwrap() == row)
        .unwrap_or_else(|| panic!("row {row} not in {}", utoc.display()));
    let shares = match st.get(3) {
        Some(PropValue::Map { entries, .. }) => entries
            .iter()
            .map(|(k, v)| (row_name(k, &pkg), if let PropValue::F32(f) = v { *f } else { -1.0 }))
            .collect(),
        _ => vec![],
    };
    let sectors = match st.get(18) {
        Some(PropValue::Array(a)) => a
            .iter()
            .map(|s| match s {
                PropValue::Struct(sec) => row_name(sec.get(1).unwrap(), &pkg),
                _ => "?".into(),
            })
            .collect(),
        _ => vec![],
    };
    Words {
        shares,
        setup: row_name(st.get(4).unwrap(), &pkg),
        tyres: row_name(st.get(5).unwrap(), &pkg),
        sectors,
        weather: row_name(st.get(20).unwrap(), &pkg),
    }
}

fn build(card: MenuCard, tmp: &TempDir, sub: &str) -> Result<PathBuf, RegistryError> {
    let out = tmp.path().join(sub);
    let (utoc, _, _) = rebuild_registry_from_utoc(&stock_utoc().unwrap(), &[input(card)], &out, "zz_rsm_registry_P")?;
    Ok(utoc)
}

#[test]
fn stock_rows_have_the_weather_the_studio_expects() {
    let Some(stock) = stock_utoc() else { return };
    assert_eq!(variant_words(&stock, "AlsaceS2MunsterFullForward").weather, "Alsace");
    let host = variant_words(&stock, "WelesS4HafrenSouthFullForward");
    assert_eq!((host.weather.as_str(), host.tyres.as_str()), ("Wales", "GravelOnly"));
}

#[test]
fn tarmac_card_on_gravel_host_gets_tarmac_weather_not_wales() {
    if stock_utoc().is_none() {
        return;
    }
    let tmp = TempDir::new().unwrap();
    let utoc = build(fixture_card(), &tmp, "plain").unwrap();
    let w = variant_words(&utoc, "RsmFixtureTarmacFullForward");
    assert_eq!(w.weather, "Alsace", "WeatherConfig must follow the surface template, not the host (Wales)");
    assert_eq!(w.shares, vec![("Tarmac".to_string(), 100.0)]);
    assert_eq!((w.setup.as_str(), w.tyres.as_str()), ("Tarmac", "TarmacSnow"));
    assert_eq!(w.sectors, vec!["Tarmac"; 3]);
}

#[test]
fn card_weather_row_and_mixed_surfaces_reach_the_registry() {
    if stock_utoc().is_none() {
        return;
    }
    let tmp = TempDir::new().unwrap();
    let mut card = fixture_card();
    let v = &mut card.variants[0];
    v.weather_config_row = Some("MonteCarlo".into());
    v.surface_shares = Some([("Tarmac".to_string(), 0.75f32), ("Gravel".to_string(), 0.25)].into_iter().collect());
    v.sector_surfaces = Some(vec!["Tarmac".into(), "Gravel".into(), "Tarmac".into()]);
    let utoc = build(card, &tmp, "mixed").unwrap();
    let w = variant_words(&utoc, "RsmFixtureTarmacFullForward");
    assert_eq!(w.weather, "MonteCarlo");
    assert_eq!(w.shares, vec![("Tarmac".to_string(), 75.0), ("Gravel".to_string(), 25.0)]);
    assert_eq!(w.sectors, vec!["Tarmac", "Gravel", "Tarmac"]);
    assert_eq!((w.setup.as_str(), w.tyres.as_str()), ("Tarmac", "TarmacSnow"));
}

#[test]
fn planted_unknown_weather_row_fails_the_install_with_its_name() {
    if stock_utoc().is_none() {
        return;
    }
    let tmp = TempDir::new().unwrap();
    let mut card = fixture_card();
    card.variants[0].weather_config_row = Some("Provence".into());
    let e = build(card, &tmp, "bad").expect_err("unknown weather row must be refused");
    let t = e.to_string();
    assert!(matches!(e, RegistryError::InvalidMenuCard(_)), "{t}");
    assert!(t.contains("'Provence'") && t.contains("Alsace") && t.contains("Wales"), "{t}");
    assert!(!tmp.path().join("bad").join("zz_rsm_registry_P.utoc").exists(), "nothing written on error");
}

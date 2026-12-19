//! 11-table UE 5.6 Zen `UDataTable` merger for `zz_rsm_registry_P.{utoc,ucas,pak}` (pure DataTables, zero UI textures).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::iostore::{
    chunk_prefix_to_package_id, make_package_chunk_id, write_uncompressed_registry_container,
    IoStoreReader, PackageToPack,
};
use crate::menu_card::{
    validate_custom_country_fields, CustomCountryCard, MenuCard, StageMenuInput, SurfacePreset,
    TextureEntry, VariantCard,
};
use crate::unversioned::{
    DataTableExport, FTextValue, MappedName, PropType, PropValue, UnversionedStruct,
    SCHEMA_DT_COUNTRIES, SCHEMA_DT_LOADING_SCREEN, SCHEMA_DT_RALLY_WEEKEND_CALENDAR_PRESET,
    SCHEMA_DT_TRACKS, SCHEMA_DT_TRACKS_LOCATIONS, SCHEMA_DT_TRACKS_VARIANTS, SCHEMA_SOFT_OBJ_ROW,
};
use crate::zen_pkg::ZenDataTablePackage;
use crate::{RegistryError, Result};

/// Summary of safe foreign DataTable row merging into `zz_rsm_registry_*`.
#[derive(Debug, Clone, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct ForeignMergeReport {
    pub merged_packs: Vec<String>,
    pub merged_rows: usize,
    pub warnings: Vec<String>,
}

pub struct StockTableSpec {
    pub name: &'static str,
    pub chunk_id_be: u64,
    pub relative_path: &'static str,
    pub schema: &'static [PropType],
}

pub const STOCK_TABLES: &[StockTableSpec] = &[
    StockTableSpec {
        name: "DT_Levels",
        chunk_id_be: 0x9f28_9b23_a7a5_0a23,
        relative_path: "acr/Content/Data/Database/Main/Common/DT_Levels.uasset",
        schema: SCHEMA_SOFT_OBJ_ROW,
    },
    StockTableSpec {
        name: "DT_Tracks",
        chunk_id_be: 0x5968_3ba0_8e4d_e735,
        relative_path: "acr/Content/Data/Database/Main/TrackSelection/DT_Tracks.uasset",
        schema: SCHEMA_DT_TRACKS,
    },
    StockTableSpec {
        name: "DT_TracksVariants",
        chunk_id_be: 0x98a3_c36f_5f19_023e,
        relative_path: "acr/Content/Data/Database/Main/TrackSelection/DT_TracksVariants.uasset",
        schema: SCHEMA_DT_TRACKS_VARIANTS,
    },
    StockTableSpec {
        name: "DT_TracksLocations",
        chunk_id_be: 0xf64f_7f14_fa51_c190,
        relative_path: "acr/Content/Data/Database/Main/TrackSelection/DT_TracksLocations.uasset",
        schema: SCHEMA_DT_TRACKS_LOCATIONS,
    },
    StockTableSpec {
        name: "DT_TracksTextures",
        chunk_id_be: 0x3715_6a0a_e002_77da,
        relative_path: "acr/Content/Data/Database/Main/TrackSelection/DT_TracksTextures.uasset",
        schema: SCHEMA_SOFT_OBJ_ROW,
    },
    StockTableSpec {
        name: "DT_TracksLocationsLogos",
        chunk_id_be: 0x3379_8afa_9f99_7032,
        relative_path:
            "acr/Content/Data/Database/Main/TrackSelection/DT_TracksLocationsLogos.uasset",
        schema: SCHEMA_SOFT_OBJ_ROW,
    },
    StockTableSpec {
        name: "DT_TracksLocationsBackgrounds",
        chunk_id_be: 0x81de_65fc_bca4_95fb,
        relative_path:
            "acr/Content/Data/Database/Main/TrackSelection/DT_TracksLocationsBackgrounds.uasset",
        schema: SCHEMA_SOFT_OBJ_ROW,
    },
    StockTableSpec {
        name: "DT_RallyWeekendCalendarPreset",
        chunk_id_be: 0x40dd_c427_b270_9839,
        relative_path:
            "acr/Content/Data/Database/Main/Common/DT_RallyWeekendCalendarPreset.uasset",
        schema: SCHEMA_DT_RALLY_WEEKEND_CALENDAR_PRESET,
    },
    StockTableSpec {
        name: "DT_LoadingScreen",
        chunk_id_be: 0x3b8a_6335_5b00_2a6b,
        relative_path: "acr/Content/Data/UI/Datatable/DT_LoadingScreen.uasset",
        schema: SCHEMA_DT_LOADING_SCREEN,
    },
    StockTableSpec {
        name: "DT_Countries",
        chunk_id_be: 0xa972_9d8e_3e6a_eb0b,
        relative_path: "acr/Content/Data/Database/Main/Common/DT_Countries.uasset",
        schema: SCHEMA_DT_COUNTRIES,
    },
    StockTableSpec {
        name: "DT_CountryFlags",
        chunk_id_be: 0x78f8_585d_8874_250c,
        relative_path: "acr/Content/Data/Database/Main/Common/DT_CountryFlags.uasset",
        schema: SCHEMA_SOFT_OBJ_ROW,
    },
];

struct LoadedTable {
    spec: &'static StockTableSpec,
    pkg: ZenDataTablePackage,
    table: DataTableExport,
    imported_packages: Vec<u64>,
}

impl LoadedTable {
    fn find_row(&self, row_name: &str) -> Result<UnversionedStruct> {
        for (mn, st) in &self.table.rows {
            if mn.number == 0 {
                if let Ok(n) = self.pkg.get_name(mn.index) {
                    if n.eq_ignore_ascii_case(row_name) {
                        return Ok(st.clone());
                    }
                }
            }
        }
        Err(RegistryError::MissingTemplateRow {
            table: self.spec.name.to_string(),
            row: row_name.to_string(),
        })
    }

    fn has_row(&self, row_name: &str) -> bool {
        self.table.rows.iter().any(|(mn, _)| {
            mn.number == 0
                && self
                    .pkg
                    .get_name(mn.index)
                    .map(|n| n.eq_ignore_ascii_case(row_name))
                    .unwrap_or(false)
        })
    }

    fn push_row(&mut self, row_name: &str, row: UnversionedStruct) -> Result<()> {
        if self.has_row(row_name) {
            return Err(RegistryError::DuplicateRow {
                table: self.spec.name.to_string(),
                row: row_name.to_string(),
            });
        }
        let idx = self.pkg.intern_name(row_name);
        self.table.rows.push((MappedName::simple(idx), row));
        Ok(())
    }

    fn db_ref(&mut self, table_name: &str, row_name: &str) -> PropValue {
        let t_idx = self.pkg.intern_name(table_name);
        let r_idx = self.pkg.intern_name(row_name);
        PropValue::Struct(UnversionedStruct::db_ref(t_idx, r_idx))
    }

    fn append_soft_object_row(&mut self, entry: &TextureEntry) -> Result<()> {
        let mut row = self.find_row(&entry.template_row)?;
        let pkg_idx = self.pkg.intern_name(&entry.package_path);
        let asset_idx = self.pkg.intern_name(&entry.asset_name);
        row.set(
            0,
            PropValue::SoftObjectPath {
                package_name: MappedName::simple(pkg_idx),
                asset_name: MappedName::simple(asset_idx),
                sub_path: String::new(),
            },
        );
        self.push_row(&entry.row_name, row)
    }

    fn into_pack(mut self) -> Result<PackageToPack> {
        self.pkg.export_data = self.table.serialize();
        let data = self.pkg.serialize()?;
        Ok(PackageToPack {
            chunk_id_be: self.spec.chunk_id_be,
            relative_path: self.spec.relative_path.to_string(),
            imported_packages: self.imported_packages,
            data,
        })
    }

    fn row_names_lower(&self) -> BTreeSet<String> {
        self.table
            .rows
            .iter()
            .filter_map(|(mn, _)| {
                if mn.number == 0 {
                    self.pkg
                        .get_name(mn.index)
                        .ok()
                        .map(|n| n.to_ascii_lowercase())
                } else {
                    None
                }
            })
            .collect()
    }
}

fn remap_mapped_name(
    mn: &mut MappedName,
    src_pkg: &ZenDataTablePackage,
    dst_pkg: &mut ZenDataTablePackage,
) -> Result<()> {
    let s = src_pkg.get_name(mn.index)?;
    mn.index = dst_pkg.intern_name(s);
    Ok(())
}

fn remap_struct_names(
    st: &mut UnversionedStruct,
    src_pkg: &ZenDataTablePackage,
    dst_pkg: &mut ZenDataTablePackage,
) -> Result<()> {
    for (_, val) in &mut st.fields {
        remap_prop_value(val, src_pkg, dst_pkg)?;
    }
    Ok(())
}

fn remap_prop_value(
    val: &mut PropValue,
    src_pkg: &ZenDataTablePackage,
    dst_pkg: &mut ZenDataTablePackage,
) -> Result<()> {
    match val {
        PropValue::Zero
        | PropValue::Bool(_)
        | PropValue::U8(_)
        | PropValue::I32(_)
        | PropValue::I64(_)
        | PropValue::F32(_)
        | PropValue::Vector2D(_, _) => Ok(()),
        PropValue::Name(mn) => remap_mapped_name(mn, src_pkg, dst_pkg),
        PropValue::Text(FTextValue::StringTableEntry { table_id, .. }) => {
            remap_mapped_name(table_id, src_pkg, dst_pkg)
        }
        PropValue::Text(_) => Ok(()),
        PropValue::SoftObjectPath {
            package_name,
            asset_name,
            ..
        } => {
            remap_mapped_name(package_name, src_pkg, dst_pkg)?;
            remap_mapped_name(asset_name, src_pkg, dst_pkg)
        }
        PropValue::Struct(st) => remap_struct_names(st, src_pkg, dst_pkg),
        PropValue::Array(elems) => {
            for e in elems {
                remap_prop_value(e, src_pkg, dst_pkg)?;
            }
            Ok(())
        }
        PropValue::Set { elements, .. } => {
            for e in elements {
                remap_prop_value(e, src_pkg, dst_pkg)?;
            }
            Ok(())
        }
        PropValue::Map { entries, .. } => {
            for (k, v) in entries {
                remap_prop_value(k, src_pkg, dst_pkg)?;
                remap_prop_value(v, src_pkg, dst_pkg)?;
            }
            Ok(())
        }
        PropValue::Optional(Some(inner)) => remap_prop_value(inner, src_pkg, dst_pkg),
        PropValue::Optional(None) => Ok(()),
    }
}

/// Safely merge added rows from a foreign `.utoc` into `tables` (diffed against `stock_rows`).
/// Never fails hard: any unparseable foreign `.utoc` or table records a clear warning and is skipped cleanly.
fn merge_foreign_utoc_into_tables(
    foreign_utoc: &Path,
    stock_rows: &[BTreeSet<String>],
    tables: &mut [LoadedTable],
    report: &mut ForeignMergeReport,
) {
    let pack_label = foreign_utoc
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("foreign.utoc")
        .to_string();

    let reader = match IoStoreReader::open(foreign_utoc) {
        Ok(r) => r,
        Err(e) => {
            report.warnings.push(format!(
                "Skipped foreign pack '{pack_label}': unable to open IoStore container ({e})"
            ));
            return;
        }
    };

    let mut pack_rows_merged = 0usize;
    for (idx, dst_table) in tables.iter_mut().enumerate() {
        let spec = dst_table.spec;
        let cid = make_package_chunk_id(spec.chunk_id_be);
        if !reader.has_chunk(&cid) {
            continue;
        }

        let raw = match reader.read_chunk(&cid) {
            Ok(b) => b,
            Err(e) => {
                report.warnings.push(format!(
                    "Skipped {}.{} from '{pack_label}': failed to read chunk ({e})",
                    pack_label, spec.name
                ));
                continue;
            }
        };

        let foreign_pkg = match ZenDataTablePackage::parse(&raw) {
            Ok(p) => p,
            Err(e) => {
                report.warnings.push(format!(
                    "Skipped {} from '{pack_label}': incompatible Zen package ({e})",
                    spec.name
                ));
                continue;
            }
        };

        let foreign_dt = match DataTableExport::parse(&foreign_pkg.export_data, spec.schema) {
            Ok(dt) => dt,
            Err(e) => {
                report.warnings.push(format!(
                    "Skipped {} from '{pack_label}': incompatible DataTable schema ({e})",
                    spec.name
                ));
                continue;
            }
        };

        for (row_mn, row_struct) in foreign_dt.rows {
            if row_mn.number != 0 {
                continue;
            }
            let Ok(row_name) = foreign_pkg.get_name(row_mn.index) else {
                continue;
            };
            let lower = row_name.to_ascii_lowercase();
            // Skip rows already in stock or already added by RSM / an earlier foreign pack
            if stock_rows[idx].contains(&lower) || dst_table.has_row(row_name) {
                continue;
            }
            let mut remapped = row_struct;
            if let Err(e) = remap_struct_names(&mut remapped, &foreign_pkg, &mut dst_table.pkg) {
                report.warnings.push(format!(
                    "Skipped row '{row_name}' in {} from '{pack_label}': NameMap remap error ({e})",
                    spec.name
                ));
                continue;
            }
            if dst_table.push_row(row_name, remapped).is_ok() {
                pack_rows_merged += 1;
            }
        }
    }

    if pack_rows_merged > 0 {
        report.merged_packs.push(pack_label);
        report.merged_rows += pack_rows_merged;
    }
}

fn resolve_stage_surface(card: &MenuCard) -> SurfacePreset {
    card.surface
        .or(card.location.surface)
        .or_else(|| card.variants.first().and_then(|v| v.surface))
        .or_else(|| {
            card.variants
                .first()
                .and_then(|v| SurfacePreset::infer_from_template(&v.surface_template_row))
        })
        .or_else(|| SurfacePreset::infer_from_template(&card.location.template_row))
        .unwrap_or(SurfacePreset::Tarmac)
}

fn resolve_variant_surface_template<'a>(
    card: &'a MenuCard,
    variant: &'a VariantCard,
) -> Result<&'a str> {
    if !variant.surface_template_row.trim().is_empty() {
        return Ok(variant.surface_template_row.as_str());
    }
    if let Some(preset) = variant
        .surface
        .or(card.surface)
        .or(card.location.surface)
        .or_else(|| SurfacePreset::infer_from_template(&card.location.template_row))
    {
        return Ok(preset.default_variant_surface_template_row());
    }
    Err(RegistryError::InvalidMenuCard(format!(
        "variant '{}' must specify either 'surface' or 'surface_template_row'",
        variant.row_name
    )))
}

fn resolve_location_template<'a>(card: &'a MenuCard, surface: SurfacePreset) -> &'a str {
    if !card.location.template_row.trim().is_empty() {
        card.location.template_row.as_str()
    } else {
        surface.default_location_template_row()
    }
}

/// `DT_TracksVariants` field indices the surface / weather step writes.
const VAR_SURFACE_TYPES: usize = 3;
const VAR_SETUP_SURFACE: usize = 4;
const VAR_TIRE_COMPOUNDS: usize = 5;
const VAR_SECTORS: usize = 18;
const VAR_WEATHER_CONFIG: usize = 20;
/// `SectorData` field indices.
const SECTOR_LENGTH: usize = 0;
const SECTOR_SURFACE: usize = 1;

/// The `WeatherConfig` and `SurfaceTypes` row references the stock `DT_TracksVariants` rows use,
/// keyed by lowercase row name. Only these names are accepted from a card (no guess, no fallback).
#[derive(Debug, Clone, Default)]
pub(crate) struct VariantCatalog {
    /// lowercase row name -> (row name as the game spells it, the `DbRef` value to write)
    pub(crate) weather: BTreeMap<String, (String, PropValue)>,
    pub(crate) surfaces: BTreeMap<String, (String, PropValue)>,
}

impl VariantCatalog {
    fn from_table(t: &LoadedTable) -> Self {
        let mut cat = Self::default();
        let add = |map: &mut BTreeMap<String, (String, PropValue)>, v: &PropValue| {
            if let PropValue::Struct(st) = v {
                if let Some(PropValue::Name(mn)) = st.get(1) {
                    if let Ok(n) = t.pkg.get_name(mn.index) {
                        map.entry(n.to_ascii_lowercase())
                            .or_insert_with(|| (n.to_string(), v.clone()));
                    }
                }
            }
        };
        for (_, row) in &t.table.rows {
            if let Some(v) = row.get(VAR_WEATHER_CONFIG) {
                add(&mut cat.weather, v);
            }
            if let Some(PropValue::Map { entries, .. }) = row.get(VAR_SURFACE_TYPES) {
                for (k, _) in entries {
                    add(&mut cat.surfaces, k);
                }
            }
            if let Some(PropValue::Struct(st)) = row.get(VAR_SETUP_SURFACE) {
                add(&mut cat.surfaces, &PropValue::Struct(st.clone()));
            }
            if let Some(PropValue::Array(secs)) = row.get(VAR_SECTORS) {
                for s in secs {
                    if let PropValue::Struct(sec) = s {
                        if let Some(v) = sec.get(SECTOR_SURFACE) {
                            add(&mut cat.surfaces, v);
                        }
                    }
                }
            }
        }
        cat
    }

    fn known(map: &BTreeMap<String, (String, PropValue)>) -> String {
        map.values().map(|(n, _)| n.as_str()).collect::<Vec<_>>().join(", ")
    }

    fn surface<'a>(&'a self, variant: &str, field: &str, name: &str) -> Result<&'a (String, PropValue)> {
        self.surfaces.get(&name.trim().to_ascii_lowercase()).ok_or_else(|| {
            RegistryError::InvalidMenuCard(format!(
                "variant '{variant}': {field} names the surface '{name}', which is not a SurfaceTypes row of the game (known: {})",
                Self::known(&self.surfaces)
            ))
        })
    }
}

/// Name (row part) of a `DbRef` value written by `VariantCatalog`, lowercase.
fn db_ref_key(v: &PropValue, cat: &VariantCatalog) -> Option<String> {
    cat.surfaces
        .iter()
        .find(|(_, (_, val))| val == v)
        .map(|(k, _)| k.clone())
}

/// Write the surface and weather fields of one RSM `DT_TracksVariants` row.
///
/// Default (old cards): SurfaceTypes (3), CarSetupDefaultSurfaceType (4) and TireCompounds (5) are
/// copied from the surface template row, every sector (18) takes the template's first sector surface,
/// and WeatherConfig (20) is copied from the surface template row too (before v0.1.2 it stayed the
/// base `template_row`'s value).
/// Optional card fields: `weather_config_row` sets 20, `surface_shares` sets 3, `sector_surfaces`
/// sets the surface of each sector. Any name the game does not use, a wrong count or shares that do
/// not sum to 1 is an error naming the field; nothing falls back silently.
pub(crate) fn apply_variant_surface_and_weather(
    row: &mut UnversionedStruct,
    surf_tmpl: &UnversionedStruct,
    v: &VariantCard,
    cat: &VariantCatalog,
) -> Result<()> {
    let vname = v.row_name.as_str();
    for idx in [VAR_SURFACE_TYPES, VAR_SETUP_SURFACE, VAR_TIRE_COMPOUNDS] {
        if let Some(val) = surf_tmpl.get(idx) {
            row.set(idx, val.clone());
        }
    }

    // 20: WeatherConfig
    match v.weather_config_row.as_deref() {
        Some(name) => {
            let (_, val) = cat
                .weather
                .get(&name.trim().to_ascii_lowercase())
                .filter(|_| !name.trim().is_empty())
                .ok_or_else(|| {
                    RegistryError::InvalidMenuCard(format!(
                        "variant '{vname}': weather_config_row '{name}' is not a WeatherConfig row of the game (known: {})",
                        VariantCatalog::known(&cat.weather)
                    ))
                })?;
            row.set(VAR_WEATHER_CONFIG, val.clone());
        }
        None => {
            if let Some(val) = surf_tmpl.get(VAR_WEATHER_CONFIG) {
                row.set(VAR_WEATHER_CONFIG, val.clone());
            }
        }
    }

    // 3: SurfaceTypes share for mixed stages
    if let Some(shares) = &v.surface_shares {
        if shares.is_empty() {
            return Err(RegistryError::InvalidMenuCard(format!(
                "variant '{vname}': surface_shares is empty"
            )));
        }
        let tmpl_total: f32 = match surf_tmpl.get(VAR_SURFACE_TYPES) {
            Some(PropValue::Map { entries, .. }) => entries
                .iter()
                .map(|(_, x)| if let PropValue::F32(f) = x { *f } else { 0.0 })
                .sum(),
            _ => 0.0,
        };
        let scale = if tmpl_total > 0.0 { tmpl_total } else { 100.0 };
        let mut sum = 0.0f32;
        let mut entries: Vec<(String, PropValue, f32)> = Vec::with_capacity(shares.len());
        for (name, &share) in shares {
            if !share.is_finite() || share <= 0.0 || share > 1.0 {
                return Err(RegistryError::InvalidMenuCard(format!(
                    "variant '{vname}': surface_shares '{name}' = {share} must be a fraction above 0 and at most 1"
                )));
            }
            let (game_name, val) = cat.surface(vname, "surface_shares", name)?;
            if entries.iter().any(|(n, _, _)| n.eq_ignore_ascii_case(game_name)) {
                return Err(RegistryError::InvalidMenuCard(format!(
                    "variant '{vname}': surface_shares names '{game_name}' twice"
                )));
            }
            sum += share;
            entries.push((game_name.clone(), val.clone(), share));
        }
        if (sum - 1.0).abs() > 0.01 {
            return Err(RegistryError::InvalidMenuCard(format!(
                "variant '{vname}': surface_shares sum to {sum:.3}, not 1"
            )));
        }
        // The setup / tyre surface (field 4, from the surface template) must not be a minor surface.
        if let Some(setup_key) = surf_tmpl.get(VAR_SETUP_SURFACE).and_then(|x| db_ref_key(x, cat)) {
            let setup_share = entries
                .iter()
                .find(|(n, _, _)| n.to_ascii_lowercase() == setup_key)
                .map(|e| e.2)
                .unwrap_or(0.0);
            if let Some(top) = entries.iter().find(|e| e.2 > setup_share + 1e-6) {
                return Err(RegistryError::InvalidMenuCard(format!(
                    "variant '{vname}': surface_shares make '{}' the main surface ({:.0} %) but the surface template \
                     gives the car setup and tyres of '{}' ({:.0} %): pick the surface template of the main surface",
                    top.0,
                    top.2 * 100.0,
                    cat.surfaces.get(&setup_key).map(|s| s.0.as_str()).unwrap_or("?"),
                    setup_share * 100.0
                )));
            }
        }
        // Main surface first (as the stock mixed rows), then by name: deterministic.
        entries.sort_by(|a, b| b.2.total_cmp(&a.2).then_with(|| a.0.cmp(&b.0)));
        let map_entries = entries
            .into_iter()
            .map(|(_, val, share)| (val, PropValue::F32(share / sum * scale)))
            .collect();
        row.set(
            VAR_SURFACE_TYPES,
            PropValue::Map {
                num_remove: 0,
                entries: map_entries,
            },
        );
    }

    // 18: Sectors (length from the card, surface from the card or the template's first sector)
    let per_sector: Option<Vec<PropValue>> = match &v.sector_surfaces {
        None => None,
        Some(list) => {
            if list.len() != v.sectors_km.len() {
                return Err(RegistryError::InvalidMenuCard(format!(
                    "variant '{vname}': sector_surfaces has {} entries but sectors_km has {}",
                    list.len(),
                    v.sectors_km.len()
                )));
            }
            let mut out = Vec::with_capacity(list.len());
            for name in list {
                let (game_name, val) = cat.surface(vname, "sector_surfaces", name)?;
                let in_share = match &v.surface_shares {
                    Some(sh) => sh.keys().any(|k| k.trim().eq_ignore_ascii_case(game_name)),
                    None => surf_tmpl
                        .get(VAR_SETUP_SURFACE)
                        .and_then(|x| db_ref_key(x, cat))
                        .map(|k| k == game_name.to_ascii_lowercase())
                        .unwrap_or(false),
                };
                if !in_share {
                    return Err(RegistryError::InvalidMenuCard(format!(
                        "variant '{vname}': sector_surfaces names '{game_name}' but surface_shares does not give it a share"
                    )));
                }
                out.push(val.clone());
            }
            Some(out)
        }
    };
    let surf_sector_surface = match surf_tmpl.get(VAR_SECTORS) {
        Some(PropValue::Array(secs)) => secs.first().and_then(|s| match s {
            PropValue::Struct(st) => st.get(SECTOR_SURFACE).cloned(),
            _ => None,
        }),
        _ => None,
    };
    let base_sector = match row.get(VAR_SECTORS) {
        Some(PropValue::Array(secs)) => secs.first().cloned(),
        _ => None,
    };
    if let Some(PropValue::Struct(tmpl_sec)) = base_sector {
        let mut new_sectors = Vec::with_capacity(v.sectors_km.len());
        for (i, &km) in v.sectors_km.iter().enumerate() {
            let mut sec = tmpl_sec.clone();
            sec.set(SECTOR_LENGTH, PropValue::F32(km));
            let surf = per_sector.as_ref().map(|p| &p[i]).or(surf_sector_surface.as_ref());
            if let Some(surf_val) = surf {
                sec.set(SECTOR_SURFACE, surf_val.clone());
            }
            new_sectors.push(PropValue::Struct(sec));
        }
        row.set(VAR_SECTORS, PropValue::Array(new_sectors));
    } else if per_sector.is_some() {
        return Err(RegistryError::InvalidMenuCard(format!(
            "variant '{vname}': sector_surfaces given but the base template row '{}' has no sector to copy",
            v.template_row
        )));
    }
    Ok(())
}

/// Stock `DT_Countries` & `DT_CountryFlags` lookup table built live from the game's `pakchunk1`.
#[derive(Debug, Clone, Default)]
pub(crate) struct CountryCatalog {
    /// lowercase stock `DT_Countries` row name -> canonical stock spelling (e.g. `"finland"` -> `"FinlAnd"`)
    pub(crate) stock_countries: BTreeMap<String, String>,
    /// lowercase stock `DT_CountryFlags` row names
    pub(crate) stock_flags: BTreeSet<String>,
}

const FORBIDDEN_CUSTOM_FLAG_PREFIXES: &[&str] = &[
    "/game/data/uitextures/",
    "/game/data/ui/",
    "/game/ui/stock/",
];

impl CountryCatalog {
    fn from_tables(dt_countries: &LoadedTable, dt_country_flags: &LoadedTable) -> Self {
        let mut stock_countries = BTreeMap::new();
        for (mn, _) in &dt_countries.table.rows {
            if mn.number == 0 {
                if let Ok(name) = dt_countries.pkg.get_name(mn.index) {
                    stock_countries
                        .entry(name.to_ascii_lowercase())
                        .or_insert_with(|| name.to_string());
                }
            }
        }
        let stock_flags = dt_country_flags.row_names_lower();
        Self {
            stock_countries,
            stock_flags,
        }
    }

    pub(crate) fn resolve_stock<'a>(&'a self, stage_id: &str, name: &str) -> Result<&'a str> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Err(RegistryError::InvalidMenuCard(format!(
                "stage '{stage_id}': location.country_row cannot be empty"
            )));
        }
        self.stock_countries
            .get(&trimmed.to_ascii_lowercase())
            .map(String::as_str)
            .ok_or_else(|| {
                RegistryError::InvalidMenuCard(format!(
                    "stage '{stage_id}': location.country_row '{name}' is not a stock DT_Countries row ({} known countries)",
                    self.stock_countries.len()
                ))
            })
    }

    pub(crate) fn validate_custom(&self, stage_id: &str, cc: &CustomCountryCard) -> Result<()> {
        validate_custom_country_fields(cc)
            .map_err(|msg| RegistryError::InvalidMenuCard(format!("stage '{stage_id}': {msg}")))?;

        let lower_row = cc.row_name.trim().to_ascii_lowercase();
        if self.stock_countries.contains_key(&lower_row) {
            return Err(RegistryError::InvalidMenuCard(format!(
                "stage '{stage_id}': location.custom_country.row_name '{}' collides with stock DT_Countries row (use location.country_row instead)",
                cc.row_name
            )));
        }
        if self.stock_flags.contains(&lower_row) {
            return Err(RegistryError::InvalidMenuCard(format!(
                "stage '{stage_id}': location.custom_country.row_name '{}' collides with stock DT_CountryFlags row",
                cc.row_name
            )));
        }
        let pkg_lower = cc.flag.package_path.trim().to_ascii_lowercase();
        if FORBIDDEN_CUSTOM_FLAG_PREFIXES
            .iter()
            .any(|p| pkg_lower.starts_with(p))
        {
            return Err(RegistryError::InvalidMenuCard(format!(
                "stage '{stage_id}': location.custom_country.flag.package_path '{}' references forbidden stock UI texture",
                cc.flag.package_path
            )));
        }
        Ok(())
    }
}

/// Deterministic rally/location group produced by [`group_stages_into_rallies`].
pub(crate) struct ResolvedRallyGroup<'a> {
    pub(crate) canonical_loc_row: String,
    pub(crate) winner: &'a StageMenuInput,
    pub(crate) stages: Vec<&'a StageMenuInput>,
}

/// Pure pairwise stage-grouping predicate (case-folded keys).
/// Legacy `rally_id == "rsmtest"` stages NEVER coalesce through `same_rally_compatible_loc`,
/// isolating pre-0.1.4 `location_id: None` TEST packs from country-scoped `RsmTest<CC>` packs.
pub(crate) fn should_merge_stage_keys(
    row_a: &str,
    row_b: &str,
    loc_id_a: Option<&str>,
    loc_id_b: Option<&str>,
    rally_a: Option<&str>,
    rally_b: Option<&str>,
) -> bool {
    let same_row = row_a == row_b;
    let same_loc_id = loc_id_a.is_some() && loc_id_a == loc_id_b;
    let is_rsmtest = rally_a == Some("rsmtest");
    let same_rally_compatible_loc = !is_rsmtest
        && rally_a.is_some()
        && rally_a == rally_b
        && match (loc_id_a, loc_id_b) {
            (Some(a), Some(b)) => a == b,
            _ => true,
        };
    same_row || same_loc_id || same_rally_compatible_loc
}

/// Group stages sharing a rally/location into deterministic equivalence classes, choosing each
/// group's canonical owner (`winner`) by highest `(build_sort_key, stage_id)` and sorting stages
/// inside each group by `(stage_order, track.row_name, stage_id)`.
pub(crate) fn group_stages_into_rallies<'a>(
    stages: &'a [StageMenuInput],
) -> Vec<ResolvedRallyGroup<'a>> {
    let n = stages.len();
    let mut parent: Vec<usize> = (0..n).collect();
    fn uf_find(parent: &mut [usize], mut x: usize) -> usize {
        while parent[x] != x {
            parent[x] = parent[parent[x]];
            x = parent[x];
        }
        x
    }
    let uf_union = |parent: &mut [usize], a: usize, b: usize| {
        let ra = uf_find(parent, a);
        let rb = uf_find(parent, b);
        if ra != rb {
            parent[rb] = ra;
        }
    };

    let row_keys: Vec<String> = stages
        .iter()
        .map(|s| s.card.location.effective_row_name().to_ascii_lowercase())
        .collect();
    let loc_id_keys: Vec<Option<String>> = stages
        .iter()
        .map(|s| {
            s.card
                .location
                .location_id
                .as_deref()
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .map(str::to_ascii_lowercase)
        })
        .collect();
    let rally_keys: Vec<Option<String>> = stages
        .iter()
        .map(|s| {
            s.rally_id
                .as_deref()
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .map(str::to_ascii_lowercase)
        })
        .collect();

    for i in 0..n {
        for j in (i + 1)..n {
            if should_merge_stage_keys(
                &row_keys[i],
                &row_keys[j],
                loc_id_keys[i].as_deref(),
                loc_id_keys[j].as_deref(),
                rally_keys[i].as_deref(),
                rally_keys[j].as_deref(),
            ) {
                uf_union(&mut parent, i, j);
            }
        }
    }

    let mut raw_groups: BTreeMap<usize, Vec<&StageMenuInput>> = BTreeMap::new();
    for (idx, st) in stages.iter().enumerate() {
        let root = uf_find(&mut parent, idx);
        raw_groups.entry(root).or_default().push(st);
    }

    // Build deterministic sorted rally groups:
    // - Each group's canonical location owner (`winner`) is the stage with highest `(build_sort_key, stage_id)`.
    // - Stages inside each group are ordered by `(stage_order, track.row_name, stage_id)` so SS1, SS2, SS3...
    //   appear in exact rally order across all 11 DataTables and DefaultVariant selects SS1.
    let mut resolved_groups: Vec<ResolvedRallyGroup<'_>> = raw_groups
        .into_values()
        .map(|mut group| {
            let winner = group
                .iter()
                .copied()
                .max_by(|a, b| {
                    (a.build_sort_key, a.stage_id.as_str())
                        .cmp(&(b.build_sort_key, b.stage_id.as_str()))
                })
                .unwrap();
            let canonical_loc_row = winner.card.location.effective_row_name().to_string();
            group.sort_by(|a, b| {
                (
                    a.effective_stage_order().unwrap_or(u32::MAX),
                    a.card.track.row_name.to_ascii_lowercase(),
                    a.card.track.row_name.as_str(),
                    a.stage_id.as_str(),
                )
                    .cmp(&(
                        b.effective_stage_order().unwrap_or(u32::MAX),
                        b.card.track.row_name.to_ascii_lowercase(),
                        b.card.track.row_name.as_str(),
                        b.stage_id.as_str(),
                    ))
            });
            ResolvedRallyGroup {
                canonical_loc_row,
                winner,
                stages: group,
            }
        })
        .collect();

    resolved_groups.sort_by(|a, b| {
        (
            a.canonical_loc_row.to_ascii_lowercase(),
            a.canonical_loc_row.as_str(),
        )
            .cmp(&(
                b.canonical_loc_row.to_ascii_lowercase(),
                b.canonical_loc_row.as_str(),
            ))
    });

    resolved_groups
}

/// Resolve the stage that owns a rally group's country/flag setting:
/// prefer `winner`, falling back to the highest `(build_sort_key, stage_id)` stage in `group`
/// that declares `country_row` or `custom_country` (mirroring `logo_owner` / `bg_owner`).
pub(crate) fn resolve_country_owner<'a>(
    winner: &'a StageMenuInput,
    group: &[&'a StageMenuInput],
) -> Option<&'a StageMenuInput> {
    let has_country = |s: &StageMenuInput| {
        s.card.location.country_row.is_some() || s.card.location.custom_country.is_some()
    };
    if has_country(winner) {
        Some(winner)
    } else {
        group
            .iter()
            .copied()
            .filter(|s| has_country(s))
            .max_by(|a, b| {
                (a.build_sort_key, a.stage_id.as_str())
                    .cmp(&(b.build_sort_key, b.stage_id.as_str()))
            })
    }
}

/// Deduplicate custom countries across distinct rally groups by case-insensitive `row_name`,
/// deterministically choosing the owner with highest `(build_sort_key, stage_id)`.
pub(crate) fn resolve_custom_country_owners<'a>(
    groups: &[ResolvedRallyGroup<'a>],
) -> BTreeMap<String, (&'a StageMenuInput, &'a CustomCountryCard)> {
    let mut custom_owners: BTreeMap<String, (&StageMenuInput, &CustomCountryCard)> =
        BTreeMap::new();
    for grp in groups {
        if let Some(owner) = resolve_country_owner(grp.winner, &grp.stages) {
            if let Some(cc) = owner.card.location.custom_country.as_ref() {
                let key = cc.row_name.trim().to_ascii_lowercase();
                let replace = match custom_owners.get(&key) {
                    None => true,
                    Some(&(prev_owner, _)) => (owner.build_sort_key, owner.stage_id.as_str())
                        > (prev_owner.build_sort_key, prev_owner.stage_id.as_str()),
                };
                if replace {
                    custom_owners.insert(key, (owner, cc));
                }
            }
        }
    }
    custom_owners
}

/// Locate the stock `.utoc` inside `paks_dir` (e.g. `pakchunk1-Windows.utoc`) that holds all 11 stock menu DataTables.
pub fn find_stock_utoc_with_menu_tables(paks_dir: &Path) -> Result<PathBuf> {
    let preferred = paks_dir.join("pakchunk1-Windows.utoc");
    if preferred.exists() {
        if let Ok(reader) = IoStoreReader::open(&preferred) {
            if STOCK_TABLES
                .iter()
                .all(|t| reader.has_chunk(&make_package_chunk_id(t.chunk_id_be)))
            {
                return Ok(preferred);
            }
        }
    }

    if let Ok(rd) = std::fs::read_dir(paks_dir) {
        let mut candidates: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.extension()
                    .and_then(|e| e.to_str())
                    .map(|e| e.eq_ignore_ascii_case("utoc"))
                    .unwrap_or(false)
            })
            .collect();
        candidates.sort();
        for cand in candidates {
            if let Ok(reader) = IoStoreReader::open(&cand) {
                if STOCK_TABLES
                    .iter()
                    .all(|t| reader.has_chunk(&make_package_chunk_id(t.chunk_id_be)))
                {
                    return Ok(cand);
                }
            }
        }
    }

    Err(RegistryError::UnsupportedGameVersion(format!(
        "could not find stock pakchunk containing all {} menu DataTables in {}",
        STOCK_TABLES.len(),
        paks_dir.display()
    )))
}

/// Read the 11 stock DataTables from `stock_utoc`, merge all installed stage `menu_card`s deterministically,
/// and write an uncompressed `zz_rsm_registry_P.{utoc,ucas,pak}` (pure DataTables only, zero UI textures)
/// into `out_dir`.
pub fn rebuild_registry_from_utoc(
    stock_utoc: &Path,
    stages: &[StageMenuInput],
    out_dir: &Path,
    base_name: &str,
) -> Result<(PathBuf, PathBuf, PathBuf)> {
    let (paths, _) =
        rebuild_registry_from_utoc_with_foreign(stock_utoc, stages, &[], out_dir, base_name)?;
    Ok(paths)
}

/// Read the 11 stock DataTables from `stock_utoc`, merge all installed RSM stage `menu_card`s AND
/// any opted-in foreign `.utoc` DataTable rows safely (skipping unparseable foreign tables with
/// clear warnings rather than failing the build), and write `<base_name>.{utoc,ucas,pak}`.
pub fn rebuild_registry_from_utoc_with_foreign(
    stock_utoc: &Path,
    stages: &[StageMenuInput],
    foreign_utocs: &[PathBuf],
    out_dir: &Path,
    base_name: &str,
) -> Result<((PathBuf, PathBuf, PathBuf), ForeignMergeReport)> {
    let reader = IoStoreReader::open(stock_utoc)?;
    let all_imports = reader.read_package_imports()?;

    let load_one = |idx: usize| -> Result<LoadedTable> {
        let spec = &STOCK_TABLES[idx];
        let cid = make_package_chunk_id(spec.chunk_id_be);
        let raw = reader.read_chunk(&cid)?;
        let pkg = ZenDataTablePackage::parse(&raw)?;
        let table = DataTableExport::parse(&pkg.export_data, spec.schema)?;
        let pid = chunk_prefix_to_package_id(spec.chunk_id_be);
        let imported_packages = all_imports.get(&pid).cloned().unwrap_or_default();
        Ok(LoadedTable {
            spec,
            pkg,
            table,
            imported_packages,
        })
    };

    let mut dt_levels = load_one(0)?;
    let mut dt_tracks = load_one(1)?;
    let mut dt_variants = load_one(2)?;
    let mut dt_locations = load_one(3)?;
    let mut dt_textures = load_one(4)?;
    let mut dt_logos = load_one(5)?;
    let mut dt_backgrounds = load_one(6)?;
    let mut dt_calendar = load_one(7)?;
    let mut dt_loading = load_one(8)?;
    let mut dt_countries = load_one(9)?;
    let mut dt_country_flags = load_one(10)?;

    // Snapshot stock row sets before merging RSM rows so foreign diffs only pick up added rows.
    let stock_rows: Vec<BTreeSet<String>> = if foreign_utocs.is_empty() {
        Vec::new()
    } else {
        vec![
            dt_levels.row_names_lower(),
            dt_tracks.row_names_lower(),
            dt_variants.row_names_lower(),
            dt_locations.row_names_lower(),
            dt_textures.row_names_lower(),
            dt_logos.row_names_lower(),
            dt_backgrounds.row_names_lower(),
            dt_calendar.row_names_lower(),
            dt_loading.row_names_lower(),
            dt_countries.row_names_lower(),
            dt_country_flags.row_names_lower(),
        ]
    };

    // Build live stock country catalog before adding any RSM custom countries.
    let country_catalog = CountryCatalog::from_tables(&dt_countries, &dt_country_flags);

    // Pre-validate basic per-stage invariants (including country_row / custom_country on ALL
    // stages, not just group winners, so broken non-winner cards cannot lurk until winner removal).
    for st in stages {
        let card = &st.card;
        if card.format_version != 1 {
            return Err(RegistryError::InvalidMenuCard(format!(
                "unsupported menu_card format_version {}",
                card.format_version
            )));
        }
        if card.location.effective_row_name().is_empty() {
            return Err(RegistryError::InvalidMenuCard(format!(
                "stage '{}' has empty location.row_name / location_id",
                st.stage_id
            )));
        }
        if card.level.row_name != card.track.row_name {
            return Err(RegistryError::InvalidMenuCard(format!(
                "DT_Tracks row_name '{}' must equal DT_Levels row_name '{}'",
                card.track.row_name, card.level.row_name
            )));
        }
        if card.variants.is_empty() {
            return Err(RegistryError::InvalidMenuCard(format!(
                "stage '{}' has zero variants",
                st.stage_id
            )));
        }
        match (&card.location.country_row, &card.location.custom_country) {
            (Some(_), Some(_)) => {
                return Err(RegistryError::InvalidMenuCard(format!(
                    "stage '{}': location.country_row and location.custom_country are mutually exclusive",
                    st.stage_id
                )));
            }
            (Some(cr), None) => {
                country_catalog.resolve_stock(&st.stage_id, cr)?;
            }
            (None, Some(cc)) => {
                country_catalog.validate_custom(&st.stage_id, cc)?;
            }
            (None, None) => {}
        }
    }

    let resolved_groups = group_stages_into_rallies(stages);

    // Pre-pass: deduplicate custom countries across distinct rally groups by case-insensitive
    // row_name, choosing the deterministic owner with highest `(build_sort_key, stage_id)`, and
    // emit their `DT_CountryFlags` + `DT_Countries` rows in deterministic key order.
    let custom_owners = resolve_custom_country_owners(&resolved_groups);
    for (_, (_, cc)) in &custom_owners {
        let canonical_row = cc.row_name.trim();
        let flag_entry = TextureEntry {
            row_name: canonical_row.to_string(),
            template_row: "Wales".to_string(),
            package_path: cc.flag.package_path.trim().to_string(),
            asset_name: cc.flag.asset_name.trim().to_string(),
        };
        dt_country_flags.append_soft_object_row(&flag_entry)?;

        let mut country_row = dt_countries.find_row("Wales")?;
        country_row.set(0, PropValue::Text(FTextValue::plain(cc.name.trim())));
        let icon_ref = dt_countries.db_ref("CountryFlags", canonical_row);
        country_row.set(1, icon_ref);
        country_row.set(
            2,
            if cc.available_to_player {
                PropValue::Bool(true)
            } else {
                PropValue::Zero
            },
        );
        dt_countries.push_row(canonical_row, country_row)?;
    }

    // Populate per-stage entries into DT_Levels, DT_TracksTextures, DT_Tracks, DT_TracksVariants, DT_LoadingScreen
    // in exact deterministic group + stage_order sequence.
    let mut seen_tex_rows: BTreeSet<String> = BTreeSet::new();
    // WeatherConfig rows and SurfaceTypes rows the stock variants use (taken before any RSM row is added).
    let variant_catalog = VariantCatalog::from_table(&dt_variants);

    for grp in &resolved_groups {
        for &st in &grp.stages {
            let card = &st.card;
            let stage_surface = resolve_stage_surface(card);

            // 1. DT_Levels
            {
                let mut row = dt_levels.find_row(&card.level.template_row)?;
                let pkg_idx = dt_levels.pkg.intern_name(&card.level.package_path);
                let asset_idx = dt_levels.pkg.intern_name(&card.level.asset_name);
                row.set(
                    0,
                    PropValue::SoftObjectPath {
                        package_name: MappedName::simple(pkg_idx),
                        asset_name: MappedName::simple(asset_idx),
                        sub_path: String::new(),
                    },
                );
                dt_levels.push_row(&card.level.row_name, row)?;
            }

            // 2. DT_TracksTextures
            for tex in &card.tracks_textures {
                if seen_tex_rows.insert(tex.row_name.to_ascii_lowercase()) {
                    dt_textures.append_soft_object_row(tex)?;
                }
            }

            // 3. DT_Tracks (explicitly sets RaceEventTypes = FreePractice + Rally + TimeAttack
            //    and binds Location to the group's single canonical DT_TracksLocations row)
            {
                let mut row = dt_tracks.find_row(&card.track.template_row)?;
                row.set(0, PropValue::Text(FTextValue::plain(&card.track.name)));
                if let Some(m) = &card.track.map_texture_row {
                    let r = dt_tracks.db_ref("TracksTextures", m);
                    row.set(1, r);
                }
                if let Some(img) = &card.track.track_image_row {
                    let r = dt_tracks.db_ref("TracksTextures", img);
                    row.set(2, r);
                }
                if let Some(limg) = &card.track.lobby_track_image_row {
                    let r = dt_tracks.db_ref("TracksTextures", limg);
                    row.set(3, r);
                }
                let asset_ref = dt_tracks.db_ref("Levels", &card.level.row_name);
                row.set(4, asset_ref);
                let loc_ref = dt_tracks.db_ref("TracksLocations", &grp.canonical_loc_row);
                row.set(5, loc_ref);

                let mut var_refs = Vec::with_capacity(card.variants.len());
                for v in &card.variants {
                    var_refs.push(dt_tracks.db_ref("TracksVariants", &v.row_name));
                }
                row.set(
                    6,
                    PropValue::Set {
                        num_remove: 0,
                        elements: var_refs,
                    },
                );

                // Field 7: RaceEventTypes — explicitly enable FreePractice, Rally, and TimeAttack.
                let event_types = vec![
                    dt_tracks.db_ref("RaceEventTypes", "FreePractice"),
                    dt_tracks.db_ref("RaceEventTypes", "Rally"),
                    dt_tracks.db_ref("RaceEventTypes", "TimeAttack"),
                ];
                row.set(
                    7,
                    PropValue::Set {
                        num_remove: 0,
                        elements: event_types,
                    },
                );

                dt_tracks.push_row(&card.track.row_name, row)?;
            }

            // 4. DT_TracksVariants
            for v in &card.variants {
                let mut row = dt_variants.find_row(&v.template_row)?;
                let surf_tmpl_name = resolve_variant_surface_template(card, v)?;
                let surf_tmpl = dt_variants.find_row(surf_tmpl_name)?;

                row.set(0, PropValue::Text(FTextValue::plain(&v.name)));
                row.set(1, PropValue::Text(FTextValue::plain(&v.stage_name)));
                let track_ref = dt_variants.db_ref("Tracks", &card.track.row_name);
                row.set(2, track_ref);

                row.set(6, PropValue::F32(v.length_km));
                row.set(7, PropValue::Vector2D(v.elevation_min_m, v.elevation_max_m));
                row.set(
                    8,
                    PropValue::Optional(Some(Box::new(PropValue::F32(v.elevation_start_m)))),
                );
                row.set(9, PropValue::F32(v.average_road_width_m));

                let lat_i64 = (v.start_lat * 360_000.0).round() as i64;
                let lon_i64 = (v.start_lon * 360_000.0).round() as i64;
                row.set(
                    10,
                    PropValue::Struct(UnversionedStruct {
                        fields: vec![(0, PropValue::I64(lat_i64)), (1, PropValue::I64(lon_i64))],
                    }),
                );

                if let Some(rname) = &v.variant_image_row {
                    let r = dt_variants.db_ref("TracksTextures", rname);
                    row.set(11, r);
                }
                if let Some(rname) = &v.lobby_variant_image_row {
                    let r = dt_variants.db_ref("TracksTextures", rname);
                    row.set(12, r);
                }
                if let Some(rname) = &v.map_small_row {
                    let r = dt_variants.db_ref("TracksTextures", rname);
                    row.set(13, r);
                }
                if let Some(rname) = &v.elevation_map_row {
                    let r = dt_variants.db_ref("TracksTextures", rname);
                    row.set(14, r);
                }

                // SurfaceTypes (3), CarSetupDefaultSurfaceType (4), TireCompounds (5), Sectors (18)
                // and WeatherConfig (20): from the surface template row, or from the card's optional
                // `weather_config_row` / `surface_shares` / `sector_surfaces`.
                apply_variant_surface_and_weather(&mut row, &surf_tmpl, v, &variant_catalog)?;

                dt_variants.push_row(&v.row_name, row)?;
            }

            // 5. DT_LoadingScreen (references stage's own UI texture or surface-matched stock fallback; never packs UI textures)
            {
                let tmpl_name = card
                    .loading_screen
                    .as_ref()
                    .filter(|ls| !ls.template_row.trim().is_empty())
                    .map(|ls| ls.template_row.as_str())
                    .unwrap_or_else(|| stage_surface.default_loading_screen_template_row());
                let mut ls_row = dt_loading
                    .find_row(tmpl_name)
                    .or_else(|_| dt_loading.find_row("Default"))?;

                let map_name_idx = dt_loading.pkg.intern_name(&card.track.row_name);
                ls_row.set(0, PropValue::Name(MappedName::simple(map_name_idx)));

                let tex_override: Option<(&str, &str)> = if let Some(ls) = &card.loading_screen {
                    Some((ls.package_path.as_str(), ls.asset_name.as_str()))
                } else if let Some(track_img_row) = &card.track.track_image_row {
                    card.tracks_textures
                        .iter()
                        .find(|t| t.row_name.eq_ignore_ascii_case(track_img_row))
                        .map(|t| (t.package_path.as_str(), t.asset_name.as_str()))
                } else {
                    card.location
                        .background
                        .as_ref()
                        .map(|bg| (bg.package_path.as_str(), bg.asset_name.as_str()))
                };

                if let Some((pkg_path, asset_name)) = tex_override {
                    let pkg_idx = dt_loading.pkg.intern_name(pkg_path);
                    let asset_idx = dt_loading.pkg.intern_name(asset_name);
                    ls_row.set(
                        1,
                        PropValue::SoftObjectPath {
                            package_name: MappedName::simple(pkg_idx),
                            asset_name: MappedName::simple(asset_idx),
                            sub_path: String::new(),
                        },
                    );
                }

                dt_loading.push_row(&card.track.row_name, ls_row)?;
            }
        }
    }

    // 6. DT_TracksLocations + DT_TracksLocationsLogos + DT_TracksLocationsBackgrounds + DT_RallyWeekendCalendarPreset
    // Deterministic shared rally owner: stage with highest (build_sort_key, stage_id).
    for grp in resolved_groups {
        let loc_row_name = grp.canonical_loc_row;
        let winner = grp.winner;
        let group = grp.stages;

        let loc_surface = resolve_stage_surface(&winner.card);
        let loc_tmpl_name = resolve_location_template(&winner.card, loc_surface);

        let mut loc_row = dt_locations.find_row(loc_tmpl_name)?;
        // If an explicit surface preset was requested, ensure SurfaceTypesData (field 9) matches it.
        if winner.card.location.surface.is_some() || winner.card.surface.is_some() {
            let surface_loc_tmpl = loc_surface.default_location_template_row();
            if !surface_loc_tmpl.eq_ignore_ascii_case(loc_tmpl_name) {
                let surf_loc = dt_locations.find_row(surface_loc_tmpl)?;
                if let Some(val) = surf_loc.get(9) {
                    loc_row.set(9, val.clone());
                }
            }
        }

        loc_row.set(
            0,
            PropValue::Text(FTextValue::plain(&winner.card.location.name)),
        );
        loc_row.set(
            1,
            PropValue::Text(FTextValue::plain(&winner.card.location.history_and_trivia)),
        );

        // Shared rally logo (prefer winner's logo; fallback to highest-build stage in group that has one)
        let logo_owner = if winner.card.location.logo.is_some() {
            Some(winner)
        } else {
            group
                .iter()
                .copied()
                .filter(|s| s.card.location.logo.is_some())
                .max_by(|a, b| {
                    (a.build_sort_key, a.stage_id.as_str())
                        .cmp(&(b.build_sort_key, b.stage_id.as_str()))
                })
        };
        if let Some(owner) = logo_owner {
            if let Some(logo) = &owner.card.location.logo {
                let mut logo_entry = logo.clone();
                logo_entry.row_name = loc_row_name.clone();
                dt_logos.append_soft_object_row(&logo_entry)?;
                let r = dt_locations.db_ref("TracksLocationsLogos", &loc_row_name);
                loc_row.set(2, r);
            }
        }

        // Shared rally background
        let bg_owner = if winner.card.location.background.is_some() {
            Some(winner)
        } else {
            group
                .iter()
                .copied()
                .filter(|s| s.card.location.background.is_some())
                .max_by(|a, b| {
                    (a.build_sort_key, a.stage_id.as_str())
                        .cmp(&(b.build_sort_key, b.stage_id.as_str()))
                })
        };
        if let Some(owner) = bg_owner {
            if let Some(bg) = &owner.card.location.background {
                let mut bg_entry = bg.clone();
                bg_entry.row_name = loc_row_name.clone();
                dt_backgrounds.append_soft_object_row(&bg_entry)?;
                let r = dt_locations.db_ref("TracksLocationsBackgrounds", &loc_row_name);
                loc_row.set(3, r);
            }
        }

        // Shared rally country / flag (field 4: Country -> Countries::<row>)
        if let Some(country_owner) = resolve_country_owner(winner, &group) {
            if let Some(cr) = country_owner.card.location.country_row.as_deref() {
                let canonical = country_catalog.resolve_stock(&country_owner.stage_id, cr)?;
                let country_ref = dt_locations.db_ref("Countries", canonical);
                loc_row.set(4, country_ref);
            } else if let Some(cc) = country_owner.card.location.custom_country.as_ref() {
                let key = cc.row_name.trim().to_ascii_lowercase();
                let canonical = custom_owners
                    .get(&key)
                    .map(|(_, winning_cc)| winning_cc.row_name.trim())
                    .unwrap_or_else(|| cc.row_name.trim());
                let country_ref = dt_locations.db_ref("Countries", canonical);
                loc_row.set(4, country_ref);
            }
        }

        // All tracks and variants in this rally in deterministic sorted order
        let mut track_refs = Vec::with_capacity(group.len());
        let mut loc_variants: Vec<String> = Vec::new();
        for st in &group {
            track_refs.push(dt_locations.db_ref("Tracks", &st.card.track.row_name));
            for v in &st.card.variants {
                loc_variants.push(v.row_name.clone());
            }
        }
        loc_row.set(
            6,
            PropValue::Set {
                num_remove: 0,
                elements: track_refs,
            },
        );

        let default_variant_row = &loc_variants[0];
        let def_var_ref = dt_locations.db_ref("TracksVariants", default_variant_row);
        loc_row.set(7, def_var_ref);

        dt_locations.push_row(&loc_row_name, loc_row)?;

        // 7. DT_RallyWeekendCalendarPreset: auto-generate <LocRow>Weekend{Short,Medium,Long}
        // cloned from a surface-matched stock template (WalesWeekend*/GreeceWeekend* for gravel,
        // AlsaceWeekend* for tarmac, SwedenWeekend* for snow) referencing ONLY this location's variants.
        let cal_prefix = if loc_surface == SurfacePreset::Gravel
            && loc_tmpl_name.eq_ignore_ascii_case("Greece")
        {
            "Greece"
        } else {
            loc_surface.weekend_calendar_prefix()
        };

        for (suffix, day_label) in [("Short", "1-Day"), ("Medium", "2-Day"), ("Long", "3-Day")] {
            let tmpl_row_name = format!("{cal_prefix}Weekend{suffix}");
            let mut cal_row = dt_calendar.find_row(&tmpl_row_name)?;

            cal_row.set(
                0,
                PropValue::Text(FTextValue::plain(&format!(
                    "{} ({day_label})",
                    winner.card.location.name
                ))),
            );
            let loc_ref = dt_calendar.db_ref("TracksLocations", &loc_row_name);
            cal_row.set(1, loc_ref);

            if let Some(PropValue::Array(days)) = cal_row.get_mut(2) {
                let mut slot_idx = 0usize;
                for day_val in days.iter_mut() {
                    if let PropValue::Struct(day_struct) = day_val {
                        if let Some(PropValue::Array(entries)) = day_struct.get_mut(1) {
                            for entry_val in entries.iter_mut() {
                                if let PropValue::Struct(entry_struct) = entry_val {
                                    let var_name = &loc_variants[slot_idx % loc_variants.len()];
                                    let track_ref = dt_calendar.db_ref("TracksVariants", var_name);
                                    entry_struct.set(1, track_ref);
                                    slot_idx += 1;
                                }
                            }
                        }
                    }
                }
            }

            cal_row.set(
                3,
                PropValue::Text(FTextValue::plain(&winner.card.location.history_and_trivia)),
            );

            let cal_row_name = format!("{loc_row_name}Weekend{suffix}");
            dt_calendar.push_row(&cal_row_name, cal_row)?;
        }
    }

    let mut tables = vec![
        dt_levels,
        dt_tracks,
        dt_variants,
        dt_locations,
        dt_textures,
        dt_logos,
        dt_backgrounds,
        dt_calendar,
        dt_loading,
        dt_countries,
        dt_country_flags,
    ];

    let mut foreign_report = ForeignMergeReport::default();
    if !foreign_utocs.is_empty() {
        let mut sorted_foreign: Vec<&PathBuf> = foreign_utocs.iter().collect();
        sorted_foreign.sort();
        for f_utoc in sorted_foreign {
            merge_foreign_utoc_into_tables(f_utoc, &stock_rows, &mut tables, &mut foreign_report);
        }
    }

    let packages: Vec<PackageToPack> = tables
        .into_iter()
        .map(LoadedTable::into_pack)
        .collect::<Result<Vec<_>>>()?;
    let written = write_uncompressed_registry_container(out_dir, base_name, &packages)?;
    Ok((written, foreign_report))
}

/// Convenience entry point: find stock `pakchunk1-Windows.utoc` in `paks_dir` and rebuild `zz_rsm_registry_P`.
pub fn rebuild_registry(
    paks_dir: &Path,
    stages: &[StageMenuInput],
    out_dir: &Path,
) -> Result<(PathBuf, PathBuf, PathBuf)> {
    let stock_utoc = find_stock_utoc_with_menu_tables(paks_dir)?;
    rebuild_registry_from_utoc(&stock_utoc, stages, out_dir, "zz_rsm_registry_P")
}

/// Convenience entry point supporting opted-in foreign `.utoc` merging and custom registry base name
/// (e.g. `"zz_rsm_registry_P"` normally, or `"zz_rsm_registry_3_P"` when co-merging with `_2_P` registries).
pub fn rebuild_registry_with_foreign(
    paks_dir: &Path,
    stages: &[StageMenuInput],
    foreign_utocs: &[PathBuf],
    out_dir: &Path,
    base_name: &str,
) -> Result<((PathBuf, PathBuf, PathBuf), ForeignMergeReport)> {
    let stock_utoc = find_stock_utoc_with_menu_tables(paks_dir)?;
    rebuild_registry_from_utoc_with_foreign(&stock_utoc, stages, foreign_utocs, out_dir, base_name)
}

#[cfg(test)]
mod surface_weather_tests {
    //! Small fixture rows (no game files): the surface / weather step of one DT_TracksVariants row.
    use super::*;

    // fixture name indices
    const SURF: u32 = 1;
    const TARMAC: u32 = 2;
    const GRAVEL: u32 = 3;
    const WTC: u32 = 4;
    const WALES: u32 = 5;
    const ALSACE: u32 = 6;
    const TCS: u32 = 7;
    const GRAVEL_ONLY: u32 = 8;
    const TARMAC_SNOW: u32 = 9;
    const DEG: u32 = 10;
    const MEDIUM: u32 = 11;

    fn db(t: u32, r: u32) -> PropValue {
        PropValue::Struct(UnversionedStruct::db_ref(t, r))
    }

    fn sector(km: f32, surf: u32) -> PropValue {
        PropValue::Struct(UnversionedStruct {
            fields: vec![(0, PropValue::F32(km)), (1, db(SURF, surf)), (2, db(DEG, MEDIUM))],
        })
    }

    fn variant_row(surf: u32, tyres: u32, weather: u32) -> UnversionedStruct {
        UnversionedStruct {
            fields: vec![
                (3, PropValue::Map { num_remove: 0, entries: vec![(db(SURF, surf), PropValue::F32(100.0))] }),
                (4, db(SURF, surf)),
                (5, db(TCS, tyres)),
                (18, PropValue::Array(vec![sector(2.0, surf), sector(3.0, surf)])),
                (20, db(WTC, weather)),
            ],
        }
    }

    fn host_gravel() -> UnversionedStruct {
        variant_row(GRAVEL, GRAVEL_ONLY, WALES)
    }

    fn tmpl_tarmac() -> UnversionedStruct {
        variant_row(TARMAC, TARMAC_SNOW, ALSACE)
    }

    fn catalog() -> VariantCatalog {
        let mut c = VariantCatalog::default();
        c.weather.insert("wales".into(), ("Wales".into(), db(WTC, WALES)));
        c.weather.insert("alsace".into(), ("Alsace".into(), db(WTC, ALSACE)));
        c.surfaces.insert("tarmac".into(), ("Tarmac".into(), db(SURF, TARMAC)));
        c.surfaces.insert("gravel".into(), ("Gravel".into(), db(SURF, GRAVEL)));
        c
    }

    fn card_variant() -> VariantCard {
        serde_json::from_str(
            r#"{"row_name":"RsmTestFullForward","template_row":"WelesS4HafrenSouthFullForward",
                "surface_template_row":"AlsaceS2MunsterFullForward","name":"T","stage_name":"T",
                "length_km":5.2,"average_road_width_m":4.7,"elevation_min_m":1,"elevation_max_m":2,
                "elevation_start_m":1,"start_lat":0,"start_lon":0,"sectors_km":[1.7,1.7,1.8]}"#,
        )
        .unwrap()
    }

    fn sector_surfaces(row: &UnversionedStruct) -> Vec<PropValue> {
        match row.get(18) {
            Some(PropValue::Array(s)) => s
                .iter()
                .map(|x| match x {
                    PropValue::Struct(st) => st.get(1).unwrap().clone(),
                    _ => panic!(),
                })
                .collect(),
            _ => panic!("no sectors"),
        }
    }

    fn run(v: &VariantCard) -> Result<UnversionedStruct> {
        let mut row = host_gravel();
        apply_variant_surface_and_weather(&mut row, &tmpl_tarmac(), v, &catalog())?;
        Ok(row)
    }

    fn err_text(v: &VariantCard) -> String {
        run(v).expect_err("planted fault must be refused").to_string()
    }

    #[test]
    fn old_card_takes_surface_and_weather_from_the_surface_template() {
        let v = card_variant();
        assert!(v.weather_config_row.is_none() && v.surface_shares.is_none() && v.sector_surfaces.is_none());
        let row = run(&v).unwrap();
        let t = tmpl_tarmac();
        for idx in [3, 4, 5, 20] {
            assert_eq!(row.get(idx), t.get(idx), "field {idx} must follow the surface template");
        }
        assert_eq!(row.get(20), Some(&db(WTC, ALSACE)), "WeatherConfig is no longer the host's Wales");
        assert_eq!(sector_surfaces(&row), vec![db(SURF, TARMAC); 3]);
        // sector lengths come from the card
        if let Some(PropValue::Array(s)) = row.get(18) {
            let km: Vec<_> = s.iter().map(|x| match x { PropValue::Struct(st) => st.get(0).cloned(), _ => None }).collect();
            assert_eq!(km, vec![Some(PropValue::F32(1.7)), Some(PropValue::F32(1.7)), Some(PropValue::F32(1.8))]);
        }
    }

    #[test]
    fn card_weather_config_row_wins_case_insensitive() {
        let mut v = card_variant();
        v.weather_config_row = Some("wALES".into());
        assert_eq!(run(&v).unwrap().get(20), Some(&db(WTC, WALES)));
    }

    #[test]
    fn unknown_or_blank_weather_row_is_an_error_naming_it() {
        let mut v = card_variant();
        v.weather_config_row = Some("Provence".into());
        let e = err_text(&v);
        assert!(e.contains("weather_config_row 'Provence'") && e.contains("Alsace, Wales"), "{e}");
        v.weather_config_row = Some("  ".into());
        assert!(err_text(&v).contains("weather_config_row"));
    }

    #[test]
    fn mixed_stage_shares_and_sector_surfaces_are_written() {
        let mut v = card_variant();
        v.surface_shares = Some([("gravel".to_string(), 0.2f32), ("Tarmac".to_string(), 0.8)].into_iter().collect());
        v.sector_surfaces = Some(vec!["Tarmac".into(), "gravel".into(), "TARMAC".into()]);
        let row = run(&v).unwrap();
        match row.get(3) {
            Some(PropValue::Map { entries, .. }) => {
                assert_eq!(entries.len(), 2);
                assert_eq!(entries[0].0, db(SURF, TARMAC), "main surface first");
                assert!(matches!(entries[0].1, PropValue::F32(f) if (f - 80.0).abs() < 1e-3));
                assert_eq!(entries[1].0, db(SURF, GRAVEL));
                assert!(matches!(entries[1].1, PropValue::F32(f) if (f - 20.0).abs() < 1e-3));
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(sector_surfaces(&row), vec![db(SURF, TARMAC), db(SURF, GRAVEL), db(SURF, TARMAC)]);
        // setup and tyres stay the surface template's (tarmac)
        assert_eq!(row.get(4), Some(&db(SURF, TARMAC)));
        assert_eq!(row.get(5), Some(&db(TCS, TARMAC_SNOW)));
    }

    #[test]
    fn planted_bad_mixed_fields_are_refused() {
        let mut v = card_variant();
        v.surface_shares = Some([("Mud".to_string(), 1.0f32)].into_iter().collect());
        assert!(err_text(&v).contains("'Mud'"));

        v.surface_shares = Some([("Tarmac".to_string(), 0.7f32), ("Gravel".to_string(), 0.2)].into_iter().collect());
        assert!(err_text(&v).contains("sum to"));

        v.surface_shares = Some([("Tarmac".to_string(), 0.3f32), ("Gravel".to_string(), 0.7)].into_iter().collect());
        assert!(err_text(&v).contains("main surface"), "gravel-main share on a tarmac template");

        v.surface_shares = Some(Default::default());
        assert!(err_text(&v).contains("empty"));

        let mut v = card_variant();
        v.sector_surfaces = Some(vec!["Tarmac".into(), "Tarmac".into()]);
        assert!(err_text(&v).contains("has 2 entries but sectors_km has 3"));

        v.sector_surfaces = Some(vec!["Tarmac".into(), "Gravel".into(), "Tarmac".into()]);
        assert!(err_text(&v).contains("does not give it a share"), "gravel sector with no share");

        v.sector_surfaces = Some(vec!["Tarmac".into(), "Ice".into(), "Tarmac".into()]);
        assert!(err_text(&v).contains("'Ice'"));
    }

    #[test]
    fn card_json_old_new_and_unknown_fields() {
        // old card: new fields absent, nothing serialized for them
        let v = card_variant();
        let s = serde_json::to_string(&v).unwrap();
        assert!(!s.contains("weather_config_row") && !s.contains("surface_shares") && !s.contains("sector_surfaces"));
        // new card round trip
        let mut v2 = v.clone();
        v2.weather_config_row = Some("Alsace".into());
        v2.surface_shares = Some([("Tarmac".to_string(), 1.0f32)].into_iter().collect());
        v2.sector_surfaces = Some(vec!["Tarmac".into(); 3]);
        let back: VariantCard = serde_json::from_str(&serde_json::to_string(&v2).unwrap()).unwrap();
        assert_eq!(back, v2);
        // a field this version does not know is ignored (forward compatibility, spec section 9)
        let mut val = serde_json::to_value(&v2).unwrap();
        val["some_future_field"] = serde_json::json!({"x": 1});
        let _: VariantCard = serde_json::from_value(val).unwrap();
    }
}

#[cfg(test)]
mod flag_proptests {
    use super::*;
    use crate::menu_card::{FlagTextureCard, LevelCard, LocationCard, StageChannel, TrackCard};
    use proptest::prelude::*;

    fn make_stage(
        stage_id: &str,
        rally_id: Option<&str>,
        loc_row: &str,
        loc_id: Option<&str>,
        build_counter: u64,
        stage_order: Option<u32>,
        country_row: Option<&str>,
        custom_country: Option<CustomCountryCard>,
    ) -> StageMenuInput {
        StageMenuInput {
            stage_id: stage_id.to_string(),
            rally_id: rally_id.map(str::to_string),
            stage_order,
            build_sort_key: (build_counter, 2026, 12, 19, 12, 0),
            card: MenuCard {
                format_version: 1,
                channel: StageChannel::Release,
                menu_art_approved: None,
                menu_art_approved_by: None,
                menu_art_approved_at_utc: None,
                surface: Some(SurfacePreset::Tarmac),
                stage_order,
                level: LevelCard {
                    row_name: format!("Lvl_{stage_id}"),
                    template_row: "WelesS4HafrenSouth".to_string(),
                    package_path: format!("/Game/RSM/r/{stage_id}/Lvl_{stage_id}"),
                    asset_name: format!("Lvl_{stage_id}"),
                },
                location: LocationCard {
                    row_name: loc_row.to_string(),
                    location_id: loc_id.map(str::to_string),
                    template_row: "Alsace".to_string(),
                    surface: None,
                    name: loc_row.to_string(),
                    history_and_trivia: "Prop test".to_string(),
                    logo: None,
                    background: None,
                    country_row: country_row.map(str::to_string),
                    custom_country,
                },
                track: TrackCard {
                    row_name: format!("Lvl_{stage_id}"),
                    template_row: "WalesS4HafrenSouth".to_string(),
                    name: stage_id.to_string(),
                    map_texture_row: None,
                    track_image_row: None,
                    lobby_track_image_row: None,
                },
                variants: vec![VariantCard {
                    row_name: format!("Var_{stage_id}"),
                    template_row: "WelesS4HafrenSouthFullForward".to_string(),
                    surface_template_row: "AlsaceS2MunsterFullForward".to_string(),
                    surface: None,
                    name: "SS1".to_string(),
                    stage_name: stage_id.to_string(),
                    length_km: 5.0,
                    average_road_width_m: 4.5,
                    elevation_min_m: 100.0,
                    elevation_max_m: 200.0,
                    elevation_start_m: 150.0,
                    start_lat: 44.0,
                    start_lon: 2.0,
                    sectors_km: vec![2.5, 2.5],
                    variant_image_row: None,
                    lobby_variant_image_row: None,
                    map_small_row: None,
                    elevation_map_row: None,
                    weather_config_row: None,
                    surface_shares: None,
                    sector_surfaces: None,
                }],
                tracks_textures: vec![],
                loading_screen: None,
                terrain_accuracy: None,
            },
        }
    }

    fn group_signature(groups: &[ResolvedRallyGroup<'_>]) -> Vec<(String, String, Vec<String>)> {
        groups
            .iter()
            .map(|g| {
                (
                    g.canonical_loc_row.clone(),
                    g.winner.stage_id.clone(),
                    g.stages.iter().map(|s| s.stage_id.clone()).collect(),
                )
            })
            .collect()
    }

    proptest! {
        #[test]
        fn grouping_and_custom_owners_are_permutation_invariant(
            builds in prop::collection::vec(1u64..100, 6..=6),
            perm_seed in any::<u64>(),
        ) {
            let custom_a = CustomCountryCard {
                row_name: "RsmCorsica".to_string(),
                name: "Corsica A".to_string(),
                flag: FlagTextureCard {
                    package_path: "/Game/RSM/corsica/s0/UI/T_Flag_RsmCorsica".to_string(),
                    asset_name: "T_Flag_RsmCorsica".to_string(),
                },
                available_to_player: false,
            };
            let custom_b = CustomCountryCard {
                row_name: "rsmcorsica".to_string(),
                name: "Corsica B".to_string(),
                flag: FlagTextureCard {
                    package_path: "/Game/RSM/other/s5/UI/T_Flag_RsmCorsica".to_string(),
                    asset_name: "T_Flag_RsmCorsica".to_string(),
                },
                available_to_player: true,
            };
            let base = vec![
                make_stage("s0", Some("corsica"), "RsmCorsicaLoc", Some("corsica_loc"), builds[0], Some(1), None, Some(custom_a)),
                make_stage("s1", Some("corsica"), "RsmCorsicaLoc", None, builds[1], Some(2), None, None),
                make_stage("s2_legacy", Some("rsmtest"), "RsmTest", None, builds[2], None, None, None),
                make_stage("s3_fr", Some("rsmtest"), "RsmTestFR", Some("RsmTestFR"), builds[3], None, Some("France"), None),
                make_stage("s4_jp", Some("rsmtest"), "RsmTestJP", Some("RsmTestJP"), builds[4], None, Some("Japan"), None),
                make_stage("s5_other", Some("other"), "OtherLoc", Some("other_loc"), builds[5], Some(1), None, Some(custom_b)),
            ];

            // Deterministic Fisher-Yates shuffle from perm_seed
            let mut permuted = base.clone();
            let mut state = perm_seed ^ 0x9e37_79b9_7f4a_7c15;
            for i in (1..permuted.len()).rev() {
                state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
                let j = (state as usize) % (i + 1);
                permuted.swap(i, j);
            }

            let g_base = group_stages_into_rallies(&base);
            let g_perm = group_stages_into_rallies(&permuted);
            prop_assert_eq!(group_signature(&g_base), group_signature(&g_perm));

            // Legacy rsmtest MUST stay isolated from RsmTestFR and RsmTestJP (3 separate TEST groups + 2 other rallies = 5 groups)
            prop_assert_eq!(g_base.len(), 5);
            for grp in &g_base {
                let ids: Vec<&str> = grp.stages.iter().map(|s| s.stage_id.as_str()).collect();
                if ids.contains(&"s2_legacy") {
                    prop_assert_eq!(ids.as_slice(), &["s2_legacy"]);
                }
                if ids.contains(&"s3_fr") {
                    prop_assert_eq!(ids.as_slice(), &["s3_fr"]);
                }
                if ids.contains(&"s4_jp") {
                    prop_assert_eq!(ids.as_slice(), &["s4_jp"]);
                }
            }

            // Custom owners deduplication must be permutation-invariant and pick highest (build_sort_key, stage_id)
            let o_base = resolve_custom_country_owners(&g_base);
            let o_perm = resolve_custom_country_owners(&g_perm);
            prop_assert_eq!(o_base.len(), 1);
            prop_assert_eq!(o_base["rsmcorsica"].0.stage_id.as_str(), o_perm["rsmcorsica"].0.stage_id.as_str());
            prop_assert_eq!(o_base["rsmcorsica"].1.row_name.as_str(), o_perm["rsmcorsica"].1.row_name.as_str());
            // Regardless of builds[0] vs builds[1], corsica group's country_owner is s0 (fallback from s1 if s1 wins!)
            let expected_owner = if (builds[0], "s0") > (builds[5], "s5_other") { "s0" } else { "s5_other" };
            prop_assert_eq!(o_base["rsmcorsica"].0.stage_id.as_str(), expected_owner);
        }

        #[test]
        fn country_catalog_resolves_all_case_variants_deterministically(
            case_mask in any::<u32>(),
            idx in 0usize..15,
        ) {
            const QUIRKS: &[&str] = &[
                "FinlAnd",
                "IcelAnd",
                "IrelAnd",
                "PolAnd",
                "ThailAnd",
                "Burkinafaso",
                "Costarica",
                "Elsalvador",
                "Sanmarino",
                "SaotomeAndPrincipe",
                "Srilanka",
                "UnitedArabemirates",
                "Vaticancity",
                "SaintVincentAndThegrenadines",
                "CoteDivoire",
            ];
            let mut cat = CountryCatalog::default();
            for &name in QUIRKS {
                cat.stock_countries
                    .insert(name.to_ascii_lowercase(), name.to_string());
                cat.stock_flags.insert(name.to_ascii_lowercase());
            }
            let target = QUIRKS[idx];
            let flipped: String = target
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
            let resolved = cat.resolve_stock("st", &flipped).unwrap();
            prop_assert_eq!(resolved, target);
        }
    }
}

#[cfg(kani)]
mod kani_proofs {
    fn should_merge_compact(
        row_a: u8,
        row_b: u8,
        loc_a: Option<u8>,
        loc_b: Option<u8>,
        is_rsmtest_a: bool,
        rally_a: Option<u8>,
        rally_b: Option<u8>,
    ) -> bool {
        let same_row = row_a == row_b;
        let same_loc_id = loc_a.is_some() && loc_a == loc_b;
        let same_rally_compatible_loc = !is_rsmtest_a
            && rally_a.is_some()
            && rally_a == rally_b
            && match (loc_a, loc_b) {
                (Some(a), Some(b)) => a == b,
                _ => true,
            };
        same_row || same_loc_id || same_rally_compatible_loc
    }

    #[kani::proof]
    #[kani::unwind(6)]
    fn proof_rsmtest_isolation_n4() {
        // Stage 0: legacy rsmtest (row=0, loc=None, rally=Some(0) [rsmtest])
        // Stages 1..4: country-scoped RsmTest<CC> (row in 1..=3, loc=Some(row), rally=Some(0) [rsmtest])
        let r1: u8 = kani::any();
        let r2: u8 = kani::any();
        let r3: u8 = kani::any();
        kani::assume(r1 >= 1 && r1 <= 3);
        kani::assume(r2 >= 1 && r2 <= 3);
        kani::assume(r3 >= 1 && r3 <= 3);

        let rows = [0u8, r1, r2, r3];
        let locs = [None, Some(r1), Some(r2), Some(r3)];
        let rallies = [Some(0u8); 4];

        let mut parent = [0usize, 1, 2, 3];
        for i in 0..4 {
            for j in (i + 1)..4 {
                if should_merge_compact(
                    rows[i],
                    rows[j],
                    locs[i],
                    locs[j],
                    true,
                    rallies[i],
                    rallies[j],
                ) {
                    let mut ra = i;
                    while parent[ra] != ra {
                        ra = parent[ra];
                    }
                    let mut rb = j;
                    while parent[rb] != rb {
                        rb = parent[rb];
                    }
                    if ra != rb {
                        parent[rb] = ra;
                    }
                }
            }
        }
        let mut root0 = 0usize;
        while parent[root0] != root0 {
            root0 = parent[root0];
        }
        for k in 1..4 {
            let mut rk = k;
            while parent[rk] != rk {
                rk = parent[rk];
            }
            assert!(
                rk != root0,
                "legacy rsmtest stage 0 must never merge with country-scoped RsmTest<CC>"
            );
        }
    }
}

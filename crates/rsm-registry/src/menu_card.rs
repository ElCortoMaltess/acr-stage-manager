//! `menu_card.json` data model aligned with `STAGE_PACK_SPEC.md` §5.

use serde::{Deserialize, Serialize};

/// First-class stage/rally surface preset for stock template selection (`tarmac`, `gravel`, `snow`).
#[derive(Debug, Clone, Copy, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SurfacePreset {
    Tarmac,
    Gravel,
    Snow,
}

impl SurfacePreset {
    /// Default stock `DT_TracksLocations` template row for this surface.
    pub fn default_location_template_row(self) -> &'static str {
        match self {
            Self::Tarmac => "Alsace",
            Self::Gravel => "Wales",
            Self::Snow => "Sweden",
        }
    }

    /// Default stock `DT_TracksVariants` surface template row (carries `SurfaceTypes`,
    /// `CarSetupDefaultSurfaceType`, `TireCompounds`, and sector surface type).
    pub fn default_variant_surface_template_row(self) -> &'static str {
        match self {
            Self::Tarmac => "AlsaceS2MunsterFullForward",
            Self::Gravel => "WelesS4HafrenSouthFullForward",
            Self::Snow => "SwedenS1VargasenFullForward",
        }
    }

    /// Stock `DT_RallyWeekendCalendarPreset` prefix (`<Prefix>Weekend{Short,Medium,Long}`).
    pub fn weekend_calendar_prefix(self) -> &'static str {
        match self {
            Self::Tarmac => "Alsace",
            Self::Gravel => "Wales",
            Self::Snow => "Sweden",
        }
    }

    /// Default stock `DT_LoadingScreen` template row for fallback loading screen texture.
    pub fn default_loading_screen_template_row(self) -> &'static str {
        match self {
            Self::Tarmac => "Munster",
            Self::Gravel => "WalesS4HafrenSouth",
            Self::Snow => "SwedenS1Vargasen",
        }
    }

    /// Best-effort inference from a legacy stock template row name (for manifests without an explicit `surface` field).
    pub fn infer_from_template(template_row: &str) -> Option<Self> {
        let lower = template_row.to_ascii_lowercase();
        if lower.contains("wales")
            || lower.contains("weles")
            || lower.contains("greece")
            || lower.contains("gravel")
        {
            Some(Self::Gravel)
        } else if lower.contains("sweden") || lower.contains("livigno") || lower.contains("snow") {
            Some(Self::Snow)
        } else if lower.contains("alsace")
            || lower.contains("montecarlo")
            || lower.contains("munster")
            || lower.contains("saverne")
            || lower.contains("tarmac")
        {
            Some(Self::Tarmac)
        } else {
            None
        }
    }
}

/// Release channel for a `.rsmstage` build (`release` vs `draft`).
/// Defaults to `Release` when absent on legacy pre-gate `menu_card.json` files.
#[derive(Debug, Clone, Copy, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StageChannel {
    #[default]
    Release,
    Draft,
}

impl StageChannel {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Release => "release",
            Self::Draft => "draft",
        }
    }
}

impl std::fmt::Display for StageChannel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Schema version identifier for terrain elevation accuracy metadata (`rsm_terrain_accuracy/1`).
pub const TERRAIN_ACCURACY_SCHEMA: &str = "rsm_terrain_accuracy/1";

fn default_terrain_accuracy_schema() -> String {
    TERRAIN_ACCURACY_SCHEMA.to_string()
}

fn default_terrain_accuracy_grade() -> String {
    "unknown".to_string()
}

/// Optional terrain elevation accuracy metadata produced by Rally Studio Maker (`v0.10.2+`).
/// Carried inside `menu_card.json` / `stage_info.json` / `.rsmstage` `manifest.json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TerrainAccuracy {
    #[serde(default = "default_terrain_accuracy_schema")]
    pub schema: String,
    /// Accuracy grade: `"A"` (high-res LiDAR), `"B"` (e.g. 5 m DTM, no LiDAR),
    /// `"C"` (e.g. 30 m DEM, no LiDAR), or `"unknown"`.
    #[serde(default = "default_terrain_accuracy_grade")]
    pub grade: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dtm_res_m: Option<f64>,
    #[serde(default)]
    pub has_canopy_lidar: bool,
    #[serde(default)]
    pub accurate: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub badge: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
}

impl PartialEq for TerrainAccuracy {
    fn eq(&self, other: &Self) -> bool {
        self.schema == other.schema
            && self.grade == other.grade
            && self.dtm_res_m.map(f64::to_bits) == other.dtm_res_m.map(f64::to_bits)
            && self.has_canopy_lidar == other.has_canopy_lidar
            && self.accurate == other.accurate
            && self.badge == other.badge
            && self.warning == other.warning
    }
}

impl Eq for TerrainAccuracy {}

impl TerrainAccuracy {
    /// Canonical uppercase grade (`"A"`, `"B"`, `"C"`, or `"unknown"`).
    pub fn normalized_grade(&self) -> &'static str {
        match self.grade.trim().to_ascii_uppercase().as_str() {
            "A" => "A",
            "B" => "B",
            "C" => "C",
            _ => "unknown",
        }
    }

    /// Returns true when the stage should display a Low-Accuracy Terrain badge
    /// (`accurate == false` or `grade` in `"B"`, `"C"`).
    pub fn is_low_accuracy(&self) -> bool {
        !self.accurate || matches!(self.normalized_grade(), "B" | "C")
    }

    /// Returns true for Grade C (critical / very coarse DEM, rendered in red alert styling).
    pub fn is_grade_c(&self) -> bool {
        self.normalized_grade() == "C"
    }

    /// Display text for the Low-Accuracy Terrain pill badge (uses explicit `badge` when set).
    pub fn display_badge(&self) -> String {
        if let Some(b) = self.badge.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            return b.to_string();
        }
        match self.dtm_res_m {
            Some(res) if res.is_finite() && res > 0.0 => {
                let res_txt = if (res - res.round()).abs() < 0.05 {
                    format!("{} m", res.round() as u64)
                } else {
                    format!("{res:.1} m")
                };
                if self.is_grade_c() {
                    format!("LOW-ACCURACY TERRAIN ({res_txt} DEM — no LiDAR)")
                } else {
                    format!("LOW-ACCURACY TERRAIN ({res_txt} DTM — no LiDAR)")
                }
            }
            _ => "LOW-ACCURACY TERRAIN".to_string(),
        }
    }

    /// Display text for tooltip / subtitle warning (returns `None` if unset/blank).
    pub fn display_warning(&self) -> Option<&str> {
        self.warning
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MenuCard {
    pub format_version: u32,
    #[serde(default)]
    pub channel: StageChannel,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub menu_art_approved: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub menu_art_approved_by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub menu_art_approved_at_utc: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface: Option<SurfacePreset>,
    /// Optional explicit stage order within a multi-stage rally (`1` = SS1, `2` = SS2, `3` = SS3...).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage_order: Option<u32>,
    pub level: LevelCard,
    pub location: LocationCard,
    pub track: TrackCard,
    pub variants: Vec<VariantCard>,
    #[serde(default)]
    pub tracks_textures: Vec<TextureEntry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loading_screen: Option<TextureEntry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terrain_accuracy: Option<TerrainAccuracy>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LevelCard {
    pub row_name: String,
    pub template_row: String,
    pub package_path: String,
    pub asset_name: String,
}

/// Custom flag texture reference inside [`CustomCountryCard`].
/// Using a dedicated struct avoids redundant `row_name` / `template_row` fields while keeping
/// strict deserialization on [`TextureEntry`]. Serde ignores unknown fields by default, so JSON
/// payloads that also include `row_name` / `template_row` keys still deserialize cleanly.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FlagTextureCard {
    pub package_path: String,
    pub asset_name: String,
}

/// Optional custom / regional country entry registered into `DT_Countries` and `DT_CountryFlags`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CustomCountryCard {
    /// UE `DT_Countries` / `DT_CountryFlags` row name (ASCII, e.g. `"RsmCorsica"`).
    pub row_name: String,
    /// Human-readable country/region display name (e.g. `"Corsica"`).
    pub name: String,
    /// Cooked `100x75` BGRA8 (or DXT) flag texture asset inside the stage's `.utoc`/`.ucas`.
    pub flag: FlagTextureCard,
    /// Whether this country appears in the player nationality picker (`false` by default,
    /// matching stock `Wales` with `PropValue::Zero`).
    #[serde(default)]
    pub available_to_player: bool,
}

/// Safe UE ASCII identifier segment (`1..=64` chars, `[A-Za-z0-9_-]`).
pub fn is_safe_ue_identifier(seg: &str) -> bool {
    !seg.is_empty()
        && seg.len() <= 64
        && seg
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// Validate syntactic & safety invariants of a [`CustomCountryCard`] shared across `rsm-core` and
/// `rsm-registry`: non-empty ASCII `row_name` / `flag.package_path` / `flag.asset_name`, no path
/// traversal or control characters, `/Game/` prefix, and FName byte cap (`<= 256` B).
pub fn validate_custom_country_fields(cc: &CustomCountryCard) -> std::result::Result<(), String> {
    const MAX_FNAME_BYTES: usize = 256;
    const MAX_DISPLAY_NAME_CHARS: usize = 128;

    let rn = cc.row_name.trim();
    if !is_safe_ue_identifier(rn) {
        return Err(format!(
            "location.custom_country.row_name '{}' must be a non-empty ASCII UE identifier (1..=64 chars of [A-Za-z0-9_-])",
            cc.row_name
        ));
    }

    let display = cc.name.trim();
    if display.is_empty() || display.chars().count() > MAX_DISPLAY_NAME_CHARS {
        return Err(format!(
            "location.custom_country.name '{}' must be non-empty and at most {MAX_DISPLAY_NAME_CHARS} characters",
            cc.name
        ));
    }
    if display.chars().any(|c| c.is_control()) {
        return Err(
            "location.custom_country.name must not contain control characters".to_string(),
        );
    }

    let pkg = cc.flag.package_path.trim();
    if pkg.is_empty()
        || !pkg.is_ascii()
        || pkg.len() > MAX_FNAME_BYTES
        || pkg.contains("..")
        || pkg.contains('\\')
        || pkg.contains(':')
        || pkg.bytes().any(|b| b == 0 || b.is_ascii_control())
    {
        return Err(format!(
            "location.custom_country.flag.package_path '{}' must be a safe ASCII UE package path (<= {MAX_FNAME_BYTES} B, no '..', '\\', ':', or control chars)",
            cc.flag.package_path
        ));
    }
    let lower = pkg.to_ascii_lowercase();
    let Some(rel) = lower.strip_prefix("/game/") else {
        return Err(format!(
            "location.custom_country.flag.package_path '{}' must start with /Game/",
            cc.flag.package_path
        ));
    };
    if rel.is_empty() || rel.split('/').any(|seg| seg.is_empty() || seg == "." || seg == "..") {
        return Err(format!(
            "location.custom_country.flag.package_path '{}' contains empty or invalid path segments",
            cc.flag.package_path
        ));
    }

    let asset = cc.flag.asset_name.trim();
    if !is_safe_ue_identifier(asset) {
        return Err(format!(
            "location.custom_country.flag.asset_name '{}' must be a non-empty ASCII UE identifier (1..=64 chars of [A-Za-z0-9_-])",
            cc.flag.asset_name
        ));
    }

    Ok(())
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LocationCard {
    pub row_name: String,
    /// Optional canonical rally/location slug (`location_id`) shared across multi-stage packs.
    /// Stages sharing the same `location_id` (or case-insensitive `row_name`) merge into ONE ACR Location card.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location_id: Option<String>,
    #[serde(default)]
    pub template_row: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface: Option<SurfacePreset>,
    pub name: String,
    pub history_and_trivia: String,
    #[serde(default)]
    pub logo: Option<TextureEntry>,
    #[serde(default)]
    pub background: Option<TextureEntry>,
    /// Optional stock ACR `DT_Countries` row name (case-insensitive, e.g. `"France"`, `"Japan"`,
    /// `"Finland"`). Mutually exclusive with `custom_country`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub country_row: Option<String>,
    /// Optional custom / regional country & cooked flag texture registered into `DT_Countries`
    /// and `DT_CountryFlags`. Mutually exclusive with `country_row`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_country: Option<CustomCountryCard>,
}

impl LocationCard {
    /// Effective UE `DT_TracksLocations` row name (prefers `row_name`, falls back to `location_id`).
    pub fn effective_row_name(&self) -> &str {
        let rn = self.row_name.trim();
        if !rn.is_empty() {
            rn
        } else {
            self.location_id.as_deref().map(str::trim).unwrap_or("")
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TrackCard {
    pub row_name: String,
    pub template_row: String,
    pub name: String,
    #[serde(default)]
    pub map_texture_row: Option<String>,
    #[serde(default)]
    pub track_image_row: Option<String>,
    #[serde(default)]
    pub lobby_track_image_row: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VariantCard {
    pub row_name: String,
    pub template_row: String,
    #[serde(default)]
    pub surface_template_row: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface: Option<SurfacePreset>,
    pub name: String,
    pub stage_name: String,
    pub length_km: f32,
    pub average_road_width_m: f32,
    pub elevation_min_m: f64,
    pub elevation_max_m: f64,
    pub elevation_start_m: f32,
    pub start_lat: f64,
    pub start_lon: f64,
    pub sectors_km: Vec<f32>,
    #[serde(default)]
    pub variant_image_row: Option<String>,
    #[serde(default)]
    pub lobby_variant_image_row: Option<String>,
    #[serde(default)]
    pub map_small_row: Option<String>,
    #[serde(default)]
    pub elevation_map_row: Option<String>,
    /// Optional `DT_TracksVariants.WeatherConfig` row (a `WeatherTrackConfigs` row name such as `Alsace`).
    /// When absent, the merger copies WeatherConfig from the surface template row.
    /// The name must be a WeatherConfig row used by a stock variant; an unknown name is an error.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weather_config_row: Option<String>,
    /// Optional share of each road surface for mixed stages, as fractions summing to 1
    /// (e.g. `{"Tarmac": 0.8, "Gravel": 0.2}`). Keys are game `SurfaceTypes` rows (`Tarmac`, `Gravel`,
    /// `Snow`; case-insensitive). When absent, `SurfaceTypes` is copied from the surface template row.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface_shares: Option<std::collections::BTreeMap<String, f32>>,
    /// Optional road surface of each sector, one per `sectors_km` entry (e.g. `["Tarmac", "Gravel", "Tarmac"]`).
    /// When absent, every sector takes the surface template row's sector surface.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sector_surfaces: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextureEntry {
    pub row_name: String,
    pub template_row: String,
    pub package_path: String,
    pub asset_name: String,
}

/// Wrapper combining a stage's `MenuCard` with its ordering key (`stage_id`, `rally_id`,
/// `stage_order`, `build_sort_key`) so multi-stage rally grouping and shared logo/background
/// selection are deterministic across install/remove orders.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StageMenuInput {
    pub stage_id: String,
    /// Optional rally slug (`rally_id`) from `manifest.json` for multi-stage rally grouping.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rally_id: Option<String>,
    /// Optional explicit stage order (`1` = SS1, `2` = SS2, `3` = SS3...) from `manifest.json`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage_order: Option<u32>,
    /// Sortable build key: `(counter, year, month, day, hour, minute)` from `BuildNumber`.
    pub build_sort_key: (u64, u16, u8, u8, u8, u8),
    pub card: MenuCard,
}

impl StageMenuInput {
    /// Effective stage order within a rally (prefers `StageMenuInput.stage_order`, falls back to `card.stage_order`).
    pub fn effective_stage_order(&self) -> Option<u32> {
        self.stage_order.or(self.card.stage_order)
    }
}

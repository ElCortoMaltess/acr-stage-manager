//! Pure-Rust UE 5.6 unversioned `UDataTable` binary parser and serializer for ACR's 11 menu DataTables.

use md5::{Digest as Md5Digest, Md5};

use crate::{RegistryError, Result};

/// Schema definition for an unversioned UE 5.6 property.
#[derive(Debug, Clone)]
pub enum PropType {
    Bool,
    U8, // 1-byte unsigned integer / ByteProperty enum
    I32,
    I64,
    F32,
    Vector2D, // 2 x f64 (16 bytes, native UE5 FVector2D)
    Name,     // FMappedName (u32 idx, u32 num)
    Text,     // FText
    SoftObjectPath,
    Struct(&'static [PropType]),
    Array(&'static PropType),
    Set(&'static PropType),
    Map(&'static PropType, &'static PropType),
    Optional(&'static PropType),
    /// Optional property expected to always be unset (0) in supported ACR builds.
    OptionalUnsetOnly,
}

// Static schemas for ACR's 11 menu DataTables:
pub static SCHEMA_DB_REF: &[PropType] = &[PropType::Name, PropType::Name]; // Table, Row
pub static TYPE_DB_REF: PropType = PropType::Struct(SCHEMA_DB_REF);
pub static TYPE_F32: PropType = PropType::F32;

pub static SCHEMA_SOFT_OBJ_ROW: &[PropType] = &[PropType::SoftObjectPath];

pub static SCHEMA_DT_LOADING_SCREEN: &[PropType] = &[
    PropType::Name,           // 0: MapName
    PropType::SoftObjectPath, // 1: LoadingScreenTexture
];

pub static SCHEMA_DT_COUNTRIES: &[PropType] = &[
    PropType::Text,                  // 0: Name
    PropType::Struct(SCHEMA_DB_REF), // 1: Icon -> CountryFlags::<row>
    PropType::Bool,                  // 2: bAvailableToPlayer
];

static SCHEMA_WEATHER_PRESET_OPTION: &[PropType] = &[
    PropType::U8,   // 0: WeatherType (EWeatherType ByteProperty)
    PropType::F32,  // 1: RandomUniform
    PropType::Bool, // 2: bRandom
];
static SCHEMA_WEATHER_TIME: &[PropType] = &[
    PropType::F32, // 0: TimeSeconds
];
static SCHEMA_WEATHER_OPTIONS: &[PropType] = &[
    PropType::Struct(SCHEMA_WEATHER_PRESET_OPTION), // 0: Preset
    PropType::Struct(SCHEMA_WEATHER_PRESET_OPTION), // 1: TargetPreset
    PropType::U8,                                   // 2: TargetWeatherProbability
    PropType::U8,                                   // 3: WeatherPersistency
    PropType::Bool,                                 // 4: bDynamicWeather
    PropType::Struct(SCHEMA_WEATHER_TIME),          // 5: StartingTime
    PropType::U8,                                   // 6: TimeSpeed
    PropType::I32,                                  // 7: Seed
    PropType::F32,                                  // 8: StartingWetness
    PropType::F32,                                  // 9: StartingAccumulatedSnow
    PropType::U8,                                   // 10: StartingGripLevel
];
static SCHEMA_RALLY_WEEKEND_DAY_ENTRY: &[PropType] = &[
    PropType::Struct(SCHEMA_DB_REF),          // 0: PreRaceZone
    PropType::Struct(SCHEMA_DB_REF),          // 1: Track
    PropType::Struct(SCHEMA_WEATHER_OPTIONS), // 2: WeatherOptions
];
static TYPE_RALLY_WEEKEND_DAY_ENTRY: PropType = PropType::Struct(SCHEMA_RALLY_WEEKEND_DAY_ENTRY);
static SCHEMA_RALLY_WEEKEND_DAY: &[PropType] = &[
    PropType::Struct(SCHEMA_DB_REF),                // 0: WeekDay
    PropType::Array(&TYPE_RALLY_WEEKEND_DAY_ENTRY), // 1: Entries
];
static TYPE_RALLY_WEEKEND_DAY: PropType = PropType::Struct(SCHEMA_RALLY_WEEKEND_DAY);

pub static SCHEMA_DT_RALLY_WEEKEND_CALENDAR_PRESET: &[PropType] = &[
    PropType::Text,                           // 0: Name
    PropType::Struct(SCHEMA_DB_REF),          // 1: Location
    PropType::Array(&TYPE_RALLY_WEEKEND_DAY), // 2: CalendarDays
    PropType::Text,                           // 3: PresetDescription
    PropType::Bool,                           // 4: bChallengeCalendar
];

pub static SCHEMA_DT_TRACKS: &[PropType] = &[
    PropType::Text,                      // 0: Name
    PropType::Struct(SCHEMA_DB_REF),     // 1: Map
    PropType::Struct(SCHEMA_DB_REF),     // 2: TrackImage
    PropType::Struct(SCHEMA_DB_REF),     // 3: LobbyTrackImage
    PropType::Struct(SCHEMA_DB_REF),     // 4: Asset
    PropType::Struct(SCHEMA_DB_REF),     // 5: Location
    PropType::Set(&TYPE_DB_REF),         // 6: Variants
    PropType::Set(&TYPE_DB_REF),         // 7: RaceEventTypes
    PropType::Struct(SCHEMA_DB_REF),     // 8: WeatherTypesDistribution
    PropType::F32,                       // 9: OptimalAirTemperature
    PropType::OptionalUnsetOnly,         // 10: FixedWeatherOptions
];

static SCHEMA_DIFFICULTY_LEVEL_DATA: &[PropType] = &[
    PropType::I32,                   // 0: Value
    PropType::Struct(SCHEMA_DB_REF), // 1: Range
];
static SCHEMA_SURFACE_TYPE_DATA: &[PropType] = &[
    PropType::Struct(SCHEMA_DB_REF), // 0: SurfaceType
    PropType::F32,                   // 1: Percentage
];
static TYPE_SURFACE_TYPE_DATA: PropType = PropType::Struct(SCHEMA_SURFACE_TYPE_DATA);

pub static SCHEMA_DT_TRACKS_LOCATIONS: &[PropType] = &[
    PropType::Text,                                // 0: Name
    PropType::Text,                                // 1: HistoryAndTrivia
    PropType::Struct(SCHEMA_DB_REF),               // 2: Logo
    PropType::Struct(SCHEMA_DB_REF),               // 3: BackgroundImage
    PropType::Struct(SCHEMA_DB_REF),               // 4: Country
    PropType::Struct(SCHEMA_DB_REF),               // 5: Discipline
    PropType::Set(&TYPE_DB_REF),                   // 6: Tracks
    PropType::Struct(SCHEMA_DB_REF),               // 7: DefaultVariant
    PropType::Struct(SCHEMA_DIFFICULTY_LEVEL_DATA),// 8: DifficultyLevelData
    PropType::Array(&TYPE_SURFACE_TYPE_DATA),      // 9: SurfaceTypesData
];

static SCHEMA_GEO_COORDS: &[PropType] = &[
    PropType::I64, // 0: Latitude
    PropType::I64, // 1: Longitude
];
static SCHEMA_DATA_LAYER_SET: &[PropType] = &[
    PropType::Set(&TYPE_DB_REF), // 0: Value
];
static TYPE_DATA_LAYER_SET: PropType = PropType::Struct(SCHEMA_DATA_LAYER_SET);
static SCHEMA_TRACK_VARIANT_DATA_LAYERS: &[PropType] = &[
    PropType::Struct(SCHEMA_DATA_LAYER_SET),             // 0: Common
    PropType::Map(&TYPE_DB_REF, &TYPE_DATA_LAYER_SET),   // 1: RaceEventTypes
];
static SCHEMA_SECTOR_DATA: &[PropType] = &[
    PropType::F32,                   // 0: Length
    PropType::Struct(SCHEMA_DB_REF), // 1: SurfaceType
    PropType::Struct(SCHEMA_DB_REF), // 2: DegradationLevel
];
static TYPE_SECTOR_DATA: PropType = PropType::Struct(SCHEMA_SECTOR_DATA);

pub static SCHEMA_DT_TRACKS_VARIANTS: &[PropType] = &[
    PropType::Text,                                  // 0: Name
    PropType::Text,                                  // 1: StageName
    PropType::Struct(SCHEMA_DB_REF),                 // 2: Track
    PropType::Map(&TYPE_DB_REF, &TYPE_F32),          // 3: SurfaceTypes
    PropType::Struct(SCHEMA_DB_REF),                 // 4: CarSetupDefaultSurfaceType
    PropType::Struct(SCHEMA_DB_REF),                 // 5: TireCompounds
    PropType::F32,                                   // 6: Length
    PropType::Vector2D,                              // 7: Elevation
    PropType::Optional(&TYPE_F32),                   // 8: ElevationAtStart
    PropType::F32,                                   // 9: AverageRoadWidness
    PropType::Struct(SCHEMA_GEO_COORDS),             // 10: StartLocation
    PropType::Struct(SCHEMA_DB_REF),                 // 11: VariantImage
    PropType::Struct(SCHEMA_DB_REF),                 // 12: LobbyVariantImage
    PropType::Struct(SCHEMA_DB_REF),                 // 13: MapSmall
    PropType::Struct(SCHEMA_DB_REF),                 // 14: ElevationMap
    PropType::I32,                                   // 15: DifficultyLevel
    PropType::Struct(SCHEMA_DB_REF),                 // 16: DegradationLevel
    PropType::Struct(SCHEMA_TRACK_VARIANT_DATA_LAYERS), // 17: DataLayers
    PropType::Array(&TYPE_SECTOR_DATA),              // 18: Sectors
    PropType::Struct(SCHEMA_DB_REF),                 // 19: CarsData
    PropType::Struct(SCHEMA_DB_REF),                 // 20: WeatherConfig
    PropType::Bool,                                  // 21: bIsCircuit
];

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct MappedName {
    pub index: u32,
    pub number: u32,
}

impl MappedName {
    pub fn simple(index: u32) -> Self {
        Self { index, number: 0 }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum FTextValue {
    None {
        flags: u32,
        culture_invariant: Option<String>,
    },
    Base {
        flags: u32,
        /// `None` serializes as FString length 0 (`null`), `Some("")` serializes as length 1 + NUL (`""`, matching UE/UAssetAPI).
        namespace: Option<String>,
        key: String,
        source: String,
    },
    StringTableEntry {
        flags: u32,
        table_id: MappedName,
        key: String,
    },
}

impl FTextValue {
    /// Plain `HistoryType::Base` text with empty `""` namespace (`1i32, 0u8`) and deterministic 32-hex uppercase MD5 key.
    pub fn plain(text: &str) -> Self {
        let mut h = Md5::new();
        h.update(b"rsm:");
        h.update(text.as_bytes());
        let key = hex::encode_upper(h.finalize());
        Self::Base {
            flags: 0,
            namespace: Some(String::new()),
            key,
            source: text.to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum PropValue {
    Zero,
    Bool(bool),
    U8(u8),
    I32(i32),
    I64(i64),
    F32(f32),
    Vector2D(f64, f64),
    Name(MappedName),
    Text(FTextValue),
    SoftObjectPath {
        package_name: MappedName,
        asset_name: MappedName,
        sub_path: String,
    },
    Struct(UnversionedStruct),
    Array(Vec<PropValue>),
    Set {
        num_remove: u32,
        elements: Vec<PropValue>,
    },
    Map {
        num_remove: u32,
        entries: Vec<(PropValue, PropValue)>,
    },
    Optional(Option<Box<PropValue>>),
}

/// Decoded unversioned struct: ordered list of `(schema_index, value)` pairs.
#[derive(Debug, Clone, PartialEq)]
pub struct UnversionedStruct {
    pub fields: Vec<(usize, PropValue)>,
}

impl UnversionedStruct {
    pub fn get(&self, idx: usize) -> Option<&PropValue> {
        self.fields.iter().find(|(i, _)| *i == idx).map(|(_, v)| v)
    }

    pub fn get_mut(&mut self, idx: usize) -> Option<&mut PropValue> {
        self.fields
            .iter_mut()
            .find(|(i, _)| *i == idx)
            .map(|(_, v)| v)
    }

    pub fn set(&mut self, idx: usize, val: PropValue) {
        if let Some(slot) = self.get_mut(idx) {
            *slot = val;
        } else {
            self.fields.push((idx, val));
            self.fields.sort_by_key(|(i, _)| *i);
        }
    }

    pub fn db_ref(table_idx: u32, row_idx: u32) -> Self {
        Self {
            fields: vec![
                (0, PropValue::Name(MappedName::simple(table_idx))),
                (1, PropValue::Name(MappedName::simple(row_idx))),
            ],
        }
    }
}

/// Parsed `UDataTable` export body (10-byte prefix + rows).
#[derive(Debug, Clone)]
pub struct DataTableExport {
    pub prefix: [u8; 10],
    pub rows: Vec<(MappedName, UnversionedStruct)>,
}

impl DataTableExport {
    pub fn parse(data: &[u8], schema: &'static [PropType]) -> Result<Self> {
        if data.len() < 14 {
            return Err(RegistryError::UnsupportedGameVersion(
                "DataTable export shorter than 14 bytes".to_string(),
            ));
        }
        let mut prefix = [0u8; 10];
        prefix.copy_from_slice(&data[0..10]);
        let mut r = Reader::new(data, 10);
        let num_rows = r.read_i32()?;
        if num_rows < 0 || num_rows > 100_000 {
            return Err(RegistryError::UnsupportedGameVersion(format!(
                "invalid DataTable row count {num_rows}"
            )));
        }
        let mut rows = Vec::with_capacity((num_rows as usize).min(r.remaining() / 8));
        for _ in 0..num_rows {
            let row_name = r.read_mapped_name()?;
            let row_struct = read_unversioned_struct(&mut r, schema)?;
            rows.push((row_name, row_struct));
        }
        if r.pos != data.len() {
            return Err(RegistryError::UnsupportedGameVersion(format!(
                "DataTable schema mismatch: parsed {} / {} bytes",
                r.pos,
                data.len()
            )));
        }
        Ok(Self { prefix, rows })
    }

    pub fn serialize(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&self.prefix);
        out.extend_from_slice(&(self.rows.len() as i32).to_le_bytes());
        for (row_name, row_struct) in &self.rows {
            write_mapped_name(&mut out, *row_name);
            write_unversioned_struct(&mut out, row_struct);
        }
        out
    }
}

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(data: &'a [u8], pos: usize) -> Self {
        Self { data, pos }
    }

    fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.pos)
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let end = self.pos.checked_add(n).ok_or_else(|| {
            RegistryError::UnsupportedGameVersion("integer overflow reading DataTable".to_string())
        })?;
        if end > self.data.len() {
            return Err(RegistryError::UnsupportedGameVersion(format!(
                "unexpected EOF at offset {} (need {n} bytes, len {})",
                self.pos,
                self.data.len()
            )));
        }
        let slice = &self.data[self.pos..end];
        self.pos = end;
        Ok(slice)
    }

    fn read_u8(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }

    fn read_i8(&mut self) -> Result<i8> {
        Ok(self.take(1)?[0] as i8)
    }

    fn read_u16(&mut self) -> Result<u16> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }

    fn read_u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }

    fn read_i32(&mut self) -> Result<i32> {
        Ok(i32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }

    fn read_i64(&mut self) -> Result<i64> {
        Ok(i64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }

    fn read_f32(&mut self) -> Result<f32> {
        Ok(f32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }

    fn read_f64(&mut self) -> Result<f64> {
        Ok(f64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }

    fn read_mapped_name(&mut self) -> Result<MappedName> {
        let index = self.read_u32()?;
        let number = self.read_u32()?;
        Ok(MappedName { index, number })
    }

    fn read_fstring_opt(&mut self) -> Result<Option<String>> {
        let len = self.read_i32()?;
        if len == 0 {
            return Ok(None);
        }
        if len > 0 {
            let bytes = self.take(len as usize)?;
            let slice = bytes.strip_suffix(&[0]).unwrap_or(bytes);
            Ok(Some(String::from_utf8_lossy(slice).into_owned()))
        } else {
            let neg = len.checked_neg().ok_or_else(|| {
                RegistryError::UnsupportedGameVersion("invalid i32::MIN fstring length".to_string())
            })?;
            let char_cnt = neg as usize;
            let nbytes = char_cnt.checked_mul(2).ok_or_else(|| {
                RegistryError::UnsupportedGameVersion("wide fstring length overflow".to_string())
            })?;
            let bytes = self.take(nbytes)?;
            let mut units: Vec<u16> = bytes
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .collect();
            if units.last() == Some(&0) {
                units.pop();
            }
            Ok(Some(String::from_utf16_lossy(&units)))
        }
    }

    fn read_fstring(&mut self) -> Result<String> {
        Ok(self.read_fstring_opt()?.unwrap_or_default())
    }
}

fn read_unversioned_struct(r: &mut Reader<'_>, schema: &[PropType]) -> Result<UnversionedStruct> {
    let mut frags: Vec<(usize, usize, bool)> = Vec::new();
    let mut has_any_zero_frag = false;
    loop {
        let packed = r.read_u16()?;
        let skip = (packed & 0x7f) as usize;
        let has_zeroes = ((packed >> 7) & 1) != 0;
        let is_last = ((packed >> 8) & 1) != 0;
        let value_num = (packed >> 9) as usize;
        frags.push((skip, value_num, has_zeroes));
        if has_zeroes {
            has_any_zero_frag = true;
        }
        if is_last {
            break;
        }
    }

    let zero_mask: Vec<u8> = if has_any_zero_frag {
        let total_zero_bits: usize = frags
            .iter()
            .filter(|&&(_, _, hz)| hz)
            .map(|&(_, vn, _)| vn)
            .sum();
        let nbytes = if total_zero_bits <= 8 {
            1
        } else if total_zero_bits <= 16 {
            2
        } else {
            total_zero_bits.div_ceil(32) * 4
        };
        r.take(nbytes)?.to_vec()
    } else {
        Vec::new()
    };

    let mut fields = Vec::new();
    let mut schema_idx = 0usize;
    let mut zero_bit_cursor = 0usize;

    for (skip, value_num, has_zeroes) in frags {
        schema_idx += skip;
        for _ in 0..value_num {
            let is_zero = if has_zeroes {
                let bit = (zero_mask[zero_bit_cursor / 8] >> (zero_bit_cursor % 8)) & 1;
                zero_bit_cursor += 1;
                bit != 0
            } else {
                false
            };

            let prop_ty = schema.get(schema_idx).ok_or_else(|| {
                RegistryError::UnsupportedGameVersion(format!(
                    "unversioned property index {schema_idx} exceeds known schema len {}",
                    schema.len()
                ))
            })?;

            if is_zero {
                fields.push((schema_idx, PropValue::Zero));
            } else {
                let val = read_prop_value(r, prop_ty)?;
                fields.push((schema_idx, val));
            }
            schema_idx += 1;
        }
    }

    Ok(UnversionedStruct { fields })
}

fn read_prop_value(r: &mut Reader<'_>, ty: &PropType) -> Result<PropValue> {
    match ty {
        PropType::Bool => Ok(PropValue::Bool(r.read_u8()? != 0)),
        PropType::U8 => Ok(PropValue::U8(r.read_u8()?)),
        PropType::I32 => Ok(PropValue::I32(r.read_i32()?)),
        PropType::I64 => Ok(PropValue::I64(r.read_i64()?)),
        PropType::F32 => Ok(PropValue::F32(r.read_f32()?)),
        PropType::Vector2D => {
            let x = r.read_f64()?;
            let y = r.read_f64()?;
            Ok(PropValue::Vector2D(x, y))
        }
        PropType::Name => Ok(PropValue::Name(r.read_mapped_name()?)),
        PropType::Text => Ok(PropValue::Text(read_ftext(r)?)),
        PropType::SoftObjectPath => {
            let package_name = r.read_mapped_name()?;
            let asset_name = r.read_mapped_name()?;
            let sub_path = r.read_fstring()?;
            Ok(PropValue::SoftObjectPath {
                package_name,
                asset_name,
                sub_path,
            })
        }
        PropType::Struct(sub) => Ok(PropValue::Struct(read_unversioned_struct(r, sub)?)),
        PropType::Array(elem_ty) => {
            let cnt = r.read_u32()? as usize;
            let mut elems = Vec::with_capacity(cnt.min(r.remaining()));
            for _ in 0..cnt {
                elems.push(read_prop_value(r, elem_ty)?);
            }
            Ok(PropValue::Array(elems))
        }
        PropType::Set(elem_ty) => {
            let num_remove = r.read_u32()?;
            if num_remove != 0 {
                return Err(RegistryError::UnsupportedGameVersion(format!(
                    "unexpected non-zero Set num_remove={num_remove}"
                )));
            }
            let cnt = r.read_u32()? as usize;
            let mut elements = Vec::with_capacity(cnt.min(r.remaining()));
            for _ in 0..cnt {
                elements.push(read_prop_value(r, elem_ty)?);
            }
            Ok(PropValue::Set {
                num_remove,
                elements,
            })
        }
        PropType::Map(k_ty, v_ty) => {
            let num_remove = r.read_u32()?;
            if num_remove != 0 {
                return Err(RegistryError::UnsupportedGameVersion(format!(
                    "unexpected non-zero Map num_remove={num_remove}"
                )));
            }
            let cnt = r.read_u32()? as usize;
            let mut entries = Vec::with_capacity(cnt.min(r.remaining() / 2));
            for _ in 0..cnt {
                let k = read_prop_value(r, k_ty)?;
                let v = read_prop_value(r, v_ty)?;
                entries.push((k, v));
            }
            Ok(PropValue::Map {
                num_remove,
                entries,
            })
        }
        PropType::Optional(inner_ty) => {
            let is_set = r.read_u32()?;
            if is_set == 0 {
                Ok(PropValue::Optional(None))
            } else {
                Ok(PropValue::Optional(Some(Box::new(read_prop_value(
                    r, inner_ty,
                )?))))
            }
        }
        PropType::OptionalUnsetOnly => {
            let is_set = r.read_u32()?;
            if is_set != 0 {
                return Err(RegistryError::UnsupportedGameVersion(
                    "FixedWeatherOptions became non-null in this game build".to_string(),
                ));
            }
            Ok(PropValue::Optional(None))
        }
    }
}

fn read_ftext(r: &mut Reader<'_>) -> Result<FTextValue> {
    let flags = r.read_u32()?;
    let history_type = r.read_i8()?;
    match history_type {
        -1 => {
            let has_ci = r.read_u32()?;
            let culture_invariant = if has_ci != 0 {
                Some(r.read_fstring()?)
            } else {
                None
            };
            Ok(FTextValue::None {
                flags,
                culture_invariant,
            })
        }
        0 => {
            let namespace = r.read_fstring_opt()?;
            let key = r.read_fstring()?;
            let source = r.read_fstring()?;
            Ok(FTextValue::Base {
                flags,
                namespace,
                key,
                source,
            })
        }
        11 => {
            let table_id = r.read_mapped_name()?;
            let key = r.read_fstring()?;
            Ok(FTextValue::StringTableEntry {
                flags,
                table_id,
                key,
            })
        }
        other => Err(RegistryError::UnsupportedGameVersion(format!(
            "unsupported FText history_type {other}"
        ))),
    }
}

fn write_mapped_name(out: &mut Vec<u8>, name: MappedName) {
    out.extend_from_slice(&name.index.to_le_bytes());
    out.extend_from_slice(&name.number.to_le_bytes());
}

fn write_fstring(out: &mut Vec<u8>, s: &str) {
    if s.is_empty() {
        out.extend_from_slice(&0i32.to_le_bytes());
        return;
    }
    if s.is_ascii() {
        let len = (s.len() + 1) as i32;
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(s.as_bytes());
        out.push(0);
    } else {
        let units: Vec<u16> = s.encode_utf16().collect();
        let len = -((units.len() + 1) as i32);
        out.extend_from_slice(&len.to_le_bytes());
        for u in units {
            out.extend_from_slice(&u.to_le_bytes());
        }
        out.extend_from_slice(&0u16.to_le_bytes());
    }
}

fn write_fstring_opt(out: &mut Vec<u8>, s: Option<&str>) {
    let Some(s) = s else {
        out.extend_from_slice(&0i32.to_le_bytes());
        return;
    };
    if s.is_ascii() {
        let len = (s.len() + 1) as i32;
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(s.as_bytes());
        out.push(0);
    } else {
        let units: Vec<u16> = s.encode_utf16().collect();
        let len = -((units.len() + 1) as i32);
        out.extend_from_slice(&len.to_le_bytes());
        for u in units {
            out.extend_from_slice(&u.to_le_bytes());
        }
        out.extend_from_slice(&0u16.to_le_bytes());
    }
}

fn write_ftext(out: &mut Vec<u8>, txt: &FTextValue) {
    match txt {
        FTextValue::None {
            flags,
            culture_invariant,
        } => {
            out.extend_from_slice(&flags.to_le_bytes());
            out.push((-1i8) as u8);
            if let Some(s) = culture_invariant {
                out.extend_from_slice(&1u32.to_le_bytes());
                write_fstring(out, s);
            } else {
                out.extend_from_slice(&0u32.to_le_bytes());
            }
        }
        FTextValue::Base {
            flags,
            namespace,
            key,
            source,
        } => {
            out.extend_from_slice(&flags.to_le_bytes());
            out.push(0u8);
            write_fstring_opt(out, namespace.as_deref());
            write_fstring(out, key);
            write_fstring(out, source);
        }
        FTextValue::StringTableEntry {
            flags,
            table_id,
            key,
        } => {
            out.extend_from_slice(&flags.to_le_bytes());
            out.push(11u8);
            write_mapped_name(out, *table_id);
            write_fstring(out, key);
        }
    }
}

fn write_unversioned_struct(out: &mut Vec<u8>, s: &UnversionedStruct) {
    // Group consecutive schema indices into fragments (max 127 values per fragment).
    if s.fields.is_empty() {
        // Empty terminator fragment: skip=0, has_zeroes=0, is_last=1, value_num=0 => 0x0100
        out.extend_from_slice(&0x0100u16.to_le_bytes());
        return;
    }

    let mut runs: Vec<(usize, usize, usize)> = Vec::new(); // (skip, start_in_fields, count)
    let mut prev_next = 0usize;
    let mut i = 0usize;
    while i < s.fields.len() {
        let start_idx = s.fields[i].0;
        let skip = start_idx - prev_next;
        let mut count = 1usize;
        while i + count < s.fields.len()
            && count < 127
            && s.fields[i + count].0 == start_idx + count
        {
            count += 1;
        }
        runs.push((skip, i, count));
        prev_next = start_idx + count;
        i += count;
    }

    let mut zero_bits: Vec<bool> = Vec::new();
    let total_runs = runs.len();
    for (r_idx, &(skip, start, count)) in runs.iter().enumerate() {
        let has_zeroes = (start..start + count).any(|k| matches!(s.fields[k].1, PropValue::Zero));
        let is_last = r_idx + 1 == total_runs;
        let packed: u16 = ((skip as u16) & 0x7f)
            | ((has_zeroes as u16) << 7)
            | ((is_last as u16) << 8)
            | ((count as u16) << 9);
        out.extend_from_slice(&packed.to_le_bytes());
        if has_zeroes {
            for k in start..start + count {
                zero_bits.push(matches!(s.fields[k].1, PropValue::Zero));
            }
        }
    }

    if !zero_bits.is_empty() {
        let nbytes = if zero_bits.len() <= 8 {
            1
        } else if zero_bits.len() <= 16 {
            2
        } else {
            zero_bits.len().div_ceil(32) * 4
        };
        let mut mask = vec![0u8; nbytes];
        for (bit_i, &is_zero) in zero_bits.iter().enumerate() {
            if is_zero {
                mask[bit_i / 8] |= 1u8 << (bit_i % 8);
            }
        }
        out.extend_from_slice(&mask);
    }

    for (_, val) in &s.fields {
        if !matches!(val, PropValue::Zero) {
            write_prop_value(out, val);
        }
    }
}

fn write_prop_value(out: &mut Vec<u8>, val: &PropValue) {
    match val {
        PropValue::Zero => {}
        PropValue::Bool(b) => out.push(u8::from(*b)),
        PropValue::U8(v) => out.push(*v),
        PropValue::I32(v) => out.extend_from_slice(&v.to_le_bytes()),
        PropValue::I64(v) => out.extend_from_slice(&v.to_le_bytes()),
        PropValue::F32(v) => out.extend_from_slice(&v.to_le_bytes()),
        PropValue::Vector2D(x, y) => {
            out.extend_from_slice(&x.to_le_bytes());
            out.extend_from_slice(&y.to_le_bytes());
        }
        PropValue::Name(n) => write_mapped_name(out, *n),
        PropValue::Text(t) => write_ftext(out, t),
        PropValue::SoftObjectPath {
            package_name,
            asset_name,
            sub_path,
        } => {
            write_mapped_name(out, *package_name);
            write_mapped_name(out, *asset_name);
            write_fstring(out, sub_path);
        }
        PropValue::Struct(s) => write_unversioned_struct(out, s),
        PropValue::Array(elems) => {
            out.extend_from_slice(&(elems.len() as u32).to_le_bytes());
            for e in elems {
                write_prop_value(out, e);
            }
        }
        PropValue::Set {
            num_remove,
            elements,
        } => {
            out.extend_from_slice(&num_remove.to_le_bytes());
            out.extend_from_slice(&(elements.len() as u32).to_le_bytes());
            for e in elements {
                write_prop_value(out, e);
            }
        }
        PropValue::Map {
            num_remove,
            entries,
        } => {
            out.extend_from_slice(&num_remove.to_le_bytes());
            out.extend_from_slice(&(entries.len() as u32).to_le_bytes());
            for (k, v) in entries {
                write_prop_value(out, k);
                write_prop_value(out, v);
            }
        }
        PropValue::Optional(opt) => match opt {
            None => out.extend_from_slice(&0u32.to_le_bytes()),
            Some(inner) => {
                out.extend_from_slice(&1u32.to_le_bytes());
                write_prop_value(out, inner);
            }
        },
    }
}

#[cfg(kani)]
mod kani_proofs {
    use super::*;

    #[kani::proof]
    #[kani::unwind(6)]
    fn proof_dt_countries_zero_mask_all_8_states() {
        let z0: bool = kani::any();
        let z1: bool = kani::any();
        let z2: bool = kani::any();
        let b_val: bool = kani::any();

        let f0 = if z0 {
            PropValue::Zero
        } else {
            PropValue::Text(FTextValue::None {
                flags: 0,
                culture_invariant: None,
            })
        };
        let f1 = if z1 {
            PropValue::Zero
        } else {
            PropValue::Struct(UnversionedStruct::db_ref(1, 2))
        };
        let f2 = if z2 {
            PropValue::Zero
        } else {
            PropValue::Bool(b_val)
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
        let bytes = dt.serialize();
        let parsed = DataTableExport::parse(&bytes, SCHEMA_DT_COUNTRIES).unwrap();
        assert_eq!(parsed.rows.len(), 1);
        assert_eq!(parsed.rows[0].1.fields, dt.rows[0].1.fields);
        assert_eq!(parsed.serialize(), bytes);
    }
}

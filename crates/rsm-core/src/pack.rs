use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs::File;
use std::io::{BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use sha2::{Digest, Sha256};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::approval::{
    sha256_bytes_hex, stamp_menu_card_json, MenuArtApproval, StageChannel,
    CONTACT_SHEET_ENTRY_NAME, DEFAULT_APPROVAL_FILENAME, DEFAULT_CONTACT_SHEET_FILENAME,
    MAX_APPROVAL_BYTES, MAX_CONTACT_SHEET_BYTES, MENU_ART_APPROVAL_ENTRY_NAME,
};
use crate::error::{Result, RsmError};
use crate::fixed_block;
use crate::signing::{
    verify_signature_bytes, SignatureStatus, MAX_SIGNATURE_BYTES, SIGNATURE_ENTRY_NAME,
};
use rsm_registry::TerrainAccuracy;

pub const MANIFEST_FORMAT_VERSION: u32 = 1;
pub const MANIFEST_ENTRY_NAME: &str = "manifest.json";
pub const MENU_CARD_ENTRY_NAME: &str = "menu_card.json";
pub const RECIPE_JSON_ENTRY_NAME: &str = "recipe/recipe.json";

pub const MAX_MANIFEST_BYTES: u64 = 256 * 1024; // 256 KB
pub const MAX_MENU_CARD_BYTES: u64 = 1024 * 1024; // 1 MB
pub const MAX_RECIPE_JSON_BYTES: u64 = 1024 * 1024; // 1 MB
pub const MAX_RECIPE_ASSET_BYTES: u64 = 64 * 1024 * 1024; // 64 MB per clean-room recipe asset
pub const MAX_MEDIA_BYTES: u64 = 10 * 1024 * 1024; // 10 MB
pub const MAX_UTOC_BYTES: u64 = 64 * 1024 * 1024; // 64 MB
pub const MAX_PAK_BYTES: u64 = 64 * 1024; // 64 KiB empty UE5 Pak stub cap
pub const MAX_MEDIA_COUNT: usize = 3;
pub const MAX_PATH_LEN: usize = 256;

/// Distinguishes traditional cooked `.rsmstage` packs from clean-room zero-game-byte recipe packs.
#[derive(Debug, Clone, Copy, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PackKind {
    #[default]
    Cooked,
    Recipe,
}

impl PackKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Cooked => "cooked",
            Self::Recipe => "recipe",
        }
    }
}

/// Optional clean-room recipe metadata (`recipe/recipe.json`) inside `pack_kind: "recipe"` packs.
#[derive(Debug, Clone, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct RecipeSpec {
    #[serde(default)]
    pub schema: String,
    /// True when local `retoc` is required to cook/assemble the IoStore stage container on the user's PC.
    #[serde(default)]
    pub requires_retoc: bool,
    /// True when local ACR `.usmap` mappings are required alongside `retoc`.
    #[serde(default)]
    pub requires_usmap: bool,
    /// Optional expected output stem (defaults to `zz_rsm_<rally_id>_<stage_id>_P`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_stem: Option<String>,
    /// Optional human-readable notes for the user when tools are needed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
}

/// Strictly ordered build identifier: `b<N>-YYYYMMDD-HHMM`.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub struct BuildNumber {
    pub counter: u64,
    pub year: u16,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
}

impl BuildNumber {
    pub fn new(
        counter: u64,
        year: u16,
        month: u8,
        day: u8,
        hour: u8,
        minute: u8,
    ) -> Result<Self> {
        if counter == 0
            || !(2000..=2999).contains(&year)
            || !(1..=12).contains(&month)
            || !(1..=31).contains(&day)
            || hour > 23
            || minute > 59
        {
            return Err(RsmError::InvalidBuildNumber(format!(
                "b{counter}-{year:04}{month:02}{day:02}-{hour:02}{minute:02}"
            )));
        }
        Ok(Self {
            counter,
            year,
            month,
            day,
            hour,
            minute,
        })
    }

    fn sort_key(&self) -> (u64, u16, u8, u8, u8, u8) {
        (
            self.counter,
            self.year,
            self.month,
            self.day,
            self.hour,
            self.minute,
        )
    }
}

impl Ord for BuildNumber {
    fn cmp(&self, other: &Self) -> Ordering {
        self.sort_key().cmp(&other.sort_key())
    }
}

impl PartialOrd for BuildNumber {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl fmt::Display for BuildNumber {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "b{}-{:04}{:02}{:02}-{:02}{:02}",
            self.counter, self.year, self.month, self.day, self.hour, self.minute
        )
    }
}

impl FromStr for BuildNumber {
    type Err = RsmError;

    fn from_str(s: &str) -> Result<Self> {
        let parts: Vec<&str> = s.split('-').collect();
        if parts.len() != 3 {
            return Err(RsmError::InvalidBuildNumber(s.to_string()));
        }
        let Some(counter_str) = parts[0].strip_prefix('b') else {
            return Err(RsmError::InvalidBuildNumber(s.to_string()));
        };
        if counter_str.is_empty()
            || !counter_str.bytes().all(|b| b.is_ascii_digit())
            || (counter_str.len() > 1 && counter_str.starts_with('0'))
        {
            return Err(RsmError::InvalidBuildNumber(s.to_string()));
        }
        let date_str = parts[1];
        let time_str = parts[2];
        if date_str.len() != 8
            || time_str.len() != 4
            || !date_str.bytes().all(|b| b.is_ascii_digit())
            || !time_str.bytes().all(|b| b.is_ascii_digit())
        {
            return Err(RsmError::InvalidBuildNumber(s.to_string()));
        }

        let counter: u64 = counter_str
            .parse()
            .map_err(|_| RsmError::InvalidBuildNumber(s.to_string()))?;
        let year: u16 = date_str[0..4]
            .parse()
            .map_err(|_| RsmError::InvalidBuildNumber(s.to_string()))?;
        let month: u8 = date_str[4..6]
            .parse()
            .map_err(|_| RsmError::InvalidBuildNumber(s.to_string()))?;
        let day: u8 = date_str[6..8]
            .parse()
            .map_err(|_| RsmError::InvalidBuildNumber(s.to_string()))?;
        let hour: u8 = time_str[0..2]
            .parse()
            .map_err(|_| RsmError::InvalidBuildNumber(s.to_string()))?;
        let minute: u8 = time_str[2..4]
            .parse()
            .map_err(|_| RsmError::InvalidBuildNumber(s.to_string()))?;

        Self::new(counter, year, month, day, hour, minute)
    }
}

impl Serialize for BuildNumber {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_string())
    }
}

impl<'de> Deserialize<'de> for BuildNumber {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        s.parse().map_err(serde::de::Error::custom)
    }
}

/// Single file entry recorded inside `manifest.json`.
#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
pub struct ManifestFileEntry {
    pub path: String,
    pub size: u64,
    pub sha256: String,
}

/// Manifest embedded as `manifest.json` inside every `.rsmstage` archive.
/// Deliberately contains NO per-user serial or player identifier.
#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
pub struct StageManifest {
    pub format_version: u32,
    pub stage_id: String,
    pub rally_id: String,
    pub stage_name: String,
    pub rally_name: String,
    pub build_number: BuildNumber,
    pub build_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_label: Option<String>,
    pub rsm_version: String,
    pub game_build_id: String,
    pub maker_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub maker_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub legacy_replaces: Option<Vec<String>>,
    /// Optional canonical rally/location slug (`location_id`) shared across multi-stage rally packs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location_id: Option<String>,
    /// Optional explicit stage order (`1` = SS1, `2` = SS2, `3` = SS3...) within a multi-stage rally.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage_order: Option<u32>,
    /// Pack payload kind: `"cooked"` (default) or `"recipe"` (clean-room zero-game-byte pack).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pack_kind: Option<PackKind>,
    /// Optional terrain elevation accuracy metadata (`rsm_terrain_accuracy/1`, Studio `v0.10.2+`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terrain_accuracy: Option<TerrainAccuracy>,
    pub files: Vec<ManifestFileEntry>,
}

impl StageManifest {
    /// Short 10-character display prefix of the canonical `build_id`.
    pub fn short_build_id(&self) -> &str {
        &self.build_id[..self.build_id.len().min(10)]
    }

    /// Strict version ordering between two manifests of a stage.
    /// Uses `build_number` only; `display_label` is display-only and strictly ignored.
    pub fn compare_version(&self, other: &Self) -> Ordering {
        self.build_number.cmp(&other.build_number)
    }

    /// Resolved pack kind (`Cooked` when omitted on legacy manifests).
    pub fn effective_pack_kind(&self) -> PackKind {
        self.pack_kind.unwrap_or(PackKind::Cooked)
    }

    /// Returns true if this manifest describes a clean-room zero-game-byte recipe pack.
    pub fn is_recipe(&self) -> bool {
        self.effective_pack_kind() == PackKind::Recipe
    }
}

/// Input specification for packing a new `.rsmstage` archive.
#[derive(Debug, Clone)]
pub struct PackSpec {
    pub stage_id: String,
    pub rally_id: String,
    pub stage_name: String,
    pub rally_name: String,
    pub build_number: BuildNumber,
    pub display_label: Option<String>,
    pub rsm_version: String,
    pub game_build_id: String,
    pub maker_name: String,
    pub maker_url: Option<String>,
    pub summary: Option<String>,
    pub legacy_replaces: Option<Vec<String>>,
    /// Pairs of `(archive_relative_path, disk_source_path)`.
    pub files: Vec<(String, PathBuf)>,
}

/// Packing options for `.rsmstage` creation (channel, approval gate, pack kind, multi-stage metadata, and internal test bypass).
#[derive(Debug, Clone, Default)]
pub struct PackOptions {
    pub channel: StageChannel,
    pub approval_path: Option<PathBuf>,
    pub contact_sheet_path: Option<PathBuf>,
    pub ui_art_dir: Option<PathBuf>,
    pub dev_smoke: bool,
    pub pack_kind: PackKind,
    pub location_id: Option<String>,
    pub stage_order: Option<u32>,
    pub terrain_accuracy: Option<TerrainAccuracy>,
}

/// Validation options for untrusted `.rsmstage` inspection.
#[derive(Debug, Clone, Copy, Default)]
pub struct ValidateOptions {
    pub dev_smoke: bool,
    pub strict_approval: bool,
}

/// Validated view of an opened `.rsmstage` archive.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ValidatedPack {
    pub manifest: StageManifest,
    pub total_payload_bytes: u64,
    pub media_files: Vec<String>,
    pub has_menu_card: bool,
    pub channel: StageChannel,
    pub menu_art_approval: Option<MenuArtApproval>,
    pub has_contact_sheet: bool,
    pub signature_status: SignatureStatus,
    pub utoc_files_checked: usize,
    pub pack_kind: PackKind,
    pub recipe_spec: Option<RecipeSpec>,
    pub recipe_files: Vec<String>,
    pub terrain_accuracy: Option<TerrainAccuracy>,
}

/// Classification of an allowed file inside a `.rsmstage` archive.
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum EntryKind {
    Manifest,
    Signature,
    MenuCard,
    MenuArtApproval,
    ContactSheet,
    StagePak,
    RecipeAsset,
    MediaImage,
}

/// Compute canonical SHA-256 `build_id` from manifest file entries per `STAGE_PACK_SPEC.md` §4.1:
/// sorted by `path`, each line formatted as `<sha256_lowercase_hex>  <size_bytes_decimal>  <path>\n`.
pub fn compute_build_id(files: &[ManifestFileEntry]) -> String {
    let mut sorted: Vec<&ManifestFileEntry> = files.iter().collect();
    sorted.sort_by(|a, b| a.path.cmp(&b.path));
    let mut hasher = Sha256::new();
    for entry in sorted {
        hasher.update(entry.sha256.to_ascii_lowercase().as_bytes());
        hasher.update(b"  ");
        hasher.update(entry.size.to_string().as_bytes());
        hasher.update(b"  ");
        hasher.update(entry.path.as_bytes());
        hasher.update(b"\n");
    }
    hex::encode(hasher.finalize())
}

/// Validate a slug identifier (`stage_id`, `rally_id`): `[a-z0-9_]+`, 1..=64 chars.
pub fn validate_slug(field: &str, value: &str) -> Result<()> {
    if value.is_empty() || value.len() > 64 {
        return Err(RsmError::InvalidManifest(format!(
            "{field} must be 1..=64 chars"
        )));
    }
    if !value
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
    {
        return Err(RsmError::InvalidManifest(format!(
            "{field} '{value}' must match [a-z0-9_]+"
        )));
    }
    Ok(())
}

/// Validate optional `maker_url`: strictly `https://`, ASCII hostname `[A-Za-z0-9.-]+` with valid dot/TLD,
/// max 256 chars, and strictly rejects quotes, shell metacharacters, whitespace, and control chars.
pub fn validate_maker_url(url: &str) -> Result<()> {
    if url.len() > 256 {
        return Err(RsmError::InvalidMakerUrl(
            url.to_string(),
            "URL exceeds 256 characters".to_string(),
        ));
    }
    if !url.is_ascii()
        || url.bytes().any(|b| {
            b.is_ascii_control()
                || b.is_ascii_whitespace()
                || matches!(
                    b,
                    b'"' | b'\'' | b'\\' | b'`' | b'|' | b'^' | b'<' | b'>' | b'{' | b'}'
                )
        })
    {
        return Err(RsmError::InvalidMakerUrl(
            url.to_string(),
            "URL contains forbidden characters, whitespace, or control bytes".to_string(),
        ));
    }
    let Some(rest) = url.strip_prefix("https://") else {
        return Err(RsmError::InvalidMakerUrl(
            url.to_string(),
            "only https:// URLs are allowed".to_string(),
        ));
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') || authority.contains(':') {
        return Err(RsmError::InvalidMakerUrl(
            url.to_string(),
            "missing host or disallowed userinfo/port in maker_url".to_string(),
        ));
    }
    if !authority
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
        || !authority.contains('.')
        || authority.starts_with('.')
        || authority.ends_with('.')
        || authority.contains("..")
    {
        return Err(RsmError::InvalidMakerUrl(
            url.to_string(),
            "invalid ASCII hostname".to_string(),
        ));
    }
    let labels: Vec<&str> = authority.split('.').collect();
    if labels.len() < 2 {
        return Err(RsmError::InvalidMakerUrl(
            url.to_string(),
            "hostname must include a TLD".to_string(),
        ));
    }
    for label in &labels {
        if label.is_empty()
            || label.len() > 63
            || label.starts_with('-')
            || label.ends_with('-')
        {
            return Err(RsmError::InvalidMakerUrl(
                url.to_string(),
                "invalid hostname label".to_string(),
            ));
        }
    }
    let tld = *labels.last().unwrap();
    if tld.len() < 2 || !tld.bytes().all(|b| b.is_ascii_alphabetic()) {
        return Err(RsmError::InvalidMakerUrl(
            url.to_string(),
            "invalid hostname TLD".to_string(),
        ));
    }
    Ok(())
}

fn is_windows_reserved_device_name(segment: &str) -> bool {
    let base = segment.split('.').next().unwrap_or(segment).trim_end();
    matches!(
        base.to_ascii_uppercase().as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

/// Validate a relative archive path for traversal, drive letters, backslashes, Windows reserved names,
/// trailing dots/spaces, and allowed extensions.
pub fn validate_archive_path(path: &str) -> Result<EntryKind> {
    if path.is_empty() {
        return Err(RsmError::UnsafePath(
            path.to_string(),
            "empty path".to_string(),
        ));
    }
    if path.len() > MAX_PATH_LEN {
        return Err(RsmError::UnsafePath(
            path.to_string(),
            format!("path exceeds {MAX_PATH_LEN} bytes"),
        ));
    }
    if path.starts_with('/') || path.ends_with('/') {
        return Err(RsmError::UnsafePath(
            path.to_string(),
            "leading or trailing slash not allowed".to_string(),
        ));
    }
    if path.contains('\\') {
        return Err(RsmError::UnsafePath(
            path.to_string(),
            "backslashes are not allowed".to_string(),
        ));
    }
    if path.contains(':') {
        return Err(RsmError::UnsafePath(
            path.to_string(),
            "drive letters or colons are not allowed".to_string(),
        ));
    }
    if path.bytes().any(|b| b == 0 || b.is_ascii_control()) {
        return Err(RsmError::UnsafePath(
            path.to_string(),
            "control characters or NUL bytes are not allowed".to_string(),
        ));
    }
    for segment in path.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return Err(RsmError::UnsafePath(
                path.to_string(),
                format!("disallowed path segment '{segment}'"),
            ));
        }
        if segment.ends_with('.') || segment.ends_with(' ') {
            return Err(RsmError::UnsafePath(
                path.to_string(),
                format!("trailing dot or space in path segment '{segment}'"),
            ));
        }
        if is_windows_reserved_device_name(segment) {
            return Err(RsmError::UnsafePath(
                path.to_string(),
                format!("Windows reserved device name in path segment '{segment}'"),
            ));
        }
    }

    if path == MANIFEST_ENTRY_NAME {
        return Ok(EntryKind::Manifest);
    }
    if path == SIGNATURE_ENTRY_NAME {
        return Ok(EntryKind::Signature);
    }
    if path == MENU_CARD_ENTRY_NAME {
        return Ok(EntryKind::MenuCard);
    }
    if path == MENU_ART_APPROVAL_ENTRY_NAME {
        return Ok(EntryKind::MenuArtApproval);
    }
    if path == CONTACT_SHEET_ENTRY_NAME {
        return Ok(EntryKind::ContactSheet);
    }

    let ext = Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase());

    // Clean-room zero-game-byte recipe assets live strictly under `recipe/` with safe data-only extensions.
    if path.to_ascii_lowercase().starts_with("recipe/") {
        return match ext.as_deref() {
            Some(
                "json" | "bin" | "raw" | "r16" | "png" | "jpg" | "jpeg" | "webp" | "glb" | "gltf"
                | "obj" | "mtl" | "svg" | "txt" | "csv" | "geojson" | "dds" | "tga" | "tif"
                | "tiff" | "exr",
            ) => Ok(EntryKind::RecipeAsset),
            _ => Err(RsmError::DisallowedExtension(path.to_string())),
        };
    }

    match ext.as_deref() {
        Some("pak") | Some("utoc") | Some("ucas") => Ok(EntryKind::StagePak),
        Some("png") | Some("jpg") | Some("jpeg") | Some("webp") => Ok(EntryKind::MediaImage),
        _ => Err(RsmError::DisallowedExtension(path.to_string())),
    }
}

fn validate_sha256_hex(field: &str, hash: &str) -> Result<()> {
    if hash.len() != 64 || !hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return Err(RsmError::InvalidManifest(format!(
            "{field} must be 64 lowercase hex characters"
        )));
    }
    Ok(())
}

fn validate_manifest_fields(manifest: &StageManifest) -> Result<()> {
    if manifest.format_version != MANIFEST_FORMAT_VERSION {
        return Err(RsmError::InvalidManifest(format!(
            "unsupported format_version {} (expected {MANIFEST_FORMAT_VERSION})",
            manifest.format_version
        )));
    }
    validate_slug("stage_id", &manifest.stage_id)?;
    validate_slug("rally_id", &manifest.rally_id)?;

    for (name, val, max_len) in [
        ("stage_name", manifest.stage_name.as_str(), 128),
        ("rally_name", manifest.rally_name.as_str(), 128),
        ("rsm_version", manifest.rsm_version.as_str(), 64),
        ("game_build_id", manifest.game_build_id.as_str(), 64),
        ("maker_name", manifest.maker_name.as_str(), 128),
    ] {
        if val.trim().is_empty() || val.len() > max_len {
            return Err(RsmError::InvalidManifest(format!(
                "{name} must be non-empty and <= {max_len} bytes"
            )));
        }
        if val.bytes().any(|b| b.is_ascii_control()) {
            return Err(RsmError::InvalidManifest(format!(
                "{name} contains control characters"
            )));
        }
    }

    if let Some(label) = &manifest.display_label {
        if label.len() > 64 || label.bytes().any(|b| b.is_ascii_control()) {
            return Err(RsmError::InvalidManifest(
                "display_label must be <= 64 bytes with no control characters".to_string(),
            ));
        }
    }

    if let Some(url) = &manifest.maker_url {
        validate_maker_url(url)?;
    }

    if let Some(summary) = &manifest.summary {
        if summary.chars().count() > 1000 {
            return Err(RsmError::InvalidManifest(
                "summary must be <= 1000 characters".to_string(),
            ));
        }
        if summary.chars().any(|c| c.is_control() && c != '\n') {
            return Err(RsmError::InvalidManifest(
                "summary contains disallowed control characters".to_string(),
            ));
        }
    }

    if let Some(ta) = &manifest.terrain_accuracy {
        validate_terrain_accuracy_fields(ta)?;
    }

    validate_sha256_hex("build_id", &manifest.build_id)?;

    if manifest.files.is_empty() {
        return Err(RsmError::InvalidManifest(
            "manifest.files must contain at least one payload file".to_string(),
        ));
    }

    let mut seen_lower = BTreeSet::new();
    let mut media_count = 0usize;
    let mut stage_paths: Vec<&str> = Vec::new();
    let mut recipe_paths: Vec<&str> = Vec::new();
    for entry in &manifest.files {
        let kind = validate_archive_path(&entry.path)?;
        if kind == EntryKind::Manifest || kind == EntryKind::Signature {
            return Err(RsmError::InvalidManifest(
                "manifest.json and signature.sig must not be listed in manifest.files".to_string(),
            ));
        }
        if !seen_lower.insert(entry.path.to_ascii_lowercase()) {
            return Err(RsmError::InvalidManifest(format!(
                "duplicate or case-colliding file entry '{}'",
                entry.path
            )));
        }
        validate_sha256_hex(&entry.path, &entry.sha256)?;
        if entry.path.to_ascii_lowercase().starts_with("stage/") && kind != EntryKind::StagePak {
            return Err(RsmError::SandboxViolation(format!(
                "disallowed non-stage file '{}' inside stage/ directory",
                entry.path
            )));
        }
        match kind {
            EntryKind::MenuCard => {
                if entry.size > MAX_MENU_CARD_BYTES {
                    return Err(RsmError::SizeLimitExceeded(
                        entry.path.clone(),
                        entry.size,
                        MAX_MENU_CARD_BYTES,
                    ));
                }
            }
            EntryKind::MenuArtApproval => {
                if entry.size > MAX_APPROVAL_BYTES {
                    return Err(RsmError::SizeLimitExceeded(
                        entry.path.clone(),
                        entry.size,
                        MAX_APPROVAL_BYTES,
                    ));
                }
            }
            EntryKind::ContactSheet => {
                if entry.size > MAX_CONTACT_SHEET_BYTES {
                    return Err(RsmError::SizeLimitExceeded(
                        entry.path.clone(),
                        entry.size,
                        MAX_CONTACT_SHEET_BYTES,
                    ));
                }
            }
            EntryKind::MediaImage => {
                media_count += 1;
                if entry.size > MAX_MEDIA_BYTES {
                    return Err(RsmError::SizeLimitExceeded(
                        entry.path.clone(),
                        entry.size,
                        MAX_MEDIA_BYTES,
                    ));
                }
            }
            EntryKind::RecipeAsset => {
                if entry.size > MAX_RECIPE_ASSET_BYTES {
                    return Err(RsmError::SizeLimitExceeded(
                        entry.path.clone(),
                        entry.size,
                        MAX_RECIPE_ASSET_BYTES,
                    ));
                }
                recipe_paths.push(entry.path.as_str());
            }
            EntryKind::StagePak => {
                if entry.path.to_ascii_lowercase().ends_with(".pak") && entry.size > MAX_PAK_BYTES {
                    return Err(RsmError::SizeLimitExceeded(
                        entry.path.clone(),
                        entry.size,
                        MAX_PAK_BYTES,
                    ));
                }
                if entry.path.to_ascii_lowercase().ends_with(".utoc") && entry.size > MAX_UTOC_BYTES
                {
                    return Err(RsmError::SizeLimitExceeded(
                        entry.path.clone(),
                        entry.size,
                        MAX_UTOC_BYTES,
                    ));
                }
                stage_paths.push(entry.path.as_str());
            }
            EntryKind::Manifest | EntryKind::Signature => unreachable!(),
        }
    }
    if media_count > MAX_MEDIA_COUNT {
        return Err(RsmError::TooManyMediaImages(media_count, MAX_MEDIA_COUNT));
    }

    if manifest.is_recipe() {
        if !stage_paths.is_empty() {
            return Err(RsmError::SandboxViolation(
                "clean-room recipe pack (pack_kind=\"recipe\") must not contain stage/ .pak/.utoc/.ucas binaries"
                    .to_string(),
            ));
        }
        if recipe_paths.is_empty() {
            return Err(RsmError::InvalidManifest(
                "clean-room recipe pack (pack_kind=\"recipe\") must contain at least one recipe/ file"
                    .to_string(),
            ));
        }
    } else {
        if !recipe_paths.is_empty() {
            return Err(RsmError::SandboxViolation(
                "cooked pack must not contain recipe/ assets; set pack_kind=\"recipe\" for clean-room packs"
                    .to_string(),
            ));
        }
        validate_stage_triplet_paths(&manifest.rally_id, &manifest.stage_id, &stage_paths)?;
    }

    let expected_build_id = compute_build_id(&manifest.files);
    if manifest.build_id != expected_build_id {
        return Err(RsmError::ChecksumMismatch(
            "build_id".to_string(),
            expected_build_id,
            manifest.build_id.clone(),
        ));
    }

    Ok(())
}

/// Allowed stage filename stems for a `(rally_id, stage_id)` pair.
pub fn allowed_stage_stems(rally_id: &str, stage_id: &str) -> Vec<String> {
    let mut stems = vec![format!("zz_rsm_{rally_id}_{stage_id}_P")];
    if rally_id == "aveyron" && stage_id == "es5" {
        stems.push("zz_aveyron_s_es5bozouls_P".to_string());
    }
    stems
}

/// Enforce that `stage/` contains an exact 3-file triplet (`1 .pak`, `1 .utoc`, `1 .ucas`)
/// matching `stage/zz_rsm_<rally_id>_<stage_id>_P.{pak,utoc,ucas}` (blocking `_99_P` priority
/// overrides, extra files, and arbitrary stems).
pub fn validate_stage_triplet_paths(
    rally_id: &str,
    stage_id: &str,
    stage_paths: &[&str],
) -> Result<String> {
    if stage_paths.len() != 3 {
        return Err(RsmError::SandboxViolation(format!(
            "stage/ must contain an exact 3-file triplet (.pak, .utoc, .ucas), found {} stage file(s): {:?}",
            stage_paths.len(),
            stage_paths
        )));
    }
    let allowed = allowed_stage_stems(rally_id, stage_id);
    let mut matched_stem: Option<String> = None;
    let mut has_pak = false;
    let mut has_utoc = false;
    let mut has_ucas = false;

    for &p in stage_paths {
        let Some(fname) = p.strip_prefix("stage/") else {
            return Err(RsmError::SandboxViolation(format!(
                "stage payload '{p}' must be placed directly under stage/"
            )));
        };
        if fname.contains('/') {
            return Err(RsmError::SandboxViolation(format!(
                "nested subdirectories are not allowed inside stage/: '{p}'"
            )));
        }
        let Some((stem, ext)) = fname.rsplit_once('.') else {
            return Err(RsmError::SandboxViolation(format!(
                "stage payload '{p}' is missing file extension"
            )));
        };
        if !allowed.iter().any(|a| a == stem) {
            return Err(RsmError::SandboxViolation(format!(
                "stage payload stem '{stem}' is disallowed (expected one of {allowed:?})"
            )));
        }
        if let Some(prev) = &matched_stem {
            if prev != stem {
                return Err(RsmError::SandboxViolation(format!(
                    "mismatched stage triplet stems '{prev}' vs '{stem}'"
                )));
            }
        } else {
            matched_stem = Some(stem.to_string());
        }
        match ext {
            "pak" => {
                if has_pak {
                    return Err(RsmError::SandboxViolation(
                        "duplicate .pak in stage/".to_string(),
                    ));
                }
                has_pak = true;
            }
            "utoc" => {
                if has_utoc {
                    return Err(RsmError::SandboxViolation(
                        "duplicate .utoc in stage/".to_string(),
                    ));
                }
                has_utoc = true;
            }
            "ucas" => {
                if has_ucas {
                    return Err(RsmError::SandboxViolation(
                        "duplicate .ucas in stage/".to_string(),
                    ));
                }
                has_ucas = true;
            }
            _ => {
                return Err(RsmError::SandboxViolation(format!(
                    "stage payload '{p}' must use exact lowercase .pak/.utoc/.ucas extension"
                )));
            }
        }
    }

    if !(has_pak && has_utoc && has_ucas) {
        return Err(RsmError::SandboxViolation(format!(
            "incomplete stage triplet in stage/: pak={has_pak}, utoc={has_utoc}, ucas={has_ucas}"
        )));
    }

    Ok(matched_stem.unwrap())
}

/// Compute SHA-256 and byte length of a file on disk via streaming read.
pub fn hash_file(path: &Path) -> Result<(u64, String)> {
    hash_file_with_progress(path, |_| true)
}

/// Like [`hash_file`], but reads in 1 MiB chunks while SHA-256 runs on a helper thread, and
/// calls `on_progress(bytes_in_chunk)` after every chunk. Returning `false` cancels with
/// [`RsmError::Cancelled`].
pub fn hash_file_with_progress(
    path: &Path,
    on_progress: impl FnMut(u64) -> bool,
) -> Result<(u64, String)> {
    let mut file = File::open(path)?;
    sha256_pipelined(&mut file, |_| Ok(()), on_progress)
}

/// Callback for long pack checks: receives `(bytes_done, bytes_total)`; return `false` to cancel.
pub type ProgressFn<'a> = &'a (dyn Fn(u64, u64) -> bool + Sync);

const PIPE_CHUNK: usize = 1 << 20;
const PIPE_DEPTH: usize = 4;

fn read_full<R: Read + ?Sized>(reader: &mut R, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut filled = 0;
    while filled < buf.len() {
        match reader.read(&mut buf[filled..]) {
            Ok(0) => break,
            Ok(k) => filled += k,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    Ok(filled)
}

/// Stream `reader` to its end: this thread reads 1 MiB chunks (and lets `on_chunk` look at each
/// one, e.g. for size caps), a scoped helper thread runs SHA-256 on them. Reading and hashing
/// overlap, so a 2+ GB stage pack is checked about 40-70 % faster than a single-thread loop.
/// The result is byte-for-byte the same digest as `Sha256::digest(all bytes)`.
fn sha256_pipelined<R: Read + ?Sized>(
    reader: &mut R,
    mut on_chunk: impl FnMut(&[u8]) -> Result<()>,
    mut on_progress: impl FnMut(u64) -> bool,
) -> Result<(u64, String)> {
    use std::sync::mpsc::sync_channel;
    let (full_tx, full_rx) = sync_channel::<(Vec<u8>, usize)>(PIPE_DEPTH);
    let (free_tx, free_rx) = sync_channel::<Vec<u8>>(PIPE_DEPTH + 2);
    for _ in 0..=PIPE_DEPTH {
        free_tx
            .send(vec![0u8; PIPE_CHUNK])
            .expect("free buffer channel has room");
    }
    std::thread::scope(|s| {
        let back_tx = free_tx.clone();
        let hasher_thread = s.spawn(move || {
            let mut hasher = Sha256::new();
            for (buf, n) in full_rx {
                hasher.update(&buf[..n]);
                let _ = back_tx.send(buf);
            }
            hasher.finalize()
        });
        let mut total = 0u64;
        let outcome: Result<()> = (|| {
            loop {
                let mut buf = free_rx.recv().map_err(|_| {
                    RsmError::Io(std::io::Error::other("hash helper thread stopped"))
                })?;
                let n = read_full(reader, &mut buf)?;
                if n == 0 {
                    return Ok(());
                }
                on_chunk(&buf[..n])?;
                total += n as u64;
                full_tx.send((buf, n)).map_err(|_| {
                    RsmError::Io(std::io::Error::other("hash helper thread stopped"))
                })?;
                if !on_progress(n as u64) {
                    return Err(RsmError::Cancelled);
                }
            }
        })();
        drop(full_tx);
        let digest = hasher_thread.join().expect("SHA-256 helper thread panicked");
        outcome.map(|()| (total, hex::encode(digest)))
    })
}

const STOCK_UI_PATH_PREFIXES: &[&str] = &[
    "/game/data/ui/",
    "/game/data/uitextures/",
    "/game/ui/stock/",
];

/// Expected dimensions of a cooked BGRA8 custom flag texture (`100x75`, 4:3, 4 B/px = 30,000 raw pixel bytes).
pub const FLAG_BGRA8_WIDTH: u32 = 100;
pub const FLAG_BGRA8_HEIGHT: u32 = 75;
pub const FLAG_BGRA8_BPP: u32 = 4;
/// Minimum allowed uncompressed `.uasset` chunk size for a cooked custom flag texture (1 KiB).
pub const MIN_FLAG_TEXTURE_CHUNK_BYTES: u64 = 1_024;
/// Maximum allowed uncompressed `.uasset` chunk size for a cooked custom flag texture (256 KiB).
pub const MAX_FLAG_TEXTURE_CHUNK_BYTES: u64 = 256 * 1024;

/// Validate that a cooked custom flag `.uasset` uncompressed chunk size falls within `[1 KiB, 256 KiB]`.
pub fn validate_flag_chunk_size(size_bytes: u64) -> Result<()> {
    if !(MIN_FLAG_TEXTURE_CHUNK_BYTES..=MAX_FLAG_TEXTURE_CHUNK_BYTES).contains(&size_bytes) {
        return Err(RsmError::SandboxViolation(format!(
            "custom flag texture chunk size {size_bytes} B is outside allowed range [{MIN_FLAG_TEXTURE_CHUNK_BYTES}, {MAX_FLAG_TEXTURE_CHUNK_BYTES}] B (expected ~{FLAG_BGRA8_WIDTH}x{FLAG_BGRA8_HEIGHT}x{FLAG_BGRA8_BPP} BGRA8 or compressed DXT flag)"
        )));
    }
    Ok(())
}

const STOCK_UI_ASSET_PREFIXES: &[&str] = &[
    "t_rallywales",
    "t_walesrally",
    "t_rallydefrance",
    "t_alsacerally",
    "t_rallysweden",
    "t_swedenrally",
    "t_hafrensouth",
    "t_munster",
    "t_vargasen",
];

/// Returns true if a UE texture package path points to stock ACR Wales/Alsace/Sweden UI art.
pub fn is_stock_ui_package_path(path: &str) -> bool {
    let lower = path.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return false;
    }
    if STOCK_UI_PATH_PREFIXES
        .iter()
        .any(|prefix| lower.starts_with(prefix))
    {
        return true;
    }
    let asset = lower.rsplit('/').next().unwrap_or("");
    STOCK_UI_ASSET_PREFIXES
        .iter()
        .any(|prefix| asset.starts_with(prefix))
}

/// Hard ship gate on `menu_card.json`: rejects stock `/Game/Data/UI/...` Wales/Alsace/Sweden
/// textures and rejects missing custom location/stage UI texture bindings unless `dev_smoke` is true.
pub fn validate_menu_card_art(raw_json: &[u8], dev_smoke: bool) -> Result<()> {
    let _: serde_json::Value = serde_json::from_slice(raw_json)?;
    if dev_smoke {
        return Ok(());
    }

    let card: rsm_registry::MenuCard = serde_json::from_slice(raw_json).map_err(|e| {
        RsmError::InvalidManifest(format!(
            "menu_card.json rejected by custom menu art gate (pass --dev-smoke only for internal tests): {e}"
        ))
    })?;

    for (slot, entry_opt) in [
        ("location.logo", card.location.logo.as_ref()),
        ("location.background", card.location.background.as_ref()),
    ] {
        let Some(entry) = entry_opt else {
            return Err(RsmError::InvalidManifest(format!(
                "menu_card.json missing required custom {slot} texture (pass --dev-smoke only for internal tests)"
            )));
        };
        if entry.package_path.trim().is_empty() || is_stock_ui_package_path(&entry.package_path) {
            return Err(RsmError::InvalidManifest(format!(
                "menu_card.json {slot} references forbidden stock UI texture '{}'",
                entry.package_path
            )));
        }
    }

    if let Some(ls) = card.loading_screen.as_ref() {
        if is_stock_ui_package_path(&ls.package_path) {
            return Err(RsmError::InvalidManifest(format!(
                "menu_card.json loading_screen references forbidden stock UI texture '{}'",
                ls.package_path
            )));
        }
    }

    match (
        card.location.country_row.as_deref(),
        card.location.custom_country.as_ref(),
    ) {
        (Some(_), Some(_)) => {
            return Err(RsmError::InvalidManifest(
                "menu_card.json location.country_row and location.custom_country are mutually exclusive"
                    .to_string(),
            ));
        }
        (Some(cr), None) => {
            if cr.trim().is_empty() {
                return Err(RsmError::InvalidManifest(
                    "menu_card.json location.country_row cannot be empty".to_string(),
                ));
            }
        }
        (None, Some(cc)) => {
            rsm_registry::menu_card::validate_custom_country_fields(cc)
                .map_err(|e| RsmError::InvalidManifest(format!("menu_card.json {e}")))?;
            if is_stock_ui_package_path(&cc.flag.package_path) {
                return Err(RsmError::InvalidManifest(format!(
                    "menu_card.json location.custom_country.flag references forbidden stock UI texture '{}'",
                    cc.flag.package_path
                )));
            }
        }
        (None, None) => {}
    }

    if card.tracks_textures.is_empty() {
        return Err(RsmError::InvalidManifest(
            "menu_card.json tracks_textures is empty: custom stage UI textures are required (pass --dev-smoke only for internal tests)".to_string(),
        ));
    }

    let mut tex_rows: BTreeSet<&str> = BTreeSet::new();
    for tex in &card.tracks_textures {
        if tex.package_path.trim().is_empty() || is_stock_ui_package_path(&tex.package_path) {
            return Err(RsmError::InvalidManifest(format!(
                "menu_card.json tracks_textures row '{}' references forbidden stock UI texture '{}'",
                tex.row_name, tex.package_path
            )));
        }
        tex_rows.insert(tex.row_name.as_str());
    }

    for (field, row_opt) in [
        ("track.map_texture_row", card.track.map_texture_row.as_deref()),
        ("track.track_image_row", card.track.track_image_row.as_deref()),
        (
            "track.lobby_track_image_row",
            card.track.lobby_track_image_row.as_deref(),
        ),
    ] {
        let Some(row) = row_opt else {
            return Err(RsmError::InvalidManifest(format!(
                "menu_card.json missing required custom stage UI binding '{field}'"
            )));
        };
        if !tex_rows.contains(row) {
            return Err(RsmError::InvalidManifest(format!(
                "menu_card.json '{field}' ('{row}') not found in tracks_textures"
            )));
        }
    }

    for variant in &card.variants {
        for (field, row_opt) in [
            ("variant_image_row", variant.variant_image_row.as_deref()),
            (
                "lobby_variant_image_row",
                variant.lobby_variant_image_row.as_deref(),
            ),
            ("map_small_row", variant.map_small_row.as_deref()),
            ("elevation_map_row", variant.elevation_map_row.as_deref()),
        ] {
            let Some(row) = row_opt else {
                return Err(RsmError::InvalidManifest(format!(
                    "menu_card.json variant '{}' missing required custom stage UI binding '{field}'",
                    variant.row_name
                )));
            };
            if !tex_rows.contains(row) {
                return Err(RsmError::InvalidManifest(format!(
                    "menu_card.json variant '{}' '{field}' ('{row}') not found in tracks_textures",
                    variant.row_name
                )));
            }
        }
    }

    Ok(())
}

const FORBIDDEN_UTOC_EXTENSIONS: &[&str] = &[
    "exe", "dll", "bat", "ps1", "cmd", "vbs", "lua", "asi", "uplugin", "so", "py", "sh", "js",
    "msi", "scr", "com", "pif", "reg", "dylib", "jar",
];

const FORBIDDEN_ZEN_NAMES_LOWER: &[&str] = &[
    "executeconsolecommand",
    "launchurl",
    "fplatformprocess",
    "createproc",
    "pythonscriptplugin",
    "luamachine",
    "webbrowser",
    "httpmodule",
];

fn is_safe_ue_segment(seg: &str) -> bool {
    !seg.is_empty()
        && seg.len() <= 64
        && seg
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// Build the exact positive allowlist of `/Game/<prefix>` paths permitted inside a stage's `.utoc`.
/// Strictly confines packages to `/Game/RSM/<rally_id>/<stage_id>/` (and optionally
/// `/Game/RSM/<rally_id>/<level.row_name>/` or `/Game/RSM/<rally_id>/ui/` when bound by `menu_card`),
/// NEVER expanding via attacker-controlled `card.location.row_name`.
/// Narrow legacy allowlist (`/Game/Aveyron/` and `/Game/AveyronOwnVeg/`) applies ONLY for `aveyron`/`es5`.
pub fn allowed_utoc_game_prefixes(
    rally_id: &str,
    stage_id: &str,
    menu_card: Option<&rsm_registry::MenuCard>,
) -> Vec<String> {
    let rally_lower = rally_id.to_ascii_lowercase();
    let stage_lower = stage_id.to_ascii_lowercase();
    let mut allowed = vec![format!("rsm/{rally_lower}/{stage_lower}/")];

    if let Some(card) = menu_card {
        let level_row_lower = card.level.row_name.trim().to_ascii_lowercase();
        if is_safe_ue_segment(&level_row_lower) {
            let p = format!("rsm/{rally_lower}/{level_row_lower}/");
            if !allowed.contains(&p) {
                allowed.push(p);
            }
        }
        // Allow shared rally UI folder ONLY under the stage's own `rally_id` if menu_card explicitly binds logo/bg there
        let rally_ui = format!("/game/rsm/{rally_lower}/ui/");
        let uses_rally_ui = card
            .location
            .logo
            .as_ref()
            .is_some_and(|t| t.package_path.to_ascii_lowercase().starts_with(&rally_ui))
            || card
                .location
                .background
                .as_ref()
                .is_some_and(|t| t.package_path.to_ascii_lowercase().starts_with(&rally_ui))
            || card
                .location
                .custom_country
                .as_ref()
                .is_some_and(|cc| cc.flag.package_path.to_ascii_lowercase().starts_with(&rally_ui));
        if uses_rally_ui {
            let ui_prefix = format!("rsm/{rally_lower}/ui/");
            if !allowed.contains(&ui_prefix) {
                allowed.push(ui_prefix);
            }
        }
    }

    // Explicit legacy allowlist ONLY for the original Aveyron ES5 build (`aveyron`/`es5`).
    if rally_lower == "aveyron" && stage_lower == "es5" {
        allowed.push("aveyron/".to_string());
        allowed.push("aveyronownveg/".to_string());
    }

    allowed
}

/// Validate `menu_card.json` `level.package_path` is strictly confined to the allowed stage prefix.
pub fn validate_menu_card_level_prefix(
    rally_id: &str,
    stage_id: &str,
    card: &rsm_registry::MenuCard,
) -> Result<()> {
    let pkg = card.level.package_path.trim();
    if pkg.contains("..") || pkg.contains('\\') || pkg.contains(':') {
        return Err(RsmError::SandboxViolation(format!(
            "menu_card.json level.package_path '{pkg}' contains unsafe path characters"
        )));
    }
    let lower = pkg.to_ascii_lowercase();
    let Some(game_rel) = lower.strip_prefix("/game/") else {
        return Err(RsmError::SandboxViolation(format!(
            "menu_card.json level.package_path '{pkg}' must start with /Game/"
        )));
    };
    let allowed = allowed_utoc_game_prefixes(rally_id, stage_id, Some(card));
    if !allowed.iter().any(|p| game_rel.starts_with(p)) {
        return Err(RsmError::SandboxViolation(format!(
            "menu_card.json level.package_path '{pkg}' escapes allowed stage root {allowed:?}"
        )));
    }
    if let Some(cc) = card.location.custom_country.as_ref() {
        let flag_pkg = cc.flag.package_path.trim();
        if flag_pkg.contains("..") || flag_pkg.contains('\\') || flag_pkg.contains(':') {
            return Err(RsmError::SandboxViolation(format!(
                "menu_card.json location.custom_country.flag.package_path '{flag_pkg}' contains unsafe path characters"
            )));
        }
        let flag_lower = flag_pkg.to_ascii_lowercase();
        let Some(flag_game_rel) = flag_lower.strip_prefix("/game/") else {
            return Err(RsmError::SandboxViolation(format!(
                "menu_card.json location.custom_country.flag.package_path '{flag_pkg}' must start with /Game/"
            )));
        };
        if !allowed.iter().any(|p| flag_game_rel.starts_with(p)) {
            return Err(RsmError::SandboxViolation(format!(
                "menu_card.json location.custom_country.flag.package_path '{flag_pkg}' escapes allowed stage root {allowed:?}"
            )));
        }
    }
    Ok(())
}

/// Layer 1 Deep Pure-Rust `.utoc` Sandbox Validator.
/// Parses the UE5 IoStore `.utoc` header, `TocChunkIds`, and `FIoDirectoryIndexResource` directly
/// from memory and hard-rejects:
/// - Corrupt/unparseable/empty/encrypted/unindexed `.utoc` containers (fail-closed!)
/// - Any forbidden/executable extension (`.exe`, `.dll`, `.bat`, `.ps1`, `.lua`, `.asi`, `.uplugin`, ...)
/// - Any path traversal (`..`), drive letter, backslash, or non-`acr/Content/` mount
/// - Any UE package path escaping the stage's allowed `/Game/RSM/<rally_id>/<stage_id>/` root
/// - Any unindexed chunk or `TocChunkIds` `FPackageId` mismatch against `CityHash64(UTF-16LE(lowercase("/Game/<rel_without_ext>")))`.
pub fn validate_utoc_sandbox(
    utoc_name: &str,
    utoc_bytes: &[u8],
    rally_id: &str,
    stage_id: &str,
    menu_card: Option<&rsm_registry::MenuCard>,
    dev_smoke: bool,
) -> Result<usize> {
    let (count, _, _, _) = validate_utoc_sandbox_detailed(
        utoc_name,
        utoc_bytes,
        rally_id,
        stage_id,
        menu_card,
        dev_smoke,
    )?;
    Ok(count)
}

#[allow(clippy::type_complexity)]
fn validate_utoc_sandbox_detailed(
    utoc_name: &str,
    utoc_bytes: &[u8],
    rally_id: &str,
    stage_id: &str,
    menu_card: Option<&rsm_registry::MenuCard>,
    dev_smoke: bool,
) -> Result<(
    usize,
    Option<rsm_registry::UtocSandboxInfo>,
    BTreeSet<u64>,
    BTreeMap<usize, &'static str>,
)> {
    let info = match rsm_registry::parse_utoc_sandbox_info_from_bytes(utoc_bytes) {
        Ok(parsed) => parsed,
        Err(e) => {
            if dev_smoke {
                return Ok((0, None, BTreeSet::new(), BTreeMap::new()));
            }
            return Err(RsmError::SandboxViolation(format!(
                "{utoc_name}: failed to parse UE5 IoStore .utoc ({e})"
            )));
        }
    };

    let mount_norm = info.mount_point.replace('\\', "/");
    let mount_after_rel = mount_norm
        .strip_prefix("../../../")
        .or_else(|| mount_norm.strip_prefix("../../.."))
        .unwrap_or(&mount_norm);
    let mount_trimmed = mount_after_rel.trim_matches('/');
    if mount_trimmed.contains("..")
        || mount_trimmed.contains(':')
        || mount_trimmed
            .bytes()
            .any(|b| b == 0 || b.is_ascii_control())
    {
        return Err(RsmError::SandboxViolation(format!(
            "{utoc_name}: unsafe .utoc mount point '{}'",
            info.mount_point
        )));
    }

    let allowed = allowed_utoc_game_prefixes(rally_id, stage_id, menu_card);
    let mut indexed_chunks: BTreeMap<usize, u64> = BTreeMap::new();
    let mut indexed_game_rel_to_chunk: BTreeMap<String, usize> = BTreeMap::new();
    let mut allowed_pkg_ids: BTreeSet<u64> = BTreeSet::new();

    for (raw_rel, user_data) in &info.dir_files {
        if raw_rel.is_empty()
            || raw_rel.contains('\\')
            || raw_rel.contains(':')
            || raw_rel.bytes().any(|b| b == 0 || b.is_ascii_control())
        {
            return Err(RsmError::SandboxViolation(format!(
                "{utoc_name}: unsafe internal path '{raw_rel}'"
            )));
        }
        for seg in raw_rel.split('/') {
            if seg.is_empty() || seg == "." || seg == ".." {
                return Err(RsmError::SandboxViolation(format!(
                    "{utoc_name}: path traversal or empty segment in '{raw_rel}'"
                )));
            }
        }
        if let Some(ext) = Path::new(raw_rel).extension().and_then(|e| e.to_str()) {
            let ext_lower = ext.to_ascii_lowercase();
            if FORBIDDEN_UTOC_EXTENSIONS.contains(&ext_lower.as_str()) {
                return Err(RsmError::SandboxViolation(format!(
                    "{utoc_name}: forbidden executable/script extension in '{raw_rel}'"
                )));
            }
        }

        let joined = if mount_trimmed.is_empty() {
            raw_rel.to_string()
        } else {
            format!("{mount_trimmed}/{raw_rel}")
        };
        let joined_lower = joined.to_ascii_lowercase();
        let Some(game_rel) = joined_lower.strip_prefix("acr/content/") else {
            return Err(RsmError::SandboxViolation(format!(
                "{utoc_name}: package '{joined}' is outside acr/Content/ (blocked by stage sandbox)"
            )));
        };

        if !allowed.iter().any(|prefix| game_rel.starts_with(prefix)) {
            return Err(RsmError::SandboxViolation(format!(
                "{utoc_name}: package '/Game/{game_rel}' escapes allowed stage root {allowed:?}"
            )));
        }

        let no_ext = match game_rel.rfind('.') {
            Some(dot) if dot > game_rel.rfind('/').unwrap_or(0) => &game_rel[..dot],
            _ => game_rel,
        };
        let pkg_path = format!("/game/{no_ext}");
        let pkg_id = rsm_registry::ue_package_id(&pkg_path);
        allowed_pkg_ids.insert(pkg_id);
        let chunk_idx = *user_data as usize;
        if chunk_idx >= info.chunk_ids.len() {
            return Err(RsmError::SandboxViolation(format!(
                "{utoc_name}: directory index entry '{raw_rel}' references out-of-bounds chunk #{chunk_idx}"
            )));
        }
        indexed_chunks.insert(chunk_idx, pkg_id);
        indexed_game_rel_to_chunk.insert(game_rel.to_string(), chunk_idx);
    }

    // Cross-check EVERY TocChunkId against FIoDirectoryIndexResource (blocks hidden unindexed chunks & hash spoofing!)
    for (idx, cid) in info.chunk_ids.iter().enumerate() {
        let chunk_type = cid[11];
        let raw_id_le = u64::from_le_bytes(cid[0..8].try_into().unwrap());
        if chunk_type == rsm_registry::iostore::CHUNK_TYPE_CONTAINER_HEADER {
            if raw_id_le != info.container_id {
                return Err(RsmError::SandboxViolation(format!(
                    "{utoc_name}: ContainerHeader chunk #{idx} id {raw_id_le:#018x} != container_id {:#018x}",
                    info.container_id
                )));
            }
            continue;
        }
        let Some(&expected_pkg_id) = indexed_chunks.get(&idx) else {
            return Err(RsmError::SandboxViolation(format!(
                "{utoc_name}: unindexed hidden chunk #{idx} (type={chunk_type}, id={raw_id_le:#018x}) not present in directory index"
            )));
        };
        if raw_id_le != expected_pkg_id {
            return Err(RsmError::SandboxViolation(format!(
                "{utoc_name}: chunk #{idx} FPackageId {raw_id_le:#018x} does not match indexed path hash {expected_pkg_id:#018x}"
            )));
        }
    }

    // Verify custom_country cooked flag .uasset presence, chunk type, and size bounds `[1 KiB, 256 KiB]`
    // and record the chunk index for lightweight Zen NameMap `"texture2d"` verification during `.ucas` scan.
    let mut required_zen_names: BTreeMap<usize, &'static str> = BTreeMap::new();
    if !dev_smoke {
        if let Some(cc) = menu_card.and_then(|c| c.location.custom_country.as_ref()) {
            let flag_lower = cc.flag.package_path.trim().to_ascii_lowercase();
            let Some(flag_rel_no_ext) = flag_lower.strip_prefix("/game/") else {
                return Err(RsmError::SandboxViolation(format!(
                    "{utoc_name}: custom_country.flag.package_path '{}' must start with /Game/",
                    cc.flag.package_path
                )));
            };
            let expected_uasset = format!("{flag_rel_no_ext}.uasset");
            let Some(&flag_chunk_idx) = indexed_game_rel_to_chunk.get(&expected_uasset) else {
                return Err(RsmError::SandboxViolation(format!(
                    "{utoc_name}: custom_country.flag.package_path '{}' missing expected cooked asset '/Game/{expected_uasset}' in .utoc",
                    cc.flag.package_path
                )));
            };
            let chunk_type = info.chunk_ids[flag_chunk_idx][11];
            if chunk_type != rsm_registry::iostore::CHUNK_TYPE_EXPORT_BUNDLE_DATA {
                return Err(RsmError::SandboxViolation(format!(
                    "{utoc_name}: custom_country.flag asset '/Game/{expected_uasset}' has unexpected chunk type {chunk_type} (expected ExportBundleData)"
                )));
            }
            let flag_size = info
                .offset_lengths
                .get(flag_chunk_idx)
                .map(|&(_, len)| len)
                .unwrap_or(0);
            validate_flag_chunk_size(flag_size)?;
            required_zen_names.insert(flag_chunk_idx, "texture2d");
        }
    }

    let count = info.dir_files.len();
    Ok((count, Some(info), allowed_pkg_ids, required_zen_names))
}

/// Pack a `.rsmstage` ZIP64 STORE archive from a `PackSpec` on the default `release` channel.
/// Enforces the custom menu art ship gate, Layer 1 `.utoc` sandbox, and Menu Art Contact Sheet Approval Gate.
pub fn pack_stage(spec: &PackSpec, output_path: &Path) -> Result<StageManifest> {
    pack_stage_with_options(spec, output_path, &PackOptions::default())
}

/// Pack a `.rsmstage` ZIP64 STORE archive on the `draft` channel for local ACR test drives
/// (enforces Layer 1 `.utoc` sandbox & custom menu art gate, does not require menu art approval).
pub fn pack_stage_draft(spec: &PackSpec, output_path: &Path) -> Result<StageManifest> {
    pack_stage_with_options(
        spec,
        output_path,
        &PackOptions {
            channel: StageChannel::Draft,
            ..Default::default()
        },
    )
}

/// Pack a `.rsmstage` ZIP64 STORE archive with explicit channel, menu art approval paths, and options.
pub fn pack_stage_with_options(
    spec: &PackSpec,
    output_path: &Path,
    options: &PackOptions,
) -> Result<StageManifest> {
    if spec.files.is_empty() {
        return Err(RsmError::InvalidManifest(
            "cannot pack stage with zero files".to_string(),
        ));
    }

    // Collect effective files (starting from spec.files, potentially appending embedded approval + contact sheet).
    let mut effective_files: Vec<(String, PathBuf)> = spec.files.clone();
    let mut validated_approval: Option<MenuArtApproval> = None;

    if options.channel == StageChannel::Draft {
        if effective_files
            .iter()
            .any(|(rel, _)| rel == MENU_ART_APPROVAL_ENTRY_NAME || rel == CONTACT_SHEET_ENTRY_NAME)
        {
            return Err(RsmError::MenuArtApprovalFailed(
                "draft builds must not embed meta/menu_art_approval.json or meta/contact_sheet_menu_art.jpg; pack with --release instead".to_string(),
            ));
        }
    } else if !options.dev_smoke {
        // Release channel Menu Art Contact Sheet Approval Gate (hard-fails if missing or 1 byte mismatched)
        let explicit_spec_approval = effective_files
            .iter()
            .find(|(rel, _)| rel == MENU_ART_APPROVAL_ENTRY_NAME)
            .map(|(_, p)| p.clone());
        let resolved_approval = options
            .approval_path
            .clone()
            .or_else(|| {
                options
                    .ui_art_dir
                    .as_ref()
                    .map(|d| d.join(DEFAULT_APPROVAL_FILENAME))
                    .filter(|p| p.is_file())
            })
            .or(explicit_spec_approval);

        let Some(approval_path) = resolved_approval else {
            return Err(RsmError::MenuArtApprovalFailed(
                "release build requires menu_art_approval.json (pass --approval <path> or --ui-art-dir <dir>, or pass --draft for local dev test builds)".to_string(),
            ));
        };

        let approval = MenuArtApproval::parse_and_validate_file(&approval_path)?;

        let explicit_spec_sheet = effective_files
            .iter()
            .find(|(rel, _)| rel == CONTACT_SHEET_ENTRY_NAME)
            .map(|(_, p)| p.clone());
        let resolved_contact_sheet = options
            .contact_sheet_path
            .clone()
            .or_else(|| {
                options
                    .ui_art_dir
                    .as_ref()
                    .map(|d| d.join(DEFAULT_CONTACT_SHEET_FILENAME))
                    .filter(|p| p.is_file())
            })
            .or_else(|| {
                approval_path
                    .parent()
                    .map(|d| d.join(DEFAULT_CONTACT_SHEET_FILENAME))
                    .filter(|p| p.is_file())
            })
            .or(explicit_spec_sheet);

        let Some(contact_sheet_path) = resolved_contact_sheet else {
            return Err(RsmError::MenuArtApprovalFailed(format!(
                "release build requires contact_sheet_menu_art.jpg matching approval contact_sheet_sha256 ({})",
                approval.contact_sheet_sha256
            )));
        };

        approval.verify_contact_sheet_file(&contact_sheet_path)?;

        if let Some(ui_dir) = &options.ui_art_dir {
            approval.verify_ui_art_dir(ui_dir)?;
        } else if let Some(parent) = approval_path.parent() {
            approval.verify_present_art_in_dir(parent)?;
        }

        if !effective_files
            .iter()
            .any(|(rel, _)| rel == MENU_ART_APPROVAL_ENTRY_NAME)
        {
            effective_files.push((MENU_ART_APPROVAL_ENTRY_NAME.to_string(), approval_path));
        }
        if !effective_files
            .iter()
            .any(|(rel, _)| rel == CONTACT_SHEET_ENTRY_NAME)
        {
            effective_files.push((CONTACT_SHEET_ENTRY_NAME.to_string(), contact_sheet_path));
        }

        validated_approval = Some(approval);
    }

    let mut entries = Vec::with_capacity(effective_files.len());
    let mut seen_paths_lower = BTreeSet::new();
    let mut media_count = 0usize;
    let mut parsed_menu_card: Option<rsm_registry::MenuCard> = None;
    let mut pak_disk_files: Vec<(String, PathBuf)> = Vec::new();
    let mut utoc_disk_files: Vec<(String, PathBuf)> = Vec::new();
    let mut ucas_disk_files: BTreeMap<String, PathBuf> = BTreeMap::new();
    let mut in_memory_overrides: BTreeMap<String, Vec<u8>> = BTreeMap::new();

    for (rel_path, disk_path) in &effective_files {
        let kind = validate_archive_path(rel_path)?;
        if kind == EntryKind::Manifest || kind == EntryKind::Signature {
            return Err(RsmError::InvalidManifest(
                "do not pass manifest.json or signature.sig in PackSpec.files; manifest is generated automatically and signing uses `rsm-packer sign`"
                    .to_string(),
            ));
        }
        if !seen_paths_lower.insert(rel_path.to_ascii_lowercase()) {
            return Err(RsmError::InvalidManifest(format!(
                "duplicate or case-colliding archive path '{rel_path}'"
            )));
        }

        match kind {
            EntryKind::MenuCard => {
                let raw = std::fs::read(disk_path)?;
                if raw.len() as u64 > MAX_MENU_CARD_BYTES {
                    return Err(RsmError::SizeLimitExceeded(
                        rel_path.clone(),
                        raw.len() as u64,
                        MAX_MENU_CARD_BYTES,
                    ));
                }
                validate_menu_card_art(&raw, options.dev_smoke)?;
                let mut stamped =
                    stamp_menu_card_json(&raw, options.channel, validated_approval.as_ref())?;
                if let Some(ta) = &options.terrain_accuracy {
                    stamped = stamp_terrain_accuracy_if_missing(&stamped, ta)?;
                }
                if stamped.len() as u64 > MAX_MENU_CARD_BYTES {
                    return Err(RsmError::SizeLimitExceeded(
                        rel_path.clone(),
                        stamped.len() as u64,
                        MAX_MENU_CARD_BYTES,
                    ));
                }
                parsed_menu_card = serde_json::from_slice(&stamped).ok();
                if !options.dev_smoke {
                    if let Some(card) = parsed_menu_card.as_ref() {
                        validate_menu_card_level_prefix(&spec.rally_id, &spec.stage_id, card)?;
                    }
                }
                let size = stamped.len() as u64;
                let sha256 = sha256_bytes_hex(&stamped);
                in_memory_overrides.insert(rel_path.clone(), stamped);
                entries.push(ManifestFileEntry {
                    path: rel_path.clone(),
                    size,
                    sha256,
                });
            }
            EntryKind::MenuArtApproval => {
                let (size, sha256) = hash_file(disk_path)?;
                if size > MAX_APPROVAL_BYTES {
                    return Err(RsmError::SizeLimitExceeded(
                        rel_path.clone(),
                        size,
                        MAX_APPROVAL_BYTES,
                    ));
                }
                entries.push(ManifestFileEntry {
                    path: rel_path.clone(),
                    size,
                    sha256,
                });
            }
            EntryKind::ContactSheet => {
                let (size, sha256) = hash_file(disk_path)?;
                if size > MAX_CONTACT_SHEET_BYTES {
                    return Err(RsmError::SizeLimitExceeded(
                        rel_path.clone(),
                        size,
                        MAX_CONTACT_SHEET_BYTES,
                    ));
                }
                entries.push(ManifestFileEntry {
                    path: rel_path.clone(),
                    size,
                    sha256,
                });
            }
            EntryKind::MediaImage => {
                let (size, sha256) = hash_file(disk_path)?;
                media_count += 1;
                if size > MAX_MEDIA_BYTES {
                    return Err(RsmError::SizeLimitExceeded(
                        rel_path.clone(),
                        size,
                        MAX_MEDIA_BYTES,
                    ));
                }
                entries.push(ManifestFileEntry {
                    path: rel_path.clone(),
                    size,
                    sha256,
                });
            }
            EntryKind::RecipeAsset => {
                let (size, sha256) = hash_file(disk_path)?;
                if size > MAX_RECIPE_ASSET_BYTES {
                    return Err(RsmError::SizeLimitExceeded(
                        rel_path.clone(),
                        size,
                        MAX_RECIPE_ASSET_BYTES,
                    ));
                }
                if rel_path.eq_ignore_ascii_case(RECIPE_JSON_ENTRY_NAME) {
                    let raw = std::fs::read(disk_path)?;
                    if raw.len() as u64 > MAX_RECIPE_JSON_BYTES {
                        return Err(RsmError::SizeLimitExceeded(
                            rel_path.clone(),
                            raw.len() as u64,
                            MAX_RECIPE_JSON_BYTES,
                        ));
                    }
                    let _: RecipeSpec = serde_json::from_slice(&raw)?;
                }
                entries.push(ManifestFileEntry {
                    path: rel_path.clone(),
                    size,
                    sha256,
                });
            }
            EntryKind::StagePak => {
                let (size, sha256) = hash_file(disk_path)?;
                let lower = rel_path.to_ascii_lowercase();
                if lower.ends_with(".pak") {
                    if size > MAX_PAK_BYTES {
                        return Err(RsmError::SizeLimitExceeded(
                            rel_path.clone(),
                            size,
                            MAX_PAK_BYTES,
                        ));
                    }
                    pak_disk_files.push((rel_path.clone(), disk_path.clone()));
                } else if lower.ends_with(".utoc") {
                    if size > MAX_UTOC_BYTES {
                        return Err(RsmError::SizeLimitExceeded(
                            rel_path.clone(),
                            size,
                            MAX_UTOC_BYTES,
                        ));
                    }
                    utoc_disk_files.push((rel_path.clone(), disk_path.clone()));
                } else if lower.ends_with(".ucas") {
                    ucas_disk_files.insert(lower, disk_path.clone());
                }
                entries.push(ManifestFileEntry {
                    path: rel_path.clone(),
                    size,
                    sha256,
                });
            }
            EntryKind::Manifest | EntryKind::Signature => unreachable!(),
        }
    }

    // Verify .pak empty stub (<= 64 KiB, 0 mounted files)
    for (rel_path, disk_path) in &pak_disk_files {
        let pak_bytes = std::fs::read(disk_path)?;
        rsm_registry::validate_empty_pak_stub_bytes(&pak_bytes).map_err(|e| {
            RsmError::SandboxViolation(format!("{rel_path}: {e}"))
        })?;
    }

    // Run Layer 1 Deep .utoc + .ucas Sandbox check on every .utoc before emitting the archive
    for (rel_path, disk_path) in &utoc_disk_files {
        let utoc_bytes = std::fs::read(disk_path)?;
        let (_, info_opt, allowed_pkg_ids, required_zen_names) = validate_utoc_sandbox_detailed(
            rel_path,
            &utoc_bytes,
            &spec.rally_id,
            &spec.stage_id,
            parsed_menu_card.as_ref(),
            options.dev_smoke,
        )?;
        if let Some(info) = info_opt {
            let expected_ucas_lower = format!(
                "{}.ucas",
                rel_path
                    .to_ascii_lowercase()
                    .trim_end_matches(".utoc")
            );
            if let Some(ucas_path) = ucas_disk_files.get(&expected_ucas_lower) {
                let mut ucas_file = File::open(ucas_path)?;
                rsm_registry::scan_ucas_zen_packages_with_required_names(
                    &info,
                    &mut ucas_file,
                    0,
                    &allowed_pkg_ids,
                    FORBIDDEN_ZEN_NAMES_LOWER,
                    &required_zen_names,
                )
                .map_err(|e| RsmError::SandboxViolation(format!("{rel_path} (.ucas scan): {e}")))?;
            }
        }
    }

    if media_count > MAX_MEDIA_COUNT {
        return Err(RsmError::TooManyMediaImages(media_count, MAX_MEDIA_COUNT));
    }

    // Sort deterministically by path for canonical output.
    entries.sort_by(|a, b| a.path.cmp(&b.path));
    let build_id = compute_build_id(&entries);

    let resolved_terrain_accuracy = options
        .terrain_accuracy
        .clone()
        .or_else(|| parsed_menu_card.as_ref().and_then(|c| c.terrain_accuracy.clone()));

    let manifest = StageManifest {
        format_version: MANIFEST_FORMAT_VERSION,
        stage_id: spec.stage_id.clone(),
        rally_id: spec.rally_id.clone(),
        stage_name: spec.stage_name.clone(),
        rally_name: spec.rally_name.clone(),
        build_number: spec.build_number,
        build_id,
        display_label: spec.display_label.clone(),
        rsm_version: spec.rsm_version.clone(),
        game_build_id: spec.game_build_id.clone(),
        maker_name: spec.maker_name.clone(),
        maker_url: spec.maker_url.clone(),
        summary: spec.summary.clone(),
        legacy_replaces: spec.legacy_replaces.clone(),
        location_id: options.location_id.clone(),
        stage_order: options.stage_order,
        pack_kind: if options.pack_kind == PackKind::Recipe {
            Some(PackKind::Recipe)
        } else {
            None
        },
        terrain_accuracy: resolved_terrain_accuracy,
        files: entries,
    };

    validate_manifest_fields(&manifest)?;

    let manifest_bytes = serde_json::to_vec_pretty(&manifest)?;
    if manifest_bytes.len() as u64 > MAX_MANIFEST_BYTES {
        return Err(RsmError::SizeLimitExceeded(
            MANIFEST_ENTRY_NAME.to_string(),
            manifest_bytes.len() as u64,
            MAX_MANIFEST_BYTES,
        ));
    }

    if let Some(parent) = output_path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }

    let disk_map: BTreeMap<&str, &Path> = effective_files
        .iter()
        .map(|(rel, p)| (rel.as_str(), p.as_path()))
        .collect();

    let out_file = File::create(output_path)?;
    let mut writer = ZipWriter::new(out_file);

    // ZIP64 STORE options (CompressionMethod::Stored + large_file(true))
    let store_opts = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Stored)
        .large_file(true);

    writer.start_file(MANIFEST_ENTRY_NAME, store_opts)?;
    writer.write_all(&manifest_bytes)?;

    let mut copy_buf = [0u8; 64 * 1024];
    for entry in &manifest.files {
        writer.start_file(&entry.path, store_opts)?;
        if let Some(mem_bytes) = in_memory_overrides.get(&entry.path) {
            writer.write_all(mem_bytes)?;
        } else {
            let src_path = disk_map[entry.path.as_str()];
            let mut src = BufReader::new(File::open(src_path)?);
            loop {
                let n = src.read(&mut copy_buf)?;
                if n == 0 {
                    break;
                }
                writer.write_all(&copy_buf[..n])?;
            }
        }
    }

    writer.finish()?;
    Ok(manifest)
}

/// Read bounded bytes from a reader, failing with `SizeLimitExceeded` if more than `limit` bytes are present.
fn read_bounded<R: Read>(mut reader: R, name: &str, limit: u64) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut limited = (&mut reader).take(limit.saturating_add(1));
    limited.read_to_end(&mut out)?;
    if out.len() as u64 > limit {
        return Err(RsmError::SizeLimitExceeded(
            name.to_string(),
            out.len() as u64,
            limit,
        ));
    }
    Ok(out)
}

/// Strictly validate an untrusted `.rsmstage` archive:
/// - Rejects path traversal, drive letters, backslashes, symlinks, disallowed extensions/executables.
/// - Enforces size caps (`manifest.json` <= 256 KB, `menu_card.json` <= 1 MB, media <= 10 MB each, max 3 images).
/// - Verifies 1-to-1 correspondence between archive entries and `manifest.files`.
/// - Verifies exact uncompressed size and SHA-256 of every entry and recomputed canonical `build_id`.
/// - Verifies Layer 1 `.utoc` sandbox, Layer 2 Ed25519 signature (if present), and embedded Menu Art Approval + contact sheet SHA-256 (if present).
pub fn validate_rsmstage(archive_path: &Path) -> Result<ValidatedPack> {
    validate_rsmstage_with_options(archive_path, ValidateOptions::default())
}

/// Strictly validate an untrusted `.rsmstage` archive with explicit `ValidateOptions`.
pub fn validate_rsmstage_with_options(
    archive_path: &Path,
    options: ValidateOptions,
) -> Result<ValidatedPack> {
    validate_rsmstage_with_progress(archive_path, options, &|_, _| true)
}

/// Exactly the same checks as [`validate_rsmstage_with_options`], with a progress callback
/// `(payload_bytes_checked, payload_bytes_total)` that may return `false` to cancel
/// ([`RsmError::Cancelled`]). Big stage files are hashed with reading and SHA-256 overlapped.
pub fn validate_rsmstage_with_progress(
    archive_path: &Path,
    options: ValidateOptions,
    progress: ProgressFn<'_>,
) -> Result<ValidatedPack> {
    let dev_smoke = options.dev_smoke;
    let file = File::open(archive_path)?;
    let mut archive = ZipArchive::new(file)?;

    // Pass 1: inspect every zip entry name & type before trusting anything.
    let mut archive_entries: BTreeMap<String, usize> = BTreeMap::new();
    let mut seen_lower_names: BTreeSet<String> = BTreeSet::new();
    let mut manifest_index: Option<usize> = None;
    let mut signature_index: Option<usize> = None;

    for i in 0..archive.len() {
        let entry = archive.by_index_raw(i)?;
        let raw_name = entry.name().to_string();

        // Reject non-STORE compression (STAGE_PACK_SPEC.md §1 & §6.1)
        if !entry.is_dir() && entry.compression() != CompressionMethod::Stored {
            return Err(RsmError::DisallowedCompression(raw_name));
        }

        // Reject symlinks (Unix mode 0o120000)
        if let Some(mode) = entry.unix_mode() {
            if (mode & 0o170000) == 0o120000 {
                return Err(RsmError::UnsafePath(
                    raw_name,
                    "symlinks are not allowed in .rsmstage archives".to_string(),
                ));
            }
        }

        // Ignore explicit directory entries ONLY if their path segments are safe.
        if entry.is_dir() {
            let trimmed = raw_name.trim_end_matches('/');
            if trimmed.is_empty()
                || trimmed.contains('\\')
                || trimmed.contains(':')
                || trimmed
                    .split('/')
                    .any(|s| s.is_empty() || s == "." || s == ".." || is_windows_reserved_device_name(s) || s.ends_with('.') || s.ends_with(' '))
            {
                return Err(RsmError::UnsafePath(
                    raw_name,
                    "unsafe directory entry".to_string(),
                ));
            }
            continue;
        }

        let kind = validate_archive_path(&raw_name)?;
        if !seen_lower_names.insert(raw_name.to_ascii_lowercase()) {
            return Err(RsmError::ArchiveMismatch(format!(
                "duplicate or case-colliding archive entry '{raw_name}'"
            )));
        }
        if kind == EntryKind::Manifest {
            manifest_index = Some(i);
        } else if kind == EntryKind::Signature {
            signature_index = Some(i);
        } else {
            archive_entries.insert(raw_name, i);
        }
    }

    let manifest_idx = manifest_index.ok_or_else(|| {
        RsmError::InvalidManifest("archive is missing root manifest.json".to_string())
    })?;

    // Pass 2: read & validate manifest.json with strict size cap (keeping exact raw bytes for Layer 2 Ed25519).
    let (manifest_raw_bytes, manifest): (Vec<u8>, StageManifest) = {
        let entry = archive.by_index(manifest_idx)?;
        if entry.size() > MAX_MANIFEST_BYTES {
            return Err(RsmError::SizeLimitExceeded(
                MANIFEST_ENTRY_NAME.to_string(),
                entry.size(),
                MAX_MANIFEST_BYTES,
            ));
        }
        let bytes = read_bounded(entry, MANIFEST_ENTRY_NAME, MAX_MANIFEST_BYTES)?;
        let parsed: StageManifest = serde_json::from_slice(&bytes)?;
        (bytes, parsed)
    };

    // Pass 2b (Layer 2 Security): verify Ed25519 signature.sig if present; ANY failure hard-blocks install!
    let signature_status = if let Some(sig_idx) = signature_index {
        let entry = archive.by_index(sig_idx)?;
        if entry.size() > MAX_SIGNATURE_BYTES {
            return Err(RsmError::SignatureTampered(format!(
                "signature.sig exceeds maximum allowed size ({MAX_SIGNATURE_BYTES} bytes)"
            )));
        }
        let sig_bytes = read_bounded(entry, SIGNATURE_ENTRY_NAME, MAX_SIGNATURE_BYTES)?;
        verify_signature_bytes(
            &manifest_raw_bytes,
            &sig_bytes,
            fixed_block::trusted_pubkeys(),
        )?
    } else {
        SignatureStatus::Unsigned
    };

    validate_manifest_fields(&manifest)?;

    // Pass 3: verify exact 1-to-1 match between archive entries and manifest.files.
    let manifest_paths: BTreeSet<&str> = manifest.files.iter().map(|f| f.path.as_str()).collect();
    let archive_paths: BTreeSet<&str> = archive_entries.keys().map(|s| s.as_str()).collect();

    if manifest_paths != archive_paths {
        let extra_in_archive: Vec<&&str> = archive_paths.difference(&manifest_paths).collect();
        let missing_in_archive: Vec<&&str> = manifest_paths.difference(&archive_paths).collect();
        return Err(RsmError::ArchiveMismatch(format!(
            "unlisted archive files: {extra_in_archive:?}; missing declared files: {missing_in_archive:?}"
        )));
    }

    // Pass 4: stream-hash every declared entry and enforce per-kind size, format & Layer 1 .utoc sandbox checks.
    let mut total_payload_bytes = 0u64;
    let mut media_files = Vec::new();
    let mut recipe_files = Vec::new();
    let mut recipe_spec: Option<RecipeSpec> = None;
    let mut has_menu_card = false;
    let mut parsed_menu_card: Option<rsm_registry::MenuCard> = None;
    let mut menu_art_approval: Option<MenuArtApproval> = None;
    let mut contact_sheet_bytes: Option<Vec<u8>> = None;
    let mut pak_payloads: Vec<(String, Vec<u8>)> = Vec::new();
    let mut utoc_payloads: Vec<(String, Vec<u8>)> = Vec::new();
    let mut ucas_offsets: BTreeMap<String, u64> = BTreeMap::new();
    let mut buf = [0u8; 64 * 1024];
    let progress_total: u64 = manifest
        .files
        .iter()
        .fold(0u64, |acc, f| acc.saturating_add(f.size));
    let mut progress_done = 0u64;
    if !progress(0, progress_total) {
        return Err(RsmError::Cancelled);
    }

    for declared in &manifest.files {
        if progress_done > 0 && !progress(progress_done, progress_total) {
            return Err(RsmError::Cancelled);
        }
        progress_done = progress_done.saturating_add(declared.size);
        let idx = archive_entries[&declared.path];
        let kind = validate_archive_path(&declared.path)?;
        let mut entry = archive.by_index(idx)?;

        match kind {
            EntryKind::MenuCard => {
                if entry.size() > MAX_MENU_CARD_BYTES {
                    return Err(RsmError::SizeLimitExceeded(
                        declared.path.clone(),
                        entry.size(),
                        MAX_MENU_CARD_BYTES,
                    ));
                }
                let bytes = read_bounded(entry, &declared.path, MAX_MENU_CARD_BYTES)?;
                let actual_size = bytes.len() as u64;
                if actual_size != declared.size {
                    return Err(RsmError::SizeMismatch(
                        declared.path.clone(),
                        declared.size,
                        actual_size,
                    ));
                }
                let actual_hash = hex::encode(Sha256::digest(&bytes));
                if actual_hash != declared.sha256 {
                    return Err(RsmError::ChecksumMismatch(
                        declared.path.clone(),
                        declared.sha256.clone(),
                        actual_hash,
                    ));
                }
                // Must be valid JSON and satisfy custom menu art gate + level prefix unless dev_smoke
                validate_menu_card_art(&bytes, dev_smoke)?;
                parsed_menu_card = serde_json::from_slice(&bytes).ok();
                if !dev_smoke {
                    if let Some(card) = parsed_menu_card.as_ref() {
                        validate_menu_card_level_prefix(
                            &manifest.rally_id,
                            &manifest.stage_id,
                            card,
                        )?;
                    }
                }
                has_menu_card = true;
                total_payload_bytes += actual_size;
            }
            EntryKind::MenuArtApproval => {
                if entry.size() > MAX_APPROVAL_BYTES {
                    return Err(RsmError::SizeLimitExceeded(
                        declared.path.clone(),
                        entry.size(),
                        MAX_APPROVAL_BYTES,
                    ));
                }
                let bytes = read_bounded(entry, &declared.path, MAX_APPROVAL_BYTES)?;
                let actual_size = bytes.len() as u64;
                if actual_size != declared.size {
                    return Err(RsmError::SizeMismatch(
                        declared.path.clone(),
                        declared.size,
                        actual_size,
                    ));
                }
                let actual_hash = hex::encode(Sha256::digest(&bytes));
                if actual_hash != declared.sha256 {
                    return Err(RsmError::ChecksumMismatch(
                        declared.path.clone(),
                        declared.sha256.clone(),
                        actual_hash,
                    ));
                }
                let parsed = MenuArtApproval::parse_and_validate_bytes(&bytes)?;
                menu_art_approval = Some(parsed);
                total_payload_bytes += actual_size;
            }
            EntryKind::ContactSheet => {
                if entry.size() > MAX_CONTACT_SHEET_BYTES {
                    return Err(RsmError::SizeLimitExceeded(
                        declared.path.clone(),
                        entry.size(),
                        MAX_CONTACT_SHEET_BYTES,
                    ));
                }
                let bytes = read_bounded(entry, &declared.path, MAX_CONTACT_SHEET_BYTES)?;
                let actual_size = bytes.len() as u64;
                if actual_size != declared.size {
                    return Err(RsmError::SizeMismatch(
                        declared.path.clone(),
                        declared.size,
                        actual_size,
                    ));
                }
                let actual_hash = hex::encode(Sha256::digest(&bytes));
                if actual_hash != declared.sha256 {
                    return Err(RsmError::ChecksumMismatch(
                        declared.path.clone(),
                        declared.sha256.clone(),
                        actual_hash,
                    ));
                }
                contact_sheet_bytes = Some(bytes);
                total_payload_bytes += actual_size;
            }
            EntryKind::MediaImage => {
                if entry.size() > MAX_MEDIA_BYTES {
                    return Err(RsmError::SizeLimitExceeded(
                        declared.path.clone(),
                        entry.size(),
                        MAX_MEDIA_BYTES,
                    ));
                }
                let mut hasher = Sha256::new();
                let mut actual_size = 0u64;
                let mut limited = (&mut entry).take(MAX_MEDIA_BYTES.saturating_add(1));
                loop {
                    let n = limited.read(&mut buf)?;
                    if n == 0 {
                        break;
                    }
                    hasher.update(&buf[..n]);
                    actual_size += n as u64;
                    if actual_size > MAX_MEDIA_BYTES {
                        return Err(RsmError::SizeLimitExceeded(
                            declared.path.clone(),
                            actual_size,
                            MAX_MEDIA_BYTES,
                        ));
                    }
                }
                if actual_size != declared.size {
                    return Err(RsmError::SizeMismatch(
                        declared.path.clone(),
                        declared.size,
                        actual_size,
                    ));
                }
                let actual_hash = hex::encode(hasher.finalize());
                if actual_hash != declared.sha256 {
                    return Err(RsmError::ChecksumMismatch(
                        declared.path.clone(),
                        declared.sha256.clone(),
                        actual_hash,
                    ));
                }
                media_files.push(declared.path.clone());
                total_payload_bytes += actual_size;
            }
            EntryKind::RecipeAsset => {
                if entry.size() > MAX_RECIPE_ASSET_BYTES {
                    return Err(RsmError::SizeLimitExceeded(
                        declared.path.clone(),
                        entry.size(),
                        MAX_RECIPE_ASSET_BYTES,
                    ));
                }
                if declared.path.eq_ignore_ascii_case(RECIPE_JSON_ENTRY_NAME) {
                    let bytes = read_bounded(entry, &declared.path, MAX_RECIPE_JSON_BYTES)?;
                    let actual_size = bytes.len() as u64;
                    if actual_size != declared.size {
                        return Err(RsmError::SizeMismatch(
                            declared.path.clone(),
                            declared.size,
                            actual_size,
                        ));
                    }
                    let actual_hash = hex::encode(Sha256::digest(&bytes));
                    if actual_hash != declared.sha256 {
                        return Err(RsmError::ChecksumMismatch(
                            declared.path.clone(),
                            declared.sha256.clone(),
                            actual_hash,
                        ));
                    }
                    recipe_spec = Some(serde_json::from_slice::<RecipeSpec>(&bytes)?);
                    recipe_files.push(declared.path.clone());
                    total_payload_bytes += actual_size;
                } else {
                    let mut hasher = Sha256::new();
                    let mut actual_size = 0u64;
                    let mut limited = (&mut entry).take(MAX_RECIPE_ASSET_BYTES.saturating_add(1));
                    loop {
                        let n = limited.read(&mut buf)?;
                        if n == 0 {
                            break;
                        }
                        hasher.update(&buf[..n]);
                        actual_size += n as u64;
                        if actual_size > MAX_RECIPE_ASSET_BYTES {
                            return Err(RsmError::SizeLimitExceeded(
                                declared.path.clone(),
                                actual_size,
                                MAX_RECIPE_ASSET_BYTES,
                            ));
                        }
                    }
                    if actual_size != declared.size {
                        return Err(RsmError::SizeMismatch(
                            declared.path.clone(),
                            declared.size,
                            actual_size,
                        ));
                    }
                    let actual_hash = hex::encode(hasher.finalize());
                    if actual_hash != declared.sha256 {
                        return Err(RsmError::ChecksumMismatch(
                            declared.path.clone(),
                            declared.sha256.clone(),
                            actual_hash,
                        ));
                    }
                    recipe_files.push(declared.path.clone());
                    total_payload_bytes += actual_size;
                }
            }
            EntryKind::StagePak => {
                let lower = declared.path.to_ascii_lowercase();
                let is_pak = lower.ends_with(".pak");
                let is_utoc = lower.ends_with(".utoc");
                let is_ucas = lower.ends_with(".ucas");
                if is_pak && entry.size() > MAX_PAK_BYTES {
                    return Err(RsmError::SizeLimitExceeded(
                        declared.path.clone(),
                        entry.size(),
                        MAX_PAK_BYTES,
                    ));
                }
                if is_utoc && entry.size() > MAX_UTOC_BYTES {
                    return Err(RsmError::SizeLimitExceeded(
                        declared.path.clone(),
                        entry.size(),
                        MAX_UTOC_BYTES,
                    ));
                }
                if is_ucas {
                    ucas_offsets.insert(lower, entry.data_start());
                }
                let mut actual_size = 0u64;
                let mut mem_buf = if is_pak {
                    Vec::with_capacity(entry.size().min(MAX_PAK_BYTES) as usize)
                } else if is_utoc {
                    Vec::with_capacity(entry.size().min(MAX_UTOC_BYTES) as usize)
                } else {
                    Vec::new()
                };
                // Same size caps as before, applied chunk by chunk while a helper thread hashes.
                let entry_base = progress_done.saturating_sub(declared.size);
                let mut entry_done = 0u64;
                let (_, actual_hash) = sha256_pipelined(
                    &mut entry,
                    |chunk| {
                        actual_size += chunk.len() as u64;
                        if is_pak {
                            if actual_size > MAX_PAK_BYTES {
                                return Err(RsmError::SizeLimitExceeded(
                                    declared.path.clone(),
                                    actual_size,
                                    MAX_PAK_BYTES,
                                ));
                            }
                            mem_buf.extend_from_slice(chunk);
                        } else if is_utoc {
                            if actual_size > MAX_UTOC_BYTES {
                                return Err(RsmError::SizeLimitExceeded(
                                    declared.path.clone(),
                                    actual_size,
                                    MAX_UTOC_BYTES,
                                ));
                            }
                            mem_buf.extend_from_slice(chunk);
                        }
                        Ok(())
                    },
                    |n| {
                        entry_done = entry_done.saturating_add(n);
                        progress(
                            entry_base
                                .saturating_add(entry_done.min(declared.size))
                                .min(progress_total),
                            progress_total,
                        )
                    },
                )?;
                if actual_size != declared.size {
                    return Err(RsmError::SizeMismatch(
                        declared.path.clone(),
                        declared.size,
                        actual_size,
                    ));
                }
                if actual_hash != declared.sha256 {
                    return Err(RsmError::ChecksumMismatch(
                        declared.path.clone(),
                        declared.sha256.clone(),
                        actual_hash,
                    ));
                }
                if is_pak {
                    pak_payloads.push((declared.path.clone(), mem_buf));
                } else if is_utoc {
                    utoc_payloads.push((declared.path.clone(), mem_buf));
                }
                total_payload_bytes += actual_size;
            }
            EntryKind::Manifest | EntryKind::Signature => unreachable!(),
        }
    }

    if !progress(progress_total, progress_total) {
        return Err(RsmError::Cancelled);
    }

    // Pass 4b (Menu Art Approval Gate): verify embedded approval JSON + contact sheet SHA-256.
    let channel = parsed_menu_card
        .as_ref()
        .map(|c| c.channel)
        .unwrap_or(StageChannel::Release);
    let has_contact_sheet = contact_sheet_bytes.is_some();

    match (&menu_art_approval, &contact_sheet_bytes) {
        (Some(approval), Some(sheet_bytes)) => {
            approval.verify_contact_sheet_bytes(sheet_bytes)?;
            if options.strict_approval && channel == StageChannel::Draft {
                return Err(RsmError::MenuArtApprovalFailed(
                    "archive is marked channel=\"draft\" and is not approved for release or signing"
                        .to_string(),
                ));
            }
        }
        (Some(_), None) => {
            return Err(RsmError::MenuArtApprovalFailed(
                "meta/menu_art_approval.json is present but meta/contact_sheet_menu_art.jpg is missing"
                    .to_string(),
            ));
        }
        (None, Some(_)) => {
            return Err(RsmError::MenuArtApprovalFailed(
                "meta/contact_sheet_menu_art.jpg is present without meta/menu_art_approval.json"
                    .to_string(),
            ));
        }
        (None, None) => {
            if options.strict_approval {
                if channel == StageChannel::Draft {
                    return Err(RsmError::MenuArtApprovalFailed(
                        "archive is a DRAFT build (channel=\"draft\") — repack with --release and approved menu art first"
                            .to_string(),
                    ));
                }
                return Err(RsmError::MenuArtApprovalFailed(
                    "release archive is missing embedded meta/menu_art_approval.json and meta/contact_sheet_menu_art.jpg"
                        .to_string(),
                ));
            }
        }
    }

    // Pass 5 (Layer 1 Security): Verify .pak empty stub, Deep pure-Rust .utoc sandbox, and .ucas Zen NameMap scan.
    for (pak_name, pak_bytes) in &pak_payloads {
        rsm_registry::validate_empty_pak_stub_bytes(pak_bytes)
            .map_err(|e| RsmError::SandboxViolation(format!("{pak_name}: {e}")))?;
    }

    let mut utoc_files_checked = 0usize;
    let mut raw_archive_file = File::open(archive_path)?;
    for (utoc_name, utoc_bytes) in &utoc_payloads {
        let (checked, info_opt, allowed_pkg_ids, required_zen_names) = validate_utoc_sandbox_detailed(
            utoc_name,
            utoc_bytes,
            &manifest.rally_id,
            &manifest.stage_id,
            parsed_menu_card.as_ref(),
            dev_smoke,
        )?;
        utoc_files_checked += checked;

        if let Some(info) = info_opt {
            let expected_ucas_lower = format!(
                "{}.ucas",
                utoc_name.to_ascii_lowercase().trim_end_matches(".utoc")
            );
            if let Some(&ucas_data_start) = ucas_offsets.get(&expected_ucas_lower) {
                rsm_registry::scan_ucas_zen_packages_with_required_names(
                    &info,
                    &mut raw_archive_file,
                    ucas_data_start,
                    &allowed_pkg_ids,
                    FORBIDDEN_ZEN_NAMES_LOWER,
                    &required_zen_names,
                )
                .map_err(|e| {
                    RsmError::SandboxViolation(format!("{utoc_name} (.ucas scan): {e}"))
                })?;
            }
        }
    }

    let pack_kind = manifest.effective_pack_kind();
    let terrain_accuracy = manifest
        .terrain_accuracy
        .clone()
        .or_else(|| parsed_menu_card.as_ref().and_then(|c| c.terrain_accuracy.clone()));
    Ok(ValidatedPack {
        manifest,
        total_payload_bytes,
        media_files,
        has_menu_card,
        channel,
        menu_art_approval,
        has_contact_sheet,
        signature_status,
        utoc_files_checked,
        pack_kind,
        recipe_spec,
        recipe_files,
        terrain_accuracy,
    })
}

/// Fast Central-Directory read of `manifest.json` from a `.rsmstage` archive (does not stream-hash payload files).
/// Useful for startup auto-queue filtering before full SHA-256 validation.
pub fn read_manifest_from_rsmstage(archive_path: &Path) -> Result<StageManifest> {
    let file = File::open(archive_path)?;
    let mut archive = ZipArchive::new(file)?;
    let entry = archive.by_name(MANIFEST_ENTRY_NAME)?;
    if entry.compression() != CompressionMethod::Stored {
        return Err(RsmError::DisallowedCompression(
            MANIFEST_ENTRY_NAME.to_string(),
        ));
    }
    if entry.size() > MAX_MANIFEST_BYTES {
        return Err(RsmError::SizeLimitExceeded(
            MANIFEST_ENTRY_NAME.to_string(),
            entry.size(),
            MAX_MANIFEST_BYTES,
        ));
    }
    let bytes = read_bounded(entry, MANIFEST_ENTRY_NAME, MAX_MANIFEST_BYTES)?;
    let manifest: StageManifest = serde_json::from_slice(&bytes)?;
    validate_manifest_fields(&manifest)?;
    Ok(manifest)
}

/// Read and parse `menu_card.json` from a validated `.rsmstage` archive.
pub fn read_menu_card_from_rsmstage(archive_path: &Path) -> Result<Option<rsm_registry::MenuCard>> {
    let file = File::open(archive_path)?;
    let mut archive = ZipArchive::new(file)?;
    let res = match archive.by_name(MENU_CARD_ENTRY_NAME) {
        Ok(entry) => {
            if entry.compression() != CompressionMethod::Stored {
                return Err(RsmError::DisallowedCompression(
                    MENU_CARD_ENTRY_NAME.to_string(),
                ));
            }
            if entry.size() > MAX_MENU_CARD_BYTES {
                return Err(RsmError::SizeLimitExceeded(
                    MENU_CARD_ENTRY_NAME.to_string(),
                    entry.size(),
                    MAX_MENU_CARD_BYTES,
                ));
            }
            let bytes = read_bounded(entry, MENU_CARD_ENTRY_NAME, MAX_MENU_CARD_BYTES)?;
            let card: rsm_registry::MenuCard = serde_json::from_slice(&bytes)?;
            Ok(Some(card))
        }
        Err(zip::result::ZipError::FileNotFound) => Ok(None),
        Err(e) => Err(RsmError::Zip(e)),
    };
    res
}

/// Read embedded `meta/contact_sheet_menu_art.jpg` bytes from a `.rsmstage` archive (if present).
pub fn read_contact_sheet_from_rsmstage(archive_path: &Path) -> Result<Option<Vec<u8>>> {
    let file = File::open(archive_path)?;
    let mut archive = ZipArchive::new(file)?;
    let res = match archive.by_name(CONTACT_SHEET_ENTRY_NAME) {
        Ok(entry) => {
            if entry.compression() != CompressionMethod::Stored {
                return Err(RsmError::DisallowedCompression(
                    CONTACT_SHEET_ENTRY_NAME.to_string(),
                ));
            }
            if entry.size() > MAX_CONTACT_SHEET_BYTES {
                return Err(RsmError::SizeLimitExceeded(
                    CONTACT_SHEET_ENTRY_NAME.to_string(),
                    entry.size(),
                    MAX_CONTACT_SHEET_BYTES,
                ));
            }
            let bytes = read_bounded(entry, CONTACT_SHEET_ENTRY_NAME, MAX_CONTACT_SHEET_BYTES)?;
            Ok(Some(bytes))
        }
        Err(zip::result::ZipError::FileNotFound) => Ok(None),
        Err(e) => Err(RsmError::Zip(e)),
    };
    res
}

/// What can be shown about a pack in a few milliseconds, BEFORE the full check: read only from
/// the zip central directory and the small members (`manifest.json`, `menu_card.json`, card
/// picture). Nothing here is trusted yet: the full [`validate_rsmstage`] must still pass before
/// any install, and the UI labels this data "not checked yet".
#[derive(Debug, Clone)]
pub struct PackPeek {
    pub file_size: u64,
    pub manifest: StageManifest,
    pub menu_card: Option<rsm_registry::MenuCard>,
    /// Raw bytes of `media/card.png` (or the first media picture), at most `MAX_MEDIA_BYTES`.
    pub card_image: Option<Vec<u8>>,
    pub has_signature: bool,
}

fn read_small_stored_entry<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    name: &str,
    limit: u64,
) -> Result<Option<Vec<u8>>> {
    let entry = match archive.by_name(name) {
        Ok(e) => e,
        Err(zip::result::ZipError::FileNotFound) => return Ok(None),
        Err(e) => return Err(RsmError::Zip(e)),
    };
    if entry.compression() != CompressionMethod::Stored {
        return Err(RsmError::DisallowedCompression(name.to_string()));
    }
    if entry.size() > limit {
        return Err(RsmError::SizeLimitExceeded(name.to_string(), entry.size(), limit));
    }
    Ok(Some(read_bounded(entry, name, limit)?))
}

/// Fast first look at a `.rsmstage` (target: well under 100 ms even for a 3 GB pack). Never
/// reads the big `stage/*.ucas` member. See [`PackPeek`] for the trust rules.
pub fn peek_rsmstage(archive_path: &Path) -> Result<PackPeek> {
    let file = File::open(archive_path)?;
    let file_size = file.metadata()?.len();
    let mut archive = ZipArchive::new(file)?;
    let manifest_bytes =
        read_small_stored_entry(&mut archive, MANIFEST_ENTRY_NAME, MAX_MANIFEST_BYTES)?
            .ok_or_else(|| {
                RsmError::InvalidManifest("archive is missing root manifest.json".to_string())
            })?;
    let manifest: StageManifest = serde_json::from_slice(&manifest_bytes)?;
    validate_manifest_fields(&manifest)?;
    let menu_card = read_small_stored_entry(&mut archive, MENU_CARD_ENTRY_NAME, MAX_MENU_CARD_BYTES)?
        .and_then(|b| serde_json::from_slice::<rsm_registry::MenuCard>(&b).ok());

    let mut picture_name: Option<String> = None;
    let mut has_signature = false;
    let mut media_names: Vec<String> = Vec::new();
    for name in archive.file_names() {
        if name == SIGNATURE_ENTRY_NAME {
            has_signature = true;
        }
        let lower = name.to_ascii_lowercase();
        if lower.starts_with("media/")
            && (lower.ends_with(".png") || lower.ends_with(".jpg") || lower.ends_with(".jpeg"))
        {
            media_names.push(name.to_string());
        }
    }
    media_names.sort();
    if let Some(card) = media_names
        .iter()
        .find(|n| n.eq_ignore_ascii_case("media/card.png"))
        .or_else(|| media_names.first())
    {
        picture_name = Some(card.clone());
    }
    let card_image = match picture_name {
        Some(name) => read_small_stored_entry(&mut archive, &name, MAX_MEDIA_BYTES)
            .ok()
            .flatten(),
        None => None,
    };
    Ok(PackPeek {
        file_size,
        manifest,
        menu_card,
        card_image,
        has_signature,
    })
}

/// Read and validate embedded `meta/menu_art_approval.json` from a `.rsmstage` archive (if present).
pub fn read_menu_art_approval_from_rsmstage(
    archive_path: &Path,
) -> Result<Option<MenuArtApproval>> {
    let file = File::open(archive_path)?;
    let mut archive = ZipArchive::new(file)?;
    let res = match archive.by_name(MENU_ART_APPROVAL_ENTRY_NAME) {
        Ok(entry) => {
            if entry.compression() != CompressionMethod::Stored {
                return Err(RsmError::DisallowedCompression(
                    MENU_ART_APPROVAL_ENTRY_NAME.to_string(),
                ));
            }
            if entry.size() > MAX_APPROVAL_BYTES {
                return Err(RsmError::SizeLimitExceeded(
                    MENU_ART_APPROVAL_ENTRY_NAME.to_string(),
                    entry.size(),
                    MAX_APPROVAL_BYTES,
                ));
            }
            let bytes = read_bounded(entry, MENU_ART_APPROVAL_ENTRY_NAME, MAX_APPROVAL_BYTES)?;
            let parsed = MenuArtApproval::parse_and_validate_bytes(&bytes)?;
            Ok(Some(parsed))
        }
        Err(zip::result::ZipError::FileNotFound) => Ok(None),
        Err(e) => Err(RsmError::Zip(e)),
    };
    res
}

/// Stream-extract a single entry from a `.rsmstage` archive directly to `dst`, fsync, and verify SHA-256 on disk.
/// Re-verifies `CompressionMethod::Stored` and exact declared size bounds to prevent TOCTOU zip-bomb attacks.
pub fn extract_entry_to_file(
    archive_path: &Path,
    entry_path: &str,
    dst: &Path,
    expected_sha256: &str,
) -> Result<()> {
    extract_entry_to_file_bounded(archive_path, entry_path, dst, expected_sha256, None)
}

pub fn extract_entry_to_file_bounded(
    archive_path: &Path,
    entry_path: &str,
    dst: &Path,
    expected_sha256: &str,
    expected_size: Option<u64>,
) -> Result<()> {
    if let Some(parent) = dst.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    let file = File::open(archive_path)?;
    let mut archive = ZipArchive::new(file)?;
    let mut entry = archive.by_name(entry_path)?;
    if entry.compression() != CompressionMethod::Stored {
        return Err(RsmError::DisallowedCompression(entry_path.to_string()));
    }
    let max_bytes = expected_size.unwrap_or_else(|| entry.size());
    if let Some(exp) = expected_size {
        if entry.size() != exp {
            return Err(RsmError::SizeMismatch(
                entry_path.to_string(),
                exp,
                entry.size(),
            ));
        }
    }
    let mut out = File::create(dst)?;
    let mut buf = [0u8; 64 * 1024];
    let mut written = 0u64;
    let mut limited = (&mut entry).take(max_bytes.saturating_add(1));
    loop {
        let n = limited.read(&mut buf)?;
        if n == 0 {
            break;
        }
        written += n as u64;
        if written > max_bytes {
            drop(out);
            let _ = std::fs::remove_file(dst);
            return Err(RsmError::SizeLimitExceeded(
                entry_path.to_string(),
                written,
                max_bytes,
            ));
        }
        out.write_all(&buf[..n])?;
    }
    out.sync_all()?;
    drop(out);

    let (_, actual_hash) = hash_file(dst)?;
    if !actual_hash.eq_ignore_ascii_case(expected_sha256) {
        let _ = std::fs::remove_file(dst);
        return Err(RsmError::ChecksumMismatch(
            entry_path.to_string(),
            expected_sha256.to_string(),
            actual_hash,
        ));
    }
    Ok(())
}

fn validate_terrain_accuracy_fields(ta: &TerrainAccuracy) -> Result<()> {
    if ta.schema.len() > 64 || ta.schema.bytes().any(|b| b.is_ascii_control()) {
        return Err(RsmError::InvalidManifest(
            "terrain_accuracy.schema must be <= 64 bytes with no control characters".to_string(),
        ));
    }
    if ta.grade.len() > 32 || ta.grade.bytes().any(|b| b.is_ascii_control()) {
        return Err(RsmError::InvalidManifest(
            "terrain_accuracy.grade must be <= 32 bytes with no control characters".to_string(),
        ));
    }
    if let Some(res) = ta.dtm_res_m {
        if !res.is_finite() || res < 0.0 || res > 100_000.0 {
            return Err(RsmError::InvalidManifest(format!(
                "terrain_accuracy.dtm_res_m '{res}' is invalid"
            )));
        }
    }
    if let Some(badge) = &ta.badge {
        if badge.chars().count() > 160 || badge.chars().any(|c| c.is_control()) {
            return Err(RsmError::InvalidManifest(
                "terrain_accuracy.badge must be <= 160 chars with no control characters"
                    .to_string(),
            ));
        }
    }
    if let Some(warning) = &ta.warning {
        if warning.chars().count() > 512 || warning.chars().any(|c| c.is_control() && c != '\n') {
            return Err(RsmError::InvalidManifest(
                "terrain_accuracy.warning must be <= 512 chars with no disallowed control characters"
                    .to_string(),
            ));
        }
    }
    Ok(())
}

fn stamp_terrain_accuracy_if_missing(
    raw_json: &[u8],
    ta: &TerrainAccuracy,
) -> Result<Vec<u8>> {
    let mut val: serde_json::Value = serde_json::from_slice(raw_json)?;
    if let Some(obj) = val.as_object_mut() {
        if !obj.contains_key("terrain_accuracy") {
            obj.insert("terrain_accuracy".to_string(), serde_json::to_value(ta)?);
            return Ok(serde_json::to_vec_pretty(&val)?);
        }
    }
    Ok(raw_json.to_vec())
}

/// Read an optional `terrain_accuracy` object from a JSON file (`stage_info.json`, `menu_card.json`,
/// or a standalone `rsm_terrain_accuracy/1` file). Returns `Ok(None)` if the field is absent.
pub fn read_terrain_accuracy_from_json_file(path: &Path) -> Result<Option<TerrainAccuracy>> {
    let bytes = std::fs::read(path)?;
    if bytes.len() as u64 > MAX_MENU_CARD_BYTES {
        return Err(RsmError::SizeLimitExceeded(
            path.display().to_string(),
            bytes.len() as u64,
            MAX_MENU_CARD_BYTES,
        ));
    }
    let val: serde_json::Value = serde_json::from_slice(&bytes)?;
    let Some(obj) = val.as_object() else {
        return Ok(None);
    };
    if let Some(nested) = obj.get("terrain_accuracy") {
        if nested.is_null() {
            return Ok(None);
        }
        let parsed: TerrainAccuracy = serde_json::from_value(nested.clone())?;
        validate_terrain_accuracy_fields(&parsed)?;
        return Ok(Some(parsed));
    }
    if obj
        .get("schema")
        .and_then(|v| v.as_str())
        .is_some_and(|s| s == rsm_registry::TERRAIN_ACCURACY_SCHEMA)
    {
        let parsed: TerrainAccuracy = serde_json::from_value(val)?;
        validate_terrain_accuracy_fields(&parsed)?;
        return Ok(Some(parsed));
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn sample_menu_card_json(ui_root: &str) -> String {
        format!(
            r#"{{
  "format_version": 1,
  "surface": "tarmac",
  "level": {{
    "row_name": "Es5Bozouls",
    "template_row": "WelesS4HafrenSouth",
    "package_path": "/Game/RSM/Aveyron/Es5Bozouls/Es5Bozouls",
    "asset_name": "Es5Bozouls"
  }},
  "location": {{
    "row_name": "Aveyron",
    "template_row": "Alsace",
    "surface": "tarmac",
    "name": "Rives d'Olt",
    "history_and_trivia": "Aveyron tarmac stage.",
    "logo": {{
      "row_name": "Aveyron",
      "template_row": "Alsace",
      "package_path": "{ui_root}/T_RallyAveyron",
      "asset_name": "T_RallyAveyron"
    }},
    "background": {{
      "row_name": "Aveyron",
      "template_row": "Alsace",
      "package_path": "{ui_root}/T_AveyronRally",
      "asset_name": "T_AveyronRally"
    }}
  }},
  "track": {{
    "row_name": "Es5Bozouls",
    "template_row": "WalesS4HafrenSouth",
    "name": "ES5 Bozouls - Bessuejouls",
    "map_texture_row": "Es5BozoulsTrack",
    "track_image_row": "Es5BozoulsBackground",
    "lobby_track_image_row": "Es5BozoulsBackground"
  }},
  "variants": [{{
    "row_name": "Es5BozoulsFullForward",
    "template_row": "WelesS4HafrenSouthFullForward",
    "surface_template_row": "AlsaceS2MunsterFullForward",
    "surface": "tarmac",
    "name": "ES5",
    "stage_name": "ES5 Bozouls - Bessuejouls",
    "length_km": 10.3,
    "average_road_width_m": 4.3,
    "elevation_min_m": 355.2,
    "elevation_max_m": 594.9,
    "elevation_start_m": 576.8,
    "start_lat": 44.4898,
    "start_lon": 2.7112,
    "sectors_km": [3.465, 3.5, 3.318],
    "variant_image_row": "Es5BozoulsFullForward_VariantImage",
    "lobby_variant_image_row": "Es5BozoulsFullForward_Lobby",
    "map_small_row": "Es5BozoulsFullForward_VariantMap",
    "elevation_map_row": "Es5BozoulsFullForward_Elevation"
  }}],
  "tracks_textures": [
    {{"row_name": "Es5BozoulsTrack", "template_row": "HafrenSouthTrack", "package_path": "{ui_root}/T_Es5StageMap", "asset_name": "T_Es5StageMap"}},
    {{"row_name": "Es5BozoulsBackground", "template_row": "HafrenSouthBackground", "package_path": "{ui_root}/T_Es5StageBackdrop", "asset_name": "T_Es5StageBackdrop"}},
    {{"row_name": "Es5BozoulsFullForward_VariantImage", "template_row": "Wales_Severn", "package_path": "{ui_root}/T_Es5StageBanner", "asset_name": "T_Es5StageBanner"}},
    {{"row_name": "Es5BozoulsFullForward_Lobby", "template_row": "Afon_Lobby", "package_path": "{ui_root}/T_Es5StageLobby", "asset_name": "T_Es5StageLobby"}},
    {{"row_name": "Es5BozoulsFullForward_VariantMap", "template_row": "HafrenSouthFullForward_VariantMap", "package_path": "{ui_root}/T_Es5StageMapSmall", "asset_name": "T_Es5StageMapSmall"}},
    {{"row_name": "Es5BozoulsFullForward_Elevation", "template_row": "HafrenSouthFullForward_Elevation", "package_path": "{ui_root}/T_Es5StageElevation", "asset_name": "T_Es5StageElevation"}}
  ]
}}"#
        )
    }

    fn write_test_utoc_triplet(dir: &Path, stem: &str, rel_paths: &[&str]) -> (PathBuf, PathBuf, PathBuf) {
        let pkgs: Vec<rsm_registry::PackageToPack> = rel_paths
            .iter()
            .enumerate()
            .map(|(idx, p)| rsm_registry::PackageToPack {
                chunk_id_be: rsm_registry::ue_package_chunk_id_be(p),
                relative_path: (*p).to_string(),
                imported_packages: vec![],
                data: format!("TEST_ASSET_{idx}").into_bytes(),
            })
            .collect();
        let (utoc, ucas, pak) =
            rsm_registry::write_uncompressed_registry_container(dir, stem, &pkgs).unwrap();
        (pak, utoc, ucas)
    }

    fn write_valid_ui_art_and_approval(dir: &Path) -> (PathBuf, PathBuf, PathBuf) {
        let ui_dir = dir.join("ui_art");
        std::fs::create_dir_all(&ui_dir).unwrap();

        let mut rally_art_sha256 = BTreeMap::new();
        for name in ["T_AveyronRally.png", "T_RallyAveyron.png"] {
            let p = ui_dir.join(name);
            let mut bytes = b"\x89PNG\r\n\x1a\nRALLY_".to_vec();
            bytes.extend_from_slice(name.as_bytes());
            std::fs::write(&p, &bytes).unwrap();
            rally_art_sha256.insert(name.to_string(), sha256_bytes_hex(&bytes));
        }

        let mut stage_art_sha256 = BTreeMap::new();
        for name in [
            "T_Es5StageBackdrop.png",
            "T_Es5StageBanner.png",
            "T_Es5StageLobby.png",
            "T_Es5StageMap.png",
            "T_Es5StageMapSmall.png",
            "T_Es5StageElevation.png",
        ] {
            let p = ui_dir.join(name);
            let mut bytes = b"\x89PNG\r\n\x1a\nSTAGE_".to_vec();
            bytes.extend_from_slice(name.as_bytes());
            std::fs::write(&p, &bytes).unwrap();
            stage_art_sha256.insert(name.to_string(), sha256_bytes_hex(&bytes));
        }

        let sheet_path = ui_dir.join(DEFAULT_CONTACT_SHEET_FILENAME);
        let sheet_bytes = b"\xff\xd8\xff\xe0CONTACT_SHEET_TEST_JPEG\xff\xd9";
        std::fs::write(&sheet_path, sheet_bytes).unwrap();

        let approval = MenuArtApproval {
            schema: crate::approval::MENU_ART_APPROVAL_SCHEMA.to_string(),
            stage_slug: "es5bozouls".to_string(),
            rally_slug: "aveyron".to_string(),
            approved_by: "ElCortoMaltess".to_string(),
            approved_at_utc: "2026-12-03T09:00:00Z".to_string(),
            hero_source: "acr".to_string(),
            contact_sheet_sha256: sha256_bytes_hex(sheet_bytes),
            rally_art_sha256,
            stage_art_sha256,
        };
        let approval_path = ui_dir.join(DEFAULT_APPROVAL_FILENAME);
        std::fs::write(&approval_path, serde_json::to_vec_pretty(&approval).unwrap()).unwrap();
        (ui_dir, approval_path, sheet_path)
    }

    fn sample_release_options(dir: &Path) -> PackOptions {
        let (ui_dir, _approval_path, _sheet_path) = write_valid_ui_art_and_approval(dir);
        PackOptions {
            channel: StageChannel::Release,
            approval_path: None,
            contact_sheet_path: None,
            ui_art_dir: Some(ui_dir),
            dev_smoke: false,
            ..Default::default()
        }
    }

    fn sample_spec(dir: &Path) -> PackSpec {
        let (pak_path, utoc_path, ucas_path) = write_test_utoc_triplet(
            dir,
            "zz_rsm_aveyron_es5bozouls_P",
            &[
                "acr/Content/RSM/Aveyron/Es5Bozouls/Es5Bozouls.umap",
                "acr/Content/RSM/Aveyron/Es5Bozouls/UI/T_RallyAveyron.uasset",
            ],
        );
        let card_path = dir.join("menu_card.json");
        let img_path = dir.join("thumb.png");

        std::fs::write(
            &card_path,
            sample_menu_card_json("/Game/RSM/Aveyron/Es5Bozouls/UI"),
        )
        .unwrap();
        std::fs::write(&img_path, b"\x89PNG\r\n\x1a\nFAKEPNG").unwrap();

        PackSpec {
            stage_id: "es5bozouls".to_string(),
            rally_id: "aveyron".to_string(),
            stage_name: "ES5 Bozouls - Bessuejouls".to_string(),
            rally_name: "Rives d'Olt".to_string(),
            build_number: "b1-20261201-1430".parse().unwrap(),
            display_label: Some("v0.1 preview".to_string()),
            rsm_version: "0.1.0".to_string(),
            game_build_id: "26756580".to_string(),
            maker_name: "Rally Studio Maker".to_string(),
            maker_url: Some("https://ko-fi.com/cortomaltess".to_string()),
            summary: None,
            legacy_replaces: None,
            files: vec![
                ("stage/zz_rsm_aveyron_es5bozouls_P.pak".to_string(), pak_path),
                ("stage/zz_rsm_aveyron_es5bozouls_P.utoc".to_string(), utoc_path),
                ("stage/zz_rsm_aveyron_es5bozouls_P.ucas".to_string(), ucas_path),
                ("menu_card.json".to_string(), card_path),
                ("media/thumb.png".to_string(), img_path),
            ],
        }
    }

    #[test]
    fn pack_and_validate_roundtrip() {
        let tmp = TempDir::new().unwrap();
        let spec = sample_spec(tmp.path());
        let opts = sample_release_options(tmp.path());
        let out = tmp.path().join("es5.rsmstage");

        let manifest =
            pack_stage_with_options(&spec, &out, &opts).expect("release pack should succeed");
        assert_eq!(manifest.format_version, 1);
        assert_eq!(manifest.short_build_id().len(), 10);

        let validated = validate_rsmstage_with_options(
            &out,
            ValidateOptions {
                dev_smoke: false,
                strict_approval: true,
            },
        )
        .expect("validate_rsmstage should pass with strict approval");
        assert_eq!(validated.manifest, manifest);
        assert!(validated.has_menu_card);
        assert_eq!(validated.channel, StageChannel::Release);
        assert!(validated.has_contact_sheet);
        let app = validated
            .menu_art_approval
            .as_ref()
            .expect("approval must be parsed");
        assert_eq!(app.approved_by, "ElCortoMaltess");
        assert_eq!(app.approved_date_short(), "2026-12-03");
        assert_eq!(validated.media_files, vec!["media/thumb.png"]);

        // Verify stamped menu_card.json inside archive has channel="release" & approval summary
        let card = read_menu_card_from_rsmstage(&out).unwrap().unwrap();
        assert_eq!(card.channel, StageChannel::Release);
        assert_eq!(card.menu_art_approved, Some(true));
        assert_eq!(card.menu_art_approved_by.as_deref(), Some("ElCortoMaltess"));
    }

    #[test]
    fn build_number_ordering_and_display_label_ignored() {
        let b1: BuildNumber = "b1-20261201-1000".parse().unwrap();
        let b2: BuildNumber = "b2-20261201-0900".parse().unwrap();
        let b2_later: BuildNumber = "b2-20261201-0905".parse().unwrap();
        let b10: BuildNumber = "b10-20261101-0000".parse().unwrap();

        assert!(b1 < b2);
        assert!(b2 < b2_later);
        assert!(b2_later < b10);

        let tmp = TempDir::new().unwrap();
        let opts = sample_release_options(tmp.path());
        let mut s1 = sample_spec(tmp.path());
        s1.build_number = b1;
        s1.display_label = Some("v99.9 FINAL".to_string());
        let m1 = pack_stage_with_options(&s1, &tmp.path().join("a.rsmstage"), &opts).unwrap();

        let mut s2 = sample_spec(tmp.path());
        s2.build_number = b2;
        s2.display_label = Some("v0.0.1 alpha".to_string());
        let m2 = pack_stage_with_options(&s2, &tmp.path().join("b.rsmstage"), &opts).unwrap();

        // display_label is ignored for ordering
        assert_eq!(m1.compare_version(&m2), Ordering::Less);
        // Same payload files -> identical deterministic build_id regardless of input order
        assert_eq!(m1.build_id, m2.build_id);
    }

    #[test]
    fn build_id_is_deterministic_across_file_order() {
        let tmp = TempDir::new().unwrap();
        let opts = sample_release_options(tmp.path());
        let s1 = sample_spec(tmp.path());
        let mut s2 = sample_spec(tmp.path());
        s2.files.reverse();

        let m1 = pack_stage_with_options(&s1, &tmp.path().join("1.rsmstage"), &opts).unwrap();
        let m2 = pack_stage_with_options(&s2, &tmp.path().join("2.rsmstage"), &opts).unwrap();
        assert_eq!(m1.build_id, m2.build_id);
    }

    #[test]
    fn rejects_path_traversal_in_archive() {
        let tmp = TempDir::new().unwrap();
        let bad_zip = tmp.path().join("traversal.rsmstage");
        let f = File::create(&bad_zip).unwrap();
        let mut w = ZipWriter::new(f);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        w.start_file("../evil.pak", opts).unwrap();
        w.write_all(b"evil").unwrap();
        w.finish().unwrap();

        let err = validate_rsmstage(&bad_zip).expect_err("path traversal must be rejected");
        assert!(matches!(err, RsmError::UnsafePath(_, _)));
    }

    #[test]
    fn rejects_exe_payload() {
        let tmp = TempDir::new().unwrap();
        let bad_zip = tmp.path().join("exe.rsmstage");
        let f = File::create(&bad_zip).unwrap();
        let mut w = ZipWriter::new(f);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        w.start_file("payload.exe", opts).unwrap();
        w.write_all(b"MZ...").unwrap();
        w.finish().unwrap();

        let err = validate_rsmstage(&bad_zip).expect_err(".exe must be rejected");
        assert!(matches!(err, RsmError::DisallowedExtension(_)));
    }

    #[test]
    fn rejects_tampered_byte_sha256_mismatch() {
        let tmp = TempDir::new().unwrap();
        let spec = sample_spec(tmp.path());
        let out = tmp.path().join("tampered.rsmstage");
        pack_stage_draft(&spec, &out).unwrap();

        // Flip a byte inside the stored payload ("TEST_ASSET_0")
        let mut raw = std::fs::read(&out).unwrap();
        let needle = b"TEST_ASSET_0";
        let pos = raw
            .windows(needle.len())
            .position(|w| w == needle)
            .expect("needle must exist in STORE archive");
        raw[pos] = b'X';
        std::fs::write(&out, &raw).unwrap();

        let err = validate_rsmstage(&out).expect_err("tampered byte must fail validation");
        // Either ZIP CRC32 check or SHA-256 check catches it; both are rejections.
        assert!(matches!(
            err,
            RsmError::ChecksumMismatch(_, _, _) | RsmError::Zip(_) | RsmError::Io(_)
        ));
    }

    #[test]
    fn rejects_tampered_payload_with_valid_zip_crc() {
        // Re-pack with valid ZIP CRC32 so we explicitly verify SHA-256 mismatch detection.
        let tmp = TempDir::new().unwrap();
        let spec = sample_spec(tmp.path());
        let good = tmp.path().join("good.rsmstage");
        let manifest = pack_stage_draft(&spec, &good).unwrap();

        let tampered = tmp.path().join("bad_sha.rsmstage");
        let mut src_zip = ZipArchive::new(File::open(&good).unwrap()).unwrap();
        let f = File::create(&tampered).unwrap();
        let mut w = ZipWriter::new(f);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        w.start_file(MANIFEST_ENTRY_NAME, opts).unwrap();
        w.write_all(&serde_json::to_vec(&manifest).unwrap()).unwrap();
        for (rel, _) in &spec.files {
            let mut entry = src_zip.by_name(rel).unwrap();
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes).unwrap();
            if rel.ends_with(".pak") {
                bytes[0] ^= 0x01; // same size, valid zip CRC, wrong SHA-256!
            }
            w.start_file(rel, opts).unwrap();
            w.write_all(&bytes).unwrap();
        }
        w.finish().unwrap();

        let err = validate_rsmstage(&tampered).expect_err("SHA-256 mismatch must be rejected");
        assert!(matches!(err, RsmError::ChecksumMismatch(_, _, _)));
    }

    #[test]
    fn rejects_non_https_maker_urls() {
        assert!(validate_maker_url("https://ko-fi.com/cortomaltess").is_ok());
        assert!(matches!(
            validate_maker_url("http://example.com"),
            Err(RsmError::InvalidMakerUrl(_, _))
        ));
        assert!(matches!(
            validate_maker_url("javascript:alert(1)"),
            Err(RsmError::InvalidMakerUrl(_, _))
        ));
        assert!(matches!(
            validate_maker_url("file:///C:/Windows/win.ini"),
            Err(RsmError::InvalidMakerUrl(_, _))
        ));
    }

    #[test]
    fn rejects_oversized_manifest_json() {
        let tmp = TempDir::new().unwrap();
        let oversized = tmp.path().join("huge_manifest.rsmstage");
        let f = File::create(&oversized).unwrap();
        let mut w = ZipWriter::new(f);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        w.start_file(MANIFEST_ENTRY_NAME, opts).unwrap();
        let huge = vec![b' '; (MAX_MANIFEST_BYTES + 1024) as usize];
        w.write_all(&huge).unwrap();
        w.finish().unwrap();

        let err = validate_rsmstage(&oversized).expect_err("oversized manifest must be rejected");
        assert!(matches!(err, RsmError::SizeLimitExceeded(_, _, _)));
    }

    #[test]
    fn rejects_stock_ui_textures_and_missing_custom_art_unless_dev_smoke() {
        let tmp = TempDir::new().unwrap();
        let spec = sample_spec(tmp.path());
        let card_path = tmp.path().join("menu_card.json");
        let out = tmp.path().join("stock_ui.rsmstage");

        // 1. Stock /Game/Data/UI/... reference must fail even on --draft
        std::fs::write(
            &card_path,
            sample_menu_card_json("/Game/Data/UI/TrackSelection"),
        )
        .unwrap();
        let err = pack_stage_draft(&spec, &out).expect_err("stock /Game/Data/UI/ must be rejected");
        assert!(matches!(err, RsmError::InvalidManifest(_)));

        // 2. Empty tracks_textures / omitted location textures must fail even on --draft
        std::fs::write(&card_path, br#"{"format_version":1}"#).unwrap();
        let err2 = pack_stage_draft(&spec, &out).expect_err("omitted UI textures must be rejected");
        assert!(matches!(err2, RsmError::InvalidManifest(_)));

        // 3. Explicit dev_smoke bypass allows internal smoke packing and validation
        pack_stage_with_options(
            &spec,
            &out,
            &PackOptions {
                channel: StageChannel::Release,
                dev_smoke: true,
                ..Default::default()
            },
        )
        .expect("dev_smoke pack must succeed");
        let err_strict = validate_rsmstage(&out).expect_err("strict validate must reject dev_smoke pack");
        assert!(matches!(err_strict, RsmError::InvalidManifest(_)));
        validate_rsmstage_with_options(
            &out,
            ValidateOptions {
                dev_smoke: true,
                strict_approval: false,
            },
        )
        .expect("dev_smoke validate must succeed");
    }

    #[test]
    fn layer1_utoc_sandbox_blocks_rogue_game_paths_and_executables() {
        let tmp = TempDir::new().unwrap();

        // 1. Rogue DataTable override (/Game/Data/Database/Main/TrackSelection/DT_Tracks.uasset)
        let (_, bad_dt_utoc, _) = write_test_utoc_triplet(
            &tmp.path().join("dt"),
            "zz_rsm_aveyron_es5bozouls_P",
            &[
                "acr/Content/RSM/Aveyron/Es5Bozouls/Es5Bozouls.umap",
                "acr/Content/Data/Database/Main/TrackSelection/DT_Tracks.uasset",
            ],
        );
        let raw_dt = std::fs::read(&bad_dt_utoc).unwrap();
        let err = validate_utoc_sandbox(
            "stage/zz_rsm_aveyron_es5bozouls_P.utoc",
            &raw_dt,
            "aveyron",
            "es5bozouls",
            None,
            false,
        )
        .expect_err("rogue DT_Tracks inside stage .utoc must be hard-rejected");
        assert!(matches!(err, RsmError::SandboxViolation(_)));

        // 2. Rogue Blueprint / Mod escape (/Game/Mods/EvilBP.uasset) packed via dev_smoke then strict-validated
        let rogue_dir = tmp.path().join("evil_bp");
        let (pak, utoc, ucas) = write_test_utoc_triplet(
            &rogue_dir,
            "zz_rsm_aveyron_es5bozouls_P",
            &[
                "acr/Content/RSM/Aveyron/Es5Bozouls/Es5Bozouls.umap",
                "acr/Content/Mods/EvilBP.uasset",
            ],
        );
        let card_path = rogue_dir.join("menu_card.json");
        std::fs::write(
            &card_path,
            sample_menu_card_json("/Game/RSM/Aveyron/Es5Bozouls/UI"),
        )
        .unwrap();
        let mut rogue_spec = sample_spec(tmp.path());
        rogue_spec.files = vec![
            ("stage/zz_rsm_aveyron_es5bozouls_P.pak".to_string(), pak),
            ("stage/zz_rsm_aveyron_es5bozouls_P.utoc".to_string(), utoc),
            ("stage/zz_rsm_aveyron_es5bozouls_P.ucas".to_string(), ucas),
            ("menu_card.json".to_string(), card_path),
        ];
        let rogue_out = tmp.path().join("rogue.rsmstage");
        let err_pack = pack_stage_draft(&rogue_spec, &rogue_out)
            .expect_err("pack_stage_draft must still hard-reject /Game/Mods/EvilBP.uasset");
        assert!(matches!(err_pack, RsmError::SandboxViolation(_)));

        // 3. Executable/DLL inside .utoc (even inside allowed stage folder!)
        let (_, dll_utoc, _) = write_test_utoc_triplet(
            &tmp.path().join("dll"),
            "zz_rsm_aveyron_es5bozouls_P",
            &["acr/Content/RSM/Aveyron/Es5Bozouls/evil.dll"],
        );
        let raw_dll = std::fs::read(&dll_utoc).unwrap();
        let err_dll = validate_utoc_sandbox(
            "stage/zz_rsm_aveyron_es5bozouls_P.utoc",
            &raw_dll,
            "aveyron",
            "es5bozouls",
            None,
            false,
        )
        .expect_err("DLL inside .utoc must be hard-rejected");
        assert!(matches!(err_dll, RsmError::SandboxViolation(_)));

        // 4. Legacy /Game/Aveyron/ allowlist works ONLY for rally_id=aveyron && stage_id=es5
        let (_, legacy_utoc, _) = write_test_utoc_triplet(
            &tmp.path().join("legacy"),
            "zz_rsm_aveyron_es5_P",
            &["acr/Content/Aveyron/ES5/ES5.umap"],
        );
        let raw_legacy = std::fs::read(&legacy_utoc).unwrap();
        assert_eq!(
            validate_utoc_sandbox("legacy.utoc", &raw_legacy, "aveyron", "es5", None, false)
                .expect("legacy aveyron/es5 allowlist must pass"),
            1
        );
        assert!(matches!(
            validate_utoc_sandbox("legacy.utoc", &raw_legacy, "tdc", "causses917", None, false),
            Err(RsmError::SandboxViolation(_))
        ));
    }

    #[test]
    fn layer2_ed25519_sign_verify_and_tamper_rejection() {
        let tmp = TempDir::new().unwrap();
        let spec = sample_spec(tmp.path());
        let opts = sample_release_options(tmp.path());
        let archive_path = tmp.path().join("signed_stage.rsmstage");
        pack_stage_with_options(&spec, &archive_path, &opts).unwrap();

        // Unsigned archive passes Layer 1 and reports Unsigned
        let unsigned = validate_rsmstage(&archive_path).expect("unsigned valid pack must pass");
        assert_eq!(unsigned.signature_status, SignatureStatus::Unsigned);
        assert_eq!(unsigned.utoc_files_checked, 2);

        // Generate Ed25519 keypair and sign archive
        let key_dir = tmp.path().join("keys");
        let (priv_path, _pub_path, pub_hex) =
            crate::signing::generate_keypair_to_dir(&key_dir).unwrap();
        let sig = crate::signing::sign_rsmstage(&archive_path, &priv_path, "Community Test Signer")
            .expect("sign_rsmstage must succeed");
        assert_eq!(sig.public_key, pub_hex);

        // Signed archive validates cleanly as CommunitySigned (since key isn't the baked official pubkey)
        let validated = validate_rsmstage(&archive_path).expect("signed archive must validate");
        assert!(matches!(
            validated.signature_status,
            SignatureStatus::CommunitySigned { ref signer, .. } if signer == "Community Test Signer"
        ));

        // Direct verify_signature_bytes against trusted_pubkeys_hex containing this pubkey returns OfficialVerified
        let manifest_raw = {
            let mut z = ZipArchive::new(File::open(&archive_path).unwrap()).unwrap();
            let mut s = Vec::new();
            z.by_name(MANIFEST_ENTRY_NAME)
                .unwrap()
                .read_to_end(&mut s)
                .unwrap();
            s
        };
        let sig_raw = serde_json::to_vec(&sig).unwrap();
        let official = verify_signature_bytes(&manifest_raw, &sig_raw, &[pub_hex.as_str()])
            .expect("trusted pubkey must verify as OfficialVerified");
        assert!(matches!(
            official,
            SignatureStatus::OfficialVerified { ref signer, .. } if signer == "Community Test Signer"
        ));

        // Flip 1 character in signature hex -> HARD REJECT (SignatureTampered)
        let mut tampered_sig = sig.clone();
        let mut sig_chars: Vec<char> = tampered_sig.signature.chars().collect();
        sig_chars[0] = if sig_chars[0] == 'a' { 'b' } else { 'a' };
        tampered_sig.signature = sig_chars.into_iter().collect();
        let err_sig = verify_signature_bytes(
            &manifest_raw,
            &serde_json::to_vec(&tampered_sig).unwrap(),
            &[pub_hex.as_str()],
        )
        .expect_err("1-byte signature tamper must fail");
        assert!(matches!(err_sig, RsmError::SignatureTampered(_)));

        // Re-pack archive with tampered signature.sig -> validate_rsmstage MUST HARD-BLOCK with SignatureTampered
        let tampered_archive = tmp.path().join("tampered_sig.rsmstage");
        {
            let mut src = ZipArchive::new(File::open(&archive_path).unwrap()).unwrap();
            let mut dst = ZipWriter::new(File::create(&tampered_archive).unwrap());
            let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
            for i in 0..src.len() {
                let mut e = src.by_index(i).unwrap();
                let name = e.name().to_string();
                dst.start_file(&name, opts).unwrap();
                if name == SIGNATURE_ENTRY_NAME {
                    dst.write_all(&serde_json::to_vec(&tampered_sig).unwrap())
                        .unwrap();
                } else {
                    let mut data = Vec::new();
                    e.read_to_end(&mut data).unwrap();
                    dst.write_all(&data).unwrap();
                }
            }
            dst.finish().unwrap();
        }
        let err_archive = validate_rsmstage(&tampered_archive)
            .expect_err("tampered signature.sig in archive must hard-block install");
        assert!(matches!(err_archive, RsmError::SignatureTampered(_)));
    }

    #[test]
    fn menu_art_approval_gate_enforces_release_vs_draft_hashes_and_sign_refusal() {
        let tmp = TempDir::new().unwrap();
        let spec = sample_spec(tmp.path());

        // 1. Default release channel without approval MUST hard-fail
        let missing_out = tmp.path().join("missing_approval.rsmstage");
        let err_missing = pack_stage(&spec, &missing_out)
            .expect_err("release pack without menu_art_approval.json must hard-fail");
        assert!(matches!(err_missing, RsmError::MenuArtApprovalFailed(_)));

        // 2. Forbidden hero_source values ("rbr", "rbr_screenshot", "stock", "") MUST hard-fail
        for bad_hero in ["rbr", "rbr_screenshot", "stock", ""] {
            let case_dir = tmp.path().join(format!("hero_{bad_hero}"));
            let (ui_dir, approval_path, _) = write_valid_ui_art_and_approval(&case_dir);
            let mut app: MenuArtApproval =
                serde_json::from_slice(&std::fs::read(&approval_path).unwrap()).unwrap();
            app.hero_source = bad_hero.to_string();
            std::fs::write(&approval_path, serde_json::to_vec_pretty(&app).unwrap()).unwrap();

            let err = pack_stage_with_options(
                &spec,
                &case_dir.join("bad_hero.rsmstage"),
                &PackOptions {
                    channel: StageChannel::Release,
                    ui_art_dir: Some(ui_dir),
                    ..Default::default()
                },
            )
            .expect_err("forbidden hero_source must hard-fail");
            assert!(
                matches!(err, RsmError::MenuArtApprovalFailed(_)),
                "hero_source={bad_hero} expected MenuArtApprovalFailed, got {err:?}"
            );
        }

        // 3. 1-byte change in ANY UI PNG inside ui_art_dir MUST hard-fail release packing
        {
            let case_dir = tmp.path().join("tampered_png");
            let (ui_dir, _, _) = write_valid_ui_art_and_approval(&case_dir);
            let png = ui_dir.join("T_Es5StageBanner.png");
            let mut bytes = std::fs::read(&png).unwrap();
            bytes[0] ^= 0x01;
            std::fs::write(&png, &bytes).unwrap();

            let err = pack_stage_with_options(
                &spec,
                &case_dir.join("tampered_png.rsmstage"),
                &PackOptions {
                    channel: StageChannel::Release,
                    ui_art_dir: Some(ui_dir),
                    ..Default::default()
                },
            )
            .expect_err("1-byte PNG change must hard-fail");
            assert!(matches!(err, RsmError::MenuArtApprovalFailed(_)));
        }

        // 4. 1-byte change in contact_sheet_menu_art.jpg MUST hard-fail release packing
        {
            let case_dir = tmp.path().join("tampered_sheet");
            let (ui_dir, _, sheet_path) = write_valid_ui_art_and_approval(&case_dir);
            let mut bytes = std::fs::read(&sheet_path).unwrap();
            bytes[4] ^= 0x01;
            std::fs::write(&sheet_path, &bytes).unwrap();

            let err = pack_stage_with_options(
                &spec,
                &case_dir.join("tampered_sheet.rsmstage"),
                &PackOptions {
                    channel: StageChannel::Release,
                    ui_art_dir: Some(ui_dir),
                    ..Default::default()
                },
            )
            .expect_err("1-byte contact sheet change must hard-fail");
            assert!(matches!(err, RsmError::MenuArtApprovalFailed(_)));
        }

        // 5. Draft channel packs WITHOUT approval, stamps channel="draft", validates for local test,
        //    and sign_rsmstage MUST HARD-REFUSE to sign it!
        let draft_out = tmp.path().join("draft_test.rsmstage");
        pack_stage_draft(&spec, &draft_out).expect("draft pack must succeed without approval");
        let draft_val = validate_rsmstage(&draft_out).expect("draft pack validates for local install");
        assert_eq!(draft_val.channel, StageChannel::Draft);
        assert!(draft_val.menu_art_approval.is_none());
        let draft_card = read_menu_card_from_rsmstage(&draft_out).unwrap().unwrap();
        assert_eq!(draft_card.channel, StageChannel::Draft);
        assert_eq!(draft_card.menu_art_approved, Some(false));

        let key_dir = tmp.path().join("keys");
        let (priv_path, _, _) = crate::signing::generate_keypair_to_dir(&key_dir).unwrap();
        let err_sign_draft = crate::signing::sign_rsmstage(&draft_out, &priv_path, "Community Test Signer")
            .expect_err("sign_rsmstage MUST hard-refuse DRAFT archives");
        assert!(matches!(err_sign_draft, RsmError::MenuArtApprovalFailed(_)));

        // 6. Legacy pre-gate release pack (channel="release" without embedded meta/menu_art_approval.json):
        //    - default validate passes for backward compatibility
        //    - strict_approval validate fails
        //    - sign_rsmstage HARD-REFUSES!
        let legacy_out = tmp.path().join("legacy_release.rsmstage");
        pack_stage_with_options(
            &spec,
            &legacy_out,
            &PackOptions {
                channel: StageChannel::Release,
                dev_smoke: true,
                ..Default::default()
            },
        )
        .unwrap();
        let legacy_val = validate_rsmstage(&legacy_out)
            .expect("legacy pre-gate release pack must remain backward-compatible");
        assert_eq!(legacy_val.channel, StageChannel::Release);
        assert!(legacy_val.menu_art_approval.is_none());
        let err_strict = validate_rsmstage_with_options(
            &legacy_out,
            ValidateOptions {
                dev_smoke: false,
                strict_approval: true,
            },
        )
        .expect_err("strict_approval must reject legacy pre-gate release pack");
        assert!(matches!(err_strict, RsmError::MenuArtApprovalFailed(_)));
        let err_sign_legacy = crate::signing::sign_rsmstage(&legacy_out, &priv_path, "Community Test Signer")
            .expect_err("sign_rsmstage MUST hard-refuse unapproved legacy release packs");
        assert!(matches!(err_sign_legacy, RsmError::MenuArtApprovalFailed(_)));

        // 7. Approved release pack succeeds AND signs cleanly; tampering embedded contact sheet in archive
        //    (even with valid manifest SHA-256) MUST fail validate_rsmstage!
        let ok_dir = tmp.path().join("approved_ok");
        let ok_opts = sample_release_options(&ok_dir);
        let ok_out = ok_dir.join("approved.rsmstage");
        pack_stage_with_options(&spec, &ok_out, &ok_opts).expect("approved release pack succeeds");
        crate::signing::sign_rsmstage(&ok_out, &priv_path, "ElCortoMaltess")
            .expect("sign_rsmstage must succeed on approved release pack");
        let ok_val = validate_rsmstage_with_options(
            &ok_out,
            ValidateOptions {
                dev_smoke: false,
                strict_approval: true,
            },
        )
        .expect("signed approved release pack must pass strict validation");
        assert_eq!(ok_val.channel, StageChannel::Release);
        assert!(ok_val.has_contact_sheet);
        assert_eq!(
            ok_val.menu_art_approval.as_ref().unwrap().approved_by,
            "ElCortoMaltess"
        );

        // Re-pack with 1-byte altered embedded contact sheet AND updated manifest SHA -> approval hash check still catches it!
        let bad_sheet_path = ok_dir.join("bad_embedded_sheet.jpg");
        std::fs::write(&bad_sheet_path, b"\xff\xd8\xff\xe0TAMPERED_SHEET_BYTES\xff\xd9").unwrap();
        let mut tampered_spec = spec.clone();
        tampered_spec.files.push((
            MENU_ART_APPROVAL_ENTRY_NAME.to_string(),
            ok_dir.join("ui_art").join(DEFAULT_APPROVAL_FILENAME),
        ));
        tampered_spec
            .files
            .push((CONTACT_SHEET_ENTRY_NAME.to_string(), bad_sheet_path));
        let bad_embedded_out = ok_dir.join("bad_embedded.rsmstage");
        pack_stage_with_options(
            &tampered_spec,
            &bad_embedded_out,
            &PackOptions {
                channel: StageChannel::Release,
                dev_smoke: true,
                ..Default::default()
            },
        )
        .unwrap();
        let err_embedded = validate_rsmstage(&bad_embedded_out)
            .expect_err("validate_rsmstage must reject mismatched embedded contact_sheet_menu_art.jpg");
        assert!(matches!(err_embedded, RsmError::MenuArtApprovalFailed(_)));
    }

    #[test]
    fn terrain_accuracy_grades_a_b_c_forwarding_and_legacy_backward_compat() {
        let tmp = TempDir::new().unwrap();

        // 1. Legacy pack without terrain_accuracy -> None, backward-compatible!
        let legacy_dir = tmp.path().join("legacy");
        std::fs::create_dir_all(&legacy_dir).unwrap();
        let legacy_spec = sample_spec(&legacy_dir);
        let legacy_out = legacy_dir.join("legacy.rsmstage");
        let legacy_manifest = pack_stage_draft(&legacy_spec, &legacy_out).unwrap();
        assert_eq!(legacy_manifest.terrain_accuracy, None);
        let legacy_val = validate_rsmstage(&legacy_out).unwrap();
        assert_eq!(legacy_val.terrain_accuracy, None);

        // 2. Grade A (accurate high-res LiDAR) carried in menu_card.json -> forwarded to manifest, NOT low-accuracy
        let ga_dir = tmp.path().join("grade_a");
        std::fs::create_dir_all(&ga_dir).unwrap();
        let ga_spec = sample_spec(&ga_dir);
        let ga_card_path = ga_spec
            .files
            .iter()
            .find(|(p, _)| p == "menu_card.json")
            .unwrap()
            .1
            .clone();
        let mut ga_card_val: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&ga_card_path).unwrap()).unwrap();
        ga_card_val["terrain_accuracy"] = serde_json::json!({
            "schema": "rsm_terrain_accuracy/1",
            "grade": "A",
            "dtm_res_m": 0.5,
            "has_canopy_lidar": true,
            "accurate": true,
            "badge": null,
            "warning": null
        });
        std::fs::write(&ga_card_path, serde_json::to_vec_pretty(&ga_card_val).unwrap()).unwrap();
        let ga_out = ga_dir.join("grade_a.rsmstage");
        let ga_manifest = pack_stage_draft(&ga_spec, &ga_out).unwrap();
        let ga_ta = ga_manifest
            .terrain_accuracy
            .as_ref()
            .expect("Grade A terrain_accuracy must be forwarded from menu_card.json");
        assert_eq!(ga_ta.normalized_grade(), "A");
        assert!(ga_ta.accurate);
        assert!(!ga_ta.is_low_accuracy());
        assert!(!ga_ta.is_grade_c());

        // 3. Grade B (5 m DTM — no LiDAR) forwarded from menu_card.json -> low-accuracy (amber)
        let gb_dir = tmp.path().join("grade_b");
        std::fs::create_dir_all(&gb_dir).unwrap();
        let gb_spec = sample_spec(&gb_dir);
        let gb_card_path = gb_spec
            .files
            .iter()
            .find(|(p, _)| p == "menu_card.json")
            .unwrap()
            .1
            .clone();
        let mut gb_card_val: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&gb_card_path).unwrap()).unwrap();
        gb_card_val["terrain_accuracy"] = serde_json::json!({
            "schema": "rsm_terrain_accuracy/1",
            "grade": "B",
            "dtm_res_m": 5.0,
            "has_canopy_lidar": false,
            "accurate": false,
            "badge": "LOW-ACCURACY TERRAIN (5 m DTM — no LiDAR)",
            "warning": "Coarse DTM terrain (5 m, no LiDAR): road camber, ditches, banks, and tree heights are approximated."
        });
        std::fs::write(&gb_card_path, serde_json::to_vec_pretty(&gb_card_val).unwrap()).unwrap();
        let gb_out = gb_dir.join("grade_b.rsmstage");
        let gb_manifest = pack_stage_draft(&gb_spec, &gb_out).unwrap();
        let gb_val = validate_rsmstage(&gb_out).unwrap();
        let gb_ta = gb_manifest.terrain_accuracy.as_ref().unwrap();
        assert_eq!(gb_ta.normalized_grade(), "B");
        assert!(gb_ta.is_low_accuracy());
        assert!(!gb_ta.is_grade_c());
        assert_eq!(
            gb_ta.display_badge(),
            "LOW-ACCURACY TERRAIN (5 m DTM — no LiDAR)"
        );
        assert_eq!(gb_val.terrain_accuracy.as_ref(), Some(gb_ta));

        // 4. Grade C (30 m DEM — no LiDAR) forwarded via stage_info.json -> stamped into both manifest.json & menu_card.json!
        let gc_dir = tmp.path().join("grade_c");
        std::fs::create_dir_all(&gc_dir).unwrap();
        let gc_spec = sample_spec(&gc_dir);
        let stage_info_path = gc_dir.join("stage_info.json");
        std::fs::write(
            &stage_info_path,
            serde_json::to_vec_pretty(&serde_json::json!({
                "stage_id": "es5bozouls",
                "terrain_accuracy": {
                    "schema": "rsm_terrain_accuracy/1",
                    "grade": "C",
                    "dtm_res_m": 30.0,
                    "has_canopy_lidar": false,
                    "accurate": false,
                    "badge": "LOW-ACCURACY TERRAIN (30 m DEM — no LiDAR)",
                    "warning": "Very coarse 30 m DEM with no LiDAR: road profile, camber, ditches, and canopy heights are rough approximations."
                }
            }))
            .unwrap(),
        )
        .unwrap();
        let loaded_gc = read_terrain_accuracy_from_json_file(&stage_info_path)
            .unwrap()
            .expect("stage_info.json terrain_accuracy must load");
        assert!(loaded_gc.is_low_accuracy());
        assert!(loaded_gc.is_grade_c());

        let gc_out = gc_dir.join("grade_c.rsmstage");
        let gc_manifest = pack_stage_with_options(
            &gc_spec,
            &gc_out,
            &PackOptions {
                channel: StageChannel::Draft,
                terrain_accuracy: Some(loaded_gc.clone()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(gc_manifest.terrain_accuracy.as_ref(), Some(&loaded_gc));
        let gc_card_in_zip = read_menu_card_from_rsmstage(&gc_out).unwrap().unwrap();
        assert_eq!(gc_card_in_zip.terrain_accuracy.as_ref(), Some(&loaded_gc));
    }
}

#[cfg(kani)]
mod kani_proofs {
    use super::*;

    #[kani::proof]
    fn proof_flag_bounds_no_overflow() {
        let sz: u64 = kani::any();
        let ok = validate_flag_chunk_size(sz).is_ok();
        assert_eq!(
            ok,
            sz >= MIN_FLAG_TEXTURE_CHUNK_BYTES && sz <= MAX_FLAG_TEXTURE_CHUNK_BYTES
        );
    }
}

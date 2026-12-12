//! Menu Art Contact Sheet Approval Gate (`rsm_menu_art_approval/1`) and `--draft` / `--release`
//! channel enforcement shared between `rbr_studio_v2`, `rsm-packer`, and `rsm-manager`.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub use rsm_registry::StageChannel;

use crate::error::{Result, RsmError};

pub const MENU_ART_APPROVAL_SCHEMA: &str = "rsm_menu_art_approval/1";
pub const MENU_ART_APPROVAL_ENTRY_NAME: &str = "meta/menu_art_approval.json";
pub const CONTACT_SHEET_ENTRY_NAME: &str = "meta/contact_sheet_menu_art.jpg";
pub const DEFAULT_APPROVAL_FILENAME: &str = "menu_art_approval.json";
pub const DEFAULT_CONTACT_SHEET_FILENAME: &str = "contact_sheet_menu_art.jpg";

pub const MAX_APPROVAL_BYTES: u64 = 256 * 1024; // 256 KiB
pub const MAX_CONTACT_SHEET_BYTES: u64 = 10 * 1024 * 1024; // 10 MiB

pub const MIN_RALLY_ART_ENTRIES: usize = 2;
pub const MIN_STAGE_ART_ENTRIES: usize = 6;

const FORBIDDEN_HERO_SOURCES: &[&str] = &["", "rbr", "rbr_screenshot", "stock"];

/// Hash-verified Menu Art Contact Sheet Approval record (`rsm_menu_art_approval/1`).
#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
pub struct MenuArtApproval {
    pub schema: String,
    pub stage_slug: String,
    pub rally_slug: String,
    pub approved_by: String,
    pub approved_at_utc: String,
    pub hero_source: String,
    pub contact_sheet_sha256: String,
    pub rally_art_sha256: BTreeMap<String, String>,
    pub stage_art_sha256: BTreeMap<String, String>,
}

impl MenuArtApproval {
    /// Short `YYYY-MM-DD` display date extracted from `approved_at_utc`.
    pub fn approved_date_short(&self) -> &str {
        let trimmed = self.approved_at_utc.trim();
        if trimmed.len() >= 10
            && trimmed.as_bytes()[4] == b'-'
            && trimmed.as_bytes()[7] == b'-'
        {
            &trimmed[..10]
        } else {
            trimmed
        }
    }

    /// Strictly validate schema version, fields, forbidden hero sources, minimum asset counts,
    /// and 64-char lowercase hex SHA-256 format.
    pub fn validate_schema(&self) -> Result<()> {
        if self.schema != MENU_ART_APPROVAL_SCHEMA {
            return Err(RsmError::MenuArtApprovalFailed(format!(
                "unsupported approval schema '{}' (expected '{MENU_ART_APPROVAL_SCHEMA}')",
                self.schema
            )));
        }

        for (field, val, max_len) in [
            ("stage_slug", self.stage_slug.as_str(), 64),
            ("rally_slug", self.rally_slug.as_str(), 64),
            ("approved_by", self.approved_by.as_str(), 128),
            ("approved_at_utc", self.approved_at_utc.as_str(), 64),
        ] {
            let trimmed = val.trim();
            if trimmed.is_empty() || trimmed.len() > max_len {
                return Err(RsmError::MenuArtApprovalFailed(format!(
                    "approval field '{field}' must be non-empty and <= {max_len} bytes"
                )));
            }
            if val.bytes().any(|b| b.is_ascii_control()) {
                return Err(RsmError::MenuArtApprovalFailed(format!(
                    "approval field '{field}' contains control characters"
                )));
            }
        }

        let hero_norm = self.hero_source.trim().to_ascii_lowercase();
        if FORBIDDEN_HERO_SOURCES.contains(&hero_norm.as_str()) {
            return Err(RsmError::MenuArtApprovalFailed(format!(
                "forbidden hero_source '{}' (RBR screenshots and stock ACR hero images are not allowed for release builds)",
                self.hero_source
            )));
        }
        if self.hero_source.len() > 64 || self.hero_source.bytes().any(|b| b.is_ascii_control()) {
            return Err(RsmError::MenuArtApprovalFailed(
                "approval field 'hero_source' is invalid".to_string(),
            ));
        }

        validate_lower_sha256("contact_sheet_sha256", &self.contact_sheet_sha256)?;

        if self.rally_art_sha256.len() < MIN_RALLY_ART_ENTRIES {
            return Err(RsmError::MenuArtApprovalFailed(format!(
                "rally_art_sha256 requires at least {MIN_RALLY_ART_ENTRIES} entries, found {}",
                self.rally_art_sha256.len()
            )));
        }
        for (name, hash) in &self.rally_art_sha256 {
            validate_art_filename("rally_art_sha256", name)?;
            validate_lower_sha256(&format!("rally_art_sha256.{name}"), hash)?;
        }

        if self.stage_art_sha256.len() < MIN_STAGE_ART_ENTRIES {
            return Err(RsmError::MenuArtApprovalFailed(format!(
                "stage_art_sha256 requires at least {MIN_STAGE_ART_ENTRIES} entries, found {}",
                self.stage_art_sha256.len()
            )));
        }
        for (name, hash) in &self.stage_art_sha256 {
            validate_art_filename("stage_art_sha256", name)?;
            validate_lower_sha256(&format!("stage_art_sha256.{name}"), hash)?;
        }

        Ok(())
    }

    /// Parse and schema-validate `menu_art_approval.json` from raw bytes.
    pub fn parse_and_validate_bytes(raw: &[u8]) -> Result<Self> {
        let approval: Self = serde_json::from_slice(raw).map_err(|e| {
            RsmError::MenuArtApprovalFailed(format!("malformed menu_art_approval.json: {e}"))
        })?;
        approval.validate_schema()?;
        Ok(approval)
    }

    /// Parse and schema-validate `menu_art_approval.json` from disk.
    pub fn parse_and_validate_file(path: &Path) -> Result<Self> {
        let meta = fs::metadata(path).map_err(|e| {
            RsmError::MenuArtApprovalFailed(format!(
                "cannot read menu_art_approval.json at '{}': {e}",
                path.display()
            ))
        })?;
        if meta.len() > MAX_APPROVAL_BYTES {
            return Err(RsmError::SizeLimitExceeded(
                path.display().to_string(),
                meta.len(),
                MAX_APPROVAL_BYTES,
            ));
        }
        let raw = fs::read(path).map_err(|e| {
            RsmError::MenuArtApprovalFailed(format!(
                "failed to read '{}': {e}",
                path.display()
            ))
        })?;
        Self::parse_and_validate_bytes(&raw)
    }

    /// Recompute exact SHA-256 of embedded or in-memory `contact_sheet_menu_art.jpg` bytes and fail hard on any mismatch.
    pub fn verify_contact_sheet_bytes(&self, bytes: &[u8]) -> Result<()> {
        if bytes.is_empty() {
            return Err(RsmError::MenuArtApprovalFailed(
                "contact_sheet_menu_art.jpg is empty".to_string(),
            ));
        }
        let actual = sha256_bytes_hex(bytes);
        if actual != self.contact_sheet_sha256 {
            return Err(RsmError::MenuArtApprovalFailed(format!(
                "contact_sheet_menu_art.jpg SHA-256 mismatch: approval expects {}, got {} (re-generate and re-approve contact sheet)",
                self.contact_sheet_sha256, actual
            )));
        }
        Ok(())
    }

    /// Recompute exact SHA-256 of `contact_sheet_menu_art.jpg` on disk and fail hard if missing or mismatched.
    pub fn verify_contact_sheet_file(&self, path: &Path) -> Result<()> {
        let meta = fs::metadata(path).map_err(|e| {
            RsmError::MenuArtApprovalFailed(format!(
                "contact_sheet_menu_art.jpg missing or unreadable at '{}': {e}",
                path.display()
            ))
        })?;
        if meta.len() == 0 {
            return Err(RsmError::MenuArtApprovalFailed(format!(
                "contact_sheet_menu_art.jpg at '{}' is empty",
                path.display()
            )));
        }
        if meta.len() > MAX_CONTACT_SHEET_BYTES {
            return Err(RsmError::SizeLimitExceeded(
                path.display().to_string(),
                meta.len(),
                MAX_CONTACT_SHEET_BYTES,
            ));
        }
        let actual = sha256_file_hex(path)?;
        if actual != self.contact_sheet_sha256 {
            return Err(RsmError::MenuArtApprovalFailed(format!(
                "contact_sheet_menu_art.jpg SHA-256 mismatch at '{}': approval expects {}, got {}",
                path.display(),
                self.contact_sheet_sha256,
                actual
            )));
        }
        Ok(())
    }

    /// Verify every single rally & stage art PNG listed in `rally_art_sha256` and `stage_art_sha256`
    /// against files inside `ui_art_dir`. Fails hard on ANY missing file or 1-byte SHA-256 mismatch.
    pub fn verify_ui_art_dir(&self, ui_art_dir: &Path) -> Result<usize> {
        if !ui_art_dir.is_dir() {
            return Err(RsmError::MenuArtApprovalFailed(format!(
                "--ui-art-dir '{}' does not exist or is not a directory",
                ui_art_dir.display()
            )));
        }

        let mut checked = 0usize;
        for (group, map) in [
            ("rally_art_sha256", &self.rally_art_sha256),
            ("stage_art_sha256", &self.stage_art_sha256),
        ] {
            for (filename, expected_hash) in map {
                let Some(found_path) = find_art_file_in_dir(ui_art_dir, filename) else {
                    return Err(RsmError::MenuArtApprovalFailed(format!(
                        "{group}: required approved art file '{filename}' not found in '{}'",
                        ui_art_dir.display()
                    )));
                };
                let actual_hash = sha256_file_hex(&found_path)?;
                if actual_hash != *expected_hash {
                    return Err(RsmError::MenuArtApprovalFailed(format!(
                        "{group}: '{filename}' SHA-256 mismatch in '{}': approval expects {expected_hash}, got {actual_hash} (art changed after approval)",
                        found_path.display()
                    )));
                }
                checked += 1;
            }
        }
        Ok(checked)
    }

    /// Defense-in-depth check when `--ui-art-dir` was omitted: if any approved PNG filename exists
    /// alongside `menu_art_approval.json`, verify its exact SHA-256 so modified PNGs cannot slip through.
    pub fn verify_present_art_in_dir(&self, dir: &Path) -> Result<usize> {
        if !dir.is_dir() {
            return Ok(0);
        }
        let mut checked = 0usize;
        for (group, map) in [
            ("rally_art_sha256", &self.rally_art_sha256),
            ("stage_art_sha256", &self.stage_art_sha256),
        ] {
            for (filename, expected_hash) in map {
                if let Some(found_path) = find_art_file_in_dir(dir, filename) {
                    let actual_hash = sha256_file_hex(&found_path)?;
                    if actual_hash != *expected_hash {
                        return Err(RsmError::MenuArtApprovalFailed(format!(
                            "{group}: '{filename}' SHA-256 mismatch in '{}': approval expects {expected_hash}, got {actual_hash}",
                            found_path.display()
                        )));
                    }
                    checked += 1;
                }
            }
        }
        Ok(checked)
    }
}

fn find_art_file_in_dir(root: &Path, filename: &str) -> Option<PathBuf> {
    let direct = root.join(filename);
    if direct.is_file() {
        return Some(direct);
    }
    // Also check one level of subdirectories (e.g. rally/, stage/, UI/) to support grouped folders
    if let Ok(entries) = fs::read_dir(root) {
        let mut subdirs: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect();
        subdirs.sort();
        for sub in subdirs {
            let candidate = sub.join(filename);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

fn validate_art_filename(group: &str, name: &str) -> Result<()> {
    if name.is_empty()
        || name.len() > 128
        || name.contains('/')
        || name.contains('\\')
        || name.contains(':')
        || name == "."
        || name == ".."
        || name.bytes().any(|b| b.is_ascii_control())
    {
        return Err(RsmError::MenuArtApprovalFailed(format!(
            "{group} contains invalid art filename '{name}'"
        )));
    }
    Ok(())
}

fn validate_lower_sha256(field: &str, hash: &str) -> Result<()> {
    if hash.len() != 64 || !hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return Err(RsmError::MenuArtApprovalFailed(format!(
            "approval field '{field}' must be 64 lowercase hex characters"
        )));
    }
    Ok(())
}

pub fn sha256_bytes_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

pub fn sha256_file_hex(path: &Path) -> Result<String> {
    let file = File::open(path)?;
    let mut reader = BufReader::new(file);
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

/// Stamp `"channel"` (`"release"` | `"draft"`) and optional menu-art approval summary metadata
/// directly into serialized `menu_card.json` bytes without mutating the source file on disk or
/// stripping any existing fields.
pub fn stamp_menu_card_json(
    raw_json: &[u8],
    channel: StageChannel,
    approval: Option<&MenuArtApproval>,
) -> Result<Vec<u8>> {
    let mut val: serde_json::Value = serde_json::from_slice(raw_json)?;
    let Some(obj) = val.as_object_mut() else {
        return Err(RsmError::InvalidManifest(
            "menu_card.json root must be a JSON object".to_string(),
        ));
    };

    obj.insert(
        "channel".to_string(),
        serde_json::Value::String(channel.as_str().to_string()),
    );

    match (channel, approval) {
        (StageChannel::Release, Some(app)) => {
            obj.insert(
                "menu_art_approved".to_string(),
                serde_json::Value::Bool(true),
            );
            obj.insert(
                "menu_art_approved_by".to_string(),
                serde_json::Value::String(app.approved_by.clone()),
            );
            obj.insert(
                "menu_art_approved_at_utc".to_string(),
                serde_json::Value::String(app.approved_at_utc.clone()),
            );
        }
        (StageChannel::Draft, _) => {
            obj.insert(
                "menu_art_approved".to_string(),
                serde_json::Value::Bool(false),
            );
            obj.remove("menu_art_approved_by");
            obj.remove("menu_art_approved_at_utc");
        }
        (StageChannel::Release, None) => {
            // dev_smoke release without approval: leave approval fields unset
            obj.remove("menu_art_approved");
            obj.remove("menu_art_approved_by");
            obj.remove("menu_art_approved_at_utc");
        }
    }

    Ok(serde_json::to_vec_pretty(&val)?)
}

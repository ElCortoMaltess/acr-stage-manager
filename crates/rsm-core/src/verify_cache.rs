//! Small on-disk memory of packs that already passed the full check, so opening the SAME file
//! again shows its Action Preview at once.
//!
//! Key = (full path, file size, last-modified time, Manager version). Any change to the file or
//! to the Manager makes the entry miss and the pack is checked again. The cache only speeds up
//! the PREVIEW: [`crate::manager::StageManager::install_stage_with_foreign`] always re-runs the
//! full check itself before writing anything to the game folder.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde::{Deserialize, Serialize};

use crate::error::Result;
use crate::journal::atomic_write_bytes;
use crate::manager::InspectedPack;

pub const VERIFY_CACHE_FILENAME: &str = "verify_cache.json";
/// Newest entries kept (each holds one manifest, a few KB).
pub const VERIFY_CACHE_MAX_ENTRIES: usize = 16;
const CACHE_FORMAT: u32 = 1;

/// Identity of a pack file on disk at one moment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackFingerprint {
    pub path_key: String,
    pub size: u64,
    pub mtime_secs: u64,
    pub mtime_nanos: u32,
}

impl PackFingerprint {
    pub fn of(path: &Path) -> std::io::Result<Self> {
        let md = fs::metadata(path)?;
        let mtime = md.modified()?.duration_since(UNIX_EPOCH).unwrap_or_default();
        let full = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        Ok(Self {
            path_key: full.to_string_lossy().to_ascii_lowercase(),
            size: md.len(),
            mtime_secs: mtime.as_secs(),
            mtime_nanos: mtime.subsec_nanos(),
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CacheEntry {
    fingerprint: PackFingerprint,
    tool_version: String,
    inspected: InspectedPack,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct CacheFile {
    format: u32,
    entries: Vec<CacheEntry>,
}

/// Verified-pack memory stored as `<dir>/verify_cache.json`.
#[derive(Debug, Clone)]
pub struct VerifyCache {
    file: PathBuf,
}

impl VerifyCache {
    pub fn new(dir: &Path) -> Self {
        Self {
            file: dir.join(VERIFY_CACHE_FILENAME),
        }
    }

    fn load(&self) -> CacheFile {
        let Ok(bytes) = fs::read(&self.file) else {
            return CacheFile::default();
        };
        match serde_json::from_slice::<CacheFile>(&bytes) {
            Ok(c) if c.format == CACHE_FORMAT => c,
            _ => CacheFile::default(),
        }
    }

    /// The stored check result if `fp` (path, size, time) and the Manager version still match.
    pub fn lookup(&self, fp: &PackFingerprint) -> Option<InspectedPack> {
        self.load()
            .entries
            .into_iter()
            .find(|e| &e.fingerprint == fp && e.tool_version == env!("CARGO_PKG_VERSION"))
            .map(|e| e.inspected)
    }

    /// Remember a pack that passed the full check. `fp_before` is the fingerprint taken BEFORE
    /// the check started: if the file changed during the check, nothing is stored.
    pub fn store(&self, pack_path: &Path, fp_before: &PackFingerprint, inspected: &InspectedPack) -> Result<bool> {
        let Ok(fp_after) = PackFingerprint::of(pack_path) else {
            return Ok(false);
        };
        if &fp_after != fp_before {
            return Ok(false);
        }
        let mut cache = self.load();
        cache.format = CACHE_FORMAT;
        cache.entries.retain(|e| e.fingerprint.path_key != fp_before.path_key);
        cache.entries.push(CacheEntry {
            fingerprint: fp_before.clone(),
            tool_version: env!("CARGO_PKG_VERSION").to_string(),
            inspected: inspected.clone(),
        });
        let excess = cache.entries.len().saturating_sub(VERIFY_CACHE_MAX_ENTRIES);
        cache.entries.drain(0..excess);
        if let Some(parent) = self.file.parent() {
            fs::create_dir_all(parent)?;
        }
        atomic_write_bytes(&self.file, &serde_json::to_vec(&cache)?)?;
        Ok(true)
    }

    /// Forget one pack (e.g. after its install failed the re-check).
    pub fn forget(&self, pack_path: &Path) -> Result<()> {
        let Ok(fp) = PackFingerprint::of(pack_path) else {
            return Ok(());
        };
        let mut cache = self.load();
        let before = cache.entries.len();
        cache.entries.retain(|e| e.fingerprint.path_key != fp.path_key);
        if cache.entries.len() != before {
            atomic_write_bytes(&self.file, &serde_json::to_vec(&cache)?)?;
        }
        Ok(())
    }
}

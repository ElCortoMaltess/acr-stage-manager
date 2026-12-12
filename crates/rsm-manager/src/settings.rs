//! Settings persistence (`%APPDATA%\RSM_StageManager\settings.json`), safe Windows URL/folder opening,
//! and strictly non-blocking/offline-safe optional update-catalog checking (`versions.json`).

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use rsm_core::journal::atomic_write_bytes;
use rsm_core::pack::{validate_maker_url, BuildNumber};
use rsm_core::trust_catalog::{https_get_bytes, TrustCatalog};
use serde::{Deserialize, Serialize};

pub const VERSIONS_FEED_URL: &str = "https://rallystudiomaker.com/api/versions.json";
pub const COMMUNITY_STAGES_URL: &str = "https://rallystudiomaker.com/stages/";
pub const MAX_VERSIONS_FEED_BYTES: usize = 512 * 1024; // 512 KiB

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AppSettings {
    pub game_root: Option<PathBuf>,
    pub last_verified_game_build: Option<String>,
    /// Stems of foreign stage/registry packs in `~mods` opted into RSM's merged registry.
    #[serde(default)]
    pub included_foreign_stems: Vec<String>,
    /// Optional local file path or `file://` URI to a `versions.json` catalog for update hints.
    /// Quiet no-op when unset or unreachable (never blocks UI or crashes offline).
    #[serde(default)]
    pub versions_url: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
struct VersionsCatalog {
    #[serde(default)]
    stages: BTreeMap<String, StageVersionEntry>,
}

#[derive(Debug, Clone, Deserialize)]
struct StageVersionEntry {
    latest_build: String,
    #[serde(default)]
    label: Option<String>,
    #[serde(default)]
    display_label: Option<String>,
    #[serde(default)]
    page_url: Option<String>,
}

impl StageVersionEntry {
    fn effective_label(&self) -> Option<&str> {
        self.label
            .as_deref()
            .or(self.display_label.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
    }
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub struct StageUpdateHint {
    pub latest_build: String,
    pub display_text: String,
    pub page_url: Option<String>,
}

/// Parse a numeric / semver-style version string like `v1.2`, `1.10.3`, `v1.0-beta`
/// into `(numeric_parts, has_prerelease)` for fallback comparison when non-`bN` versions appear.
fn parse_numeric_version(s: &str) -> Option<(Vec<u64>, bool)> {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return None;
    }
    let stripped = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed);
    let (core, has_prerelease) = match stripped.split_once('-') {
        Some((c, pre)) => (c, !pre.trim().is_empty()),
        None => (stripped, false),
    };
    if core.is_empty() {
        return None;
    }
    let mut parts = Vec::new();
    for seg in core.split('.') {
        if seg.is_empty() || !seg.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        parts.push(seg.parse::<u64>().ok()?);
    }
    Some((parts, has_prerelease))
}

/// Compare two version strings using `BuildNumber` (`bN-YYYYMMDD-HHMM`) first,
/// falling back cleanly to semver/numeric comparison (e.g. `v1.2 > v1.1`, `1.10 > 1.2`).
pub fn compare_versions(a: &str, b: &str) -> Option<Ordering> {
    let a_t = a.trim();
    let b_t = b.trim();
    if let (Ok(bn_a), Ok(bn_b)) = (a_t.parse::<BuildNumber>(), b_t.parse::<BuildNumber>()) {
        return Some(bn_a.cmp(&bn_b));
    }
    if let (Some((pa, pre_a)), Some((pb, pre_b))) =
        (parse_numeric_version(a_t), parse_numeric_version(b_t))
    {
        let max_len = pa.len().max(pb.len());
        for i in 0..max_len {
            let va = pa.get(i).copied().unwrap_or(0);
            let vb = pb.get(i).copied().unwrap_or(0);
            match va.cmp(&vb) {
                Ordering::Equal => continue,
                ord => return Some(ord),
            }
        }
        // Release (no prerelease suffix) sorts strictly above prerelease of same numeric core.
        return Some(pre_b.cmp(&pre_a));
    }
    None
}

fn sanitize_https_url(url: Option<&str>) -> Option<String> {
    url.map(str::trim)
        .filter(|u| !u.is_empty() && validate_maker_url(u).is_ok())
        .map(str::to_string)
}

fn format_update_display_text(label: Option<&str>, latest_build: &str) -> String {
    match label.map(str::trim).filter(|s| !s.is_empty()) {
        Some(lbl) => format!("{lbl} ({latest_build})"),
        None => latest_build.to_string(),
    }
}

fn resolve_local_versions_path(raw_url: &str) -> Option<PathBuf> {
    let trimmed = raw_url.trim();
    if trimmed.is_empty()
        || trimmed.starts_with("http://")
        || trimmed.starts_with("https://")
    {
        return None;
    }
    if let Some(rest) = trimmed.strip_prefix("file:///") {
        Some(PathBuf::from(rest.replace('/', "\\")))
    } else if let Some(rest) = trimmed.strip_prefix("file://") {
        Some(PathBuf::from(rest))
    } else {
        Some(PathBuf::from(trimmed))
    }
}

fn load_versions_catalog_file(path: &Path) -> Option<VersionsCatalog> {
    let bytes = fs::read(path).ok()?;
    if bytes.len() > MAX_VERSIONS_FEED_BYTES {
        return None;
    }
    serde_json::from_slice::<VersionsCatalog>(&bytes).ok()
}

/// Non-blocking-friendly HTTPS fetch of `VERSIONS_FEED_URL`
/// (reusing `trust_catalog.rs`'s Win32 `WinHttp` downloader, max 512 KiB, quiet no-op offline)
/// with atomic write to `dest` (`%APPDATA%\RSM_StageManager\trust\versions.json`).
pub fn refresh_versions_feed_to_path(dest: &Path) -> bool {
    let Some(rest) = VERSIONS_FEED_URL.strip_prefix("https://") else {
        return false;
    };
    let Some((host, path_tail)) = rest.split_once('/') else {
        return false;
    };
    let path = format!("/{path_tail}");
    let Some(bytes) = https_get_bytes(host, &path, MAX_VERSIONS_FEED_BYTES) else {
        return false;
    };
    if serde_json::from_slice::<VersionsCatalog>(&bytes).is_err() {
        return false;
    }
    if let Some(parent) = dest.parent() {
        let _ = fs::create_dir_all(parent);
    }
    atomic_write_bytes(dest, &bytes).is_ok()
}

/// Merge update hints across:
/// 1. Local `versions_url` (if configured),
/// 2. Cached/refreshed `versions.json`, and
/// 3. Verified `TrustCatalog` (`latest_approved_builds()`),
/// picking the strictly newest version per installed `stage_id` (`BuildNumber` first, with
/// semver/numeric fallback). Strictly offline-safe (zero network I/O).
pub fn check_all_updates(
    versions_url: Option<&str>,
    cached_versions_path: Option<&Path>,
    trust_catalog: Option<&TrustCatalog>,
    installed_builds: &[(String, String)],
) -> BTreeMap<String, StageUpdateHint> {
    let local_catalog = versions_url
        .and_then(resolve_local_versions_path)
        .and_then(|p| load_versions_catalog_file(&p));
    let cached_catalog = cached_versions_path.and_then(load_versions_catalog_file);
    let trust_latest = trust_catalog.map(TrustCatalog::latest_approved_builds);

    let mut updates = BTreeMap::new();

    for (stage_id, cur_build_str) in installed_builds {
        let mut candidates: Vec<(String, Option<String>, Option<String>)> = Vec::new();

        if let Some(entry) = local_catalog.as_ref().and_then(|c| c.stages.get(stage_id)) {
            candidates.push((
                entry.latest_build.trim().to_string(),
                entry.effective_label().map(str::to_string),
                sanitize_https_url(entry.page_url.as_deref()),
            ));
        }
        if let Some(entry) = cached_catalog.as_ref().and_then(|c| c.stages.get(stage_id)) {
            candidates.push((
                entry.latest_build.trim().to_string(),
                entry.effective_label().map(str::to_string),
                sanitize_https_url(entry.page_url.as_deref()),
            ));
        }
        if let Some((bn, lbl, url)) = trust_latest.as_ref().and_then(|m| m.get(stage_id)) {
            candidates.push((
                bn.trim().to_string(),
                lbl.as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string),
                sanitize_https_url(url.as_deref()),
            ));
        }

        let mut best: Option<(String, Option<String>, Option<String>)> = None;
        for (cand_build, cand_label, cand_url) in candidates {
            if compare_versions(&cand_build, cur_build_str) != Some(Ordering::Greater) {
                continue;
            }
            match &mut best {
                None => {
                    best = Some((cand_build, cand_label, cand_url));
                }
                Some((best_build, best_label, best_url)) => {
                    match compare_versions(&cand_build, best_build) {
                        Some(Ordering::Greater) => {
                            *best_build = cand_build;
                            *best_label = cand_label;
                            *best_url = cand_url;
                        }
                        Some(Ordering::Equal) => {
                            if best_label.is_none() {
                                *best_label = cand_label;
                            }
                            if best_url.is_none() {
                                *best_url = cand_url;
                            }
                        }
                        _ => {}
                    }
                }
            }
        }

        if let Some((latest_build, label, page_url)) = best {
            let display_text = format_update_display_text(label.as_deref(), &latest_build);
            updates.insert(
                stage_id.clone(),
                StageUpdateHint {
                    latest_build,
                    display_text,
                    page_url,
                },
            );
        }
    }

    updates
}

/// Strictly non-blocking, offline-safe update check against an optional local `versions.json` catalog.
/// Returns `stage_id -> displayable newer build string` for installed stages that have a strictly
/// higher `BuildNumber`. Silently returns an empty map when unset, offline, or unparseable.
#[allow(dead_code)]
pub fn check_updates_offline_safe(
    versions_url: Option<&str>,
    installed_builds: &[(String, String)],
) -> BTreeMap<String, String> {
    let mut updates = BTreeMap::new();
    let Some(raw_url) = versions_url.map(str::trim).filter(|s| !s.is_empty()) else {
        return updates;
    };

    // Offline-safe local file / file:// support only (never performs blocking network I/O on the UI thread).
    let local_path = if let Some(rest) = raw_url.strip_prefix("file:///") {
        PathBuf::from(rest.replace('/', "\\"))
    } else if let Some(rest) = raw_url.strip_prefix("file://") {
        PathBuf::from(rest)
    } else if raw_url.starts_with("http://") || raw_url.starts_with("https://") {
        return updates;
    } else {
        PathBuf::from(raw_url)
    };

    let Ok(bytes) = fs::read(&local_path) else {
        return updates;
    };
    let Ok(catalog) = serde_json::from_slice::<VersionsCatalog>(&bytes) else {
        return updates;
    };

    for (stage_id, cur_build_str) in installed_builds {
        let Some(entry) = catalog.stages.get(stage_id) else {
            continue;
        };
        let (Ok(cur_bn), Ok(latest_bn)) = (
            cur_build_str.parse::<BuildNumber>(),
            entry.latest_build.parse::<BuildNumber>(),
        ) else {
            continue;
        };
        if latest_bn > cur_bn {
            let text = match &entry.label {
                Some(lbl) if !lbl.trim().is_empty() => format!("{lbl} ({})", entry.latest_build),
                _ => entry.latest_build.clone(),
            };
            updates.insert(stage_id.clone(), text);
        }
    }

    updates
}

pub fn app_data_dir() -> PathBuf {
    if let Ok(appdata) = std::env::var("APPDATA") {
        PathBuf::from(appdata).join("RSM_StageManager")
    } else {
        PathBuf::from("RSM_StageManager_state")
    }
}

pub fn settings_path() -> PathBuf {
    app_data_dir().join("settings.json")
}

pub fn cached_versions_path() -> PathBuf {
    app_data_dir().join("trust").join("versions.json")
}

pub fn logs_dir() -> PathBuf {
    app_data_dir().join("logs")
}

pub fn load_settings() -> AppSettings {
    let path = settings_path();
    fs::read(&path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

pub fn save_settings(settings: &AppSettings) -> std::io::Result<()> {
    let dir = app_data_dir();
    fs::create_dir_all(&dir)?;
    let bytes = serde_json::to_vec_pretty(settings).unwrap_or_default();
    fs::write(settings_path(), bytes)
}

#[cfg(windows)]
fn shell_execute_open_wide(target_wide: &[u16]) {
    #[link(name = "shell32")]
    extern "system" {
        fn ShellExecuteW(
            hwnd: *mut core::ffi::c_void,
            lp_operation: *const u16,
            lp_file: *const u16,
            lp_parameters: *const u16,
            lp_directory: *const u16,
            n_show_cmd: i32,
        ) -> isize;
    }
    const SW_SHOWNORMAL: i32 = 1;
    let op: Vec<u16> = "open".encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            op.as_ptr(),
            target_wide.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        );
    }
}

/// Open an `https://` URL in the user's default browser via direct Win32 `ShellExecuteW`
/// (strictly rejects non-https URLs and shell metacharacters; never invokes `cmd.exe`).
pub fn open_https_url(url: &str) {
    if rsm_core::pack::validate_maker_url(url).is_err() {
        return;
    }
    #[cfg(windows)]
    {
        let target: Vec<u16> = url.encode_utf16().chain(std::iter::once(0)).collect();
        shell_execute_open_wide(&target);
    }
}

/// Open a local folder in Windows Explorer via `ShellExecuteW` (spawns zero subprocesses).
pub fn open_folder(path: &Path) {
    if !path.is_dir() {
        return;
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        let target: Vec<u16> = path
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        shell_execute_open_wide(&target);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_updates_offline_safe_handles_missing_and_valid_catalog() {
        let installed = vec![
            ("es5bozouls".to_string(), "b18-20261201-2015".to_string()),
            ("causses917".to_string(), "b25-20261203-0550".to_string()),
        ];

        // None or unreachable path -> quiet no-op
        assert!(check_updates_offline_safe(None, &installed).is_empty());
        assert!(check_updates_offline_safe(
            Some(r"Z:\nonexistent\versions.json"),
            &installed
        )
        .is_empty());
        assert!(check_updates_offline_safe(
            Some("https://offline.invalid/versions.json"),
            &installed
        )
        .is_empty());

        // Local catalog with newer es5bozouls & older causses917
        let tmp = tempfile::TempDir::new().unwrap();
        let cat = tmp.path().join("versions.json");
        fs::write(
            &cat,
            r#"{
                "stages": {
                    "es5bozouls": { "latest_build": "b19-20261204-1000", "label": "v1.1" },
                    "causses917": { "latest_build": "b24-20261202-1000", "label": "v0.9" }
                }
            }"#,
        )
        .unwrap();

        let updates = check_updates_offline_safe(cat.to_str(), &installed);
        assert_eq!(updates.len(), 1);
        assert_eq!(
            updates.get("es5bozouls").map(String::as_str),
            Some("v1.1 (b19-20261204-1000)")
        );
        assert!(!updates.contains_key("causses917"));
    }

    #[test]
    fn compare_versions_supports_build_number_and_semver_fallback() {
        assert_eq!(
            compare_versions("b19-20261203-0441", "b18-20261201-2015"),
            Some(Ordering::Greater)
        );
        assert_eq!(
            compare_versions("b18-20261201-2015", "b18-20261201-2015"),
            Some(Ordering::Equal)
        );
        assert_eq!(compare_versions("v1.2", "v1.1"), Some(Ordering::Greater));
        assert_eq!(compare_versions("1.10", "1.2"), Some(Ordering::Greater));
        assert_eq!(compare_versions("v1.2.0", "1.2"), Some(Ordering::Equal));
        assert_eq!(
            compare_versions("v1.0", "v1.0-beta"),
            Some(Ordering::Greater)
        );
        // Incomparable formats return None (never false-positive)
        assert_eq!(compare_versions("b19-20261203-0441", "v1.2"), None);
    }

    #[test]
    fn check_all_updates_merges_trust_catalog_and_cached_versions_and_is_offline_safe() {
        use rsm_core::trust_catalog::{TrustCatalog, TrustCatalogEntry, TRUST_CATALOG_SCHEMA};

        let installed = vec![
            ("es5bozouls".to_string(), "b18-20261201-2015".to_string()),
            ("shakedown".to_string(), "b25-20261203-0550".to_string()),
            ("semverstage".to_string(), "v1.1".to_string()),
        ];

        // 1. Offline safety: missing paths / remote https versions_url / None trust catalog -> empty
        assert!(check_all_updates(
            Some("https://offline.invalid/versions.json"),
            Some(Path::new(r"Z:\nonexistent\versions.json")),
            None,
            &installed,
        )
        .is_empty());

        // 2. Merge cached versions.json + verified TrustCatalog, picking strictly highest build
        let tmp = tempfile::TempDir::new().unwrap();
        let cached_path = tmp.path().join("versions.json");
        fs::write(
            &cached_path,
            r#"{
                "stages": {
                    "es5bozouls": {
                        "latest_build": "b19-20261203-0441",
                        "label": "v1.1",
                        "page_url": "https://rallystudiomaker.com/stages/#es5bozouls"
                    },
                    "shakedown": {
                        "latest_build": "b26-20261204-0800",
                        "display_label": "v1.1",
                        "page_url": "https://rallystudiomaker.com/stages/#shakedown"
                    },
                    "semverstage": {
                        "latest_build": "v1.2",
                        "page_url": "javascript:alert(1)"
                    }
                }
            }"#,
        )
        .unwrap();

        let sha = "a".repeat(64);
        let trust = TrustCatalog {
            schema: TRUST_CATALOG_SCHEMA.to_string(),
            updated_utc: "2026-12-04T00:00:00Z".to_string(),
            approved: vec![
                TrustCatalogEntry {
                    stage_id: "es5bozouls".to_string(),
                    rally_id: "rivesdolt".to_string(),
                    version: "b20-20261204-1200".to_string(),
                    sha256: sha.clone(),
                    title: "ES5 Bozouls".to_string(),
                    maker: "ElCortoMaltess".to_string(),
                    display_label: Some("v1.2".to_string()),
                    page_url: Some("https://rallystudiomaker.com/stages/#es5-v12".to_string()),
                },
                TrustCatalogEntry {
                    stage_id: "shakedown".to_string(),
                    rally_id: "causses".to_string(),
                    version: "b25-20261203-0550".to_string(),
                    sha256: sha,
                    title: "Shakedown Villeneuve".to_string(),
                    maker: "ElCortoMaltess".to_string(),
                    display_label: Some("v1.0".to_string()),
                    page_url: None,
                },
            ],
            revoked_sha256: vec![],
        };

        let merged = check_all_updates(None, Some(&cached_path), Some(&trust), &installed);
        assert_eq!(merged.len(), 3);

        // es5bozouls: TrustCatalog (b20) beats cached versions.json (b19)
        let es5 = merged.get("es5bozouls").unwrap();
        assert_eq!(es5.latest_build, "b20-20261204-1200");
        assert_eq!(es5.display_text, "v1.2 (b20-20261204-1200)");
        assert_eq!(
            es5.page_url.as_deref(),
            Some("https://rallystudiomaker.com/stages/#es5-v12")
        );

        // shakedown: cached versions.json (b26) beats TrustCatalog (b25)
        let sd = merged.get("shakedown").unwrap();
        assert_eq!(sd.latest_build, "b26-20261204-0800");
        assert_eq!(sd.display_text, "v1.1 (b26-20261204-0800)");
        assert_eq!(
            sd.page_url.as_deref(),
            Some("https://rallystudiomaker.com/stages/#shakedown")
        );

        // semverstage: semver fallback v1.2 > v1.1, unsafe javascript: page_url stripped!
        let sv = merged.get("semverstage").unwrap();
        assert_eq!(sv.latest_build, "v1.2");
        assert_eq!(sv.display_text, "v1.2");
        assert_eq!(sv.page_url, None);
    }
}

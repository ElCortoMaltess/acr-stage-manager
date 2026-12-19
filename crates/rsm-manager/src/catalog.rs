//! Zero-telemetry Verified Community Stage Catalog client for RSM Stage Manager.
//!
//! Fetches and caches:
//! - `https://rallystudiomaker.com/api/stages` (community stage listing with country badges,
//!   surface tags, length, rally grouping, `build_id`, `pack_kind`, and download URLs)
//! - `https://rallystudiomaker.com/trust/catalog.json` + `.sig` (Ed25519-verified TrustCatalog)
//!
//! Supports `RSM_CATALOG_URL` env override (local directory, local JSON file, `file://`,
//! `http://127.0.0.1:<port>`, or `https://...`) for offline and automated unit/integration tests.
//! Zero telemetry: read-only GET requests, no cookies, no machine IDs, no tracking headers.

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rsm_core::fixed_block;
use rsm_core::journal::atomic_write_bytes;
use rsm_core::pack::{
    hash_file, validate_maker_url, validate_rsmstage, PackKind, ValidatedPack,
};
use rsm_core::signing::{SignatureStatus, MAX_SIGNATURE_BYTES};
use rsm_core::trust_catalog::{
    https_download_to_file, https_get_bytes, load_cached_trust_catalog,
    verify_trust_catalog_bytes, TrustCatalog, MAX_TRUST_CATALOG_BYTES, TRUST_CATALOG_FILENAME,
    TRUST_CATALOG_SIG_FILENAME,
};
use rsm_core::{Result, RsmError};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::settings::compare_versions;

pub const DEFAULT_CATALOG_ORIGIN: &str = "https://rallystudiomaker.com";
pub const CATALOG_URL_ENV: &str = "RSM_CATALOG_URL";
pub const CACHED_STAGES_FILENAME: &str = "stages.json";
pub const MAX_STAGES_FEED_BYTES: usize = 2 * 1024 * 1024; // 2 MiB
pub const MAX_PACK_DOWNLOAD_BYTES: u64 = 16 * 1024 * 1024 * 1024; // 16 GiB

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CatalogStageRaw {
    pub stage_id: String,
    #[serde(default)]
    pub rally_id: String,
    #[serde(default)]
    pub rally_name: String,
    #[serde(alias = "title", alias = "name")]
    pub stage_name: String,
    #[serde(default, alias = "country", alias = "country_code")]
    pub country_code: Option<String>,
    #[serde(default)]
    pub surface: Option<String>,
    #[serde(default, alias = "length")]
    pub length_km: Option<f32>,
    #[serde(default)]
    pub stage_order: Option<u32>,
    #[serde(default, alias = "maker")]
    pub maker_name: String,
    #[serde(default)]
    pub maker_url: Option<String>,
    #[serde(default)]
    pub build_id: Option<String>,
    #[serde(default, alias = "version")]
    pub build_number: Option<String>,
    #[serde(default, alias = "label")]
    pub display_label: Option<String>,
    #[serde(default)]
    pub pack_kind: Option<PackKind>,
    #[serde(default)]
    pub sha256: Option<String>,
    #[serde(default)]
    pub size_bytes: Option<u64>,
    #[serde(default, alias = "url")]
    pub download_url: Option<String>,
    #[serde(default)]
    pub page_url: Option<String>,
    #[serde(default, alias = "description")]
    pub summary: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
enum StagesApiPayload {
    List(Vec<CatalogStageRaw>),
    Wrapped {
        #[serde(default)]
        updated_utc: Option<String>,
        #[serde(default)]
        stages: Vec<CatalogStageRaw>,
    },
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Default)]
pub enum CatalogTrustBadge {
    VerifiedCatalog,
    Revoked,
    #[default]
    Unverified,
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub enum CatalogInstallStatus {
    NotInstalled,
    InstalledUpToDate,
    UpdateAvailable {
        installed_build_number: String,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct CatalogStageView {
    pub stage_id: String,
    pub rally_id: String,
    pub rally_name: String,
    pub stage_name: String,
    /// Normalized 2-letter ISO country badge (e.g., `"FR"`, `"PL"`, `"ES"`).
    pub country_code: Option<String>,
    /// Normalized surface tag (`"TARMAC"`, `"GRAVEL"`, `"SNOW"`).
    pub surface: Option<String>,
    pub length_km: Option<f32>,
    pub stage_order: Option<u32>,
    pub maker_name: String,
    pub maker_url: Option<String>,
    pub build_id: Option<String>,
    pub build_number: Option<String>,
    pub display_label: Option<String>,
    pub pack_kind: PackKind,
    pub sha256: Option<String>,
    pub size_bytes: Option<u64>,
    pub download_url: Option<String>,
    pub page_url: Option<String>,
    pub summary: Option<String>,
    pub trust_badge: CatalogTrustBadge,
}

impl CatalogStageView {
    /// Short 10-character prefix of `build_id` for compact display.
    pub fn short_build_id(&self) -> Option<&str> {
        self.build_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| &s[..s.len().min(10)])
    }

    /// Compare this catalog stage against an installed `(build_id, build_number)` pair.
    pub fn install_status(
        &self,
        installed_by_id: &BTreeMap<String, (String, String)>,
    ) -> CatalogInstallStatus {
        let Some((inst_build_id, inst_build_num)) = installed_by_id.get(&self.stage_id) else {
            return CatalogInstallStatus::NotInstalled;
        };

        if let Some(cat_bid) = self
            .build_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if cat_bid.eq_ignore_ascii_case(inst_build_id.trim()) {
                return CatalogInstallStatus::InstalledUpToDate;
            }
            // Different build_id: only flag UpdateAvailable if catalog build_number isn't strictly older.
            if let Some(cat_bn) = self
                .build_number
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                if compare_versions(cat_bn, inst_build_num) == Some(Ordering::Less) {
                    return CatalogInstallStatus::InstalledUpToDate;
                }
            }
            return CatalogInstallStatus::UpdateAvailable {
                installed_build_number: inst_build_num.clone(),
            };
        }

        if let Some(cat_bn) = self
            .build_number
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if compare_versions(cat_bn, inst_build_num) == Some(Ordering::Greater) {
                return CatalogInstallStatus::UpdateAvailable {
                    installed_build_number: inst_build_num.clone(),
                };
            }
        }

        CatalogInstallStatus::InstalledUpToDate
    }
}

#[derive(Debug, Clone, Default)]
pub struct CommunityCatalogSnapshot {
    pub stages: Vec<CatalogStageView>,
    pub trust_catalog: Option<TrustCatalog>,
    pub trust_verified: bool,
    pub updated_utc: Option<String>,
    pub source_label: String,
    pub from_cache: bool,
    pub allow_local_downloads: bool,
    pub error: Option<String>,
}

impl CommunityCatalogSnapshot {
    /// Look up a stage by exact `stage_id`.
    pub fn find_stage(&self, stage_id: &str) -> Option<&CatalogStageView> {
        self.stages
            .iter()
            .find(|s| s.stage_id.eq_ignore_ascii_case(stage_id))
    }

    /// Collect sorted unique country codes present in the catalog (`FR`, `PL`, `ES`, ...).
    pub fn country_codes(&self) -> Vec<String> {
        let mut set = std::collections::BTreeSet::new();
        for s in &self.stages {
            if let Some(cc) = &s.country_code {
                set.insert(cc.clone());
            }
        }
        set.into_iter().collect()
    }
}

#[derive(Debug, Clone)]
enum CatalogSource {
    RemoteBase {
        origin: String,
        stages_path: String,
        allow_local: bool,
    },
    LocalDir(PathBuf),
    LocalFile(PathBuf),
}

fn strip_file_scheme(raw: &str) -> Option<PathBuf> {
    if let Some(rest) = raw.strip_prefix("file:///") {
        Some(PathBuf::from(rest.replace('/', "\\")))
    } else if let Some(rest) = raw.strip_prefix("file://") {
        Some(PathBuf::from(rest))
    } else {
        None
    }
}

fn resolve_catalog_source(override_raw: Option<&str>) -> CatalogSource {
    let Some(trimmed) = override_raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return CatalogSource::RemoteBase {
            origin: DEFAULT_CATALOG_ORIGIN.to_string(),
            stages_path: "/api/stages".to_string(),
            allow_local: false,
        };
    };

    if let Some(local) = strip_file_scheme(trimmed) {
        return if local.is_file() {
            CatalogSource::LocalFile(local)
        } else {
            CatalogSource::LocalDir(local)
        };
    }

    if trimmed.starts_with("https://") || trimmed.starts_with("http://") {
        let is_loopback = is_loopback_http_url(trimmed);
        let scheme_len = if trimmed.starts_with("https://") {
            "https://".len()
        } else {
            "http://".len()
        };
        let rest = &trimmed[scheme_len..];
        let (authority, path_part) = match rest.split_once('/') {
            Some((a, p)) => (a, format!("/{}", p.trim_end_matches('/'))),
            None => (rest, String::new()),
        };
        let origin = format!("{}{}", &trimmed[..scheme_len], authority);
        let stages_path = if path_part.is_empty() || path_part == "/" {
            "/api/stages".to_string()
        } else if path_part.ends_with("/api/stages") || path_part.ends_with(".json") {
            path_part
        } else {
            format!("{path_part}/api/stages")
        };
        return CatalogSource::RemoteBase {
            origin,
            stages_path,
            allow_local: is_loopback,
        };
    }

    let p = PathBuf::from(trimmed);
    if p.is_file() {
        CatalogSource::LocalFile(p)
    } else {
        CatalogSource::LocalDir(p)
    }
}

fn is_loopback_http_url(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("http://") else {
        return false;
    };
    let authority = rest.split('/').next().unwrap_or("");
    let host = authority.split(':').next().unwrap_or("");
    host == "127.0.0.1" || host.eq_ignore_ascii_case("localhost")
}

fn split_https_url(url: &str) -> Option<(String, String)> {
    let rest = url.strip_prefix("https://")?;
    let (host, tail) = match rest.split_once('/') {
        Some((h, p)) => (h, format!("/{p}")),
        None => (rest, "/".to_string()),
    };
    if host.is_empty() || host.contains('@') || host.contains(':') {
        return None;
    }
    Some((host.to_string(), tail))
}

fn parse_loopback_http(url: &str) -> Option<(String, String)> {
    let rest = url.strip_prefix("http://")?;
    let (authority, tail) = match rest.split_once('/') {
        Some((a, p)) => (a, format!("/{p}")),
        None => (rest, "/".to_string()),
    };
    let host = authority.split(':').next().unwrap_or("");
    if host != "127.0.0.1" && !host.eq_ignore_ascii_case("localhost") {
        return None;
    }
    let addr = if authority.contains(':') {
        authority.to_string()
    } else {
        format!("{authority}:80")
    };
    Some((addr, tail))
}

/// Minimal loopback-only HTTP/1.1 GET client (zero extra crates, strictly `127.0.0.1`/`localhost`
/// for offline/unit tests using `RSM_CATALOG_URL=http://127.0.0.1:<port>`).
fn loopback_http_get_bytes(url: &str, max_bytes: usize) -> Option<Vec<u8>> {
    let (addr, path) = parse_loopback_http(url)?;
    let mut stream = TcpStream::connect(&addr).ok()?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let req = format!(
        "GET {path} HTTP/1.1\r\nHost: {addr}\r\nUser-Agent: RSM-StageManager/0.1\r\nConnection: close\r\n\r\n"
    );
    stream.write_all(req.as_bytes()).ok()?;

    let mut raw = Vec::new();
    let mut limited = stream.take((max_bytes + 16 * 1024) as u64);
    limited.read_to_end(&mut raw).ok()?;

    let header_end = raw.windows(4).position(|w| w == b"\r\n\r\n")?;
    let header_str = std::str::from_utf8(&raw[..header_end]).ok()?;
    let status_line = header_str.lines().next()?;
    let status_code: u16 = status_line.split_whitespace().nth(1)?.parse().ok()?;
    if status_code != 200 {
        return None;
    }
    let body = &raw[header_end + 4..];
    if body.len() > max_bytes {
        return None;
    }
    Some(body.to_vec())
}

fn loopback_http_download_to_file(
    url: &str,
    dst: &Path,
    max_bytes: u64,
) -> Result<(u64, String)> {
    let Some((addr, path)) = parse_loopback_http(url) else {
        return Err(RsmError::InvalidMakerUrl(
            url.to_string(),
            "loopback downloader only accepts http://127.0.0.1 or http://localhost".to_string(),
        ));
    };
    let mut stream = TcpStream::connect(&addr)?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(15)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let req = format!(
        "GET {path} HTTP/1.1\r\nHost: {addr}\r\nUser-Agent: RSM-StageManager/0.1\r\nConnection: close\r\n\r\n"
    );
    stream.write_all(req.as_bytes())?;

    // Read headers first
    let mut header_buf = Vec::new();
    let mut one = [0u8; 1];
    loop {
        let n = stream.read(&mut one)?;
        if n == 0 {
            return Err(RsmError::Io(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "EOF while reading HTTP response headers",
            )));
        }
        header_buf.push(one[0]);
        if header_buf.len() > 16 * 1024 {
            return Err(RsmError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "HTTP response headers too large",
            )));
        }
        if header_buf.ends_with(b"\r\n\r\n") {
            break;
        }
    }
    let header_str = std::str::from_utf8(&header_buf).map_err(|_| {
        RsmError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "invalid UTF-8 HTTP header",
        ))
    })?;
    let status_code: u16 = header_str
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    if status_code != 200 {
        return Err(RsmError::Io(std::io::Error::new(
            std::io::ErrorKind::Other,
            format!("HTTP download returned status {status_code}"),
        )));
    }

    if let Some(parent) = dst.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    let mut out = fs::File::create(dst)?;
    let mut hasher = Sha256::new();
    let mut total: u64 = 0;
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = stream.read(&mut buf)?;
        if n == 0 {
            break;
        }
        total = total.saturating_add(n as u64);
        if total > max_bytes {
            drop(out);
            let _ = fs::remove_file(dst);
            return Err(RsmError::SizeLimitExceeded(
                url.to_string(),
                total,
                max_bytes,
            ));
        }
        out.write_all(&buf[..n])?;
        hasher.update(&buf[..n]);
    }
    out.sync_all()?;
    Ok((total, hex::encode(hasher.finalize())))
}

fn fetch_url_bytes(url: &str, max_bytes: usize) -> Option<Vec<u8>> {
    if url.starts_with("https://") {
        let (host, path) = split_https_url(url)?;
        https_get_bytes(&host, &path, max_bytes)
    } else if is_loopback_http_url(url) {
        loopback_http_get_bytes(url, max_bytes)
    } else {
        None
    }
}

fn normalize_country_code(raw: Option<&str>) -> Option<String> {
    let trimmed = raw?.trim().to_ascii_uppercase();
    if trimmed.len() == 2 && trimmed.bytes().all(|b| b.is_ascii_alphabetic()) {
        Some(trimmed)
    } else {
        None
    }
}

fn normalize_surface_label(raw: Option<&str>) -> Option<String> {
    let lower = raw?.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return None;
    }
    if lower.contains("gravel") || lower.contains("terre") || lower.contains("dirt") {
        Some("GRAVEL".to_string())
    } else if lower.contains("snow") || lower.contains("ice") || lower.contains("winter") {
        Some("SNOW".to_string())
    } else if lower.contains("tarmac") || lower.contains("asphalt") || lower.contains("paved") {
        Some("TARMAC".to_string())
    } else {
        Some(lower.to_ascii_uppercase())
    }
}

fn parse_stages_payload(bytes: &[u8]) -> Option<(Option<String>, Vec<CatalogStageRaw>)> {
    if bytes.len() > MAX_STAGES_FEED_BYTES {
        return None;
    }
    match serde_json::from_slice::<StagesApiPayload>(bytes).ok()? {
        StagesApiPayload::List(list) => Some((None, list)),
        StagesApiPayload::Wrapped {
            updated_utc,
            stages,
        } => Some((updated_utc, stages)),
    }
}

fn enrich_stages(
    raw_stages: Vec<CatalogStageRaw>,
    trust_catalog: Option<&TrustCatalog>,
    origin_for_relative_urls: Option<&str>,
) -> Vec<CatalogStageView> {
    let mut out = Vec::with_capacity(raw_stages.len());

    for raw in raw_stages {
        let sha = raw
            .sha256
            .as_deref()
            .map(str::trim)
            .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            .map(str::to_ascii_lowercase);

        let trust_badge = match (trust_catalog, sha.as_deref()) {
            (Some(tc), Some(h)) if tc.is_revoked(h) => CatalogTrustBadge::Revoked,
            (Some(tc), Some(h)) => match tc.find_approved(h) {
                Some(entry) if entry.stage_id.eq_ignore_ascii_case(&raw.stage_id) => {
                    CatalogTrustBadge::VerifiedCatalog
                }
                _ => CatalogTrustBadge::Unverified,
            },
            _ => CatalogTrustBadge::Unverified,
        };

        let resolved_download = raw
            .download_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|u| {
                if u.starts_with('/') {
                    if let Some(orig) = origin_for_relative_urls {
                        format!("{}{u}", orig.trim_end_matches('/'))
                    } else {
                        u.to_string()
                    }
                } else {
                    u.to_string()
                }
            });

        let maker_url = raw
            .maker_url
            .as_deref()
            .map(str::trim)
            .filter(|u| validate_maker_url(u).is_ok())
            .map(str::to_string);
        let page_url = raw
            .page_url
            .as_deref()
            .map(str::trim)
            .filter(|u| validate_maker_url(u).is_ok())
            .map(str::to_string);

        let rally_name = if raw.rally_name.trim().is_empty() {
            raw.rally_id.clone()
        } else {
            raw.rally_name.trim().to_string()
        };

        out.push(CatalogStageView {
            stage_id: raw.stage_id.trim().to_string(),
            rally_id: raw.rally_id.trim().to_string(),
            rally_name,
            stage_name: raw.stage_name.trim().to_string(),
            country_code: normalize_country_code(raw.country_code.as_deref()),
            surface: normalize_surface_label(raw.surface.as_deref()),
            length_km: raw.length_km,
            stage_order: raw.stage_order,
            maker_name: if raw.maker_name.trim().is_empty() {
                "Rally Studio Maker".to_string()
            } else {
                raw.maker_name.trim().to_string()
            },
            maker_url,
            build_id: raw
                .build_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string),
            build_number: raw
                .build_number
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string),
            display_label: raw
                .display_label
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string),
            pack_kind: raw.pack_kind.unwrap_or(PackKind::Cooked),
            sha256: sha,
            size_bytes: raw.size_bytes,
            download_url: resolved_download,
            page_url,
            summary: raw
                .summary
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string),
            trust_badge,
        });
    }

    // Deterministic rally + stage_order sort
    out.sort_by(|a, b| {
        (
            a.rally_name.to_ascii_lowercase(),
            a.stage_order.unwrap_or(u32::MAX),
            a.stage_name.to_ascii_lowercase(),
            a.stage_id.as_str(),
        )
            .cmp(&(
                b.rally_name.to_ascii_lowercase(),
                b.stage_order.unwrap_or(u32::MAX),
                b.stage_name.to_ascii_lowercase(),
                b.stage_id.as_str(),
            ))
    });
    out
}

fn synthesize_stages_from_trust_catalog(tc: &TrustCatalog) -> Vec<CatalogStageView> {
    let mut out = Vec::new();
    for entry in &tc.approved {
        let trust_badge = if tc.is_revoked(&entry.sha256) {
            CatalogTrustBadge::Revoked
        } else {
            CatalogTrustBadge::VerifiedCatalog
        };
        out.push(CatalogStageView {
            stage_id: entry.stage_id.clone(),
            rally_id: entry.rally_id.clone(),
            rally_name: entry.rally_id.clone(),
            stage_name: entry.title.clone(),
            country_code: None,
            surface: None,
            length_km: None,
            stage_order: None,
            maker_name: entry.maker.clone(),
            maker_url: None,
            build_id: None,
            build_number: Some(entry.version.clone()),
            display_label: entry.display_label.clone(),
            pack_kind: PackKind::Cooked,
            sha256: Some(entry.sha256.to_ascii_lowercase()),
            size_bytes: None,
            download_url: None,
            page_url: entry.page_url.clone(),
            summary: None,
            trust_badge,
        });
    }
    out
}

/// Load the cached community stage catalog from `trust_dir` without any network I/O.
pub fn load_cached_community_catalog(trust_dir: &Path) -> CommunityCatalogSnapshot {
    let trust_catalog = load_cached_trust_catalog(trust_dir);
    let stages_path = trust_dir.join(CACHED_STAGES_FILENAME);
    let raw_bytes = fs::read(&stages_path).ok();
    let (updated_utc, stages) = if let Some((upd, raw)) =
        raw_bytes.as_deref().and_then(parse_stages_payload)
    {
        (
            upd.or_else(|| trust_catalog.as_ref().map(|t| t.updated_utc.clone())),
            enrich_stages(raw, trust_catalog.as_ref(), Some(DEFAULT_CATALOG_ORIGIN)),
        )
    } else if let Some(tc) = &trust_catalog {
        (
            Some(tc.updated_utc.clone()),
            synthesize_stages_from_trust_catalog(tc),
        )
    } else {
        (None, Vec::new())
    };

    CommunityCatalogSnapshot {
        trust_verified: trust_catalog.is_some(),
        trust_catalog,
        stages,
        updated_utc,
        source_label: "Cached Catalog".to_string(),
        from_cache: true,
        allow_local_downloads: false,
        error: None,
    }
}

/// Fetch, cryptographically verify (`catalog.json` + `.sig` against Ed25519 pubkey), cache,
/// and return the live Community Stage Catalog.
/// Honors `RSM_CATALOG_URL` environment variable when set (for offline / unit / integration tests).
pub fn refresh_community_catalog(trust_dir: &Path) -> CommunityCatalogSnapshot {
    let env_override = std::env::var(CATALOG_URL_ENV).ok();
    refresh_community_catalog_with_pubkeys(
        trust_dir,
        env_override.as_deref(),
        fixed_block::trusted_pubkeys(),
    )
}

/// Fetch & verify community catalog with explicit URL override and trusted Ed25519 pubkeys.
pub fn refresh_community_catalog_with_pubkeys(
    trust_dir: &Path,
    override_url: Option<&str>,
    trusted_pubkeys: &[&str],
) -> CommunityCatalogSnapshot {
    let source = resolve_catalog_source(override_url);

    let (source_label, origin_opt, allow_local, stages_bytes, cat_bytes, sig_bytes) = match source {
        CatalogSource::RemoteBase {
            origin,
            stages_path,
            allow_local,
        } => {
            let stages_url = format!("{origin}{stages_path}");
            let cat_url = format!("{origin}/trust/{TRUST_CATALOG_FILENAME}");
            let sig_url = format!("{origin}/trust/{TRUST_CATALOG_SIG_FILENAME}");

            let stages_b = fetch_url_bytes(&stages_url, MAX_STAGES_FEED_BYTES);
            let cat_b = fetch_url_bytes(&cat_url, MAX_TRUST_CATALOG_BYTES);
            let sig_b = fetch_url_bytes(&sig_url, MAX_SIGNATURE_BYTES as usize);
            (
                stages_url,
                Some(origin),
                allow_local,
                stages_b,
                cat_b,
                sig_b,
            )
        }
        CatalogSource::LocalDir(dir) => {
            let stages_b = fs::read(dir.join("stages.json"))
                .or_else(|_| fs::read(dir.join("api").join("stages")))
                .or_else(|_| fs::read(dir.join("api").join("stages.json")))
                .ok();
            let cat_b = fs::read(dir.join("trust").join(TRUST_CATALOG_FILENAME))
                .or_else(|_| fs::read(dir.join(TRUST_CATALOG_FILENAME)))
                .ok();
            let sig_b = fs::read(dir.join("trust").join(TRUST_CATALOG_SIG_FILENAME))
                .or_else(|_| fs::read(dir.join(TRUST_CATALOG_SIG_FILENAME)))
                .ok();
            (dir.display().to_string(), None, true, stages_b, cat_b, sig_b)
        }
        CatalogSource::LocalFile(file) => {
            let parent = file.parent().unwrap_or_else(|| Path::new("."));
            let stages_b = fs::read(&file).ok();
            let cat_b = fs::read(parent.join("trust").join(TRUST_CATALOG_FILENAME))
                .or_else(|_| fs::read(parent.join(TRUST_CATALOG_FILENAME)))
                .ok();
            let sig_b = fs::read(parent.join("trust").join(TRUST_CATALOG_SIG_FILENAME))
                .or_else(|_| fs::read(parent.join(TRUST_CATALOG_SIG_FILENAME)))
                .ok();
            (
                file.display().to_string(),
                None,
                true,
                stages_b,
                cat_b,
                sig_b,
            )
        }
    };

    // 1. Verify TrustCatalog + Ed25519 `.sig` strictly before trusting or caching it!
    let mut trust_error: Option<String> = None;
    let verified_trust: Option<TrustCatalog> = match (cat_bytes, sig_bytes) {
        (Some(cb), Some(sb)) => match verify_trust_catalog_bytes(&cb, &sb, trusted_pubkeys) {
            Ok(tc) => {
                let _ = fs::create_dir_all(trust_dir);
                let _ = atomic_write_bytes(&trust_dir.join(TRUST_CATALOG_FILENAME), &cb);
                let _ = atomic_write_bytes(&trust_dir.join(TRUST_CATALOG_SIG_FILENAME), &sb);
                Some(tc)
            }
            Err(e) => {
                trust_error = Some(format!("TrustCatalog signature verification failed: {e}"));
                load_cached_trust_catalog(trust_dir)
            }
        },
        _ => load_cached_trust_catalog(trust_dir),
    };

    // 2. Parse & cache `/api/stages` feed
    if let Some(sb) = stages_bytes {
        if let Some((upd, raw_stages)) = parse_stages_payload(&sb) {
            let _ = fs::create_dir_all(trust_dir);
            let _ = atomic_write_bytes(&trust_dir.join(CACHED_STAGES_FILENAME), &sb);
            let stages = enrich_stages(raw_stages, verified_trust.as_ref(), origin_opt.as_deref());
            return CommunityCatalogSnapshot {
                trust_verified: verified_trust.is_some(),
                updated_utc: upd.or_else(|| verified_trust.as_ref().map(|t| t.updated_utc.clone())),
                trust_catalog: verified_trust,
                stages,
                source_label,
                from_cache: false,
                allow_local_downloads: allow_local,
                error: trust_error,
            };
        }
    }

    // 3. Offline fallback to cached catalog
    let mut cached = load_cached_community_catalog(trust_dir);
    if verified_trust.is_some() {
        cached.trust_catalog = verified_trust;
        cached.trust_verified = true;
    }
    cached.allow_local_downloads = allow_local;
    cached.error = trust_error.or_else(|| {
        if cached.stages.is_empty() {
            Some("Offline — could not reach community stage catalog.".to_string())
        } else {
            None
        }
    });
    cached
}

/// Download a catalog stage `.rsmstage`, strictly verify outer SHA-256 + TrustCatalog revocation
/// + Layer 1 `.utoc` sandbox + Layer 2 Ed25519 signature, and return `(local_pack_path, validated, sig_status)`.
pub fn download_and_verify_catalog_stage(
    stage: &CatalogStageView,
    trust_catalog: Option<&TrustCatalog>,
    downloads_dir: &Path,
    allow_local_override: bool,
) -> Result<(PathBuf, ValidatedPack, SignatureStatus)> {
    if stage.trust_badge == CatalogTrustBadge::Revoked {
        return Err(RsmError::PackRevoked(format!(
            "stage '{}' is revoked by official TrustCatalog",
            stage.stage_id
        )));
    }
    if let (Some(tc), Some(expected_sha)) = (trust_catalog, stage.sha256.as_deref()) {
        if tc.is_revoked(expected_sha) {
            return Err(RsmError::PackRevoked(format!(
                "pack SHA-256 {expected_sha} is revoked by official TrustCatalog"
            )));
        }
    }

    let Some(download_url) = stage
        .download_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return Err(RsmError::InvalidManifest(format!(
            "catalog stage '{}' does not provide a direct download_url",
            stage.stage_id
        )));
    };

    fs::create_dir_all(downloads_dir)?;
    let safe_id: String = stage
        .stage_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .collect();
    if safe_id.is_empty() {
        return Err(RsmError::InvalidManifest(
            "invalid catalog stage_id for download filename".to_string(),
        ));
    }
    let part_path = downloads_dir.join(format!("{safe_id}.rsmstage.part"));
    let final_path = downloads_dir.join(format!("{safe_id}.rsmstage"));
    let _ = fs::remove_file(&part_path);

    let max_bytes = stage
        .size_bytes
        .map(|s| s.saturating_add(1024 * 1024).min(MAX_PACK_DOWNLOAD_BYTES))
        .unwrap_or(MAX_PACK_DOWNLOAD_BYTES);

    let (_written, actual_sha256) = if download_url.starts_with("https://") {
        validate_maker_url(download_url)?;
        let (host, path) = split_https_url(download_url).ok_or_else(|| {
            RsmError::InvalidMakerUrl(download_url.to_string(), "invalid https URL".to_string())
        })?;
        https_download_to_file(&host, &path, &part_path, max_bytes)?
    } else if allow_local_override && is_loopback_http_url(download_url) {
        loopback_http_download_to_file(download_url, &part_path, max_bytes)?
    } else if allow_local_override {
        let local_src = strip_file_scheme(download_url)
            .unwrap_or_else(|| PathBuf::from(download_url));
        fs::copy(&local_src, &part_path)?;
        hash_file(&part_path)?
    } else {
        return Err(RsmError::InvalidMakerUrl(
            download_url.to_string(),
            "only https:// download URLs are permitted".to_string(),
        ));
    };

    // Strict outer SHA-256 verification before renaming `.part`
    if let Some(expected_sha) = stage.sha256.as_deref() {
        if !actual_sha256.eq_ignore_ascii_case(expected_sha) {
            let _ = fs::remove_file(&part_path);
            return Err(RsmError::ChecksumMismatch(
                format!("{safe_id}.rsmstage"),
                expected_sha.to_string(),
                actual_sha256,
            ));
        }
    }

    // Check revocation on the actual downloaded hash
    if let Some(tc) = trust_catalog {
        if tc.is_revoked(&actual_sha256) {
            let _ = fs::remove_file(&part_path);
            return Err(RsmError::PackRevoked(format!(
                "downloaded pack SHA-256 {actual_sha256} is revoked by official TrustCatalog"
            )));
        }
    }

    if final_path.exists() {
        let _ = fs::remove_file(&final_path);
    }
    fs::rename(&part_path, &final_path)?;

    // Full Layer 1 (.utoc sandbox + manifest SHA-256) + Layer 2 (Ed25519) validation
    let validated = match validate_rsmstage(&final_path) {
        Ok(v) => v,
        Err(e) => {
            let _ = fs::remove_file(&final_path);
            return Err(e);
        }
    };

    let effective_sig = if let Some(tc) = trust_catalog {
        tc.evaluate_pack(&actual_sha256, validated.signature_status.clone())?
    } else {
        validated.signature_status.clone()
    };

    Ok((final_path, validated, effective_sig))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::BufRead;
    use std::net::TcpListener;
    use std::thread;

    use rsm_core::pack::{pack_stage_with_options, PackOptions, PackSpec, RecipeSpec};
    use rsm_core::signing::generate_keypair_to_dir;
    use rsm_core::trust_catalog::{sign_trust_catalog_file, TrustCatalogEntry, TRUST_CATALOG_SCHEMA};
    use rsm_registry::{LevelCard, LocationCard, MenuCard, SurfacePreset, TextureEntry, TrackCard, VariantCard};
    use tempfile::TempDir;

    fn build_sample_recipe_pack(dir: &Path, stage_id: &str) -> (PathBuf, String, String) {
        let src = dir.join(format!("src_{stage_id}"));
        fs::create_dir_all(&src).unwrap();
        let track_row = format!("RsmCat{stage_id}");
        let variant_row = format!("{track_row}FullForward");
        let ui_root = format!("/Game/RSM/causses/{stage_id}/UI");
        let card = MenuCard {
            format_version: 1,
            channel: rsm_registry::StageChannel::Release,
            menu_art_approved: None,
            menu_art_approved_by: None,
            menu_art_approved_at_utc: None,
            surface: Some(SurfacePreset::Gravel),
            stage_order: Some(1),
            level: LevelCard {
                row_name: track_row.clone(),
                template_row: "WelesS4HafrenSouth".to_string(),
                package_path: format!("/Game/RSM/causses/{stage_id}/{track_row}"),
                asset_name: track_row.clone(),
            },
            location: LocationCard {
                row_name: "TerreDesCausses".to_string(),
                location_id: Some("terre_des_causses".to_string()),
                template_row: "Wales".to_string(),
                surface: Some(SurfacePreset::Gravel),
                name: "Terre des Causses".to_string(),
                history_and_trivia: "Gravel rally.".to_string(),
                logo: Some(TextureEntry {
                    row_name: "TerreDesCausses".to_string(),
                    template_row: "Wales".to_string(),
                    package_path: format!("{ui_root}/T_Logo"),
                    asset_name: "T_Logo".to_string(),
                }),
                background: Some(TextureEntry {
                    row_name: "TerreDesCausses".to_string(),
                    template_row: "Wales".to_string(),
                    package_path: format!("{ui_root}/T_Bg"),
                    asset_name: "T_Bg".to_string(),
                }),
                country_row: None,
                custom_country: None,
            },
            track: TrackCard {
                row_name: track_row.clone(),
                template_row: "WalesS4HafrenSouth".to_string(),
                name: "SS1 Villeneuve".to_string(),
                map_texture_row: Some(format!("{track_row}Track")),
                track_image_row: Some(format!("{track_row}Background")),
                lobby_track_image_row: Some(format!("{track_row}Background")),
            },
            variants: vec![VariantCard {
                row_name: variant_row.clone(),
                template_row: "WelesS4HafrenSouthFullForward".to_string(),
                surface_template_row: "WelesS4HafrenSouthFullForward".to_string(),
                surface: Some(SurfacePreset::Gravel),
                name: "SS1".to_string(),
                stage_name: "SS1 Villeneuve".to_string(),
                length_km: 5.4,
                average_road_width_m: 4.2,
                elevation_min_m: 380.0,
                elevation_max_m: 450.0,
                elevation_start_m: 400.0,
                start_lat: 44.4,
                start_lon: 2.0,
                sectors_km: vec![2.7, 2.7],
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
        };
        let card_path = src.join("menu_card.json");
        let recipe_path = src.join("recipe.json");
        fs::write(&card_path, serde_json::to_vec_pretty(&card).unwrap()).unwrap();
        fs::write(
            &recipe_path,
            serde_json::to_vec_pretty(&RecipeSpec {
                schema: "rsm_recipe/1".to_string(),
                requires_retoc: false,
                requires_usmap: false,
                output_stem: None,
                notes: None,
            })
            .unwrap(),
        )
        .unwrap();

        let pack_path = dir.join(format!("{stage_id}.rsmstage"));
        let manifest = pack_stage_with_options(
            &PackSpec {
                stage_id: stage_id.to_string(),
                rally_id: "causses".to_string(),
                stage_name: "SS1 Villeneuve".to_string(),
                rally_name: "Terre des Causses".to_string(),
                build_number: "b2-20261211-1000".parse().unwrap(),
                display_label: Some("1.0".to_string()),
                rsm_version: "0.10.0".to_string(),
                game_build_id: "26756580".to_string(),
                maker_name: "Rally Studio Maker".to_string(),
                maker_url: None,
                summary: None,
                legacy_replaces: None,
                files: vec![
                    ("menu_card.json".to_string(), card_path),
                    ("recipe/recipe.json".to_string(), recipe_path),
                ],
            },
            &pack_path,
            &PackOptions {
                channel: rsm_core::approval::StageChannel::Draft,
                pack_kind: PackKind::Recipe,
                stage_order: Some(1),
                ..Default::default()
            },
        )
        .unwrap();
        let (_, outer_sha) = hash_file(&pack_path).unwrap();
        (pack_path, outer_sha, manifest.build_id)
    }

    #[test]
    fn loopback_catalog_fetch_ed25519_verify_update_diff_and_download() {
        let tmp = TempDir::new().unwrap();
        let keys_dir = tmp.path().join("keys");
        let (priv_key, _pub_key, pub_hex) = generate_keypair_to_dir(&keys_dir).unwrap();

        let (pack_path, pack_sha, pack_build_id) = build_sample_recipe_pack(tmp.path(), "ss1_fr");
        let pack_bytes = fs::read(&pack_path).unwrap();

        // Build and Ed25519-sign TrustCatalog
        let trust_cat = TrustCatalog {
            schema: TRUST_CATALOG_SCHEMA.to_string(),
            updated_utc: "2026-12-11T12:00:00Z".to_string(),
            approved: vec![TrustCatalogEntry {
                stage_id: "ss1_fr".to_string(),
                rally_id: "causses".to_string(),
                version: "b2-20261211-1000".to_string(),
                sha256: pack_sha.clone(),
                title: "SS1 Villeneuve".to_string(),
                maker: "Rally Studio Maker".to_string(),
                display_label: Some("1.0".to_string()),
                page_url: Some("https://rallystudiomaker.com/stages/#ss1_fr".to_string()),
            }],
            revoked_sha256: vec!["f".repeat(64)],
        };
        let cat_file = tmp.path().join("catalog.json");
        fs::write(&cat_file, serde_json::to_vec_pretty(&trust_cat).unwrap()).unwrap();
        let sig_file = sign_trust_catalog_file(&cat_file, &priv_key, "Test Official").unwrap();
        let cat_bytes = fs::read(&cat_file).unwrap();
        let sig_bytes = fs::read(&sig_file).unwrap();

        // Start a real local loopback HTTP/1.1 test server serving /api/stages, /trust/catalog.json(.sig), and /packs/ss1_fr.rsmstage
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let base_url = format!("http://{addr}");

        let stages_json = serde_json::to_vec_pretty(&serde_json::json!({
            "updated_utc": "2026-12-11T12:00:00Z",
            "stages": [
                {
                    "stage_id": "ss1_fr",
                    "rally_id": "causses",
                    "rally_name": "Terre des Causses",
                    "stage_name": "SS1 Villeneuve",
                    "country_code": "fr",
                    "surface": "gravel",
                    "length_km": 5.4,
                    "stage_order": 1,
                    "maker_name": "Rally Studio Maker",
                    "build_id": pack_build_id,
                    "build_number": "b2-20261211-1000",
                    "display_label": "1.0",
                    "pack_kind": "recipe",
                    "sha256": pack_sha,
                    "size_bytes": pack_bytes.len(),
                    "download_url": "/packs/ss1_fr.rsmstage"
                },
                {
                    "stage_id": "pl_tarmac_01",
                    "rally_id": "poland",
                    "rally_name": "Rajd Polski",
                    "stage_name": "SS1 Mikolajki",
                    "country_code": "PL",
                    "surface": "tarmac",
                    "length_km": 9.8,
                    "stage_order": 1,
                    "maker_name": "Community Maker",
                    "build_id": "b".repeat(64),
                    "build_number": "b1-20261210-0800",
                    "sha256": "f".repeat(64)
                },
                {
                    "stage_id": "es_catalunya_01",
                    "rally_id": "catalunya",
                    "rally_name": "Rally Catalunya",
                    "stage_name": "SS1 Salou",
                    "country_code": "ES",
                    "surface": "tarmac",
                    "length_km": 12.1,
                    "stage_order": 1,
                    "maker_name": "Community Maker",
                    "build_id": "c".repeat(64)
                }
            ]
        }))
        .unwrap();

        let srv_stages = stages_json.clone();
        let srv_cat = cat_bytes.clone();
        let srv_sig = sig_bytes.clone();
        let srv_pack = pack_bytes.clone();
        let server_thread = thread::spawn(move || {
            for _ in 0..4 {
                let Ok((mut stream, _)) = listener.accept() else {
                    break;
                };
                let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
                let mut req_line = String::new();
                let _ = reader.read_line(&mut req_line);
                let path = req_line.split_whitespace().nth(1).unwrap_or("/");
                let body: Option<&[u8]> = match path {
                    "/api/stages" => Some(&srv_stages),
                    "/trust/catalog.json" => Some(&srv_cat),
                    "/trust/catalog.json.sig" => Some(&srv_sig),
                    "/packs/ss1_fr.rsmstage" => Some(&srv_pack),
                    _ => None,
                };
                if let Some(b) = body {
                    let hdr = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        b.len()
                    );
                    let _ = stream.write_all(hdr.as_bytes());
                    let _ = stream.write_all(b);
                } else {
                    let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                }
            }
        });

        let trust_cache = tmp.path().join("trust_cache");
        let snapshot = refresh_community_catalog_with_pubkeys(
            &trust_cache,
            Some(&base_url),
            &[pub_hex.as_str()],
        );
        assert!(snapshot.trust_verified, "TrustCatalog Ed25519 signature must verify");
        assert_eq!(snapshot.stages.len(), 3);
        assert_eq!(snapshot.country_codes(), vec!["ES", "FR", "PL"]);

        let fr = snapshot.find_stage("ss1_fr").unwrap();
        assert_eq!(fr.country_code.as_deref(), Some("FR"));
        assert_eq!(fr.surface.as_deref(), Some("GRAVEL"));
        assert_eq!(fr.pack_kind, PackKind::Recipe);
        assert_eq!(fr.trust_badge, CatalogTrustBadge::VerifiedCatalog);

        // Revoked Polish stage must be flagged Revoked and hard-blocked from download
        let pl = snapshot.find_stage("pl_tarmac_01").unwrap();
        assert_eq!(pl.trust_badge, CatalogTrustBadge::Revoked);
        assert!(matches!(
            download_and_verify_catalog_stage(
                pl,
                snapshot.trust_catalog.as_ref(),
                &tmp.path().join("dl"),
                true,
            ),
            Err(RsmError::PackRevoked(_))
        ));

        // Update indicator comparison by installed build_id vs catalog build_id
        let mut installed = BTreeMap::new();
        assert_eq!(fr.install_status(&installed), CatalogInstallStatus::NotInstalled);
        installed.insert(
            "ss1_fr".to_string(),
            ("0".repeat(64), "b1-20261209-1000".to_string()),
        );
        assert!(matches!(
            fr.install_status(&installed),
            CatalogInstallStatus::UpdateAvailable { .. }
        ));
        installed.insert(
            "ss1_fr".to_string(),
            (pack_build_id.clone(), "b2-20261211-1000".to_string()),
        );
        assert_eq!(fr.install_status(&installed), CatalogInstallStatus::InstalledUpToDate);

        // 1-click download + SHA-256 + TrustCatalog verification + recipe validation
        let (dl_path, validated, sig_status) = download_and_verify_catalog_stage(
            fr,
            snapshot.trust_catalog.as_ref(),
            &tmp.path().join("dl"),
            true,
        )
        .expect("verified catalog download must succeed");
        assert!(dl_path.is_file());
        assert_eq!(validated.pack_kind, PackKind::Recipe);
        assert!(matches!(sig_status, SignatureStatus::CatalogVerified { .. }));

        let _ = server_thread.join();
    }
}

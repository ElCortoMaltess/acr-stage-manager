//! In-app self-updater for RSM Stage Manager (v0.1.4+).
//!
//! - Zero extra Cargo crates: reuses `rsm-core` WinHTTP helpers (`https_get_bytes`,
//!   `https_download_to_file`), `rsm_core::signing::verify_signature_bytes`,
//!   `rsm_core::fixed_block::trusted_pubkeys`, `sha2`, `hex`, `zip`, `serde`, and `serde_json`.
//! - Strict URL allowlist: production requires `https://rallystudiomaker.com/...` (and WinHTTP
//!   forbids redirects via `WINHTTP_OPTION_REDIRECT_POLICY_NEVER`). Loopback
//!   `http://127.0.0.1:<port>/...` and `http://localhost:<port>/...` are permitted **only** when
//!   `RSM_MANAGER_UPDATE_URL` is explicitly set to a loopback URL (for offline/loopback tests).
//! - Cryptographic integrity: verifies detached Ed25519 `manager-latest.json.sig` against
//!   `fixed_block::trusted_pubkeys()`, then verifies exact constant-time SHA-256 (and `zip_bytes`
//!   when declared) before extracting, enforces strict zip-slip + symlink + zip-bomb checks into
//!   `<exe_dir>\.rsm_update_staging\`, verifies PE `MZ` headers, and hands off to a static
//!   UTF-8-safe Windows `.cmd` helper receiving paths via environment variables (no raw path
//!   interpolation) with `.old` backup + rollback on failure.
//! - Leaves `%APPDATA%\RSM_StageManager\` (installed stages, settings, verify cache) untouched.

use std::fs;
use std::io::{self, Read, Write};
use std::net::TcpStream;
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use rsm_core::fixed_block;
use rsm_core::signing::{verify_signature_bytes, SignatureStatus, MAX_SIGNATURE_BYTES};
use rsm_core::trust_catalog::{https_download_to_file, https_get_bytes};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const DEFAULT_UPDATE_MANIFEST_URL: &str =
    "https://rallystudiomaker.com/updates/manager-latest.json";
pub const DOWNLOAD_PAGE_URL: &str = "https://rallystudiomaker.com/manager/";
pub const UPDATE_MANIFEST_SCHEMA: &str = "rsm_manager_update_manifest/1";
pub const UPDATE_URL_ENV: &str = "RSM_MANAGER_UPDATE_URL";
pub const STAGING_DIR_NAME: &str = ".rsm_update_staging";

const MAX_MANIFEST_BYTES: usize = 64 * 1024;
const MAX_UPDATE_ZIP_BYTES: u64 = 128 * 1024 * 1024;
const MAX_EXTRACTED_FILE_BYTES: u64 = 128 * 1024 * 1024;
const MAX_EXTRACTED_TOTAL_BYTES: u64 = 256 * 1024 * 1024;
const MAX_ZIP_ENTRIES: usize = 64;
const MAX_LOOPBACK_HEADER_BYTES: usize = 16 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct SemVer {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
}

impl std::fmt::Display for SemVer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

/// Strict `major.minor.patch` parser (no `v` prefix, no prerelease/build tags, no leading zeros).
pub fn parse_strict_semver(raw: &str) -> Result<SemVer, String> {
    if raw.is_empty() || raw.trim() != raw {
        return Err(format!("invalid semver '{raw}': empty or padded"));
    }
    let mut parts = raw.split('.');
    let Some(a) = parts.next() else {
        return Err(format!("invalid semver '{raw}'"));
    };
    let Some(b) = parts.next() else {
        return Err(format!("invalid semver '{raw}': expected major.minor.patch"));
    };
    let Some(c) = parts.next() else {
        return Err(format!("invalid semver '{raw}': expected major.minor.patch"));
    };
    if parts.next().is_some() {
        return Err(format!("invalid semver '{raw}': too many version segments"));
    }

    let parse_part = |s: &str| -> Result<u64, String> {
        if s.is_empty() || !s.bytes().all(|ch| ch.is_ascii_digit()) {
            return Err(format!("invalid semver '{raw}': non-numeric segment '{s}'"));
        }
        if s.len() > 1 && s.starts_with('0') {
            return Err(format!("invalid semver '{raw}': leading zero in '{s}'"));
        }
        s.parse::<u64>()
            .map_err(|_| format!("invalid semver '{raw}': numeric overflow in '{s}'"))
    };

    Ok(SemVer {
        major: parse_part(a)?,
        minor: parse_part(b)?,
        patch: parse_part(c)?,
    })
}

/// Returns `Ok(true)` strictly when `remote > current` under `major.minor.patch` ordering.
pub fn is_newer_version(remote: &str, current: &str) -> Result<bool, String> {
    let r = parse_strict_semver(remote)?;
    let c = parse_strict_semver(current)?;
    Ok(r > c)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ValidatedUrl {
    Https { host: String, path: String },
    LoopbackHttp { addr: String, path: String },
}

fn validate_url_path(path: &str) -> Result<(), String> {
    if !path.starts_with('/') || path.len() < 2 {
        return Err("URL must include a non-empty path starting with '/'".to_string());
    }
    if path.contains('\\') || path.contains('#') || path.contains('@') || path.contains("..") {
        return Err("URL path contains disallowed characters or traversal".to_string());
    }
    let lower = path.to_ascii_lowercase();
    if lower.contains("%2e") || lower.contains("%2f") || lower.contains("%5c") {
        return Err("URL path contains encoded traversal characters".to_string());
    }
    let path_no_query = path.split('?').next().unwrap_or(path);
    for seg in path_no_query.split('/') {
        if seg == ".." || seg == "." {
            return Err("URL path contains traversal segment".to_string());
        }
    }
    Ok(())
}

/// Strict URL allowlist:
/// - Production: `https://rallystudiomaker.com/<path>` only (rejects `http://`, foreign hosts,
///   ports, credentialed URLs `@`, backslashes, control characters, and `..` escapes).
/// - Loopback override (`allow_loopback == true`): additionally allows
///   `http://127.0.0.1:<port>/<path>` and `http://localhost:<port>/<path>`.
pub fn validate_update_url(raw: &str, allow_loopback: bool) -> Result<ValidatedUrl, String> {
    if raw.is_empty() || raw.trim() != raw {
        return Err("URL must not be empty or contain leading/trailing whitespace".to_string());
    }
    if raw.bytes().any(|b| b <= 0x20 || b == 0x7F) {
        return Err("URL contains whitespace or control characters".to_string());
    }
    if raw.contains('\\')
        || raw.contains('"')
        || raw.contains('\'')
        || raw.contains('<')
        || raw.contains('>')
        || raw.contains('`')
        || raw.contains('|')
        || raw.contains(';')
    {
        return Err("URL contains disallowed characters".to_string());
    }

    if let Some(rest) = raw.strip_prefix("https://") {
        let Some(slash) = rest.find('/') else {
            return Err("HTTPS URL must contain a '/' path".to_string());
        };
        let authority = &rest[..slash];
        let path = &rest[slash..];
        if authority.contains('@') || authority.contains(':') {
            return Err("HTTPS URL must not contain credentials or custom ports".to_string());
        }
        if !authority.eq_ignore_ascii_case("rallystudiomaker.com") {
            return Err(format!(
                "host '{authority}' is not on the update allowlist (rallystudiomaker.com)"
            ));
        }
        validate_url_path(path)?;
        return Ok(ValidatedUrl::Https {
            host: "rallystudiomaker.com".to_string(),
            path: path.to_string(),
        });
    }

    if let Some(rest) = raw.strip_prefix("http://") {
        if !allow_loopback {
            return Err("non-HTTPS update URLs are forbidden in production".to_string());
        }
        let Some(slash) = rest.find('/') else {
            return Err("loopback URL must contain a '/' path".to_string());
        };
        let authority = &rest[..slash];
        let path = &rest[slash..];
        if authority.contains('@') {
            return Err("loopback URL must not contain credentials".to_string());
        }
        let Some((host, port_str)) = authority.split_once(':') else {
            return Err("loopback URL must include an explicit :port".to_string());
        };
        let port: u16 = port_str
            .parse()
            .map_err(|_| format!("invalid loopback port '{port_str}'"))?;
        if port == 0 {
            return Err("loopback port must be non-zero".to_string());
        }
        let is_loopback_host = host == "127.0.0.1" || host.eq_ignore_ascii_case("localhost");
        if !is_loopback_host {
            return Err(format!(
                "non-loopback HTTP host '{host}' is forbidden even with override"
            ));
        }
        validate_url_path(path)?;
        return Ok(ValidatedUrl::LoopbackHttp {
            addr: format!("{host}:{port}"),
            path: path.to_string(),
        });
    }

    Err(format!("unsupported URL scheme in '{raw}'"))
}

/// True only if `url` explicitly starts with `http://127.0.0.1:` or `http://localhost:` (case-insensitive `localhost`).
fn is_explicit_loopback_override(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("http://") else {
        return false;
    };
    rest.starts_with("127.0.0.1:")
        || rest
            .get(..10)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("localhost:"))
}

/// Pure resolver helper: gates `allow_loopback` strictly on `override_val` starting with
/// `http://127.0.0.1:` or `http://localhost:` (not just any non-empty env value).
pub fn resolve_manifest_url_from_override(override_val: Option<&str>) -> (String, bool) {
    if let Some(trimmed) = override_val.map(str::trim).filter(|s| !s.is_empty()) {
        let allow_loopback = is_explicit_loopback_override(trimmed);
        return (trimmed.to_string(), allow_loopback);
    }
    (DEFAULT_UPDATE_MANIFEST_URL.to_string(), false)
}

/// Resolve the active update manifest URL and whether loopback HTTP is permitted.
/// Loopback HTTP is enabled **only** when `RSM_MANAGER_UPDATE_URL` starts with
/// `http://127.0.0.1:` or `http://localhost:`.
pub fn resolve_manifest_url() -> (String, bool) {
    let custom = std::env::var(UPDATE_URL_ENV).ok();
    resolve_manifest_url_from_override(custom.as_deref())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateManifest {
    pub schema: String,
    pub version: String,
    pub released_at: String,
    pub zip_url: String,
    pub zip_sha256: String,
    #[serde(default)]
    pub zip_bytes: Option<u64>,
    #[serde(default)]
    pub notes: Vec<String>,
}

fn is_valid_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Constant-time bytewise comparison for two lowercase hex strings.
fn constant_time_eq_hex(a_lower: &str, b_lower: &str) -> bool {
    let a = a_lower.as_bytes();
    let b = b_lower.as_bytes();
    if a.len() != b.len() {
        return false;
    }
    let mut diff: u8 = 0;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

pub fn parse_manifest_bytes(bytes: &[u8], allow_loopback: bool) -> Result<UpdateManifest, String> {
    if bytes.is_empty() || bytes.len() > MAX_MANIFEST_BYTES {
        return Err(format!(
            "update manifest size {} bytes is out of range (1..={MAX_MANIFEST_BYTES})",
            bytes.len()
        ));
    }
    let mut manifest: UpdateManifest = serde_json::from_slice(bytes)
        .map_err(|e| format!("failed to parse update manifest JSON: {e}"))?;
    if manifest.schema != UPDATE_MANIFEST_SCHEMA {
        return Err(format!(
            "unsupported update manifest schema '{}' (expected '{UPDATE_MANIFEST_SCHEMA}')",
            manifest.schema
        ));
    }
    parse_strict_semver(&manifest.version)?;
    manifest.zip_sha256 = manifest.zip_sha256.trim().to_ascii_lowercase();
    if !is_valid_sha256_hex(&manifest.zip_sha256) {
        return Err("update manifest zip_sha256 must be exactly 64 hex characters".to_string());
    }
    validate_update_url(&manifest.zip_url, allow_loopback)?;
    if let Some(sz) = manifest.zip_bytes {
        if sz == 0 || sz > MAX_UPDATE_ZIP_BYTES {
            return Err(format!(
                "update manifest zip_bytes ({sz}) is out of allowed bounds"
            ));
        }
    }
    manifest.notes = manifest
        .notes
        .into_iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .take(10)
        .collect();
    Ok(manifest)
}

/// Verify detached Ed25519 signature bytes (`manager-latest.json.sig`) against exact raw
/// `manager-latest.json` bytes and `trusted_pubkeys_hex`, then parse and validate the manifest.
/// Strictly requires `SignatureStatus::OfficialVerified` (untrusted keys are rejected).
pub fn verify_signed_manifest_bytes(
    manifest_bytes: &[u8],
    sig_bytes: &[u8],
    trusted_pubkeys_hex: &[&str],
    allow_loopback: bool,
) -> Result<UpdateManifest, String> {
    if manifest_bytes.is_empty() || manifest_bytes.len() > MAX_MANIFEST_BYTES {
        return Err(format!(
            "update manifest size {} bytes is out of range (1..={MAX_MANIFEST_BYTES})",
            manifest_bytes.len()
        ));
    }
    if sig_bytes.is_empty() || sig_bytes.len() as u64 > MAX_SIGNATURE_BYTES {
        return Err(format!(
            "update manifest signature size {} bytes is out of range (1..={MAX_SIGNATURE_BYTES})",
            sig_bytes.len()
        ));
    }
    let status = verify_signature_bytes(manifest_bytes, sig_bytes, trusted_pubkeys_hex)
        .map_err(|e| format!("update manifest Ed25519 signature verification failed: {e}"))?;
    if !matches!(status, SignatureStatus::OfficialVerified { .. }) {
        return Err(
            "update manifest signature is not signed by an official Rally Studio Maker public key"
                .to_string(),
        );
    }
    parse_manifest_bytes(manifest_bytes, allow_loopback)
}

fn derive_manifest_sig_url(manifest_url: &str) -> Result<String, String> {
    if manifest_url.contains('?') {
        return Err("update manifest URL must not contain a query string".to_string());
    }
    Ok(format!("{manifest_url}.sig"))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateCheckOutcome {
    UpdateAvailable(UpdateManifest),
    UpToDate { current: String, latest: String },
    Failed(String),
}

fn read_http_headers(stream: &mut TcpStream) -> Result<(u16, Vec<u8>), String> {
    let mut raw = Vec::new();
    let mut byte = [0u8; 1];
    loop {
        let n = stream
            .read(&mut byte)
            .map_err(|e| format!("loopback HTTP read error: {e}"))?;
        if n == 0 {
            return Err("unexpected EOF while reading loopback HTTP headers".to_string());
        }
        raw.push(byte[0]);
        if raw.len() > MAX_LOOPBACK_HEADER_BYTES {
            return Err("loopback HTTP response headers exceeded size limit".to_string());
        }
        if raw.ends_with(b"\r\n\r\n") {
            break;
        }
    }
    let header_str =
        std::str::from_utf8(&raw).map_err(|_| "invalid UTF-8 in HTTP headers".to_string())?;
    let status_code: u16 = header_str
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    Ok((status_code, raw))
}

fn loopback_http_get_bytes(addr: &str, path: &str, max_bytes: usize) -> Result<Vec<u8>, String> {
    let mut stream =
        TcpStream::connect(addr).map_err(|e| format!("loopback connect failed ({addr}): {e}"))?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let req = format!(
        "GET {path} HTTP/1.1\r\nHost: {addr}\r\nUser-Agent: RSM-StageManager/{}\r\nConnection: close\r\n\r\n",
        env!("CARGO_PKG_VERSION")
    );
    stream
        .write_all(req.as_bytes())
        .map_err(|e| format!("loopback HTTP write error: {e}"))?;

    let (status_code, _) = read_http_headers(&mut stream)?;
    if status_code != 200 {
        return Err(format!("update manifest server returned HTTP {status_code}"));
    }

    let mut body = Vec::new();
    let mut buf = [0u8; 16 * 1024];
    loop {
        let n = stream
            .read(&mut buf)
            .map_err(|e| format!("loopback HTTP body read error: {e}"))?;
        if n == 0 {
            break;
        }
        if body.len().saturating_add(n) > max_bytes {
            return Err(format!(
                "update response exceeded maximum allowed size ({max_bytes} bytes)"
            ));
        }
        body.extend_from_slice(&buf[..n]);
    }
    Ok(body)
}

fn loopback_http_download_to_file(
    addr: &str,
    path: &str,
    dst: &Path,
    max_bytes: u64,
) -> Result<(u64, String), String> {
    let mut stream =
        TcpStream::connect(addr).map_err(|e| format!("loopback connect failed ({addr}): {e}"))?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(15)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let req = format!(
        "GET {path} HTTP/1.1\r\nHost: {addr}\r\nUser-Agent: RSM-StageManager/{}\r\nConnection: close\r\n\r\n",
        env!("CARGO_PKG_VERSION")
    );
    stream
        .write_all(req.as_bytes())
        .map_err(|e| format!("loopback HTTP write error: {e}"))?;

    let (status_code, _) = read_http_headers(&mut stream)?;
    if status_code != 200 {
        return Err(format!("update ZIP server returned HTTP {status_code}"));
    }

    if let Some(parent) = dst.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("failed to create staging folder: {e}"))?;
        }
    }
    let mut out =
        fs::File::create(dst).map_err(|e| format!("failed to create download file: {e}"))?;
    let mut hasher = Sha256::new();
    let mut total: u64 = 0;
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = match stream.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) => {
                drop(out);
                let _ = fs::remove_file(dst);
                return Err(format!("download stream error: {e}"));
            }
        };
        total = total.saturating_add(n as u64);
        if total > max_bytes {
            drop(out);
            let _ = fs::remove_file(dst);
            return Err(format!(
                "update download exceeded maximum allowed size ({max_bytes} bytes)"
            ));
        }
        if let Err(e) = out.write_all(&buf[..n]) {
            drop(out);
            let _ = fs::remove_file(dst);
            return Err(format!("failed writing update file: {e}"));
        }
        hasher.update(&buf[..n]);
    }
    out.sync_all()
        .map_err(|e| format!("failed syncing downloaded update file: {e}"))?;
    Ok((total, hex::encode(hasher.finalize())))
}

fn fetch_url_bytes(url: &ValidatedUrl, max_bytes: usize) -> Result<Vec<u8>, String> {
    match url {
        ValidatedUrl::Https { host, path } => https_get_bytes(host, path, max_bytes).ok_or_else(|| {
            "Could not reach rallystudiomaker.com (offline or server unavailable).".to_string()
        }),
        ValidatedUrl::LoopbackHttp { addr, path } => loopback_http_get_bytes(addr, path, max_bytes),
    }
}

fn download_url_to_file(
    url: &ValidatedUrl,
    dst: &Path,
    max_bytes: u64,
) -> Result<(u64, String), String> {
    match url {
        ValidatedUrl::Https { host, path } => https_download_to_file(host, path, dst, max_bytes)
            .map_err(|e| format!("HTTPS download failed: {e}")),
        ValidatedUrl::LoopbackHttp { addr, path } => {
            loopback_http_download_to_file(addr, path, dst, max_bytes)
        }
    }
}

/// Check for a newer RSM Stage Manager release using the active manifest URL (or
/// `RSM_MANAGER_UPDATE_URL` override) against `env!("CARGO_PKG_VERSION")`,
/// verifying detached `<manifest_url>.sig` against `fixed_block::trusted_pubkeys()`.
pub fn check_for_update() -> UpdateCheckOutcome {
    let (url, allow_loopback) = resolve_manifest_url();
    check_for_update_from_url_with_keys(
        &url,
        allow_loopback,
        env!("CARGO_PKG_VERSION"),
        fixed_block::trusted_pubkeys(),
    )
}

pub fn check_for_update_from_url_with_keys(
    manifest_url: &str,
    allow_loopback: bool,
    current_version: &str,
    trusted_pubkeys_hex: &[&str],
) -> UpdateCheckOutcome {
    let validated_manifest = match validate_update_url(manifest_url, allow_loopback) {
        Ok(v) => v,
        Err(e) => return UpdateCheckOutcome::Failed(e),
    };
    let sig_url = match derive_manifest_sig_url(manifest_url) {
        Ok(u) => u,
        Err(e) => return UpdateCheckOutcome::Failed(e),
    };
    let validated_sig = match validate_update_url(&sig_url, allow_loopback) {
        Ok(v) => v,
        Err(e) => return UpdateCheckOutcome::Failed(e),
    };

    let manifest_bytes = match fetch_url_bytes(&validated_manifest, MAX_MANIFEST_BYTES) {
        Ok(b) => b,
        Err(e) => return UpdateCheckOutcome::Failed(e),
    };
    let sig_bytes = match fetch_url_bytes(&validated_sig, MAX_SIGNATURE_BYTES as usize) {
        Ok(b) => b,
        Err(e) => {
            return UpdateCheckOutcome::Failed(format!(
                "failed to fetch detached update signature (.sig): {e}"
            ))
        }
    };

    let manifest = match verify_signed_manifest_bytes(
        &manifest_bytes,
        &sig_bytes,
        trusted_pubkeys_hex,
        allow_loopback,
    ) {
        Ok(m) => m,
        Err(e) => return UpdateCheckOutcome::Failed(e),
    };

    match is_newer_version(&manifest.version, current_version) {
        Ok(true) => UpdateCheckOutcome::UpdateAvailable(manifest),
        Ok(false) => UpdateCheckOutcome::UpToDate {
            current: current_version.to_string(),
            latest: manifest.version,
        },
        Err(e) => UpdateCheckOutcome::Failed(e),
    }
}

#[derive(Debug, Clone)]
pub struct StagedUpdate {
    pub version: String,
    pub exe_dir: PathBuf,
    pub staging_dir: PathBuf,
    pub staged_manager_exe: PathBuf,
    pub staged_packer_exe: Option<PathBuf>,
}

/// Verify `<exe_dir>` is writable before downloading anything.
pub fn check_dir_writable(dir: &Path) -> Result<(), String> {
    if !dir.is_dir() {
        return Err(format!(
            "Install folder '{}' does not exist.",
            dir.display()
        ));
    }
    let probe = dir.join(format!(".rsm_update_write_probe_{}.tmp", std::process::id()));
    match fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
    {
        Ok(f) => {
            drop(f);
            let _ = fs::remove_file(&probe);
            Ok(())
        }
        Err(e) => Err(format!(
            "Folder '{}' is not writable ({e}). Open the Download page to update manually, or move rsm-manager.exe to a writable folder.",
            dir.display()
        )),
    }
}

fn is_windows_reserved_name(segment: &str) -> bool {
    let stem = segment.split('.').next().unwrap_or(segment);
    let upper = stem.to_ascii_uppercase();
    matches!(
        upper.as_str(),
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

/// Strictly validate a ZIP entry's relative path against zip-slip, absolute paths,
/// Windows drive prefixes, backslash escapes, control chars, and reserved device names.
pub fn validate_zip_entry_rel_path(raw_name: &str) -> Result<PathBuf, String> {
    if raw_name.is_empty() {
        return Err("ZIP contains an empty entry name".to_string());
    }
    if raw_name.starts_with('/') || raw_name.starts_with('\\') {
        return Err(format!("ZIP entry '{raw_name}' is an absolute path"));
    }
    if raw_name.contains('\\') {
        return Err(format!(
            "ZIP entry '{raw_name}' contains disallowed backslash separator"
        ));
    }
    if raw_name.contains(':') {
        return Err(format!(
            "ZIP entry '{raw_name}' contains disallowed drive/stream prefix ':'"
        ));
    }
    if raw_name.bytes().any(|b| b < 0x20 || b == 0x7F) {
        return Err(format!("ZIP entry '{raw_name}' contains control characters"));
    }

    let trimmed = raw_name.trim_end_matches('/');
    if trimmed.is_empty() {
        return Err(format!("ZIP entry '{raw_name}' has no path components"));
    }

    let mut rel = PathBuf::new();
    for seg in trimmed.split('/') {
        if seg.is_empty() || seg == "." || seg == ".." {
            return Err(format!(
                "ZIP entry '{raw_name}' contains disallowed path traversal segment"
            ));
        }
        if seg.ends_with('.') || seg.ends_with(' ') {
            return Err(format!(
                "ZIP entry '{raw_name}' contains trailing dot/space segment"
            ));
        }
        if is_windows_reserved_name(seg) {
            return Err(format!(
                "ZIP entry '{raw_name}' uses reserved Windows device name '{seg}'"
            ));
        }
        rel.push(seg);
    }

    if rel
        .components()
        .any(|c| !matches!(c, Component::Normal(_)))
    {
        return Err(format!(
            "ZIP entry '{raw_name}' resolved to non-normal path components"
        ));
    }
    Ok(rel)
}

fn verify_pe_mz_header(path: &Path) -> Result<(), String> {
    let mut f = fs::File::open(path)
        .map_err(|e| format!("failed to open staged binary '{}': {e}", path.display()))?;
    let mut magic = [0u8; 2];
    f.read_exact(&mut magic).map_err(|_| {
        format!(
            "staged binary '{}' is too small to be a valid Windows executable",
            path.display()
        )
    })?;
    if &magic != b"MZ" {
        return Err(format!(
            "staged binary '{}' does not start with a valid Windows PE 'MZ' header",
            path.display()
        ));
    }
    Ok(())
}

fn find_staged_binary(staging_dir: &Path, target_name: &str) -> Result<Option<PathBuf>, String> {
    let mut matches = Vec::new();
    let entries = fs::read_dir(staging_dir)
        .map_err(|e| format!("failed reading staging directory: {e}"))?;
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_file() {
            if p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.eq_ignore_ascii_case(target_name))
            {
                matches.push(p);
            }
        } else if p.is_dir() {
            if let Ok(sub) = fs::read_dir(&p) {
                for sub_entry in sub.flatten() {
                    let sp = sub_entry.path();
                    if sp.is_file()
                        && sp
                            .file_name()
                            .and_then(|n| n.to_str())
                            .is_some_and(|n| n.eq_ignore_ascii_case(target_name))
                    {
                        matches.push(sp);
                    }
                }
            }
        }
    }
    match matches.len() {
        0 => Ok(None),
        1 => Ok(matches.into_iter().next()),
        n => Err(format!(
            "update archive contains {n} copies of '{target_name}' (expected at most 1)"
        )),
    }
}

/// Safely extract an update ZIP into `staging_dir` with zip-slip, symlink, and zip-bomb checks,
/// then verify `rsm-manager.exe` (and optional `rsm-packer.exe`) exist with valid `MZ` headers.
pub fn extract_update_zip_safely(
    zip_path: &Path,
    staging_dir: &Path,
) -> Result<(PathBuf, Option<PathBuf>), String> {
    let file =
        fs::File::open(zip_path).map_err(|e| format!("failed to open downloaded ZIP: {e}"))?;
    let mut archive =
        zip::ZipArchive::new(file).map_err(|e| format!("downloaded file is not a valid ZIP: {e}"))?;

    if archive.is_empty() {
        return Err("update ZIP archive is empty".to_string());
    }
    if archive.len() > MAX_ZIP_ENTRIES {
        return Err(format!(
            "update ZIP contains {} entries (max {MAX_ZIP_ENTRIES})",
            archive.len()
        ));
    }

    fs::create_dir_all(staging_dir)
        .map_err(|e| format!("failed to create staging directory: {e}"))?;
    let canonical_staging = fs::canonicalize(staging_dir)
        .map_err(|e| format!("failed to canonicalize staging directory: {e}"))?;

    let mut total_extracted: u64 = 0;

    for idx in 0..archive.len() {
        let mut entry = archive
            .by_index(idx)
            .map_err(|e| format!("failed to read ZIP entry #{idx}: {e}"))?;

        if entry.is_symlink() {
            return Err(format!(
                "update ZIP contains disallowed symlink entry '{}'",
                entry.name()
            ));
        }
        if let Some(mode) = entry.unix_mode() {
            if (mode & 0o170000) == 0o120000 {
                return Err(format!(
                    "update ZIP contains disallowed Unix symlink entry '{}'",
                    entry.name()
                ));
            }
        }

        let raw_name = entry.name().to_string();
        let rel = validate_zip_entry_rel_path(&raw_name)?;
        if entry.enclosed_name().is_none() {
            return Err(format!(
                "ZIP entry '{raw_name}' failed enclosed_name containment check"
            ));
        }

        let out_path = staging_dir.join(&rel);
        if entry.is_dir() {
            fs::create_dir_all(&out_path)
                .map_err(|e| format!("failed creating staged folder: {e}"))?;
            let canon = fs::canonicalize(&out_path)
                .map_err(|e| format!("failed canonicalizing staged folder: {e}"))?;
            if !canon.starts_with(&canonical_staging) {
                return Err(format!(
                    "ZIP entry '{raw_name}' escaped staging directory"
                ));
            }
            continue;
        }

        if let Some(parent) = out_path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("failed creating parent directory for '{raw_name}': {e}"))?;
            let canon_parent = fs::canonicalize(parent)
                .map_err(|e| format!("failed canonicalizing parent for '{raw_name}': {e}"))?;
            if !canon_parent.starts_with(&canonical_staging) {
                return Err(format!(
                    "ZIP entry '{raw_name}' parent escaped staging directory"
                ));
            }
        }

        let mut out_file = fs::File::create(&out_path)
            .map_err(|e| format!("failed creating staged file '{raw_name}': {e}"))?;
        let mut limited = (&mut entry).take(MAX_EXTRACTED_FILE_BYTES + 1);
        let written = io::copy(&mut limited, &mut out_file)
            .map_err(|e| format!("failed extracting '{raw_name}': {e}"))?;
        if written > MAX_EXTRACTED_FILE_BYTES {
            return Err(format!(
                "ZIP entry '{raw_name}' exceeded maximum file size ({MAX_EXTRACTED_FILE_BYTES} bytes)"
            ));
        }
        total_extracted = total_extracted.saturating_add(written);
        if total_extracted > MAX_EXTRACTED_TOTAL_BYTES {
            return Err(format!(
                "update ZIP exceeded maximum total extracted size ({MAX_EXTRACTED_TOTAL_BYTES} bytes)"
            ));
        }
        out_file
            .sync_all()
            .map_err(|e| format!("failed flushing staged file '{raw_name}': {e}"))?;
    }

    let Some(staged_mgr) = find_staged_binary(staging_dir, "rsm-manager.exe")? else {
        return Err("update ZIP does not contain rsm-manager.exe".to_string());
    };
    verify_pe_mz_header(&staged_mgr)?;

    let staged_pkr = find_staged_binary(staging_dir, "rsm-packer.exe")?;
    if let Some(pkr) = &staged_pkr {
        verify_pe_mz_header(pkr)?;
    }

    Ok((staged_mgr, staged_pkr))
}

/// Validate a path passed via `Command::env(...)` into the Windows swap `.cmd` script.
/// Unicode characters are fully allowed (passed as UTF-16LE env vars + `chcp 65001`);
/// batch metacharacters and control characters are rejected.
fn validate_cmd_safe_path(path: &Path) -> Result<String, String> {
    let s = path.to_string_lossy();
    if s.is_empty() {
        return Err("update helper path is empty".to_string());
    }
    for bad in ['\r', '\n', '"', '%', '!', '&', '|', '<', '>', '^', '\0'] {
        if s.contains(bad) {
            return Err(format!(
                "Install path '{}' contains unsupported character '{bad}' for automatic swap. Please update from the Download page.",
                s
            ));
        }
    }
    Ok(s.into_owned())
}

/// Download `manifest.zip_url`, verify exact constant-time SHA-256 (and `zip_bytes` if set),
/// extract safely into `<exe_dir>\.rsm_update_staging\`, and verify staged PE `MZ` headers.
/// Validates `exe_dir` upfront before any network download and deletes temp/staging on ANY error.
pub fn download_and_stage_update(
    manifest: &UpdateManifest,
    exe_dir: &Path,
    allow_loopback: bool,
) -> Result<StagedUpdate, String> {
    validate_cmd_safe_path(exe_dir)?;
    check_dir_writable(exe_dir)?;

    let expected_sha = manifest.zip_sha256.trim().to_ascii_lowercase();
    if !is_valid_sha256_hex(&expected_sha) {
        return Err("update manifest contains an invalid SHA-256 hash".to_string());
    }
    let validated_url = validate_update_url(&manifest.zip_url, allow_loopback)?;

    let staging_dir = exe_dir.join(STAGING_DIR_NAME);
    if staging_dir.exists() {
        fs::remove_dir_all(&staging_dir)
            .map_err(|e| format!("failed cleaning previous staging folder: {e}"))?;
    }
    fs::create_dir_all(&staging_dir)
        .map_err(|e| format!("failed creating update staging folder: {e}"))?;

    let zip_part = staging_dir.join("update_download.zip.part");
    let download_res = download_url_to_file(&validated_url, &zip_part, MAX_UPDATE_ZIP_BYTES);
    let (written_bytes, actual_sha_raw) = match download_res {
        Ok(ok) => ok,
        Err(e) => {
            let _ = fs::remove_file(&zip_part);
            let _ = fs::remove_dir_all(&staging_dir);
            return Err(e);
        }
    };
    let actual_sha = actual_sha_raw.to_ascii_lowercase();

    if let Some(expected_bytes) = manifest.zip_bytes {
        if written_bytes != expected_bytes {
            let _ = fs::remove_file(&zip_part);
            let _ = fs::remove_dir_all(&staging_dir);
            return Err(format!(
                "Update download size mismatch (expected {expected_bytes} bytes, got {written_bytes} bytes). Temp file removed."
            ));
        }
    }

    if !constant_time_eq_hex(&actual_sha, &expected_sha) {
        let _ = fs::remove_file(&zip_part);
        let _ = fs::remove_dir_all(&staging_dir);
        return Err(format!(
            "Update SHA-256 verification failed (expected {expected_sha}, got {actual_sha}). Temp file removed."
        ));
    }

    let extracted = extract_update_zip_safely(&zip_part, &staging_dir);
    let _ = fs::remove_file(&zip_part);
    let (staged_manager_exe, staged_packer_exe) = match extracted {
        Ok(pair) => pair,
        Err(e) => {
            let _ = fs::remove_dir_all(&staging_dir);
            return Err(e);
        }
    };

    Ok(StagedUpdate {
        version: manifest.version.clone(),
        exe_dir: exe_dir.to_path_buf(),
        staging_dir,
        staged_manager_exe,
        staged_packer_exe,
    })
}

/// Static UTF-8 Windows batch script for swapping `rsm-manager.exe` (+ optional `rsm-packer.exe`).
/// Receives all paths strictly through `RSM_UPD_*` environment variables (never raw-interpolated
/// into `.cmd` text) so Unicode folder names work cleanly and batch injection is impossible.
const UPDATE_SWAP_SCRIPT_BODY: &str = "\
@echo off\r\n\
chcp 65001 >nul\r\n\
setlocal\r\n\
set \"CUR_MGR=%RSM_UPD_EXE_DIR%\\rsm-manager.exe\"\r\n\
set \"OLD_MGR=%RSM_UPD_EXE_DIR%\\rsm-manager.exe.old\"\r\n\
set \"CUR_PKR=%RSM_UPD_EXE_DIR%\\rsm-packer.exe\"\r\n\
set \"OLD_PKR=%RSM_UPD_EXE_DIR%\\rsm-packer.exe.old\"\r\n\
\r\n\
set /a TRIES=0\r\n\
:wait_loop\r\n\
tasklist /FI \"PID eq %RSM_UPD_PID%\" /FO CSV /NH 2>nul | findstr /C:\"\\\"%RSM_UPD_PID%\\\"\" >nul\r\n\
if not errorlevel 1 (\r\n\
    set /a TRIES+=1\r\n\
    if %TRIES% GEQ 30 goto wait_timeout\r\n\
    ping -n 2 127.0.0.1 >nul\r\n\
    goto wait_loop\r\n\
)\r\n\
\r\n\
if exist \"%OLD_MGR%\" del /f /q \"%OLD_MGR%\" >nul 2>&1\r\n\
if exist \"%OLD_PKR%\" del /f /q \"%OLD_PKR%\" >nul 2>&1\r\n\
\r\n\
set /a SWAP_TRIES=0\r\n\
:swap_mgr\r\n\
if exist \"%CUR_MGR%\" (\r\n\
    move /y \"%CUR_MGR%\" \"%OLD_MGR%\" >nul 2>&1\r\n\
    if errorlevel 1 (\r\n\
        set /a SWAP_TRIES+=1\r\n\
        if %SWAP_TRIES% LSS 5 (\r\n\
            ping -n 2 127.0.0.1 >nul\r\n\
            goto swap_mgr\r\n\
        )\r\n\
        goto rollback_mgr\r\n\
    )\r\n\
)\r\n\
copy /y \"%RSM_UPD_NEW_MGR%\" \"%CUR_MGR%\" >nul 2>&1\r\n\
if errorlevel 1 goto rollback_mgr\r\n\
\r\n\
if not \"%RSM_UPD_NEW_PKR%\"==\"\" (\r\n\
    if exist \"%RSM_UPD_NEW_PKR%\" (\r\n\
        if exist \"%CUR_PKR%\" (\r\n\
            move /y \"%CUR_PKR%\" \"%OLD_PKR%\" >nul 2>&1\r\n\
            if errorlevel 1 goto rollback_all\r\n\
        )\r\n\
        copy /y \"%RSM_UPD_NEW_PKR%\" \"%CUR_PKR%\" >nul 2>&1\r\n\
        if errorlevel 1 goto rollback_all\r\n\
    )\r\n\
)\r\n\
\r\n\
if exist \"%OLD_MGR%\" del /f /q \"%OLD_MGR%\" >nul 2>&1\r\n\
if exist \"%OLD_PKR%\" del /f /q \"%OLD_PKR%\" >nul 2>&1\r\n\
if exist \"%RSM_UPD_STAGING_DIR%\" rmdir /s /q \"%RSM_UPD_STAGING_DIR%\" >nul 2>&1\r\n\
start \"\" /D \"%RSM_UPD_EXE_DIR%\" \"%CUR_MGR%\"\r\n\
goto self_delete\r\n\
\r\n\
:rollback_all\r\n\
if exist \"%OLD_PKR%\" (\r\n\
    if exist \"%CUR_PKR%\" del /f /q \"%CUR_PKR%\" >nul 2>&1\r\n\
    move /y \"%OLD_PKR%\" \"%CUR_PKR%\" >nul 2>&1\r\n\
)\r\n\
:rollback_mgr\r\n\
if exist \"%OLD_MGR%\" (\r\n\
    if exist \"%CUR_MGR%\" del /f /q \"%CUR_MGR%\" >nul 2>&1\r\n\
    move /y \"%OLD_MGR%\" \"%CUR_MGR%\" >nul 2>&1\r\n\
)\r\n\
if exist \"%RSM_UPD_STAGING_DIR%\" rmdir /s /q \"%RSM_UPD_STAGING_DIR%\" >nul 2>&1\r\n\
if exist \"%CUR_MGR%\" start \"\" /D \"%RSM_UPD_EXE_DIR%\" \"%CUR_MGR%\"\r\n\
goto self_delete\r\n\
\r\n\
:wait_timeout\r\n\
if exist \"%RSM_UPD_STAGING_DIR%\" rmdir /s /q \"%RSM_UPD_STAGING_DIR%\" >nul 2>&1\r\n\
\r\n\
:self_delete\r\n\
(goto) 2>nul & del /f /q \"%~f0\"\r\n";

/// Validate and build the `RSM_UPD_*` environment variables passed to the swap `.cmd` helper.
pub fn build_swap_command_env(
    staged: &StagedUpdate,
    current_pid: u32,
) -> Result<Vec<(&'static str, String)>, String> {
    let exe_dir_s = validate_cmd_safe_path(&staged.exe_dir)?;
    let staging_s = validate_cmd_safe_path(&staged.staging_dir)?;
    let new_mgr_s = validate_cmd_safe_path(&staged.staged_manager_exe)?;
    let new_pkr_s = match &staged.staged_packer_exe {
        Some(p) => validate_cmd_safe_path(p)?,
        None => String::new(),
    };
    Ok(vec![
        ("RSM_UPD_PID", current_pid.to_string()),
        ("RSM_UPD_EXE_DIR", exe_dir_s),
        ("RSM_UPD_STAGING_DIR", staging_s),
        ("RSM_UPD_NEW_MGR", new_mgr_s),
        ("RSM_UPD_NEW_PKR", new_pkr_s),
    ])
}

/// Choose a safe directory for the temporary `.cmd` helper (preferring `preferred_temp_dir` if
/// ASCII + batch-safe, falling back to `fallback_exe_dir` if needed).
fn pick_safe_script_dir(preferred_temp_dir: &Path, fallback_exe_dir: &Path) -> Result<PathBuf, String> {
    let is_ascii_cmd_safe = |p: &Path| -> bool {
        validate_cmd_safe_path(p)
            .map(|s| s.is_ascii())
            .unwrap_or(false)
    };
    if is_ascii_cmd_safe(preferred_temp_dir) {
        return Ok(preferred_temp_dir.to_path_buf());
    }
    if is_ascii_cmd_safe(fallback_exe_dir) {
        return Ok(fallback_exe_dir.to_path_buf());
    }
    // Non-ASCII but batch-safe temp dir still works via CreateProcessW + chcp 65001
    if validate_cmd_safe_path(preferred_temp_dir).is_ok() {
        return Ok(preferred_temp_dir.to_path_buf());
    }
    if validate_cmd_safe_path(fallback_exe_dir).is_ok() {
        return Ok(fallback_exe_dir.to_path_buf());
    }
    Err(
        "Neither %TEMP% nor the install folder is safe for automatic script execution. Please update manually from the Download page."
            .to_string(),
    )
}

/// Write the static UTF-8 `.cmd` swap helper script and return `(script_path, env_vars)`.
pub fn write_update_swap_script(
    staged: &StagedUpdate,
    current_pid: u32,
    preferred_temp_dir: &Path,
) -> Result<(PathBuf, Vec<(&'static str, String)>), String> {
    let env_vars = build_swap_command_env(staged, current_pid)?;
    let script_dir = pick_safe_script_dir(preferred_temp_dir, &staged.exe_dir)?;
    fs::create_dir_all(&script_dir)
        .map_err(|e| format!("failed to access temp folder for swap helper: {e}"))?;
    let script_path = script_dir.join(format!("rsm_stage_manager_update_{current_pid}.cmd"));
    validate_cmd_safe_path(&script_path)?;

    fs::write(&script_path, UPDATE_SWAP_SCRIPT_BODY.as_bytes())
        .map_err(|e| format!("failed to write update swap helper script: {e}"))?;
    Ok((script_path, env_vars))
}

/// Spawn the hidden Windows `.cmd` swap helper passing all paths via environment variables.
pub fn launch_update_swap_helper(staged: &StagedUpdate) -> Result<PathBuf, String> {
    let temp_dir = std::env::temp_dir();
    let (script_path, env_vars) = write_update_swap_script(staged, std::process::id(), &temp_dir)?;

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;

        let mut cmd = std::process::Command::new("cmd.exe");
        cmd.arg("/C")
            .arg(&script_path)
            .creation_flags(CREATE_NO_WINDOW);
        for (k, v) in env_vars {
            cmd.env(k, v);
        }
        cmd.spawn()
            .map_err(|e| format!("failed to launch update swap helper: {e}"))?;
    }

    #[cfg(not(windows))]
    {
        let _ = env_vars;
    }

    Ok(script_path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rsm_core::signing::{generate_keypair_to_dir, sign_manifest_bytes};
    use std::collections::HashMap;
    use std::net::TcpListener;
    use std::sync::Arc;
    use std::thread;
    use tempfile::TempDir;
    use zip::write::SimpleFileOptions;
    use zip::CompressionMethod;

    fn sha256_hex(data: &[u8]) -> String {
        hex::encode(Sha256::digest(data))
    }

    fn build_zip_bytes(entries: &[(&str, &[u8], CompressionMethod)]) -> Vec<u8> {
        let mut cursor = io::Cursor::new(Vec::new());
        {
            let mut zw = zip::ZipWriter::new(&mut cursor);
            for (name, content, method) in entries {
                let opts = SimpleFileOptions::default().compression_method(*method);
                zw.start_file(*name, opts).unwrap();
                zw.write_all(content).unwrap();
            }
            zw.finish().unwrap();
        }
        cursor.into_inner()
    }

    enum MockResp {
        Ok(Vec<u8>),
        Redirect(String),
    }

    fn spawn_loopback_server(
        routes: HashMap<String, MockResp>,
        max_requests: usize,
    ) -> (u16, thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let routes = Arc::new(routes);
        let handle = thread::spawn(move || {
            for _ in 0..max_requests {
                let Ok((mut stream, _)) = listener.accept() else {
                    break;
                };
                let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                let mut req_buf = [0u8; 4096];
                let n = stream.read(&mut req_buf).unwrap_or(0);
                let req_str = String::from_utf8_lossy(&req_buf[..n]);
                let req_path = req_str
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .unwrap_or("/");
                match routes.get(req_path) {
                    Some(MockResp::Ok(body)) => {
                        let hdr = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        let _ = stream.write_all(hdr.as_bytes());
                        let _ = stream.write_all(body);
                    }
                    Some(MockResp::Redirect(loc)) => {
                        let hdr = format!(
                            "HTTP/1.1 302 Found\r\nLocation: {loc}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        );
                        let _ = stream.write_all(hdr.as_bytes());
                    }
                    None => {
                        let _ = stream.write_all(
                            b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                        );
                    }
                }
            }
        });
        (port, handle)
    }

    #[test]
    fn semver_parsing_comparison_and_malformed_rejections() {
        assert_eq!(
            parse_strict_semver("0.1.4").unwrap(),
            SemVer {
                major: 0,
                minor: 1,
                patch: 4
            }
        );
        assert!(is_newer_version("0.1.5", "0.1.4").unwrap());
        assert!(is_newer_version("0.2.0", "0.1.99").unwrap());
        assert!(is_newer_version("1.0.0", "0.9.9").unwrap());
        assert!(!is_newer_version("0.1.4", "0.1.4").unwrap());
        assert!(!is_newer_version("0.1.3", "0.1.4").unwrap());
        assert!(!is_newer_version("0.0.9", "0.1.0").unwrap());

        for bad in [
            "",
            "0.1",
            "0.1.4.0",
            "v0.1.5",
            "V0.1.5",
            "0.1.5-beta.1",
            "0.1.5+build",
            "0.01.5",
            "01.0.0",
            "0.1.x",
            "-0.1.5",
            " 0.1.5",
            "0.1.5 ",
        ] {
            assert!(
                parse_strict_semver(bad).is_err(),
                "expected malformed semver '{bad}' to be rejected"
            );
        }
    }

    #[test]
    fn url_allowlist_and_loopback_override_gating() {
        // Valid production HTTPS URLs
        assert_eq!(
            validate_update_url(DEFAULT_UPDATE_MANIFEST_URL, false).unwrap(),
            ValidatedUrl::Https {
                host: "rallystudiomaker.com".to_string(),
                path: "/updates/manager-latest.json".to_string(),
            }
        );
        assert!(validate_update_url(
            "https://rallystudiomaker.com/downloads/RSM_StageManager_v0.1.5_win64.zip",
            false
        )
        .is_ok());

        // Strict gating of allow_loopback in resolve_manifest_url_from_override
        assert_eq!(
            resolve_manifest_url_from_override(None),
            (DEFAULT_UPDATE_MANIFEST_URL.to_string(), false)
        );
        assert_eq!(
            resolve_manifest_url_from_override(Some(
                "https://rallystudiomaker.com/updates/manager-latest.json"
            )),
            (
                "https://rallystudiomaker.com/updates/manager-latest.json".to_string(),
                false
            )
        );
        assert_eq!(
            resolve_manifest_url_from_override(Some("http://127.0.0.1:18080/m.json")),
            ("http://127.0.0.1:18080/m.json".to_string(), true)
        );
        assert_eq!(
            resolve_manifest_url_from_override(Some("http://LOCALHOST:18080/m.json")),
            ("http://LOCALHOST:18080/m.json".to_string(), true)
        );
        assert_eq!(
            resolve_manifest_url_from_override(Some("http://evil.com:8080/m.json")),
            ("http://evil.com:8080/m.json".to_string(), false)
        );

        // Production rejections
        for bad in [
            "",
            "http://rallystudiomaker.com/updates/manager-latest.json",
            "https://evil.com/updates/manager-latest.json",
            "https://rallystudiomaker.com.evil.com/updates/manager-latest.json",
            "https://sub.rallystudiomaker.com/updates/manager-latest.json",
            "https://user:pass@rallystudiomaker.com/updates/manager-latest.json",
            "https://rallystudiomaker.com@evil.com/updates/manager-latest.json",
            "https://rallystudiomaker.com:8443/updates/manager-latest.json",
            "https://rallystudiomaker.com/updates/../secret.json",
            "https://rallystudiomaker.com/updates/%2e%2e/secret.json",
            "https://rallystudiomaker.com/updates\\evil.zip",
            "https://rallystudiomaker.com",
            "file:///C:/Windows/System32/cmd.exe",
            "javascript:alert(1)",
            "http://127.0.0.1:8080/updates/manager-latest.json",
            "http://localhost:8080/updates/manager-latest.json",
        ] {
            assert!(
                validate_update_url(bad, false).is_err(),
                "production allowlist must reject '{bad}'"
            );
        }

        // Loopback override allowed ONLY when allow_loopback = true
        assert_eq!(
            validate_update_url("http://127.0.0.1:18080/manifest.json", true).unwrap(),
            ValidatedUrl::LoopbackHttp {
                addr: "127.0.0.1:18080".to_string(),
                path: "/manifest.json".to_string(),
            }
        );
        assert_eq!(
            validate_update_url("http://localhost:18080/update.zip", true).unwrap(),
            ValidatedUrl::LoopbackHttp {
                addr: "localhost:18080".to_string(),
                path: "/update.zip".to_string(),
            }
        );

        // Even with loopback enabled, foreign HTTP, credentialed URLs, and traversals are rejected
        for bad_loopback in [
            "http://evil.com:8080/manifest.json",
            "http://127.0.0.1/manifest.json",
            "http://127.0.0.1:0/manifest.json",
            "http://user@127.0.0.1:8080/manifest.json",
            "http://127.0.0.1:8080/../escape.zip",
            "http://127.0.0.1:8080/a\\b.zip",
        ] {
            assert!(
                validate_update_url(bad_loopback, true).is_err(),
                "loopback allowlist must reject '{bad_loopback}'"
            );
        }
    }

    #[test]
    fn ed25519_detached_signature_accepts_valid_and_rejects_bad_untrusted_or_missing() {
        let tmp = TempDir::new().unwrap();
        let (priv_path, _pub_path, pub_hex) = generate_keypair_to_dir(&tmp.path().join("trusted")).unwrap();
        let (untrusted_priv_path, _, _) = generate_keypair_to_dir(&tmp.path().join("other")).unwrap();

        let priv_hex = fs::read_to_string(&priv_path).unwrap();
        let untrusted_priv_hex = fs::read_to_string(&untrusted_priv_path).unwrap();

        let manifest = UpdateManifest {
            schema: UPDATE_MANIFEST_SCHEMA.to_string(),
            version: "0.1.5".to_string(),
            released_at: "2026-12-22T09:00:00Z".to_string(),
            zip_url: "https://rallystudiomaker.com/downloads/RSM_StageManager_v0.1.5_win64.zip"
                .to_string(),
            zip_sha256: "a".repeat(64),
            zip_bytes: Some(5_000_000),
            notes: vec!["Signed update".to_string()],
        };
        let manifest_bytes = serde_json::to_vec_pretty(&manifest).unwrap();
        let trusted_keys = [pub_hex.as_str()];

        // 1. Valid signature from trusted key -> accepted
        let sig_file = sign_manifest_bytes(&manifest_bytes, &priv_hex, "Rally Studio Maker").unwrap();
        let sig_bytes = serde_json::to_vec_pretty(&sig_file).unwrap();
        let verified =
            verify_signed_manifest_bytes(&manifest_bytes, &sig_bytes, &trusted_keys, false).unwrap();
        assert_eq!(verified.version, "0.1.5");

        // 2. Tampered manifest byte -> rejected
        let mut tampered_manifest = manifest_bytes.clone();
        tampered_manifest.push(b' ');
        assert!(verify_signed_manifest_bytes(&tampered_manifest, &sig_bytes, &trusted_keys, false)
            .is_err());

        // 3. Corrupted signature JSON -> rejected
        assert!(verify_signed_manifest_bytes(&manifest_bytes, b"{bad json", &trusted_keys, false)
            .is_err());

        // 4. Empty signature -> rejected
        assert!(verify_signed_manifest_bytes(&manifest_bytes, b"", &trusted_keys, false).is_err());

        // 5. Valid Ed25519 signature from UNTRUSTED foreign keypair -> rejected
        let untrusted_sig =
            sign_manifest_bytes(&manifest_bytes, &untrusted_priv_hex, "Someone Else").unwrap();
        let untrusted_sig_bytes = serde_json::to_vec_pretty(&untrusted_sig).unwrap();
        let err =
            verify_signed_manifest_bytes(&manifest_bytes, &untrusted_sig_bytes, &trusted_keys, false)
                .unwrap_err();
        assert!(err.contains("official"), "{err}");
    }

    #[test]
    fn zip_slip_and_bad_archives_are_rejected_cleanly() {
        let tmp = TempDir::new().unwrap();

        // 1. Traversal entry `../evil.exe`
        let slip_zip = build_zip_bytes(&[
            ("../evil.exe", b"MZevil", CompressionMethod::Stored),
            (
                "ACR_Stage_Manager_v0.1.5/rsm-manager.exe",
                b"MZgood",
                CompressionMethod::Stored,
            ),
        ]);
        let slip_path = tmp.path().join("slip.zip");
        fs::write(&slip_path, &slip_zip).unwrap();
        let err = extract_update_zip_safely(&slip_path, &tmp.path().join("stage_slip")).unwrap_err();
        assert!(err.contains("traversal") || err.contains("enclosed"), "{err}");
        assert!(!tmp.path().join("evil.exe").exists());

        // 2. Backslash traversal `..\\evil.exe`
        let bs_zip = build_zip_bytes(&[("..\\evil.exe", b"MZevil", CompressionMethod::Stored)]);
        let bs_path = tmp.path().join("bs.zip");
        fs::write(&bs_path, &bs_zip).unwrap();
        let err = extract_update_zip_safely(&bs_path, &tmp.path().join("stage_bs")).unwrap_err();
        assert!(err.contains("backslash"), "{err}");

        // 3. Drive-letter absolute entry `C:/evil.exe`
        let drv_zip = build_zip_bytes(&[("C:/evil.exe", b"MZevil", CompressionMethod::Stored)]);
        let drv_path = tmp.path().join("drv.zip");
        fs::write(&drv_path, &drv_zip).unwrap();
        let err = extract_update_zip_safely(&drv_path, &tmp.path().join("stage_drv")).unwrap_err();
        assert!(err.contains("drive/stream") || err.contains("':'"), "{err}");

        // 4. Missing PE MZ header in rsm-manager.exe
        let not_pe_zip = build_zip_bytes(&[(
            "ACR_Stage_Manager_v0.1.5/rsm-manager.exe",
            b"NOT_A_PE_BINARY",
            CompressionMethod::Deflated,
        )]);
        let not_pe_path = tmp.path().join("not_pe.zip");
        fs::write(&not_pe_path, &not_pe_zip).unwrap();
        let err =
            extract_update_zip_safely(&not_pe_path, &tmp.path().join("stage_not_pe")).unwrap_err();
        assert!(err.contains("MZ"), "{err}");
    }

    #[test]
    fn unicode_paths_produce_clean_env_based_swap_script_without_raw_interpolation() {
        let tmp = TempDir::new().unwrap();
        let unicode_exe_dir = tmp.path().join("Jeux_Été_Café_日本語");
        let staging_dir = unicode_exe_dir.join(STAGING_DIR_NAME);
        let staged_mgr = staging_dir.join("ACR_Stage_Manager_v0.1.5").join("rsm-manager.exe");
        let staged_pkr = staging_dir.join("ACR_Stage_Manager_v0.1.5").join("rsm-packer.exe");
        fs::create_dir_all(staged_mgr.parent().unwrap()).unwrap();

        let staged = StagedUpdate {
            version: "0.1.5".to_string(),
            exe_dir: unicode_exe_dir.clone(),
            staging_dir: staging_dir.clone(),
            staged_manager_exe: staged_mgr.clone(),
            staged_packer_exe: Some(staged_pkr.clone()),
        };

        let (script_path, env_vars) = write_update_swap_script(&staged, 42424, tmp.path()).unwrap();
        let script_text = fs::read_to_string(&script_path).unwrap();

        // Must set UTF-8 codepage, use real ping sleep, locale-independent CSV tasklist, /D relaunch,
        // and separate wait_timeout (no duplicate relaunch on timeout).
        assert!(script_text.contains("chcp 65001 >nul"));
        assert!(script_text.contains("ping -n 2 127.0.0.1 >nul"));
        assert!(!script_text.contains("ping -n 1"));
        assert!(script_text.contains("tasklist /FI \"PID eq %RSM_UPD_PID%\" /FO CSV /NH"));
        assert!(script_text.contains("start \"\" /D \"%RSM_UPD_EXE_DIR%\" \"%CUR_MGR%\""));
        assert!(script_text.contains(":wait_timeout"));
        assert!(script_text.contains(":rollback_all"));
        assert!(script_text.contains(":rollback_mgr"));

        // Raw Unicode paths must NOT be interpolated into the .cmd text; they live in env vars!
        assert!(!script_text.contains("Jeux_Été_Café_日本語"));
        assert!(!script_text.contains("42424"));

        let env_map: HashMap<&str, String> = env_vars.into_iter().collect();
        assert_eq!(env_map.get("RSM_UPD_PID").map(String::as_str), Some("42424"));
        assert_eq!(
            env_map.get("RSM_UPD_EXE_DIR").map(String::as_str),
            Some(unicode_exe_dir.to_string_lossy().as_ref())
        );
        assert_eq!(
            env_map.get("RSM_UPD_STAGING_DIR").map(String::as_str),
            Some(staging_dir.to_string_lossy().as_ref())
        );
        assert_eq!(
            env_map.get("RSM_UPD_NEW_MGR").map(String::as_str),
            Some(staged_mgr.to_string_lossy().as_ref())
        );
        assert_eq!(
            env_map.get("RSM_UPD_NEW_PKR").map(String::as_str),
            Some(staged_pkr.to_string_lossy().as_ref())
        );
    }

    #[test]
    fn loopback_e2e_signed_manifest_redirect_rejection_sha256_and_staging() {
        let tmp = TempDir::new().unwrap();
        let (priv_path, _pub_path, pub_hex) = generate_keypair_to_dir(&tmp.path().join("keys")).unwrap();
        let priv_hex = fs::read_to_string(&priv_path).unwrap();
        let trusted_keys = [pub_hex.as_str()];

        // Build a real DEFLATE-compressed update ZIP matching v0.1.3/v0.1.4 internal layout
        let good_zip = build_zip_bytes(&[
            (
                "ACR_Stage_Manager_v0.1.5/LICENSE",
                b"MIT License",
                CompressionMethod::Deflated,
            ),
            (
                "ACR_Stage_Manager_v0.1.5/README.md",
                b"# ACR Stage Manager",
                CompressionMethod::Deflated,
            ),
            (
                "ACR_Stage_Manager_v0.1.5/rsm-manager.exe",
                b"MZ\x90\x00FAKE_NEW_MANAGER_BINARY_PAYLOAD",
                CompressionMethod::Deflated,
            ),
            (
                "ACR_Stage_Manager_v0.1.5/rsm-packer.exe",
                b"MZ\x90\x00FAKE_NEW_PACKER_BINARY_PAYLOAD",
                CompressionMethod::Deflated,
            ),
        ]);
        let good_sha = sha256_hex(&good_zip);
        let good_len = good_zip.len() as u64;
        let tampered_zip = b"PK\x03\x04TAMPERED_BYTES".to_vec();

        // Bind listener first so URLs embed the exact live port (zero TOCTOU race)
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let actual_port = listener.local_addr().unwrap().port();

        let manifest_good = UpdateManifest {
            schema: UPDATE_MANIFEST_SCHEMA.to_string(),
            version: "0.1.5".to_string(),
            released_at: "2026-12-22T09:00:00Z".to_string(),
            zip_url: format!("http://127.0.0.1:{actual_port}/dl/RSM_StageManager_v0.1.5_win64.zip"),
            zip_sha256: good_sha.clone(),
            zip_bytes: Some(good_len),
            notes: vec![
                "In-app 1-click auto-updater".to_string(),
                "Ed25519 + SHA-256 verified staging".to_string(),
            ],
        };
        let manifest_good_bytes = serde_json::to_vec(&manifest_good).unwrap();
        let sig_good =
            sign_manifest_bytes(&manifest_good_bytes, &priv_hex, "Rally Studio Maker").unwrap();
        let sig_good_bytes = serde_json::to_vec(&sig_good).unwrap();

        let manifest_bad_sha = UpdateManifest {
            zip_url: format!("http://127.0.0.1:{actual_port}/dl/tampered.zip"),
            zip_bytes: None,
            ..manifest_good.clone()
        };
        let manifest_redirect = UpdateManifest {
            zip_url: format!("http://127.0.0.1:{actual_port}/dl/redirect.zip"),
            zip_bytes: None,
            ..manifest_good.clone()
        };

        let mut routes: HashMap<String, MockResp> = HashMap::new();
        routes.insert(
            "/updates/manager-latest.json".to_string(),
            MockResp::Ok(manifest_good_bytes.clone()),
        );
        routes.insert(
            "/updates/manager-latest.json.sig".to_string(),
            MockResp::Ok(sig_good_bytes),
        );
        // Unsigned manifest (missing .sig -> 404)
        routes.insert(
            "/updates/unsigned.json".to_string(),
            MockResp::Ok(manifest_good_bytes),
        );
        // Redirecting manifest -> 302 (must NOT be followed!)
        routes.insert(
            "/updates/redirect.json".to_string(),
            MockResp::Redirect("https://evil.example/manifest.json".to_string()),
        );
        routes.insert(
            "/dl/RSM_StageManager_v0.1.5_win64.zip".to_string(),
            MockResp::Ok(good_zip),
        );
        routes.insert("/dl/tampered.zip".to_string(), MockResp::Ok(tampered_zip));
        routes.insert(
            "/dl/redirect.zip".to_string(),
            MockResp::Redirect("https://evil.example/payload.zip".to_string()),
        );

        let routes = Arc::new(routes);
        let server_handle = thread::spawn(move || {
            for _ in 0..10 {
                let Ok((mut stream, _)) = listener.accept() else {
                    break;
                };
                let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                let mut req_buf = [0u8; 4096];
                let n = stream.read(&mut req_buf).unwrap_or(0);
                let req_str = String::from_utf8_lossy(&req_buf[..n]);
                let req_path = req_str
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .unwrap_or("/");
                match routes.get(req_path) {
                    Some(MockResp::Ok(body)) => {
                        let hdr = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        let _ = stream.write_all(hdr.as_bytes());
                        let _ = stream.write_all(body);
                    }
                    Some(MockResp::Redirect(loc)) => {
                        let hdr = format!(
                            "HTTP/1.1 302 Found\r\nLocation: {loc}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        );
                        let _ = stream.write_all(hdr.as_bytes());
                    }
                    None => {
                        let _ = stream.write_all(
                            b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                        );
                    }
                }
            }
        });

        let manifest_url = format!("http://127.0.0.1:{actual_port}/updates/manager-latest.json");

        // 1. Signed manifest detects newer version 0.1.5 > 0.1.4
        let outcome =
            check_for_update_from_url_with_keys(&manifest_url, true, "0.1.4", &trusted_keys);
        let detected = match outcome {
            UpdateCheckOutcome::UpdateAvailable(m) => m,
            other => panic!("expected UpdateAvailable, got {other:?}"),
        };
        assert_eq!(detected.version, "0.1.5");
        assert_eq!(detected.notes.len(), 2);

        // 2. Signed manifest reports UpToDate when current == remote (0.1.5)
        let up_to_date =
            check_for_update_from_url_with_keys(&manifest_url, true, "0.1.5", &trusted_keys);
        assert!(matches!(up_to_date, UpdateCheckOutcome::UpToDate { .. }));

        // 3. Missing detached .sig (404) is rejected
        let unsigned_url = format!("http://127.0.0.1:{actual_port}/updates/unsigned.json");
        let missing_sig =
            check_for_update_from_url_with_keys(&unsigned_url, true, "0.1.4", &trusted_keys);
        assert!(
            matches!(missing_sig, UpdateCheckOutcome::Failed(ref msg) if msg.contains(".sig") || msg.contains("404")),
            "missing .sig must fail: {missing_sig:?}"
        );

        // 4. 302 redirect on manifest is rejected (never followed)
        let redir_url = format!("http://127.0.0.1:{actual_port}/updates/redirect.json");
        let redir_res =
            check_for_update_from_url_with_keys(&redir_url, true, "0.1.4", &trusted_keys);
        assert!(
            matches!(redir_res, UpdateCheckOutcome::Failed(ref msg) if msg.contains("302")),
            "302 redirect must fail: {redir_res:?}"
        );

        // 5. Download + SHA-256 mismatch aborts and deletes temp/staging directory
        let exe_dir = tmp.path().join("install_dir");
        fs::create_dir_all(&exe_dir).unwrap();
        let err = download_and_stage_update(&manifest_bad_sha, &exe_dir, true).unwrap_err();
        assert!(err.contains("SHA-256"), "expected SHA-256 mismatch error: {err}");
        assert!(
            !exe_dir.join(STAGING_DIR_NAME).exists(),
            "staging dir must be removed after SHA-256 failure"
        );

        // 5b. 302 redirect on ZIP download is rejected and staging is cleaned
        let err = download_and_stage_update(&manifest_redirect, &exe_dir, true).unwrap_err();
        assert!(err.contains("302"), "expected 302 rejection on zip: {err}");
        assert!(!exe_dir.join(STAGING_DIR_NAME).exists());

        // 5c. Non-existent/unwritable install dir fails cleanly before any network request
        let missing_dir = tmp.path().join("does_not_exist_dir");
        let err = download_and_stage_update(&detected, &missing_dir, true).unwrap_err();
        assert!(err.contains("does not exist") || err.contains("not writable"), "{err}");

        // 6. Valid download + constant-time SHA-256 match + DEFLATE extraction + MZ check succeeds
        let staged = download_and_stage_update(&detected, &exe_dir, true).unwrap();
        assert_eq!(staged.version, "0.1.5");
        assert!(staged.staged_manager_exe.is_file());
        assert!(staged
            .staged_packer_exe
            .as_ref()
            .is_some_and(|p| p.is_file()));
        assert!(!staged.staging_dir.join("update_download.zip.part").exists());
        assert!(fs::read(&staged.staged_manager_exe)
            .unwrap()
            .starts_with(b"MZ"));
        assert!(fs::read(staged.staged_packer_exe.as_ref().unwrap())
            .unwrap()
            .starts_with(b"MZ"));

        let _ = server_handle.join();
    }

    #[test]
    fn loopback_server_rejects_zip_slip_archive_and_cleans_staging() {
        let tmp = TempDir::new().unwrap();
        let slip_zip = build_zip_bytes(&[
            ("../escape.exe", b"MZescape", CompressionMethod::Stored),
            (
                "ACR_Stage_Manager_v0.1.5/rsm-manager.exe",
                b"MZgood",
                CompressionMethod::Stored,
            ),
        ]);
        let slip_sha = sha256_hex(&slip_zip);

        let mut routes = HashMap::new();
        routes.insert("/dl/slip.zip".to_string(), MockResp::Ok(slip_zip));
        let (port, handle) = spawn_loopback_server(routes, 1);

        let manifest = UpdateManifest {
            schema: UPDATE_MANIFEST_SCHEMA.to_string(),
            version: "0.1.5".to_string(),
            released_at: "2026-12-22T09:00:00Z".to_string(),
            zip_url: format!("http://127.0.0.1:{port}/dl/slip.zip"),
            zip_sha256: slip_sha,
            zip_bytes: None,
            notes: vec![],
        };

        let exe_dir = tmp.path().join("install_slip");
        fs::create_dir_all(&exe_dir).unwrap();
        let err = download_and_stage_update(&manifest, &exe_dir, true).unwrap_err();
        assert!(err.contains("traversal") || err.contains("enclosed"), "{err}");
        assert!(!exe_dir.join(STAGING_DIR_NAME).exists());
        assert!(!tmp.path().join("escape.exe").exists());

        let _ = handle.join();
    }
}

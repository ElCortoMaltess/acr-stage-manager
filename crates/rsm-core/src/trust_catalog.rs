//! Signed official `TrustCatalog` (`rsm_trust_catalog/1`) verified against the compile-time
//! `OFFICIAL_RSM_SIGNING_PUBKEY_HEX` via detached `catalog.json.sig`.
//!
//! Supports:
//! - Offline-first loading from `%APPDATA%\RSM_StageManager\trust\catalog.json` (+ `.sig`)
//! - Optional non-blocking HTTPS refresh from `https://rallystudiomaker.com/trust/catalog.json` (+ `.sig`)
//!   via Win32 `WinHttp` (zero extra Rust crates, zero shell calls, graceful offline fallback)
//! - Hard-blocking revoked pack SHA-256s (`RsmError::PackRevoked`).

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::{Result, RsmError};
use crate::fixed_block;
use crate::journal::atomic_write_bytes;
use crate::pack::BuildNumber;
use crate::signing::{sign_manifest_bytes, verify_signature_bytes, SignatureStatus, MAX_SIGNATURE_BYTES};

pub const TRUST_CATALOG_SCHEMA: &str = "rsm_trust_catalog/1";
pub const TRUST_CATALOG_FILENAME: &str = "catalog.json";
pub const TRUST_CATALOG_SIG_FILENAME: &str = "catalog.json.sig";
pub const TRUST_CATALOG_URL: &str = "https://rallystudiomaker.com/trust/catalog.json";
pub const TRUST_CATALOG_SIG_URL: &str = "https://rallystudiomaker.com/trust/catalog.json.sig";
pub const MAX_TRUST_CATALOG_BYTES: usize = 1024 * 1024; // 1 MiB

#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
pub struct TrustCatalogEntry {
    pub stage_id: String,
    pub rally_id: String,
    pub version: String,
    pub sha256: String,
    pub title: String,
    pub maker: String,
    #[serde(default)]
    pub display_label: Option<String>,
    #[serde(default)]
    pub page_url: Option<String>,
}

#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
pub struct TrustCatalog {
    pub schema: String,
    pub updated_utc: String,
    #[serde(default)]
    pub approved: Vec<TrustCatalogEntry>,
    #[serde(default)]
    pub revoked_sha256: Vec<String>,
}

fn is_valid_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

impl TrustCatalog {
    /// Returns true if the given outer `.rsmstage` SHA-256 is explicitly revoked.
    pub fn is_revoked(&self, outer_sha256: &str) -> bool {
        self.revoked_sha256
            .iter()
            .any(|h| h.eq_ignore_ascii_case(outer_sha256))
    }

    /// Look up an approved stage entry by its exact outer `.rsmstage` SHA-256.
    pub fn find_approved(&self, outer_sha256: &str) -> Option<&TrustCatalogEntry> {
        self.approved
            .iter()
            .find(|e| e.sha256.eq_ignore_ascii_case(outer_sha256))
    }

    /// Map each `stage_id` across `approved` entries to `(latest_build_number, display_label, page_url)`,
    /// selecting the strictly highest `BuildNumber` per `stage_id`.
    pub fn latest_approved_builds(
        &self,
    ) -> BTreeMap<String, (String, Option<String>, Option<String>)> {
        let mut best: BTreeMap<String, (BuildNumber, &TrustCatalogEntry)> = BTreeMap::new();
        for entry in &self.approved {
            let Ok(bn) = entry.version.trim().parse::<BuildNumber>() else {
                continue;
            };
            match best.get(&entry.stage_id) {
                Some((cur_bn, _)) if bn <= *cur_bn => {}
                _ => {
                    best.insert(entry.stage_id.clone(), (bn, entry));
                }
            }
        }
        best.into_iter()
            .map(|(stage_id, (_, entry))| {
                (
                    stage_id,
                    (
                        entry.version.trim().to_string(),
                        entry.display_label.clone(),
                        entry.page_url.clone(),
                    ),
                )
            })
            .collect()
    }

    /// Evaluate an outer `.rsmstage` SHA-256 against this verified catalog, returning
    /// `Err(RsmError::PackRevoked)` if revoked, or upgrading an `Unsigned`/`CommunitySigned`
    /// status to `SignatureStatus::CatalogVerified` if approved.
    pub fn evaluate_pack(
        &self,
        outer_sha256: &str,
        current_status: SignatureStatus,
    ) -> Result<SignatureStatus> {
        if self.is_revoked(outer_sha256) {
            return Err(RsmError::PackRevoked(format!(
                "pack SHA-256 {outer_sha256} is revoked in official TrustCatalog ({})",
                self.updated_utc
            )));
        }
        if matches!(current_status, SignatureStatus::OfficialVerified { .. }) {
            return Ok(current_status);
        }
        if let Some(entry) = self.find_approved(outer_sha256) {
            return Ok(SignatureStatus::CatalogVerified {
                title: entry.title.clone(),
                maker: entry.maker.clone(),
                catalog_updated_utc: self.updated_utc.clone(),
            });
        }
        Ok(current_status)
    }
}

/// Verify raw `catalog.json` bytes against detached `catalog.json.sig` bytes using `trusted_pubkeys_hex`.
/// Only accepts signatures from an official trusted public key (`SignatureStatus::OfficialVerified`).
pub fn verify_trust_catalog_bytes(
    catalog_bytes: &[u8],
    sig_bytes: &[u8],
    trusted_pubkeys_hex: &[&str],
) -> Result<TrustCatalog> {
    if catalog_bytes.len() > MAX_TRUST_CATALOG_BYTES {
        return Err(RsmError::SizeLimitExceeded(
            TRUST_CATALOG_FILENAME.to_string(),
            catalog_bytes.len() as u64,
            MAX_TRUST_CATALOG_BYTES as u64,
        ));
    }
    if sig_bytes.len() as u64 > MAX_SIGNATURE_BYTES {
        return Err(RsmError::SignatureTampered(
            "catalog.json.sig exceeds maximum allowed size".to_string(),
        ));
    }

    let status = verify_signature_bytes(catalog_bytes, sig_bytes, trusted_pubkeys_hex)?;
    if !matches!(status, SignatureStatus::OfficialVerified { .. }) {
        return Err(RsmError::SignatureTampered(
            "catalog.json.sig is not signed by an official Rally Studio Maker public key"
                .to_string(),
        ));
    }

    let catalog: TrustCatalog = serde_json::from_slice(catalog_bytes)?;
    if catalog.schema != TRUST_CATALOG_SCHEMA {
        return Err(RsmError::InvalidManifest(format!(
            "unsupported trust catalog schema '{}' (expected '{TRUST_CATALOG_SCHEMA}')",
            catalog.schema
        )));
    }
    for e in &catalog.approved {
        if !is_valid_sha256_hex(&e.sha256) {
            return Err(RsmError::InvalidManifest(format!(
                "invalid sha256 '{}' in trust catalog entry '{}'",
                e.sha256, e.stage_id
            )));
        }
    }
    for h in &catalog.revoked_sha256 {
        if !is_valid_sha256_hex(h) {
            return Err(RsmError::InvalidManifest(format!(
                "invalid sha256 '{h}' in trust catalog revoked_sha256"
            )));
        }
    }

    Ok(catalog)
}

/// Sign a `catalog.json` file with an Ed25519 private key and write detached `<catalog_path>.sig`.
pub fn sign_trust_catalog_file(
    catalog_path: &Path,
    privkey_path: &Path,
    signer: &str,
) -> Result<PathBuf> {
    let raw_catalog = fs::read(catalog_path)?;
    if raw_catalog.len() > MAX_TRUST_CATALOG_BYTES {
        return Err(RsmError::SizeLimitExceeded(
            catalog_path.display().to_string(),
            raw_catalog.len() as u64,
            MAX_TRUST_CATALOG_BYTES as u64,
        ));
    }
    // Validate JSON schema before signing
    let parsed: TrustCatalog = serde_json::from_slice(&raw_catalog)?;
    if parsed.schema != TRUST_CATALOG_SCHEMA {
        return Err(RsmError::InvalidManifest(format!(
            "unsupported trust catalog schema '{}' (expected '{TRUST_CATALOG_SCHEMA}')",
            parsed.schema
        )));
    }
    for e in &parsed.approved {
        if !is_valid_sha256_hex(&e.sha256) {
            return Err(RsmError::InvalidManifest(format!(
                "invalid sha256 '{}' in trust catalog entry '{}'",
                e.sha256, e.stage_id
            )));
        }
    }
    for h in &parsed.revoked_sha256 {
        if !is_valid_sha256_hex(h) {
            return Err(RsmError::InvalidManifest(format!(
                "invalid sha256 '{h}' in trust catalog revoked_sha256"
            )));
        }
    }

    let priv_hex = fs::read_to_string(privkey_path)?;
    let sig_file = sign_manifest_bytes(&raw_catalog, &priv_hex, signer)?;
    let sig_bytes = serde_json::to_vec_pretty(&sig_file)?;

    let mut sig_os = catalog_path.as_os_str().to_os_string();
    sig_os.push(".sig");
    let sig_path = PathBuf::from(sig_os);
    atomic_write_bytes(&sig_path, &sig_bytes)?;
    Ok(sig_path)
}

/// Load and cryptographically verify the cached `catalog.json` + `catalog.json.sig` from `trust_dir`.
/// Returns `None` if absent, malformed, or not validly signed by `OFFICIAL_RSM_SIGNING_PUBKEY_HEX`.
pub fn load_cached_trust_catalog(trust_dir: &Path) -> Option<TrustCatalog> {
    let cat_path = trust_dir.join(TRUST_CATALOG_FILENAME);
    let sig_path = trust_dir.join(TRUST_CATALOG_SIG_FILENAME);
    let cat_bytes = fs::read(&cat_path).ok()?;
    let sig_bytes = fs::read(&sig_path).ok()?;
    verify_trust_catalog_bytes(&cat_bytes, &sig_bytes, fixed_block::trusted_pubkeys()).ok()
}

/// Attempt to fetch and verify the latest official `TrustCatalog` from `rallystudiomaker.com/trust/`
/// over HTTPS using Win32 `WinHttp` (short 3-second timeouts, strictly verified against
/// `OFFICIAL_RSM_SIGNING_PUBKEY_HEX` before caching to `trust_dir`).
/// Gracefully returns `load_cached_trust_catalog(trust_dir)` if offline or unreachable.
pub fn refresh_trust_catalog_to_dir(trust_dir: &Path) -> Option<TrustCatalog> {
    #[cfg(windows)]
    {
        if let (Some(cat_bytes), Some(sig_bytes)) = (
            winhttp_https_get(
                "rallystudiomaker.com",
                "/trust/catalog.json",
                MAX_TRUST_CATALOG_BYTES,
            ),
            winhttp_https_get(
                "rallystudiomaker.com",
                "/trust/catalog.json.sig",
                MAX_SIGNATURE_BYTES as usize,
            ),
        ) {
            if let Ok(verified) =
                verify_trust_catalog_bytes(&cat_bytes, &sig_bytes, fixed_block::trusted_pubkeys())
            {
                let _ = fs::create_dir_all(trust_dir);
                let _ = atomic_write_bytes(&trust_dir.join(TRUST_CATALOG_FILENAME), &cat_bytes);
                let _ = atomic_write_bytes(&trust_dir.join(TRUST_CATALOG_SIG_FILENAME), &sig_bytes);
                return Some(verified);
            }
        }
    }
    load_cached_trust_catalog(trust_dir)
}

/// Lightweight HTTPS GET returning response body bytes (capped at `max_bytes`),
/// using Win32 `WinHttp` with short timeouts and zero extra crates.
/// Returns `None` on network errors, non-200 status, size overflow, or non-Windows platforms.
pub fn https_get_bytes(host: &str, path: &str, max_bytes: usize) -> Option<Vec<u8>> {
    #[cfg(windows)]
    {
        winhttp_https_get(host, path, max_bytes)
    }
    #[cfg(not(windows))]
    {
        let _ = (host, path, max_bytes);
        None
    }
}

/// Zero-telemetry HTTPS streaming download to `dst` using Win32 `WinHttp`, returning
/// `(bytes_written, sha256_lowercase_hex)`. Never sends cookies, telemetry, or machine IDs.
pub fn https_download_to_file(
    host: &str,
    path: &str,
    dst: &Path,
    max_bytes: u64,
) -> Result<(u64, String)> {
    #[cfg(windows)]
    {
        winhttp_https_download_to_file(host, path, dst, max_bytes)
    }
    #[cfg(not(windows))]
    {
        let _ = (host, path, dst, max_bytes);
        Err(RsmError::Io(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "WinHttp download is only available on Windows",
        )))
    }
}

#[cfg(windows)]
fn winhttp_https_get(host: &str, path: &str, max_bytes: usize) -> Option<Vec<u8>> {
    use core::ffi::c_void;

    type Hinternet = *mut c_void;

    const WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY: u32 = 4;
    const INTERNET_DEFAULT_HTTPS_PORT: u16 = 443;
    const WINHTTP_FLAG_SECURE: u32 = 0x0080_0000;
    const WINHTTP_QUERY_STATUS_CODE: u32 = 19;
    const WINHTTP_QUERY_FLAG_NUMBER: u32 = 0x2000_0000;
    const WINHTTP_OPTION_REDIRECT_POLICY: u32 = 88;
    const WINHTTP_OPTION_REDIRECT_POLICY_NEVER: u32 = 0;

    #[link(name = "winhttp")]
    extern "system" {
        fn WinHttpOpen(
            psz_agent_w: *const u16,
            dw_access_type: u32,
            psz_proxy_w: *const u16,
            psz_proxy_bypass_w: *const u16,
            dw_flags: u32,
        ) -> Hinternet;
        fn WinHttpSetTimeouts(
            h_internet: Hinternet,
            n_resolve_timeout: i32,
            n_connect_timeout: i32,
            n_send_timeout: i32,
            n_receive_timeout: i32,
        ) -> i32;
        fn WinHttpSetOption(
            h_internet: Hinternet,
            dw_option: u32,
            lp_buffer: *mut c_void,
            dw_buffer_length: u32,
        ) -> i32;
        fn WinHttpConnect(
            h_session: Hinternet,
            pswz_server_name: *const u16,
            n_server_port: u16,
            dw_reserved: u32,
        ) -> Hinternet;
        fn WinHttpOpenRequest(
            h_connect: Hinternet,
            pwsz_verb: *const u16,
            pwsz_object_name: *const u16,
            pwsz_version: *const u16,
            pwsz_referrer: *const u16,
            ppwsz_accept_types: *const *const u16,
            dw_flags: u32,
        ) -> Hinternet;
        fn WinHttpSendRequest(
            h_request: Hinternet,
            lpsz_headers: *const u16,
            dw_headers_length: u32,
            lp_optional: *mut c_void,
            dw_optional_length: u32,
            dw_total_length: u32,
            dw_context: usize,
        ) -> i32;
        fn WinHttpReceiveResponse(h_request: Hinternet, lp_reserved: *mut c_void) -> i32;
        fn WinHttpQueryHeaders(
            h_request: Hinternet,
            dw_info_level: u32,
            pwsz_name: *const u16,
            lp_buffer: *mut c_void,
            lpdw_buffer_length: *mut u32,
            lpdw_index: *mut u32,
        ) -> i32;
        fn WinHttpQueryDataAvailable(
            h_request: Hinternet,
            lpdw_number_of_bytes_available: *mut u32,
        ) -> i32;
        fn WinHttpReadData(
            h_request: Hinternet,
            lp_buffer: *mut c_void,
            dw_number_of_bytes_to_read: u32,
            lpdw_number_of_bytes_read: *mut u32,
        ) -> i32;
        fn WinHttpCloseHandle(h_internet: Hinternet) -> i32;
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    struct HandleGuard(Hinternet);
    impl Drop for HandleGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    WinHttpCloseHandle(self.0);
                }
            }
        }
    }

    let agent = wide("RSM-StageManager/0.1");
    let session = HandleGuard(unsafe {
        WinHttpOpen(
            agent.as_ptr(),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            std::ptr::null(),
            std::ptr::null(),
            0,
        )
    });
    if session.0.is_null() {
        return None;
    }
    unsafe {
        WinHttpSetTimeouts(session.0, 2500, 3000, 3000, 3500);
    }

    let host_w = wide(host);
    let conn = HandleGuard(unsafe {
        WinHttpConnect(session.0, host_w.as_ptr(), INTERNET_DEFAULT_HTTPS_PORT, 0)
    });
    if conn.0.is_null() {
        return None;
    }

    let verb = wide("GET");
    let path_w = wide(path);
    let req = HandleGuard(unsafe {
        WinHttpOpenRequest(
            conn.0,
            verb.as_ptr(),
            path_w.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        )
    });
    if req.0.is_null() {
        return None;
    }

    // Never silently follow HTTP/HTTPS redirects (prevents cross-host allowlist bypass).
    let mut redirect_policy: u32 = WINHTTP_OPTION_REDIRECT_POLICY_NEVER;
    if unsafe {
        WinHttpSetOption(
            req.0,
            WINHTTP_OPTION_REDIRECT_POLICY,
            (&mut redirect_policy as *mut u32).cast::<c_void>(),
            std::mem::size_of::<u32>() as u32,
        )
    } == 0
    {
        return None;
    }

    if unsafe { WinHttpSendRequest(req.0, std::ptr::null(), 0, std::ptr::null_mut(), 0, 0, 0) } == 0
    {
        return None;
    }
    if unsafe { WinHttpReceiveResponse(req.0, std::ptr::null_mut()) } == 0 {
        return None;
    }

    let mut status_code: u32 = 0;
    let mut status_size: u32 = std::mem::size_of::<u32>() as u32;
    if unsafe {
        WinHttpQueryHeaders(
            req.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            std::ptr::null(),
            (&mut status_code as *mut u32).cast::<c_void>(),
            &mut status_size,
            std::ptr::null_mut(),
        )
    } == 0
        || status_code != 200
    {
        return None;
    }

    let mut out = Vec::new();
    loop {
        let mut avail: u32 = 0;
        if unsafe { WinHttpQueryDataAvailable(req.0, &mut avail) } == 0 {
            return None;
        }
        if avail == 0 {
            break;
        }
        let to_read = (avail as usize).min(16 * 1024);
        if out.len().saturating_add(to_read) > max_bytes {
            return None;
        }
        let mut chunk = vec![0u8; to_read];
        let mut read_now: u32 = 0;
        if unsafe {
            WinHttpReadData(
                req.0,
                chunk.as_mut_ptr().cast::<c_void>(),
                to_read as u32,
                &mut read_now,
            )
        } == 0
        {
            return None;
        }
        if read_now == 0 {
            break;
        }
        out.extend_from_slice(&chunk[..read_now as usize]);
    }

    Some(out)
}

#[cfg(windows)]
fn winhttp_https_download_to_file(
    host: &str,
    path: &str,
    dst: &Path,
    max_bytes: u64,
) -> Result<(u64, String)> {
    use core::ffi::c_void;

    type Hinternet = *mut c_void;

    const WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY: u32 = 4;
    const INTERNET_DEFAULT_HTTPS_PORT: u16 = 443;
    const WINHTTP_FLAG_SECURE: u32 = 0x0080_0000;
    const WINHTTP_QUERY_STATUS_CODE: u32 = 19;
    const WINHTTP_QUERY_FLAG_NUMBER: u32 = 0x2000_0000;
    const WINHTTP_OPTION_REDIRECT_POLICY: u32 = 88;
    const WINHTTP_OPTION_REDIRECT_POLICY_NEVER: u32 = 0;

    #[link(name = "winhttp")]
    extern "system" {
        fn WinHttpOpen(
            psz_agent_w: *const u16,
            dw_access_type: u32,
            psz_proxy_w: *const u16,
            psz_proxy_bypass_w: *const u16,
            dw_flags: u32,
        ) -> Hinternet;
        fn WinHttpSetTimeouts(
            h_internet: Hinternet,
            n_resolve_timeout: i32,
            n_connect_timeout: i32,
            n_send_timeout: i32,
            n_receive_timeout: i32,
        ) -> i32;
        fn WinHttpSetOption(
            h_internet: Hinternet,
            dw_option: u32,
            lp_buffer: *mut c_void,
            dw_buffer_length: u32,
        ) -> i32;
        fn WinHttpConnect(
            h_session: Hinternet,
            pswz_server_name: *const u16,
            n_server_port: u16,
            dw_reserved: u32,
        ) -> Hinternet;
        fn WinHttpOpenRequest(
            h_connect: Hinternet,
            pwsz_verb: *const u16,
            pwsz_object_name: *const u16,
            pwsz_version: *const u16,
            pwsz_referrer: *const u16,
            ppwsz_accept_types: *const *const u16,
            dw_flags: u32,
        ) -> Hinternet;
        fn WinHttpSendRequest(
            h_request: Hinternet,
            lpsz_headers: *const u16,
            dw_headers_length: u32,
            lp_optional: *mut c_void,
            dw_optional_length: u32,
            dw_total_length: u32,
            dw_context: usize,
        ) -> i32;
        fn WinHttpReceiveResponse(h_request: Hinternet, lp_reserved: *mut c_void) -> i32;
        fn WinHttpQueryHeaders(
            h_request: Hinternet,
            dw_info_level: u32,
            pwsz_name: *const u16,
            lp_buffer: *mut c_void,
            lpdw_buffer_length: *mut u32,
            lpdw_index: *mut u32,
        ) -> i32;
        fn WinHttpQueryDataAvailable(
            h_request: Hinternet,
            lpdw_number_of_bytes_available: *mut u32,
        ) -> i32;
        fn WinHttpReadData(
            h_request: Hinternet,
            lp_buffer: *mut c_void,
            dw_number_of_bytes_to_read: u32,
            lpdw_number_of_bytes_read: *mut u32,
        ) -> i32;
        fn WinHttpCloseHandle(h_internet: Hinternet) -> i32;
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    struct HandleGuard(Hinternet);
    impl Drop for HandleGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    WinHttpCloseHandle(self.0);
                }
            }
        }
    }

    let io_err = |msg: &str| RsmError::Io(std::io::Error::new(std::io::ErrorKind::Other, msg));

    let agent = wide("RSM-StageManager/0.1");
    let session = HandleGuard(unsafe {
        WinHttpOpen(
            agent.as_ptr(),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            std::ptr::null(),
            std::ptr::null(),
            0,
        )
    });
    if session.0.is_null() {
        return Err(io_err("WinHttpOpen failed"));
    }
    unsafe {
        WinHttpSetTimeouts(session.0, 5000, 10_000, 10_000, 30_000);
    }

    let host_w = wide(host);
    let conn = HandleGuard(unsafe {
        WinHttpConnect(session.0, host_w.as_ptr(), INTERNET_DEFAULT_HTTPS_PORT, 0)
    });
    if conn.0.is_null() {
        return Err(io_err("WinHttpConnect failed"));
    }

    let verb = wide("GET");
    let path_w = wide(path);
    let req = HandleGuard(unsafe {
        WinHttpOpenRequest(
            conn.0,
            verb.as_ptr(),
            path_w.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        )
    });
    if req.0.is_null() {
        return Err(io_err("WinHttpOpenRequest failed"));
    }

    // Never silently follow HTTP/HTTPS redirects (prevents cross-host allowlist bypass).
    let mut redirect_policy: u32 = WINHTTP_OPTION_REDIRECT_POLICY_NEVER;
    if unsafe {
        WinHttpSetOption(
            req.0,
            WINHTTP_OPTION_REDIRECT_POLICY,
            (&mut redirect_policy as *mut u32).cast::<c_void>(),
            std::mem::size_of::<u32>() as u32,
        )
    } == 0
    {
        return Err(io_err("WinHttpSetOption(REDIRECT_POLICY_NEVER) failed"));
    }

    if unsafe { WinHttpSendRequest(req.0, std::ptr::null(), 0, std::ptr::null_mut(), 0, 0, 0) } == 0
    {
        return Err(io_err("WinHttpSendRequest failed"));
    }
    if unsafe { WinHttpReceiveResponse(req.0, std::ptr::null_mut()) } == 0 {
        return Err(io_err("WinHttpReceiveResponse failed"));
    }

    let mut status_code: u32 = 0;
    let mut status_size: u32 = std::mem::size_of::<u32>() as u32;
    if unsafe {
        WinHttpQueryHeaders(
            req.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            std::ptr::null(),
            (&mut status_code as *mut u32).cast::<c_void>(),
            &mut status_size,
            std::ptr::null_mut(),
        )
    } == 0
        || status_code != 200
    {
        return Err(RsmError::Io(std::io::Error::new(
            std::io::ErrorKind::Other,
            format!("HTTPS download returned HTTP status {status_code}"),
        )));
    }

    if let Some(parent) = dst.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    let mut file = fs::File::create(dst)?;
    let mut hasher = Sha256::new();
    let mut total: u64 = 0;
    let mut buf = vec![0u8; 64 * 1024];

    loop {
        let mut avail: u32 = 0;
        if unsafe { WinHttpQueryDataAvailable(req.0, &mut avail) } == 0 {
            drop(file);
            let _ = fs::remove_file(dst);
            return Err(io_err("WinHttpQueryDataAvailable failed"));
        }
        if avail == 0 {
            break;
        }
        let to_read = (avail as usize).min(buf.len());
        if total.saturating_add(to_read as u64) > max_bytes {
            drop(file);
            let _ = fs::remove_file(dst);
            return Err(RsmError::SizeLimitExceeded(
                path.to_string(),
                total.saturating_add(to_read as u64),
                max_bytes,
            ));
        }
        let mut read_now: u32 = 0;
        if unsafe {
            WinHttpReadData(
                req.0,
                buf.as_mut_ptr().cast::<c_void>(),
                to_read as u32,
                &mut read_now,
            )
        } == 0
        {
            drop(file);
            let _ = fs::remove_file(dst);
            return Err(io_err("WinHttpReadData failed"));
        }
        if read_now == 0 {
            break;
        }
        let slice = &buf[..read_now as usize];
        if let Err(e) = file.write_all(slice) {
            drop(file);
            let _ = fs::remove_file(dst);
            return Err(e.into());
        }
        hasher.update(slice);
        total += read_now as u64;
    }

    file.sync_all()?;
    Ok((total, hex::encode(hasher.finalize())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn latest_approved_builds_selects_strictly_highest_build_number() {
        let sha = "a".repeat(64);
        let catalog = TrustCatalog {
            schema: TRUST_CATALOG_SCHEMA.to_string(),
            updated_utc: "2026-12-04T00:00:00Z".to_string(),
            approved: vec![
                TrustCatalogEntry {
                    stage_id: "es5bozouls".to_string(),
                    rally_id: "rivesdolt".to_string(),
                    version: "b18-20261201-2015".to_string(),
                    sha256: sha.clone(),
                    title: "ES5 Bozouls".to_string(),
                    maker: "ElCortoMaltess".to_string(),
                    display_label: Some("v1.0".to_string()),
                    page_url: Some("https://rallystudiomaker.com/stages/#es5-old".to_string()),
                },
                TrustCatalogEntry {
                    stage_id: "es5bozouls".to_string(),
                    rally_id: "rivesdolt".to_string(),
                    version: "b20-20261204-0900".to_string(),
                    sha256: sha.clone(),
                    title: "ES5 Bozouls".to_string(),
                    maker: "ElCortoMaltess".to_string(),
                    display_label: Some("v1.2".to_string()),
                    page_url: Some("https://rallystudiomaker.com/stages/#es5bozouls".to_string()),
                },
                TrustCatalogEntry {
                    stage_id: "es5bozouls".to_string(),
                    rally_id: "rivesdolt".to_string(),
                    version: "b19-20261203-0441".to_string(),
                    sha256: sha.clone(),
                    title: "ES5 Bozouls".to_string(),
                    maker: "ElCortoMaltess".to_string(),
                    display_label: Some("v1.1".to_string()),
                    page_url: None,
                },
                TrustCatalogEntry {
                    stage_id: "shakedown".to_string(),
                    rally_id: "causses".to_string(),
                    version: "b25-20261203-0550".to_string(),
                    sha256: sha.clone(),
                    title: "Shakedown Villeneuve".to_string(),
                    maker: "ElCortoMaltess".to_string(),
                    display_label: None,
                    page_url: None,
                },
                TrustCatalogEntry {
                    stage_id: "invalid_ver".to_string(),
                    rally_id: "other".to_string(),
                    version: "not-a-build-number".to_string(),
                    sha256: sha,
                    title: "Invalid".to_string(),
                    maker: "Maker".to_string(),
                    display_label: None,
                    page_url: None,
                },
            ],
            revoked_sha256: vec![],
        };

        let latest = catalog.latest_approved_builds();
        assert_eq!(latest.len(), 2);
        assert_eq!(
            latest.get("es5bozouls"),
            Some(&(
                "b20-20261204-0900".to_string(),
                Some("v1.2".to_string()),
                Some("https://rallystudiomaker.com/stages/#es5bozouls".to_string()),
            ))
        );
        assert_eq!(
            latest.get("shakedown"),
            Some(&("b25-20261203-0550".to_string(), None, None))
        );
        assert!(!latest.contains_key("invalid_ver"));
    }

    #[test]
    fn trust_catalog_entry_deserializes_backwards_compatibly_without_optional_fields() {
        let legacy_json = format!(
            r#"{{
                "schema": "{TRUST_CATALOG_SCHEMA}",
                "updated_utc": "2026-12-03T00:00:00Z",
                "approved": [
                    {{
                        "stage_id": "es5",
                        "rally_id": "aveyron",
                        "version": "b19-20261203-0441",
                        "sha256": "{}",
                        "title": "ES5",
                        "maker": "ElCortoMaltess"
                    }}
                ],
                "revoked_sha256": []
            }}"#,
            "a".repeat(64)
        );
        let parsed: TrustCatalog = serde_json::from_str(&legacy_json).unwrap();
        assert_eq!(parsed.approved.len(), 1);
        assert_eq!(parsed.approved[0].display_label, None);
        assert_eq!(parsed.approved[0].page_url, None);
    }

    #[cfg(windows)]
    #[test]
    fn winhttp_redirect_policy_never_option_is_accepted_on_request_handle() {
        use core::ffi::c_void;
        type Hinternet = *mut c_void;
        const WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY: u32 = 4;
        const INTERNET_DEFAULT_HTTPS_PORT: u16 = 443;
        const WINHTTP_FLAG_SECURE: u32 = 0x0080_0000;
        const WINHTTP_OPTION_REDIRECT_POLICY: u32 = 88;
        const WINHTTP_OPTION_REDIRECT_POLICY_NEVER: u32 = 0;

        #[link(name = "winhttp")]
        extern "system" {
            fn WinHttpOpen(
                psz_agent_w: *const u16,
                dw_access_type: u32,
                psz_proxy_w: *const u16,
                psz_proxy_bypass_w: *const u16,
                dw_flags: u32,
            ) -> Hinternet;
            fn WinHttpConnect(
                h_session: Hinternet,
                pswz_server_name: *const u16,
                n_server_port: u16,
                dw_reserved: u32,
            ) -> Hinternet;
            fn WinHttpOpenRequest(
                h_connect: Hinternet,
                pwsz_verb: *const u16,
                pwsz_object_name: *const u16,
                pwsz_version: *const u16,
                pwsz_referrer: *const u16,
                ppwsz_accept_types: *const *const u16,
                dw_flags: u32,
            ) -> Hinternet;
            fn WinHttpSetOption(
                h_internet: Hinternet,
                dw_option: u32,
                lp_buffer: *mut c_void,
                dw_buffer_length: u32,
            ) -> i32;
            fn WinHttpCloseHandle(h_internet: Hinternet) -> i32;
        }

        let wide = |s: &str| s.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
        let agent = wide("RSM-StageManager-Test/0.1");
        let host = wide("rallystudiomaker.com");
        let verb = wide("GET");
        let path = wide("/updates/manager-latest.json");

        unsafe {
            let session = WinHttpOpen(
                agent.as_ptr(),
                WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                std::ptr::null(),
                std::ptr::null(),
                0,
            );
            assert!(!session.is_null());
            let conn = WinHttpConnect(session, host.as_ptr(), INTERNET_DEFAULT_HTTPS_PORT, 0);
            assert!(!conn.is_null());
            let req = WinHttpOpenRequest(
                conn,
                verb.as_ptr(),
                path.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                WINHTTP_FLAG_SECURE,
            );
            assert!(!req.is_null());

            let mut policy: u32 = WINHTTP_OPTION_REDIRECT_POLICY_NEVER;
            let ok = WinHttpSetOption(
                req,
                WINHTTP_OPTION_REDIRECT_POLICY,
                (&mut policy as *mut u32).cast::<c_void>(),
                std::mem::size_of::<u32>() as u32,
            );
            assert_ne!(ok, 0, "WinHttpSetOption(REDIRECT_POLICY_NEVER) must succeed");

            WinHttpCloseHandle(req);
            WinHttpCloseHandle(conn);
            WinHttpCloseHandle(session);
        }
    }
}

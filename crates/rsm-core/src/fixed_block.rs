use sha2::{Digest, Sha256};

use crate::error::{Result, RsmError};

/// Fixed creator attribution line (immutable).
pub const CREATOR_LINE: &str = "Created with Rally Studio Maker";

/// Fixed Ko-fi URL (immutable).
pub const KOFI_URL: &str = "https://ko-fi.com/cortomaltess";

/// Fixed Ko-fi call-to-action copy (immutable).
pub const KOFI_CTA: &str = "Buy me a coffee \u{2022} Help me make more stages";

/// Compile-time embedded Ko-fi QR PNG asset (single static instance in `.rdata` shared by UI & self-check).
pub static KOFI_QR_PNG_STATIC: &[u8] = include_bytes!("../../../assets/kofi_qr.png");

/// Alias for callers referencing `KOFI_QR_PNG`.
pub const KOFI_QR_PNG: &[u8] = include_bytes!("../../../assets/kofi_qr.png");

/// Single canonical static accessor used by both UI rendering and startup self-check so there is
/// only one authoritative copy of the QR PNG in the compiled binary.
#[inline(never)]
pub fn kofi_qr_png_bytes() -> &'static [u8] {
    std::hint::black_box(KOFI_QR_PNG_STATIC)
}

#[inline(never)]
pub fn creator_line_str() -> &'static str {
    static S: &str = CREATOR_LINE;
    std::hint::black_box(S)
}

#[inline(never)]
pub fn kofi_url_str() -> &'static str {
    static S: &str = KOFI_URL;
    std::hint::black_box(S)
}

#[inline(never)]
pub fn kofi_cta_str() -> &'static str {
    static S: &str = KOFI_CTA;
    std::hint::black_box(S)
}

/// Official Rally Studio Maker Ed25519 signing public key (32 bytes, lowercase hex).
/// Private key is stored offline outside all repositories (`~/.rsm-keys/rsm_official_ed25519.key`).
pub const OFFICIAL_RSM_SIGNING_PUBKEY_HEX: &str =
    "f3dc1efd3196f06a073070017a7e9314b06719218636acb0119a6d1468495b59";

#[inline(never)]
pub fn trusted_pubkeys() -> &'static [&'static str] {
    static KEYS: &[&str] = &[OFFICIAL_RSM_SIGNING_PUBKEY_HEX];
    std::hint::black_box(KEYS)
}

/// Compute canonical SHA-256 digest of the trusted Ed25519 public key list.
pub fn compute_trusted_keys_sha256(keys: &[&str]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"rsm-trusted-keys-v1\n");
    for k in keys {
        hasher.update(k.as_bytes());
        hasher.update(b"\n");
    }
    hex::encode(hasher.finalize())
}

/// Compute the canonical SHA-256 digest of the attribution block fields + QR bytes.
pub fn compute_fixed_block_sha256(
    creator_line: &str,
    kofi_url: &str,
    kofi_cta: &str,
    qr_png: &[u8],
) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"rsm-fixed-block-v1\n");
    hasher.update(creator_line.as_bytes());
    hasher.update(b"\n");
    hasher.update(kofi_url.as_bytes());
    hasher.update(b"\n");
    hasher.update(kofi_cta.as_bytes());
    hasher.update(b"\n");
    hasher.update(qr_png);
    hex::encode(hasher.finalize())
}

/// Lightweight startup sanity check.
///
/// Historically this enforced a hardcoded hash lock on the Ko-fi QR asset and attribution strings;
/// that lock is intentionally disabled in the open-source MIT release so contributors and forks can
/// freely customize assets, attribution, and trusted signing keys.
///
/// Only validates that every configured entry in `trusted_pubkeys()` is a well-formed 32-byte hex
/// Ed25519 public key.
pub fn verify_fixed_block() -> Result<()> {
    for &key_hex in trusted_pubkeys() {
        let decoded = hex::decode(key_hex).map_err(|_| RsmError::FixedBlockTampered {
            expected: "64-char hex Ed25519 public key".to_string(),
            actual: key_hex.to_string(),
        })?;
        if decoded.len() != 32 {
            return Err(RsmError::FixedBlockTampered {
                expected: "32-byte Ed25519 public key".to_string(),
                actual: format!("{} bytes", decoded.len()),
            });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixed_block_self_check_passes() {
        verify_fixed_block().expect("compile-time sanity check must pass");
        assert!(!KOFI_QR_PNG.is_empty());
        assert_eq!(&KOFI_QR_PNG[..8], b"\x89PNG\r\n\x1a\n");
    }

    #[test]
    fn fixed_block_digest_is_deterministic() {
        let a = compute_fixed_block_sha256(CREATOR_LINE, KOFI_URL, KOFI_CTA, KOFI_QR_PNG);
        let b = compute_fixed_block_sha256(CREATOR_LINE, KOFI_URL, KOFI_CTA, KOFI_QR_PNG);
        assert_eq!(a, b);
        assert_eq!(a.len(), 64);

        let k = compute_trusted_keys_sha256(trusted_pubkeys());
        assert_eq!(k.len(), 64);
    }
}

//! Layer 2 Ed25519 cryptographic signing and verification for `.rsmstage` archives (`signature.sig`).

use std::fs::{self, File};
use std::io::{BufReader, Read, Write};
use std::path::{Path, PathBuf};

use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use rand_core::OsRng;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::approval::StageChannel;
use crate::error::{Result, RsmError};
use crate::pack::{
    validate_rsmstage_with_options, ValidateOptions, MANIFEST_ENTRY_NAME, MAX_MANIFEST_BYTES,
};

pub const SIGNATURE_ENTRY_NAME: &str = "signature.sig";
pub const MAX_SIGNATURE_BYTES: u64 = 4 * 1024; // 4 KiB
pub const SIGNATURE_FORMAT_VERSION: u32 = 1;

/// JSON structure stored inside `signature.sig` at the root of signed `.rsmstage` archives.
/// Signs the exact raw `manifest.json` bytes (which transitively lock every payload file's SHA-256).
#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
pub struct SignatureFile {
    pub format_version: u32,
    pub algorithm: String,
    pub signer: String,
    /// 64-character lowercase hex Ed25519 public key (32 bytes).
    pub public_key: String,
    /// 128-character lowercase hex Ed25519 signature over raw `manifest.json` bytes (64 bytes).
    pub signature: String,
}

/// Cryptographic trust state returned by `.rsmstage` validation.
#[derive(Debug, Clone, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SignatureStatus {
    /// Valid Ed25519 signature from an official RSM / trusted creator public key.
    OfficialVerified {
        signer: String,
        key_fingerprint: String,
    },
    /// Outer `.rsmstage` SHA-256 matched an approved entry in the Ed25519-verified official TrustCatalog.
    CatalogVerified {
        title: String,
        maker: String,
        catalog_updated_utc: String,
    },
    /// Valid Ed25519 signature from an unrecognized external key (NOT trusted by Rally Studio Maker).
    CommunitySigned {
        signer: String,
        key_fingerprint: String,
    },
    /// No `signature.sig` present and not matched in official TrustCatalog.
    #[default]
    Unsigned,
}

impl SignatureStatus {
    pub fn is_verified(&self) -> bool {
        matches!(
            self,
            Self::OfficialVerified { .. } | Self::CatalogVerified { .. }
        )
    }

    pub fn short_badge(&self) -> &'static str {
        match self {
            Self::OfficialVerified { .. } => "VERIFIED \u{00b7} OFFICIAL",
            Self::CatalogVerified { .. } => "VERIFIED \u{00b7} CATALOG",
            Self::CommunitySigned { .. } => "UNVERIFIED \u{00b7} UNTRUSTED KEY",
            Self::Unsigned => "UNVERIFIED \u{00b7} EXTERNAL SOURCE",
        }
    }
}

/// Short 12-character SHA-256 fingerprint of a 32-byte Ed25519 public key.
pub fn key_fingerprint(pubkey_bytes: &[u8; 32]) -> String {
    let digest = Sha256::digest(pubkey_bytes);
    hex::encode(&digest[..6])
}

/// Generate a fresh Ed25519 signing keypair and write `<out_dir>/rsm_signing.key` (32-byte seed hex)
/// and `<out_dir>/rsm_signing.pub` (32-byte public key hex).
pub fn generate_keypair_to_dir(out_dir: &Path) -> Result<(PathBuf, PathBuf, String)> {
    fs::create_dir_all(out_dir)?;
    let signing_key = SigningKey::generate(&mut OsRng);
    let verifying_key = signing_key.verifying_key();

    let priv_hex = hex::encode(signing_key.to_bytes());
    let pub_hex = hex::encode(verifying_key.to_bytes());

    let priv_path = out_dir.join("rsm_signing.key");
    let pub_path = out_dir.join("rsm_signing.pub");
    fs::write(&priv_path, format!("{priv_hex}\n"))?;
    fs::write(&pub_path, format!("{pub_hex}\n"))?;

    Ok((priv_path, pub_path, pub_hex))
}

/// Sign raw `manifest.json` bytes with a 64-hex-char Ed25519 private key seed.
pub fn sign_manifest_bytes(
    manifest_bytes: &[u8],
    privkey_hex: &str,
    signer: &str,
) -> Result<SignatureFile> {
    let trimmed = privkey_hex.trim();
    let raw = hex::decode(trimmed).map_err(|e| {
        RsmError::InvalidManifest(format!("invalid Ed25519 private key hex: {e}"))
    })?;
    let seed: [u8; 32] = raw.try_into().map_err(|_| {
        RsmError::InvalidManifest(
            "Ed25519 private key must be exactly 32 bytes (64 hex chars)".to_string(),
        )
    })?;
    let signing_key = SigningKey::from_bytes(&seed);
    let verifying_key = signing_key.verifying_key();
    let sig = signing_key.sign(manifest_bytes);

    Ok(SignatureFile {
        format_version: SIGNATURE_FORMAT_VERSION,
        algorithm: "ed25519".to_string(),
        signer: signer.trim().to_string(),
        public_key: hex::encode(verifying_key.to_bytes()),
        signature: hex::encode(sig.to_bytes()),
    })
}

/// Verify raw `signature.sig` bytes against exact raw `manifest.json` bytes and trusted official public keys.
/// ANY malformed JSON, bad key/signature encoding, or cryptographic mismatch returns `Err(RsmError::SignatureTampered)`.
pub fn verify_signature_bytes(
    manifest_bytes: &[u8],
    sig_bytes: &[u8],
    trusted_pubkeys_hex: &[&str],
) -> Result<SignatureStatus> {
    let parsed: SignatureFile = serde_json::from_slice(sig_bytes).map_err(|e| {
        RsmError::SignatureTampered(format!("malformed signature.sig JSON: {e}"))
    })?;

    if parsed.format_version != SIGNATURE_FORMAT_VERSION {
        return Err(RsmError::SignatureTampered(format!(
            "unsupported signature format_version {}",
            parsed.format_version
        )));
    }
    if !parsed.algorithm.eq_ignore_ascii_case("ed25519") {
        return Err(RsmError::SignatureTampered(format!(
            "unsupported signature algorithm '{}'",
            parsed.algorithm
        )));
    }
    if parsed.signer.trim().is_empty() || parsed.signer.len() > 128 {
        return Err(RsmError::SignatureTampered(
            "invalid or empty signer field in signature.sig".to_string(),
        ));
    }

    let pub_raw = hex::decode(parsed.public_key.trim()).map_err(|e| {
        RsmError::SignatureTampered(format!("invalid public_key hex in signature.sig: {e}"))
    })?;
    let pub_arr: [u8; 32] = pub_raw.try_into().map_err(|_| {
        RsmError::SignatureTampered("public_key in signature.sig must be 32 bytes".to_string())
    })?;
    let verifying_key = VerifyingKey::from_bytes(&pub_arr).map_err(|e| {
        RsmError::SignatureTampered(format!("invalid Ed25519 public key: {e}"))
    })?;

    let sig_raw = hex::decode(parsed.signature.trim()).map_err(|e| {
        RsmError::SignatureTampered(format!("invalid signature hex in signature.sig: {e}"))
    })?;
    let sig_arr: [u8; 64] = sig_raw.try_into().map_err(|_| {
        RsmError::SignatureTampered("signature in signature.sig must be 64 bytes".to_string())
    })?;
    let signature = Signature::from_bytes(&sig_arr);

    verifying_key
        .verify(manifest_bytes, &signature)
        .map_err(|_| {
            RsmError::SignatureTampered(
                "Ed25519 cryptographic signature verification failed against manifest.json"
                    .to_string(),
            )
        })?;

    let fp = key_fingerprint(&pub_arr);
    let pub_lower = parsed.public_key.trim().to_ascii_lowercase();
    let is_official = trusted_pubkeys_hex
        .iter()
        .any(|&k| k.eq_ignore_ascii_case(&pub_lower));

    if is_official {
        Ok(SignatureStatus::OfficialVerified {
            signer: parsed.signer,
            key_fingerprint: fp,
        })
    } else {
        Ok(SignatureStatus::CommunitySigned {
            signer: parsed.signer,
            key_fingerprint: fp,
        })
    }
}

/// Sign an existing `.rsmstage` ZIP64 STORE archive in-place (atomically via temp file) by embedding
/// `signature.sig` at archive root over the exact raw `manifest.json` bytes without modifying `manifest.json`
/// or `build_id`.
///
/// HARD-REFUSES to sign any archive that is on the `draft` channel, fails Layer 1 `.utoc` sandbox,
/// or lacks a valid embedded `meta/menu_art_approval.json` + SHA-256-verified `meta/contact_sheet_menu_art.jpg`.
pub fn sign_rsmstage(
    archive_path: &Path,
    privkey_path: &Path,
    signer: &str,
) -> Result<SignatureFile> {
    let validated = validate_rsmstage_with_options(
        archive_path,
        ValidateOptions {
            dev_smoke: false,
            strict_approval: true,
        },
    )?;
    if validated.channel != StageChannel::Release {
        return Err(RsmError::MenuArtApprovalFailed(
            "refusing to sign a DRAFT build (channel=\"draft\"); repack with --release and approved menu art first"
                .to_string(),
        ));
    }
    if validated.menu_art_approval.is_none() || !validated.has_contact_sheet {
        return Err(RsmError::MenuArtApprovalFailed(
            "refusing to sign an archive without valid embedded meta/menu_art_approval.json and SHA-256-verified meta/contact_sheet_menu_art.jpg"
                .to_string(),
        ));
    }

    let priv_hex = fs::read_to_string(privkey_path)?;

    // Read exact raw manifest.json bytes and copy all non-signature entries into a staging archive
    let parent = archive_path.parent().unwrap_or_else(|| Path::new("."));
    let stem = archive_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("stage.rsmstage");
    let tmp_path = parent.join(format!("{stem}.rsm_sign_tmp"));

    let sig_file: SignatureFile;
    {
        let src_file = File::open(archive_path)?;
        let mut archive = ZipArchive::new(src_file)?;

        let manifest_bytes: Vec<u8> = {
            let mut m_entry = archive.by_name(MANIFEST_ENTRY_NAME)?;
            if m_entry.size() > MAX_MANIFEST_BYTES {
                return Err(RsmError::SizeLimitExceeded(
                    MANIFEST_ENTRY_NAME.to_string(),
                    m_entry.size(),
                    MAX_MANIFEST_BYTES,
                ));
            }
            let mut buf = Vec::new();
            m_entry.read_to_end(&mut buf)?;
            buf
        };

        sig_file = sign_manifest_bytes(&manifest_bytes, &priv_hex, signer)?;
        let sig_bytes = serde_json::to_vec_pretty(&sig_file)?;

        let out_file = File::create(&tmp_path)?;
        let mut writer = ZipWriter::new(out_file);
        let store_opts = SimpleFileOptions::default()
            .compression_method(CompressionMethod::Stored)
            .large_file(true);

        // Write manifest.json + signature.sig first, then copy all other payload entries verbatim
        writer.start_file(MANIFEST_ENTRY_NAME, store_opts)?;
        writer.write_all(&manifest_bytes)?;

        writer.start_file(SIGNATURE_ENTRY_NAME, store_opts)?;
        writer.write_all(&sig_bytes)?;

        let mut copy_buf = [0u8; 64 * 1024];
        for i in 0..archive.len() {
            let entry = archive.by_index(i)?;
            let name = entry.name().to_string();
            if entry.is_dir() || name == MANIFEST_ENTRY_NAME || name == SIGNATURE_ENTRY_NAME {
                continue;
            }
            writer.start_file(&name, store_opts)?;
            let mut reader = BufReader::new(entry);
            loop {
                let n = reader.read(&mut copy_buf)?;
                if n == 0 {
                    break;
                }
                writer.write_all(&copy_buf[..n])?;
            }
        }
        writer.finish()?;
    }

    // Atomic swap into archive_path
    if archive_path.exists() {
        let _ = fs::remove_file(archive_path);
    }
    fs::rename(&tmp_path, archive_path)?;
    Ok(sig_file)
}

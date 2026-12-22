use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use rsm_core::approval::StageChannel;
use rsm_core::fixed_block::verify_fixed_block;
use rsm_core::journal::atomic_write_bytes;
use rsm_core::pack::{
    pack_stage_with_options, read_terrain_accuracy_from_json_file, validate_rsmstage_with_options,
    BuildNumber, PackOptions, PackSpec, ValidateOptions,
};
use rsm_core::signing::{
    generate_keypair_to_dir, sign_manifest_bytes, sign_rsmstage, SignatureStatus,
};
use rsm_core::trust_catalog::sign_trust_catalog_file;

#[derive(Parser)]
#[command(
    name = "rsm-packer",
    version,
    about = "Rally Studio Maker stage packer and validator (.rsmstage)"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Build a validated .rsmstage (ZIP64 STORE) archive with SHA-256 manifest and canonical build_id.
    Pack {
        #[arg(short, long)]
        output: PathBuf,
        #[arg(long)]
        stage_id: String,
        #[arg(long)]
        rally_id: String,
        #[arg(long)]
        stage_name: String,
        #[arg(long)]
        rally_name: String,
        #[arg(long)]
        build_number: BuildNumber,
        #[arg(long)]
        display_label: Option<String>,
        #[arg(long)]
        rsm_version: String,
        #[arg(long)]
        game_build_id: String,
        #[arg(long)]
        maker_name: String,
        #[arg(long)]
        maker_url: Option<String>,
        /// Optional menu_card.json file to embed at archive root.
        #[arg(long)]
        menu_card: Option<PathBuf>,
        /// Optional stage_info.json carrying `terrain_accuracy` metadata to forward into manifest.json.
        #[arg(long)]
        stage_info: Option<PathBuf>,
        /// Stage payload files (.pak/.utoc/.ucas) placed under stage/<filename>.
        #[arg(long = "pak")]
        paks: Vec<PathBuf>,
        /// Media images (.png/.jpg/.jpeg/.webp, max 3) placed under media/<filename>.
        #[arg(long = "media")]
        media: Vec<PathBuf>,
        /// Explicit mapping `<archive_rel_path>=<disk_path>` (repeatable).
        #[arg(long = "file")]
        files: Vec<String>,
        /// Pack as a local dev-test DRAFT build (allowed without menu_art_approval.json; stamps channel="draft").
        #[arg(long, conflicts_with = "release")]
        draft: bool,
        /// Pack as an approved RELEASE build (default; enforces Menu Art Contact Sheet Approval Gate).
        #[arg(long, conflicts_with = "draft")]
        release: bool,
        /// Path to `menu_art_approval.json` (`rsm_menu_art_approval/1`); auto-discovered in `--ui-art-dir` if omitted.
        #[arg(long)]
        approval: Option<PathBuf>,
        /// Path to `contact_sheet_menu_art.jpg`; auto-discovered in `--ui-art-dir` or next to `--approval` if omitted.
        #[arg(long)]
        contact_sheet: Option<PathBuf>,
        /// Directory containing cooked/source UI art PNGs (and optionally `menu_art_approval.json` + `contact_sheet_menu_art.jpg`).
        #[arg(long)]
        ui_art_dir: Option<PathBuf>,
        /// Internal test bypass ONLY: allow packing without custom menu art / UI texture bindings or approval gate.
        #[arg(long)]
        dev_smoke: bool,
    },
    /// Run the strict untrusted-pack validator (Layer 1 .utoc sandbox + Layer 2 Ed25519 signature + Menu Art Approval) on a .rsmstage archive.
    Validate {
        archive: PathBuf,
        #[arg(long)]
        json: bool,
        /// Require embedded `meta/menu_art_approval.json` + SHA-256-verified contact sheet and reject drafts or pre-gate legacy packs.
        #[arg(long)]
        strict_approval: bool,
        /// Internal test bypass ONLY: skip custom menu art check during validation.
        #[arg(long)]
        dev_smoke: bool,
    },
    /// Generate a fresh Ed25519 signing keypair (`rsm_signing.key` + `rsm_signing.pub`).
    Keygen {
        /// Directory where `rsm_signing.key` and `rsm_signing.pub` will be written.
        #[arg(long)]
        out: PathBuf,
    },
    /// Sign an approved RELEASE `.rsmstage` archive in-place with an Ed25519 private key (`signature.sig`).
    Sign {
        /// Path to the Ed25519 private key hex file (`rsm_signing.key`).
        #[arg(long)]
        key: PathBuf,
        /// Signer display name recorded in `signature.sig`.
        #[arg(long, default_value = "Rally Studio Maker")]
        signer: String,
        /// Path to the `.rsmstage` archive to sign.
        archive: PathBuf,
    },
    /// Sign a `catalog.json` TrustCatalog file with an Ed25519 private key, emitting detached `catalog.json.sig`.
    CatalogSign {
        /// Path to the Ed25519 private key hex file.
        #[arg(long)]
        key: PathBuf,
        /// Path to the `catalog.json` file to sign.
        #[arg(long)]
        catalog: PathBuf,
        /// Signer display name recorded in `catalog.json.sig`.
        #[arg(long, default_value = "Rally Studio Maker")]
        signer: String,
    },
    /// Sign a `manager-latest.json` (`rsm_manager_update_manifest/1`) file with an Ed25519 private key, emitting detached `<manifest>.sig`.
    SignManifest {
        /// Path to the Ed25519 private key hex file.
        #[arg(long)]
        key: PathBuf,
        /// Path to the `manager-latest.json` update manifest file to sign.
        #[arg(long)]
        manifest: PathBuf,
        /// Signer display name recorded in `<manifest>.sig`.
        #[arg(long, default_value = "Rally Studio Maker")]
        signer: String,
    },
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    verify_fixed_block()?;

    let cli = Cli::parse();
    match cli.command {
        Commands::Pack {
            output,
            stage_id,
            rally_id,
            stage_name,
            rally_name,
            build_number,
            display_label,
            rsm_version,
            game_build_id,
            maker_name,
            maker_url,
            menu_card,
            stage_info,
            paks,
            media,
            files,
            draft,
            release: _release,
            approval,
            contact_sheet,
            ui_art_dir,
            dev_smoke,
        } => {
            let mut file_pairs: Vec<(String, PathBuf)> = Vec::new();

            // Resolve optional `terrain_accuracy` metadata from `--stage-info`, `--menu-card`,
            // or sibling `stage_info.json` beside `--menu-card`.
            let mut terrain_accuracy = if let Some(si_path) = &stage_info {
                read_terrain_accuracy_from_json_file(si_path)?
            } else {
                None
            };

            if let Some(card) = &menu_card {
                if terrain_accuracy.is_none() {
                    terrain_accuracy = read_terrain_accuracy_from_json_file(card)?;
                }
                if terrain_accuracy.is_none() {
                    if let Some(sibling_si) = card
                        .parent()
                        .map(|p| p.join("stage_info.json"))
                        .filter(|p| p.is_file())
                    {
                        terrain_accuracy = read_terrain_accuracy_from_json_file(&sibling_si)?;
                    }
                }
                file_pairs.push(("menu_card.json".to_string(), card.clone()));
            }
            for pak in paks {
                let name = pak
                    .file_name()
                    .and_then(|n| n.to_str())
                    .ok_or("invalid --pak filename")?;
                file_pairs.push((format!("stage/{name}"), pak));
            }
            for img in media {
                let name = img
                    .file_name()
                    .and_then(|n| n.to_str())
                    .ok_or("invalid --media filename")?;
                file_pairs.push((format!("media/{name}"), img));
            }
            for mapping in files {
                let (rel, disk) = mapping
                    .split_once('=')
                    .ok_or_else(|| format!("invalid --file '{mapping}': expected <rel>=<disk_path>"))?;
                file_pairs.push((rel.to_string(), PathBuf::from(disk)));
            }

            let spec = PackSpec {
                stage_id,
                rally_id,
                stage_name,
                rally_name,
                build_number,
                display_label,
                rsm_version,
                game_build_id,
                maker_name,
                maker_url,
                summary: None,
                legacy_replaces: None,
                files: file_pairs,
            };

            let channel = if draft {
                StageChannel::Draft
            } else {
                StageChannel::Release
            };
            let options = PackOptions {
                channel,
                approval_path: approval,
                contact_sheet_path: contact_sheet,
                ui_art_dir,
                dev_smoke,
                terrain_accuracy,
                ..Default::default()
            };

            let manifest = pack_stage_with_options(&spec, &output, &options)?;
            println!(
                "Packed {} ({}/{}) channel={} build={} id={} ({} files)",
                output.display(),
                manifest.rally_id,
                manifest.stage_id,
                channel.as_str().to_ascii_uppercase(),
                manifest.build_number,
                manifest.short_build_id(),
                manifest.files.len()
            );
        }
        Commands::Validate {
            archive,
            json,
            strict_approval,
            dev_smoke,
        } => {
            let validated = validate_rsmstage_with_options(
                &archive,
                ValidateOptions {
                    dev_smoke,
                    strict_approval,
                },
            )?;
            if json {
                println!("{}", serde_json::to_string_pretty(&validated.manifest)?);
            } else {
                let m = &validated.manifest;
                println!("VALID .rsmstage: {}", archive.display());
                println!("  stage:        {} / {} ({} - {})", m.rally_id, m.stage_id, m.rally_name, m.stage_name);
                println!("  channel:      {}", validated.channel.as_str().to_ascii_uppercase());
                println!("  build_number: {}", m.build_number);
                println!("  build_id:     {} (short: {})", m.build_id, m.short_build_id());
                if let Some(label) = &m.display_label {
                    println!("  label:        {label}");
                }
                println!("  maker:        {}", m.maker_name);
                if let Some(ta) = &validated.terrain_accuracy {
                    if ta.is_low_accuracy() {
                        println!(
                            "  terrain:      GRADE {} · {} (accurate={})",
                            ta.normalized_grade(),
                            ta.display_badge(),
                            ta.accurate
                        );
                    } else {
                        println!(
                            "  terrain:      GRADE {} · ACCURATE (LiDAR={}, dtm_res_m={:?})",
                            ta.normalized_grade(),
                            ta.has_canopy_lidar,
                            ta.dtm_res_m
                        );
                    }
                }
                match (&validated.channel, &validated.menu_art_approval) {
                    (StageChannel::Draft, _) => {
                        println!("  menu_art:     UNAPPROVED DRAFT (local dev test build)");
                    }
                    (StageChannel::Release, Some(app)) => {
                        println!(
                            "  menu_art:     APPROVED · {} · {} (hero: {}, contact sheet SHA-256 verified)",
                            app.approved_by,
                            app.approved_date_short(),
                            app.hero_source
                        );
                    }
                    (StageChannel::Release, None) => {
                        println!(
                            "  menu_art:     LEGACY / PRE-GATE RELEASE (no embedded meta/menu_art_approval.json; pass --strict-approval to require)"
                        );
                    }
                }
                println!(
                    "  files:        {} ({} bytes payload, {} media, menu_card={})",
                    m.files.len(),
                    validated.total_payload_bytes,
                    validated.media_files.len(),
                    validated.has_menu_card
                );
                println!(
                    "  sandbox:      PASS ({} UE5 package entries verified inside .utoc)",
                    validated.utoc_files_checked
                );
                match &validated.signature_status {
                    SignatureStatus::OfficialVerified {
                        signer,
                        key_fingerprint,
                    } => {
                        println!("  signature:    VERIFIED · OFFICIAL ({signer}, key {key_fingerprint})");
                    }
                    SignatureStatus::CatalogVerified {
                        title,
                        maker,
                        catalog_updated_utc,
                    } => {
                        println!("  signature:    VERIFIED · CATALOG ({title} by {maker}, catalog {catalog_updated_utc})");
                    }
                    SignatureStatus::CommunitySigned {
                        signer,
                        key_fingerprint,
                    } => {
                        println!("  signature:    UNVERIFIED · UNTRUSTED KEY ({signer}, key {key_fingerprint})");
                    }
                    SignatureStatus::Unsigned => {
                        println!("  signature:    UNVERIFIED · EXTERNAL SOURCE (unsigned; sandbox checked)");
                    }
                }
            }
        }
        Commands::Keygen { out } => {
            let (priv_path, pub_path, pub_hex) = generate_keypair_to_dir(&out)?;
            println!("Generated Ed25519 signing keypair:");
            println!("  private key (KEEP SECRET): {}", priv_path.display());
            println!("  public key:                {}", pub_path.display());
            println!("  public key hex:            {pub_hex}");
        }
        Commands::Sign {
            key,
            signer,
            archive,
        } => {
            // `sign_rsmstage` strictly enforces Layer 1 sandbox + channel=="release" + valid embedded Menu Art Approval + contact sheet SHA-256!
            let sig = sign_rsmstage(&archive, &key, &signer)?;
            println!(
                "Signed {} with Ed25519 key {} (signer: {})",
                archive.display(),
                &sig.public_key[..12.min(sig.public_key.len())],
                sig.signer
            );
        }
        Commands::CatalogSign {
            key,
            catalog,
            signer,
        } => {
            let sig_path = sign_trust_catalog_file(&catalog, &key, &signer)?;
            println!(
                "Signed TrustCatalog {} -> {}",
                catalog.display(),
                sig_path.display()
            );
        }
        Commands::SignManifest {
            key,
            manifest,
            signer,
        } => {
            let sig_path = sign_update_manifest_file(&manifest, &key, &signer)?;
            println!(
                "Signed update manifest {} -> {}",
                manifest.display(),
                sig_path.display()
            );
        }
    }

    Ok(())
}

/// Validate a `manager-latest.json` (`rsm_manager_update_manifest/1`) file and emit a detached
/// Ed25519 signature at `<manifest_path>.sig` (never logs or echoes private key material).
fn sign_update_manifest_file(
    manifest_path: &std::path::Path,
    privkey_path: &std::path::Path,
    signer: &str,
) -> Result<PathBuf, Box<dyn std::error::Error>> {
    const MAX_UPDATE_MANIFEST_BYTES: usize = 64 * 1024;
    const EXPECTED_SCHEMA: &str = "rsm_manager_update_manifest/1";

    let raw_manifest = std::fs::read(manifest_path)?;
    if raw_manifest.is_empty() || raw_manifest.len() > MAX_UPDATE_MANIFEST_BYTES {
        return Err(format!(
            "update manifest size {} bytes is out of bounds (1..={MAX_UPDATE_MANIFEST_BYTES})",
            raw_manifest.len()
        )
        .into());
    }
    let val: serde_json::Value = serde_json::from_slice(&raw_manifest)?;
    let schema = val
        .get("schema")
        .and_then(|v| v.as_str())
        .unwrap_or_default();
    if schema != EXPECTED_SCHEMA {
        return Err(format!(
            "unsupported update manifest schema '{schema}' (expected '{EXPECTED_SCHEMA}')"
        )
        .into());
    }
    let version = val
        .get("version")
        .and_then(|v| v.as_str())
        .ok_or("update manifest missing string 'version'")?;
    let mut parts = version.split('.');
    let valid_semver = match (parts.next(), parts.next(), parts.next(), parts.next()) {
        (Some(a), Some(b), Some(c), None) => [a, b, c].iter().all(|s| {
            !s.is_empty()
                && s.bytes().all(|ch| ch.is_ascii_digit())
                && !(s.len() > 1 && s.starts_with('0'))
        }),
        _ => false,
    };
    if !valid_semver {
        return Err(format!(
            "update manifest version '{version}' must be strict major.minor.patch"
        )
        .into());
    }
    let zip_sha = val
        .get("zip_sha256")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .ok_or("update manifest missing string 'zip_sha256'")?;
    if zip_sha.len() != 64 || !zip_sha.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("update manifest 'zip_sha256' must be exactly 64 hex characters".into());
    }
    let zip_url = val
        .get("zip_url")
        .and_then(|v| v.as_str())
        .ok_or("update manifest missing string 'zip_url'")?;
    let rest = zip_url
        .strip_prefix("https://")
        .ok_or("update manifest 'zip_url' must start with https://")?;
    let slash = rest
        .find('/')
        .ok_or("update manifest 'zip_url' must contain a '/' path")?;
    let authority = &rest[..slash];
    let path = &rest[slash..];
    if !authority.eq_ignore_ascii_case("rallystudiomaker.com")
        || path.contains("..")
        || path.contains('\\')
        || path.contains('@')
    {
        return Err(format!(
            "update manifest 'zip_url' '{zip_url}' is not an allowed https://rallystudiomaker.com/... URL"
        )
        .into());
    }

    let priv_hex = std::fs::read_to_string(privkey_path)?;
    let sig_file = sign_manifest_bytes(&raw_manifest, &priv_hex, signer)?;
    let sig_bytes = serde_json::to_vec_pretty(&sig_file)?;

    let mut sig_os = manifest_path.as_os_str().to_os_string();
    sig_os.push(".sig");
    let sig_path = PathBuf::from(sig_os);
    atomic_write_bytes(&sig_path, &sig_bytes)?;
    Ok(sig_path)
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

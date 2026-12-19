use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use rsm_registry::{
    rebuild_registry_with_foreign, ForeignMergeReport, MenuCard, StageMenuInput, TerrainAccuracy,
};
use serde::{Deserialize, Serialize};

use crate::approval::{MenuArtApproval, StageChannel};
use crate::error::{Result, RsmError};
use crate::game::{ensure_acr_not_running, scan_mods_dir, ModsScanReport, PARKED_SUFFIX};
use crate::journal::{
    atomic_write_bytes, make_temp_path, recover_journal as recover_journal_file, OperationKind,
    RecoveryReport, Transaction,
};
use crate::pack::{
    extract_entry_to_file_bounded, hash_file, hash_file_with_progress,
    read_contact_sheet_from_rsmstage, read_menu_card_from_rsmstage, validate_rsmstage_with_progress,
    validate_stage_triplet_paths, PackKind, ProgressFn, RecipeSpec, StageManifest, ValidateOptions,
    ValidatedPack,
};
use crate::signing::SignatureStatus;
use crate::trust_catalog::load_cached_trust_catalog;

const REGISTRY_HEADROOM_BYTES: u64 = 4 * 1024 * 1024; // 4 MiB safety margin
const REGISTRY_EXTENSIONS: &[&str] = &["pak", "utoc", "ucas"];
pub const REGISTRY_BASE_DEFAULT: &str = "zz_rsm_registry_P";
pub const REGISTRY_BASE_PRIORITY_3: &str = "zz_rsm_registry_3_P";

/// Persisted metadata for an installed stage, stored under `<state_dir>/rsm_cards/<stage_id>.json`
/// (never inside `~mods`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InstalledStageRecord {
    pub manifest: StageManifest,
    pub menu_card: MenuCard,
    /// Exact filenames installed inside `~mods` (e.g. `zz_rsm_rivesdolt_es5bozouls_P.{pak,utoc,ucas}`).
    pub mod_files: Vec<String>,
    /// Verified cryptographic signature status recorded at install time.
    #[serde(default)]
    pub signature_status: SignatureStatus,
    /// Stage build channel (`release` vs `draft`).
    #[serde(default)]
    pub channel: StageChannel,
    /// Verified Menu Art Contact Sheet Approval record (if embedded in `.rsmstage`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub menu_art_approval: Option<MenuArtApproval>,
}

/// Preview of exact file-level changes before executing an install, update, or removal.
#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
pub struct ActionPreview {
    pub operation: OperationKind,
    pub stage_id: String,
    pub files_to_add: Vec<PathBuf>,
    pub files_to_replace: Vec<PathBuf>,
    pub files_to_delete: Vec<PathBuf>,
    pub required_bytes: u64,
    pub available_bytes: u64,
    pub has_enough_space: bool,
    pub is_legacy_migration: bool,
    pub warnings: Vec<String>,
    /// Non-blocking informational notice when ACR Daily (`zz_acrdaily_stagelist_9_P`) is installed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acr_daily_notice: Option<String>,
    /// Layer 2 Ed25519 signature status for Install/Update previews.
    #[serde(default)]
    pub signature_status: SignatureStatus,
    /// Number of UE5 packages checked inside `.utoc` by Layer 1 sandbox validator.
    #[serde(default)]
    pub utoc_files_checked: usize,
    /// Pack payload kind (`cooked` vs clean-room `recipe`).
    #[serde(default)]
    pub pack_kind: PackKind,
    /// Actionable guidance when a `pack_kind: "recipe"` pack needs local user tools (`retoc`/`usmap`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recipe_tools_guidance: Option<String>,
    /// Optional terrain elevation accuracy metadata (`rsm_terrain_accuracy/1`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terrain_accuracy: Option<TerrainAccuracy>,
}

/// Detected availability of local user tools (`retoc` & `.usmap`) for clean-room recipe packs.
#[derive(Debug, Clone, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct RecipeToolsStatus {
    pub retoc_path: Option<PathBuf>,
    pub usmap_path: Option<PathBuf>,
    pub tools_dir: PathBuf,
}

impl RecipeToolsStatus {
    /// Evaluate whether all tools requested by `spec` are available, returning
    /// `Ok(())` or `Err((missing_csv, guidance_message))`.
    pub fn check_requirements(&self, spec: &RecipeSpec) -> std::result::Result<(), (String, String)> {
        let mut missing = Vec::new();
        if spec.requires_retoc && self.retoc_path.is_none() {
            missing.push("retoc");
        }
        if spec.requires_usmap && self.usmap_path.is_none() {
            missing.push("usmap");
        }
        if missing.is_empty() {
            return Ok(());
        }
        let missing_csv = missing.join(", ");
        let mut lines = vec![format!(
            "Missing required local tool(s): {missing_csv}. Place retoc.exe and your ACR Mappings.usmap inside '{}' (or set RSM_RETOC_PATH / RSM_USMAP_PATH).",
            self.tools_dir.display()
        )];
        if let Some(notes) = spec.notes.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            lines.push(notes.to_string());
        }
        Err((missing_csv, lines.join(" ")))
    }
}

/// Discover local `retoc` and `.usmap` paths for clean-room `pack_kind: "recipe"` packs.
/// Checks `RSM_RETOC_PATH` / `RSM_USMAP_PATH` env vars, `<state_dir>/tools/`, `<exe_dir>/tools/`, and `PATH`.
pub fn detect_recipe_tools(state_dir: &Path) -> RecipeToolsStatus {
    let tools_dir = state_dir.join("tools");

    let retoc_from_env = std::env::var_os("RSM_RETOC_PATH")
        .map(PathBuf::from)
        .filter(|p| p.is_file());
    let usmap_from_env = std::env::var_os("RSM_USMAP_PATH")
        .map(PathBuf::from)
        .filter(|p| p.is_file());

    let mut search_dirs = vec![tools_dir.clone()];
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            search_dirs.push(parent.join("tools"));
            search_dirs.push(parent.to_path_buf());
        }
    }
    if let Some(path_var) = std::env::var_os("PATH") {
        search_dirs.extend(std::env::split_paths(&path_var));
    }

    let retoc_path = retoc_from_env.or_else(|| {
        for dir in &search_dirs {
            for name in ["retoc.exe", "retoc"] {
                let cand = dir.join(name);
                if cand.is_file() {
                    return Some(cand);
                }
            }
        }
        None
    });

    let usmap_path = usmap_from_env.or_else(|| {
        for dir in &[tools_dir.clone()] {
            if let Ok(rd) = fs::read_dir(dir) {
                let mut found: Vec<PathBuf> = rd
                    .flatten()
                    .map(|e| e.path())
                    .filter(|p| {
                        p.is_file()
                            && p.extension()
                                .and_then(|e| e.to_str())
                                .is_some_and(|e| e.eq_ignore_ascii_case("usmap"))
                    })
                    .collect();
                found.sort();
                if let Some(first) = found.into_iter().next() {
                    return Some(first);
                }
            }
        }
        None
    });

    RecipeToolsStatus {
        retoc_path,
        usmap_path,
        tools_dir,
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InstallReport {
    pub manifest: StageManifest,
    pub installed_files: Vec<PathBuf>,
    pub migrated_legacy_files: Vec<PathBuf>,
    pub registry_files: Vec<PathBuf>,
    #[serde(default)]
    pub signature_status: SignatureStatus,
    #[serde(default)]
    pub registry_base_name: String,
    #[serde(default)]
    pub foreign_warnings: Vec<String>,
}

#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
pub struct RemoveReport {
    pub stage_id: String,
    pub removed_files: Vec<PathBuf>,
    pub registry_removed: bool,
    pub remaining_stages: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RebuildReport {
    pub registry_base_name: String,
    pub registry_files: Vec<PathBuf>,
    pub rsm_stage_count: usize,
    pub merged_foreign_stems: Vec<String>,
    pub foreign_report: ForeignMergeReport,
    pub warnings: Vec<String>,
}

/// Result of one full pack check: the validated contents plus the SHA-256 of the whole file.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InspectedPack {
    pub validated: ValidatedPack,
    /// SHA-256 (hex) of the whole `.rsmstage` file, used for the trust catalog.
    pub outer_sha256: String,
    /// Size in bytes of the whole `.rsmstage` file.
    pub file_size: u64,
}

/// See [`StageManager::inspect_pack`]. Free function so it can run without a game folder.
pub fn inspect_pack_file(pack_path: &Path, progress: ProgressFn<'_>) -> Result<InspectedPack> {
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering as AtOrd};
    let file_size = fs::metadata(pack_path)?.len().max(1);
    let cancel = AtomicBool::new(false);
    let outer_done = AtomicU64::new(0);
    let inner_frac_milli = AtomicU64::new(0);
    // Report the slower of the two passes, in bytes of the pack file.
    let report = || -> bool {
        if cancel.load(AtOrd::Relaxed) {
            return false;
        }
        let outer = outer_done.load(AtOrd::Relaxed).min(file_size);
        let inner = inner_frac_milli.load(AtOrd::Relaxed).min(1_000_000);
        let inner_bytes = ((file_size as u128 * inner as u128) / 1_000_000) as u64;
        let ok = progress(outer.min(inner_bytes), file_size);
        if !ok {
            cancel.store(true, AtOrd::Relaxed);
        }
        ok
    };
    std::thread::scope(|s| {
        let outer = s.spawn(|| {
            hash_file_with_progress(pack_path, |n| {
                outer_done.fetch_add(n, AtOrd::Relaxed);
                report()
            })
        });
        let validated = validate_rsmstage_with_progress(
            pack_path,
            ValidateOptions::default(),
            &|done, total| {
                let frac = if total == 0 {
                    1_000_000
                } else {
                    ((done as u128 * 1_000_000) / total as u128) as u64
                };
                inner_frac_milli.store(frac, AtOrd::Relaxed);
                report()
            },
        );
        if validated.is_err() {
            cancel.store(true, AtOrd::Relaxed);
        }
        let outer = outer.join().expect("pack hash thread panicked");
        let validated = validated?;
        let (_, outer_sha256) = outer?;
        Ok(InspectedPack {
            validated,
            outer_sha256,
            file_size: fs::metadata(pack_path)?.len(),
        })
    })
}


/// Core Stage Manager engine coordinating validation, conflict checks, crash-safe journaling,
/// and pure-Rust `zz_rsm_registry_P` rebuilding.
pub struct StageManager {
    pub paks_dir: PathBuf,
    pub mods_dir: PathBuf,
    pub state_dir: PathBuf,
    enforce_game_not_running: bool,
}

impl StageManager {
    pub fn new(paks_dir: PathBuf, mods_dir: PathBuf, state_dir: PathBuf) -> Self {
        Self {
            paks_dir,
            mods_dir,
            state_dir,
            enforce_game_not_running: true,
        }
    }

    /// For isolated `TempDir` integration tests only: bypasses the live `acr.exe` process lock
    /// when testing against a temporary directory outside the live game install.
    #[doc(hidden)]
    pub fn without_live_game_lock(mut self) -> Self {
        self.enforce_game_not_running = false;
        self
    }

    fn check_game_lock(&self) -> Result<()> {
        if self.enforce_game_not_running {
            ensure_acr_not_running()?;
        }
        Ok(())
    }

    pub fn journal_path(&self) -> PathBuf {
        self.state_dir.join("journal.json")
    }

    pub fn cards_dir(&self) -> PathBuf {
        self.state_dir.join("rsm_cards")
    }

    pub fn trust_dir(&self) -> PathBuf {
        self.state_dir.join("trust")
    }

    pub fn tools_dir(&self) -> PathBuf {
        self.state_dir.join("tools")
    }

    pub fn recipe_dir(&self, rally_id: &str, stage_id: &str) -> PathBuf {
        self.state_dir.join("recipes").join(rally_id).join(stage_id)
    }

    pub fn detect_recipe_tools(&self) -> RecipeToolsStatus {
        detect_recipe_tools(&self.state_dir)
    }

    /// Evaluate an archive's outer SHA-256 against the verified cached `TrustCatalog` (if present).
    /// Hard-blocks revoked packs (`RsmError::PackRevoked`) and upgrades catalog-approved packs
    /// to `SignatureStatus::CatalogVerified`.
    pub fn evaluate_pack_trust(
        &self,
        pack_path: &Path,
        current_status: SignatureStatus,
    ) -> Result<SignatureStatus> {
        let Some(catalog) = load_cached_trust_catalog(&self.trust_dir()) else {
            return Ok(current_status);
        };
        let (_, outer_sha256) = hash_file(pack_path)?;
        catalog.evaluate_pack(&outer_sha256, current_status)
    }

    /// Same as [`Self::evaluate_pack_trust`] when the SHA-256 of the whole pack file is already known
    /// (computed in parallel with the content check by [`Self::inspect_pack`]).
    pub fn evaluate_pack_trust_for_sha(
        &self,
        outer_sha256: &str,
        current_status: SignatureStatus,
    ) -> Result<SignatureStatus> {
        let Some(catalog) = load_cached_trust_catalog(&self.trust_dir()) else {
            return Ok(current_status);
        };
        catalog.evaluate_pack(outer_sha256, current_status)
    }

    /// Run the full pack check ONCE: every content check of `validate_rsmstage` plus the SHA-256
    /// of the whole file (for the trust catalog), both at the same time on separate threads.
    /// `progress(done, total)` is called often (from either thread); returning `false` cancels
    /// both with [`RsmError::Cancelled`]. Before 0.1.3 the Manager ran these as 2-3 separate full
    /// passes over the pack on the UI thread.
    pub fn inspect_pack(&self, pack_path: &Path, progress: ProgressFn<'_>) -> Result<InspectedPack> {
        inspect_pack_file(pack_path, progress)
    }

    /// Build the install / update preview from an already inspected pack (no file re-read).
    /// The trust catalog is evaluated now, so a catalog refreshed since the check still counts.
    pub fn preview_install_from_inspected(&self, inspected: &InspectedPack) -> Result<ActionPreview> {
        self.preview_from_inspected(inspected, None)
    }

    fn card_path(&self, stage_id: &str) -> PathBuf {
        self.cards_dir().join(format!("{stage_id}.json"))
    }

    pub fn contact_sheet_cache_path(&self, stage_id: &str) -> PathBuf {
        self.cards_dir()
            .join(format!("{stage_id}_contact_sheet.jpg"))
    }

    fn staging_dir(&self) -> PathBuf {
        self.state_dir.join("staging")
    }

    /// Recover any unfinished transaction recorded in `journal.json`.
    pub fn recover_journal(&self) -> Result<RecoveryReport> {
        recover_journal_file(&self.journal_path())
    }

    /// List all installed RSM stage records from `<state_dir>/rsm_cards/`.
    pub fn list_installed(&self) -> Result<Vec<InstalledStageRecord>> {
        let dir = self.cards_dir();
        if !dir.exists() {
            return Ok(Vec::new());
        }
        let mut records = Vec::new();
        for entry_res in fs::read_dir(&dir)? {
            let entry = entry_res?;
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            let bytes = fs::read(&path)?;
            let rec: InstalledStageRecord = serde_json::from_slice(&bytes)?;
            records.push(rec);
        }
        records.sort_by(|a, b| a.manifest.stage_id.cmp(&b.manifest.stage_id));
        Ok(records)
    }

    /// Preview installing a `.rsmstage` pack without modifying any files.
    pub fn preview_install(&self, pack_path: &Path) -> Result<ActionPreview> {
        self.preview_install_or_update(pack_path, None)
    }

    /// Preview updating an existing installed stage from a `.rsmstage` pack without modifying any files.
    pub fn preview_update(&self, pack_path: &Path) -> Result<ActionPreview> {
        self.preview_install_or_update(pack_path, Some(OperationKind::Update))
    }

    fn preview_install_or_update(
        &self,
        pack_path: &Path,
        forced_op: Option<OperationKind>,
    ) -> Result<ActionPreview> {
        let inspected = self.inspect_pack(pack_path, &|_, _| true)?;
        self.preview_from_inspected(&inspected, forced_op)
    }

    fn preview_from_inspected(
        &self,
        inspected: &InspectedPack,
        forced_op: Option<OperationKind>,
    ) -> Result<ActionPreview> {
        let validated = &inspected.validated;
        let signature_status = self.evaluate_pack_trust_for_sha(
            &inspected.outer_sha256,
            validated.signature_status.clone(),
        )?;
        let manifest = &validated.manifest;
        let installed = self.list_installed()?;
        let existing = installed
            .iter()
            .find(|r| r.manifest.stage_id == manifest.stage_id);
        let operation = forced_op.unwrap_or_else(|| {
            if existing.is_some() {
                OperationKind::Update
            } else {
                OperationKind::Install
            }
        });

        let scan = scan_mods_dir(&self.mods_dir)?;
        let mut warnings = Vec::new();

        for fm in &scan.foreign_mods {
            if fm.is_conflicting_registry {
                warnings.push(format!(
                    "Conflicting foreign registry: {} ({})",
                    fm.file_name,
                    fm.conflict_reason.as_deref().unwrap_or("unknown")
                ));
            }
        }

        let mut files_to_add = Vec::new();
        let mut files_to_replace = Vec::new();
        let mut files_to_delete = Vec::new();
        let mut required_bytes = REGISTRY_HEADROOM_BYTES;
        let mut recipe_tools_guidance: Option<String> = None;

        if validated.pack_kind == PackKind::Recipe {
            let recipe_spec = validated.recipe_spec.clone().unwrap_or_default();
            let tools = self.detect_recipe_tools();
            if let Err((_, guidance)) = tools.check_requirements(&recipe_spec) {
                warnings.push(guidance.clone());
                recipe_tools_guidance = Some(guidance);
            }
            for f in &manifest.files {
                if f.path.to_ascii_lowercase().starts_with("recipe/") {
                    required_bytes = required_bytes.saturating_add(f.size);
                }
            }
            let stem = recipe_output_stem(manifest, validated.recipe_spec.as_ref());
            for ext in REGISTRY_EXTENSIONS {
                let dst = self.mods_dir.join(format!("{stem}.{ext}"));
                if dst.exists() {
                    files_to_replace.push(dst);
                } else {
                    files_to_add.push(dst);
                }
            }
        } else {
            // Stage triplet files from cooked pack
            for f in &manifest.files {
                if is_stage_pak_entry(&f.path) {
                    let fname = Path::new(&f.path)
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap();
                    let dst = self.mods_dir.join(fname);
                    required_bytes = required_bytes.saturating_add(f.size);
                    if dst.exists() {
                        files_to_replace.push(dst);
                    } else {
                        files_to_add.push(dst);
                    }
                }
            }
        }

        // Merged registry triplet
        for ext in REGISTRY_EXTENSIONS {
            let dst = self.mods_dir.join(format!("zz_rsm_registry_P.{ext}"));
            if dst.exists() {
                files_to_replace.push(dst);
            } else {
                files_to_add.push(dst);
            }
        }

        // Legacy ES5 check
        let mut is_legacy_migration = false;
        if !scan.legacy_es5_files.is_empty() {
            if legacy_replaces_covers(manifest, &scan.legacy_es5_files) {
                is_legacy_migration = true;
                files_to_delete.extend(scan.legacy_es5_files.clone());
            } else {
                warnings.push(
                    "Legacy single-stage ES5 registry (zz_aveyron_registry_P.*) is installed and must be migrated or removed first."
                        .to_string(),
                );
            }
        }

        let available_bytes = available_disk_space(&self.mods_dir)?;
        let has_enough_space = available_bytes >= required_bytes;

        Ok(ActionPreview {
            operation,
            stage_id: manifest.stage_id.clone(),
            files_to_add,
            files_to_replace,
            files_to_delete,
            required_bytes,
            available_bytes,
            has_enough_space,
            is_legacy_migration,
            warnings,
            acr_daily_notice: scan.acr_daily_notice(),
            signature_status,
            utoc_files_checked: validated.utoc_files_checked,
            pack_kind: validated.pack_kind,
            recipe_tools_guidance,
            terrain_accuracy: validated.terrain_accuracy.clone(),
        })
    }

    /// Safely move legacy single-stage ES5 files (`zz_aveyron_*`) out of `~mods` into
    /// `~mods\_legacy_backup\<filename>.bak` (the `.bak` suffix ensures UE5 will not mount them).
    /// Returns the list of `(original_path, backup_path)` pairs moved.
    pub fn backup_legacy_files(&self) -> Result<Vec<(PathBuf, PathBuf)>> {
        self.check_game_lock()?;
        let scan = scan_mods_dir(&self.mods_dir)?;
        if scan.legacy_es5_files.is_empty() {
            return Ok(Vec::new());
        }

        let backup_dir = self.mods_dir.join("_legacy_backup");
        fs::create_dir_all(&backup_dir)?;

        let mut moved = Vec::with_capacity(scan.legacy_es5_files.len());
        for src in scan.legacy_es5_files {
            if !src.exists() {
                continue;
            }
            let fname = src
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("legacy_file");
            let mut dst = backup_dir.join(format!("{fname}.bak"));
            if dst.exists() {
                let ts = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_secs())
                    .unwrap_or(0);
                dst = backup_dir.join(format!("{fname}.{ts}.bak"));
            }
            match fs::rename(&src, &dst) {
                Ok(()) => {}
                Err(_) => {
                    fs::copy(&src, &dst)?;
                    fs::remove_file(&src)?;
                }
            }
            moved.push((src, dst));
        }

        Ok(moved)
    }

    /// Preview removing an installed stage without modifying any files.
    pub fn preview_remove(&self, stage_id: &str) -> Result<ActionPreview> {
        let installed = self.list_installed()?;
        let target = installed
            .iter()
            .find(|r| r.manifest.stage_id == stage_id)
            .ok_or_else(|| RsmError::StageNotInstalled(stage_id.to_string()))?;

        let scan = scan_mods_dir(&self.mods_dir)?;
        let remaining_count = installed.len().saturating_sub(1);
        let mut files_to_delete: Vec<PathBuf> = target
            .mod_files
            .iter()
            .map(|f| self.mods_dir.join(f))
            .collect();
        let mut files_to_replace = Vec::new();

        if remaining_count == 0 {
            for ext in REGISTRY_EXTENSIONS {
                let p = self.mods_dir.join(format!("zz_rsm_registry_P.{ext}"));
                if p.exists() {
                    files_to_delete.push(p);
                }
            }
        } else {
            for ext in REGISTRY_EXTENSIONS {
                files_to_replace.push(self.mods_dir.join(format!("zz_rsm_registry_P.{ext}")));
            }
        }

        let available_bytes = available_disk_space(&self.mods_dir)?;
        let required_bytes = if remaining_count == 0 {
            0
        } else {
            REGISTRY_HEADROOM_BYTES
        };

        Ok(ActionPreview {
            operation: OperationKind::Remove,
            stage_id: stage_id.to_string(),
            files_to_add: Vec::new(),
            files_to_replace,
            files_to_delete,
            required_bytes,
            available_bytes,
            has_enough_space: available_bytes >= required_bytes,
            is_legacy_migration: false,
            warnings: Vec::new(),
            acr_daily_notice: scan.acr_daily_notice(),
            signature_status: target.signature_status.clone(),
            utoc_files_checked: 0,
            pack_kind: target.manifest.effective_pack_kind(),
            recipe_tools_guidance: None,
            terrain_accuracy: target
                .manifest
                .terrain_accuracy
                .clone()
                .or_else(|| target.menu_card.terrain_accuracy.clone()),
        })
    }

    /// Select `"zz_rsm_registry_3_P"` when co-merging alongside an active `_2_P` foreign registry
    /// (such as `pakchunk99-SandoRegistry_2_P`), otherwise plain `"zz_rsm_registry_P"`.
    pub fn select_registry_base_name(
        scan: &ModsScanReport,
        included_foreign_stems: &[String],
    ) -> &'static str {
        let needs_p3 = scan.foreign_stage_packs.iter().any(|p| {
            !p.is_parked
                && p.requires_priority_3
                && included_foreign_stems
                    .iter()
                    .any(|s| s.eq_ignore_ascii_case(&p.stem))
        });
        if needs_p3 {
            REGISTRY_BASE_PRIORITY_3
        } else {
            REGISTRY_BASE_DEFAULT
        }
    }

    /// Non-destructively park (`.rsm-off`) or re-enable a detected foreign stage pack in `~mods`.
    /// NEVER deletes foreign files.
    pub fn set_foreign_pack_parked(
        &self,
        stem: &str,
        park: bool,
    ) -> Result<Vec<(PathBuf, PathBuf)>> {
        self.check_game_lock()?;
        let scan = scan_mods_dir(&self.mods_dir)?;
        let Some(pack) = scan
            .foreign_stage_packs
            .iter()
            .find(|p| p.stem.eq_ignore_ascii_case(stem))
        else {
            return Err(RsmError::StageNotInstalled(stem.to_string()));
        };

        let mut moved = Vec::new();
        for src in &pack.files {
            if !src.exists() {
                continue;
            }
            let Some(fname) = src.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let lower = fname.to_ascii_lowercase();
            let dst = if park {
                if lower.ends_with(PARKED_SUFFIX) {
                    continue;
                }
                self.mods_dir.join(format!("{fname}{PARKED_SUFFIX}"))
            } else {
                let Some(stripped) = lower.strip_suffix(PARKED_SUFFIX) else {
                    continue;
                };
                self.mods_dir.join(&fname[..stripped.len()])
            };
            fs::rename(src, &dst)?;
            moved.push((src.clone(), dst));
        }
        Ok(moved)
    }

    fn resolve_included_foreign_utocs(
        scan: &ModsScanReport,
        included_foreign_stems: &[String],
    ) -> (Vec<PathBuf>, Vec<String>) {
        let mut utocs = Vec::new();
        let mut stems = Vec::new();
        for pack in &scan.foreign_stage_packs {
            if pack.is_parked {
                continue;
            }
            let selected = included_foreign_stems
                .iter()
                .any(|s| s.eq_ignore_ascii_case(&pack.stem));
            if !selected {
                continue;
            }
            if let Some(utoc) = &pack.utoc_path {
                if utoc.exists() {
                    utocs.push(utoc.clone());
                    stems.push(pack.stem.clone());
                }
            }
        }
        (utocs, stems)
    }

    fn cleanup_alternate_registry(&self, active_base: &str) {
        let alt = if active_base == REGISTRY_BASE_PRIORITY_3 {
            REGISTRY_BASE_DEFAULT
        } else {
            REGISTRY_BASE_PRIORITY_3
        };
        for ext in REGISTRY_EXTENSIONS {
            let p = self.mods_dir.join(format!("{alt}.{ext}"));
            if p.exists() {
                let _ = fs::remove_file(&p);
            }
        }
    }

    /// Rebuild RSM's 11-table merged registry from all installed RSM stages plus any selected
    /// active foreign stage `.utoc` registries in `~mods`.
    pub fn rebuild_merged_registry(
        &self,
        included_foreign_stems: &[String],
    ) -> Result<RebuildReport> {
        self.check_game_lock()?;
        fs::create_dir_all(&self.mods_dir)?;
        fs::create_dir_all(self.cards_dir())?;

        let installed = self.list_installed()?;
        let scan = scan_mods_dir(&self.mods_dir)?;
        let (foreign_utocs, merged_foreign_stems) =
            Self::resolve_included_foreign_utocs(&scan, included_foreign_stems);
        let registry_base_name =
            Self::select_registry_base_name(&scan, &merged_foreign_stems).to_string();

        if installed.is_empty() && foreign_utocs.is_empty() {
            for base in [REGISTRY_BASE_DEFAULT, REGISTRY_BASE_PRIORITY_3] {
                for ext in REGISTRY_EXTENSIONS {
                    let p = self.mods_dir.join(format!("{base}.{ext}"));
                    if p.exists() {
                        fs::remove_file(&p)?;
                    }
                }
            }
            return Ok(RebuildReport {
                registry_base_name,
                registry_files: Vec::new(),
                rsm_stage_count: 0,
                merged_foreign_stems: Vec::new(),
                foreign_report: ForeignMergeReport::default(),
                warnings: Vec::new(),
            });
        }

        let menu_inputs: Vec<StageMenuInput> =
            installed.iter().map(record_to_menu_input).collect();
        let staging = self.staging_dir();
        if staging.exists() {
            fs::remove_dir_all(&staging)?;
        }
        fs::create_dir_all(&staging)?;

        let ((reg_utoc_src, reg_ucas_src, reg_pak_src), foreign_report) =
            rebuild_registry_with_foreign(
                &self.paks_dir,
                &menu_inputs,
                &foreign_utocs,
                &staging,
                &registry_base_name,
            )?;

        let warnings = foreign_report.warnings.clone();

        let mut tx =
            Transaction::begin(&self.journal_path(), OperationKind::Update, "rsm_registry")?;
        let reg_pairs = [
            (
                &reg_pak_src,
                self.mods_dir.join(format!("{registry_base_name}.pak")),
            ),
            (
                &reg_utoc_src,
                self.mods_dir.join(format!("{registry_base_name}.utoc")),
            ),
            (
                &reg_ucas_src,
                self.mods_dir.join(format!("{registry_base_name}.ucas")),
            ),
        ];
        let mut registry_files = Vec::with_capacity(3);
        for (src, dst) in &reg_pairs {
            tx.stage_registry_file(src, dst, None)?;
            registry_files.push(dst.clone());
        }
        tx.swap_registry_files()?;
        self.cleanup_alternate_registry(&registry_base_name);
        tx.commit()?;
        let _ = fs::remove_dir_all(&staging);

        Ok(RebuildReport {
            registry_base_name,
            registry_files,
            rsm_stage_count: installed.len(),
            merged_foreign_stems,
            foreign_report,
            warnings,
        })
    }

    /// Install or update a stage from an untrusted `.rsmstage` archive atomically.
    pub fn install_stage(&self, pack_path: &Path) -> Result<InstallReport> {
        self.install_stage_with_foreign(pack_path, &[])
    }

    /// Install or update a stage from an untrusted `.rsmstage` archive atomically, optionally
    /// co-merging selected active foreign stage registries (`included_foreign_stems`).
    pub fn install_stage_with_foreign(
        &self,
        pack_path: &Path,
        included_foreign_stems: &[String],
    ) -> Result<InstallReport> {
        self.check_game_lock()?;

        // Full check again right before writing (never skipped, never taken from a cache).
        let inspected = self.inspect_pack(pack_path, &|_, _| true)?;
        let validated = inspected.validated;
        let signature_status =
            self.evaluate_pack_trust_for_sha(&inspected.outer_sha256, validated.signature_status)?;
        let manifest = validated.manifest;
        let channel = validated.channel;
        let menu_art_approval = validated.menu_art_approval;
        let has_contact_sheet = validated.has_contact_sheet;
        let menu_card = read_menu_card_from_rsmstage(pack_path)?.ok_or_else(|| {
            RsmError::InvalidManifest("archive is missing required menu_card.json".to_string())
        })?;

        let scan = scan_mods_dir(&self.mods_dir)?;
        for fm in &scan.foreign_mods {
            if !fm.is_conflicting_registry {
                continue;
            }
            let stem = Path::new(&fm.file_name)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or(&fm.file_name);
            let is_co_merged = included_foreign_stems
                .iter()
                .any(|s| s.eq_ignore_ascii_case(stem));
            if !is_co_merged {
                return Err(RsmError::ForeignRegistryConflict(format!(
                    "{} ({})",
                    fm.file_name,
                    fm.conflict_reason.as_deref().unwrap_or("conflict")
                )));
            }
        }

        let legacy_to_remove: Vec<PathBuf> = if !scan.legacy_es5_files.is_empty() {
            if legacy_replaces_covers(&manifest, &scan.legacy_es5_files) {
                scan.legacy_es5_files.clone()
            } else {
                return Err(RsmError::LegacyRegistryConflict(
                    "zz_aveyron_registry_P.* is present; install the updated ES5 .rsmstage pack to migrate or remove legacy files first"
                        .to_string(),
                ));
            }
        } else {
            Vec::new()
        };

        let is_recipe = validated.pack_kind == PackKind::Recipe;
        let recipe_spec = validated.recipe_spec.clone().unwrap_or_default();
        let stage_entries: Vec<_> = manifest
            .files
            .iter()
            .filter(|f| is_stage_pak_entry(&f.path))
            .collect();
        let recipe_entries: Vec<_> = manifest
            .files
            .iter()
            .filter(|f| f.path.to_ascii_lowercase().starts_with("recipe/"))
            .collect();

        if is_recipe {
            let tools = self.detect_recipe_tools();
            if let Err((missing_tools, guidance)) = tools.check_requirements(&recipe_spec) {
                return Err(RsmError::RecipeToolsMissing {
                    missing_tools,
                    guidance,
                });
            }
        } else {
            let stage_paths: Vec<&str> = stage_entries.iter().map(|f| f.path.as_str()).collect();
            validate_stage_triplet_paths(&manifest.rally_id, &manifest.stage_id, &stage_paths)?;
        }

        let required_bytes: u64 = if is_recipe {
            recipe_entries
                .iter()
                .map(|f| f.size)
                .fold(REGISTRY_HEADROOM_BYTES, u64::saturating_add)
        } else {
            stage_entries
                .iter()
                .map(|f| f.size)
                .fold(REGISTRY_HEADROOM_BYTES, u64::saturating_add)
        };
        fs::create_dir_all(&self.mods_dir)?;
        fs::create_dir_all(self.cards_dir())?;
        let available_bytes = available_disk_space(&self.mods_dir)?;
        if available_bytes < required_bytes {
            return Err(RsmError::InsufficientDiskSpace {
                required: required_bytes,
                available: available_bytes,
            });
        }

        // Build complete StageMenuInput list (all currently installed stages + this new/updated stage)
        let mut installed = self.list_installed()?;
        let is_update = installed
            .iter()
            .any(|r| r.manifest.stage_id == manifest.stage_id);
        installed.retain(|r| r.manifest.stage_id != manifest.stage_id);

        let mut menu_inputs: Vec<StageMenuInput> = installed
            .iter()
            .map(record_to_menu_input)
            .collect();
        let recipe_stem = recipe_output_stem(&manifest, Some(&recipe_spec));
        let new_mod_files: Vec<String> = if is_recipe {
            REGISTRY_EXTENSIONS
                .iter()
                .map(|ext| format!("{recipe_stem}.{ext}"))
                .collect()
        } else {
            stage_entries
                .iter()
                .map(|f| {
                    Path::new(&f.path)
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap()
                        .to_string()
                })
                .collect()
        };
        let new_record = InstalledStageRecord {
            manifest: manifest.clone(),
            menu_card: menu_card.clone(),
            mod_files: new_mod_files,
            signature_status: signature_status.clone(),
            channel,
            menu_art_approval,
        };
        menu_inputs.push(record_to_menu_input(&new_record));

        let (foreign_utocs, merged_foreign_stems) =
            Self::resolve_included_foreign_utocs(&scan, included_foreign_stems);
        let registry_base_name =
            Self::select_registry_base_name(&scan, &merged_foreign_stems).to_string();

        // Rebuild registry in staging dir FIRST (validates stock game version before touching ~mods!)
        let staging = self.staging_dir();
        if staging.exists() {
            fs::remove_dir_all(&staging)?;
        }
        fs::create_dir_all(&staging)?;
        let ((reg_utoc_src, reg_ucas_src, reg_pak_src), foreign_report) =
            rebuild_registry_with_foreign(
                &self.paks_dir,
                &menu_inputs,
                &foreign_utocs,
                &staging,
                &registry_base_name,
            )?;

        let foreign_warnings = foreign_report.warnings;

        // Begin crash-safe journaled transaction
        let op = if is_update {
            OperationKind::Update
        } else {
            OperationKind::Install
        };
        let mut tx = Transaction::begin(&self.journal_path(), op, &manifest.stage_id)?;

        // Stream-extract verified stage payload files (or clean-room recipe assets + synthesized stage triplet)
        let mut installed_paths = Vec::with_capacity(3);
        if is_recipe {
            let recipe_out_dir = self.recipe_dir(&manifest.rally_id, &manifest.stage_id);
            if recipe_out_dir.exists() {
                fs::remove_dir_all(&recipe_out_dir)?;
            }
            fs::create_dir_all(&recipe_out_dir)?;

            for entry in &recipe_entries {
                let rel_under_recipe = entry
                    .path
                    .strip_prefix("recipe/")
                    .unwrap_or(&entry.path);
                let dst = recipe_out_dir.join(rel_under_recipe.replace('/', "\\"));
                extract_entry_to_file_bounded(
                    pack_path,
                    &entry.path,
                    &dst,
                    &entry.sha256,
                    Some(entry.size),
                )?;
            }

            // Build clean-room IoStore stage triplet in staging dir (zero stock game bytes redistributed)
            let recipe_stage_dir = staging.join("recipe_stage");
            fs::create_dir_all(&recipe_stage_dir)?;
            let level_rel = format!(
                "acr/Content/RSM/{}/{}/{}.umap",
                manifest.rally_id, manifest.stage_id, menu_card.level.row_name
            );
            let pkg = rsm_registry::PackageToPack {
                chunk_id_be: rsm_registry::ue_package_chunk_id_be(&level_rel),
                relative_path: level_rel,
                imported_packages: vec![],
                data: serde_json::to_vec(&recipe_spec)?,
            };
            let (utoc_src, ucas_src, pak_src) =
                rsm_registry::write_uncompressed_registry_container(
                    &recipe_stage_dir,
                    &recipe_stem,
                    &[pkg],
                )?;

            for (src, ext) in [(&pak_src, "pak"), (&utoc_src, "utoc"), (&ucas_src, "ucas")] {
                let final_dst = self.mods_dir.join(format!("{recipe_stem}.{ext}"));
                tx.stage_file(src, &final_dst, None)?;
                installed_paths.push(final_dst);
            }
        } else {
            for entry in &stage_entries {
                let fname = Path::new(&entry.path)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap();
                let final_dst = self.mods_dir.join(fname);
                let extract_tmp = make_temp_path(&staging.join(fname));
                extract_entry_to_file_bounded(
                    pack_path,
                    &entry.path,
                    &extract_tmp,
                    &entry.sha256,
                    Some(entry.size),
                )?;
                tx.stage_file(&extract_tmp, &final_dst, Some(&entry.sha256))?;
                let _ = fs::remove_file(&extract_tmp);
                installed_paths.push(final_dst);
            }
        }

        // Swap stage files into ~mods
        tx.swap_staged_files()?;

        // Stage & swap rebuilt registry files into ~mods
        let reg_pairs = [
            (
                &reg_pak_src,
                self.mods_dir.join(format!("{registry_base_name}.pak")),
            ),
            (
                &reg_utoc_src,
                self.mods_dir.join(format!("{registry_base_name}.utoc")),
            ),
            (
                &reg_ucas_src,
                self.mods_dir.join(format!("{registry_base_name}.ucas")),
            ),
        ];
        let mut registry_paths = Vec::with_capacity(3);
        for (src, dst) in &reg_pairs {
            tx.stage_registry_file(src, dst, None)?;
            registry_paths.push(dst.clone());
        }
        tx.swap_registry_files()?;
        self.cleanup_alternate_registry(&registry_base_name);

        // Persist stage record in <state_dir>/rsm_cards/<stage_id>.json (never in ~mods!)
        let card_bytes = serde_json::to_vec_pretty(&new_record)?;
        atomic_write_bytes(&self.card_path(&manifest.stage_id), &card_bytes)?;
        let sheet_cache = self.contact_sheet_cache_path(&manifest.stage_id);
        if has_contact_sheet {
            if let Ok(Some(jpg)) = read_contact_sheet_from_rsmstage(pack_path) {
                let _ = atomic_write_bytes(&sheet_cache, &jpg);
            }
        } else if sheet_cache.exists() {
            let _ = fs::remove_file(&sheet_cache);
        }

        // Remove migrated legacy zz_aveyron_* files only after new files & registry are safely in place
        for legacy in &legacy_to_remove {
            if legacy.exists() {
                fs::remove_file(legacy)?;
            }
        }

        tx.commit()?;
        let _ = fs::remove_dir_all(&staging);

        Ok(InstallReport {
            manifest,
            installed_files: installed_paths,
            migrated_legacy_files: legacy_to_remove,
            registry_files: registry_paths,
            signature_status,
            registry_base_name,
            foreign_warnings,
        })
    }

    /// Remove an installed stage cleanly. When 0 stages remain, deletes `zz_rsm_registry*_P.{pak,utoc,ucas}`.
    pub fn remove_stage(&self, stage_id: &str) -> Result<RemoveReport> {
        self.remove_stage_with_foreign(stage_id, &[])
    }

    /// Remove an installed stage cleanly, preserving any selected co-merged foreign registries if stages remain.
    pub fn remove_stage_with_foreign(
        &self,
        stage_id: &str,
        included_foreign_stems: &[String],
    ) -> Result<RemoveReport> {
        self.check_game_lock()?;

        let mut installed = self.list_installed()?;
        let pos = installed
            .iter()
            .position(|r| r.manifest.stage_id == stage_id)
            .ok_or_else(|| RsmError::StageNotInstalled(stage_id.to_string()))?;
        let target = installed.remove(pos);

        let mut tx = Transaction::begin(&self.journal_path(), OperationKind::Remove, stage_id)?;
        let mut removed_files = Vec::new();
        let mut registry_removed = false;

        if installed.is_empty() {
            // 0 stages remain: remove stage triplet AND delete zz_rsm_registry*_P.{pak,utoc,ucas}
            for fname in &target.mod_files {
                let p = self.mods_dir.join(fname);
                if p.exists() {
                    fs::remove_file(&p)?;
                    removed_files.push(p);
                }
            }
            for base in [REGISTRY_BASE_DEFAULT, REGISTRY_BASE_PRIORITY_3] {
                for ext in REGISTRY_EXTENSIONS {
                    let p = self.mods_dir.join(format!("{base}.{ext}"));
                    if p.exists() {
                        fs::remove_file(&p)?;
                        removed_files.push(p);
                        registry_removed = true;
                    }
                }
            }
        } else {
            // Rebuild registry for remaining stages first, then swap atomically, then remove old stage triplet
            let staging = self.staging_dir();
            if staging.exists() {
                fs::remove_dir_all(&staging)?;
            }
            fs::create_dir_all(&staging)?;
            let scan = scan_mods_dir(&self.mods_dir)?;
            let (foreign_utocs, merged_foreign_stems) =
                Self::resolve_included_foreign_utocs(&scan, included_foreign_stems);
            let registry_base_name =
                Self::select_registry_base_name(&scan, &merged_foreign_stems).to_string();

            let menu_inputs: Vec<StageMenuInput> =
                installed.iter().map(record_to_menu_input).collect();
            let ((reg_utoc_src, reg_ucas_src, reg_pak_src), _) = rebuild_registry_with_foreign(
                &self.paks_dir,
                &menu_inputs,
                &foreign_utocs,
                &staging,
                &registry_base_name,
            )?;

            for (src, ext) in [
                (&reg_pak_src, "pak"),
                (&reg_utoc_src, "utoc"),
                (&reg_ucas_src, "ucas"),
            ] {
                let dst = self.mods_dir.join(format!("{registry_base_name}.{ext}"));
                tx.stage_registry_file(src, &dst, None)?;
            }
            tx.swap_registry_files()?;
            self.cleanup_alternate_registry(&registry_base_name);

            for fname in &target.mod_files {
                let p = self.mods_dir.join(fname);
                if p.exists() {
                    fs::remove_file(&p)?;
                    removed_files.push(p);
                }
            }
            let _ = fs::remove_dir_all(&staging);
        }

        let card_file = self.card_path(stage_id);
        if card_file.exists() {
            fs::remove_file(&card_file)?;
        }
        let sheet_cache = self.contact_sheet_cache_path(stage_id);
        if sheet_cache.exists() {
            let _ = fs::remove_file(&sheet_cache);
        }
        let recipe_out_dir = self.recipe_dir(&target.manifest.rally_id, stage_id);
        if recipe_out_dir.exists() {
            let _ = fs::remove_dir_all(&recipe_out_dir);
        }

        tx.commit()?;

        Ok(RemoveReport {
            stage_id: stage_id.to_string(),
            removed_files,
            registry_removed,
            remaining_stages: installed.len(),
        })
    }
}

fn is_stage_pak_entry(rel_path: &str) -> bool {
    matches!(
        Path::new(rel_path)
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .as_deref(),
        Some("pak" | "utoc" | "ucas")
    )
}

fn legacy_replaces_covers(manifest: &StageManifest, legacy_files: &[PathBuf]) -> bool {
    let Some(replaces) = &manifest.legacy_replaces else {
        return false;
    };
    let declared: BTreeSet<String> = replaces.iter().map(|s| s.to_ascii_lowercase()).collect();
    legacy_files.iter().all(|p| {
        p.file_stem()
            .and_then(|s| s.to_str())
            .map(|s| declared.contains(&s.to_ascii_lowercase()))
            .unwrap_or(false)
    })
}

fn recipe_output_stem(manifest: &StageManifest, spec: Option<&RecipeSpec>) -> String {
    if let Some(stem) = spec
        .and_then(|s| s.output_stem.as_deref())
        .map(str::trim)
        .filter(|s| {
            !s.is_empty()
                && s.starts_with("zz_rsm_")
                && s.ends_with("_P")
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_')
        })
    {
        return stem.to_string();
    }
    format!("zz_rsm_{}_{}_P", manifest.rally_id, manifest.stage_id)
}

fn record_to_menu_input(rec: &InstalledStageRecord) -> StageMenuInput {
    let bn = rec.manifest.build_number;
    let mut card = rec.menu_card.clone();
    if card.location.location_id.is_none() {
        card.location.location_id = rec.manifest.location_id.clone();
    }
    if card.stage_order.is_none() {
        card.stage_order = rec.manifest.stage_order;
    }
    StageMenuInput {
        stage_id: rec.manifest.stage_id.clone(),
        rally_id: Some(rec.manifest.rally_id.clone()),
        stage_order: rec.manifest.stage_order.or(card.stage_order),
        build_sort_key: (bn.counter, bn.year, bn.month, bn.day, bn.hour, bn.minute),
        card,
    }
}

/// Query free disk space available to the caller on the volume containing `dir`.
#[cfg(windows)]
pub fn available_disk_space(dir: &Path) -> Result<u64> {
    use std::os::windows::ffi::OsStrExt;

    #[link(name = "kernel32")]
    extern "system" {
        fn GetDiskFreeSpaceExW(
            lp_directory_name: *const u16,
            lp_free_bytes_available_to_caller: *mut u64,
            lp_total_number_of_bytes: *mut u64,
            lp_total_number_of_free_bytes: *mut u64,
        ) -> i32;
    }

    let mut check = dir.to_path_buf();
    while !check.exists() {
        if let Some(p) = check.parent() {
            check = p.to_path_buf();
        } else {
            break;
        }
    }

    let wide: Vec<u16> = check
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut avail: u64 = 0;
    let mut total: u64 = 0;
    let mut free: u64 = 0;
    let ok = unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut avail, &mut total, &mut free) };
    if ok == 0 {
        return Err(RsmError::Io(std::io::Error::last_os_error()));
    }
    Ok(avail)
}

#[cfg(not(windows))]
pub fn available_disk_space(_dir: &Path) -> Result<u64> {
    Ok(u64::MAX)
}

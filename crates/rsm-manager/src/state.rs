//! All 17 UI states and view models for RSM Stage Manager, plus deterministic fixture builders
//! for headless off-screen rendering (`--render-states`).

use std::path::PathBuf;

use rsm_core::approval::StageChannel;
use rsm_core::journal::OperationKind;
use rsm_core::pack::PackKind;
use rsm_core::signing::SignatureStatus;
use rsm_core::{TerrainAccuracy, TERRAIN_ACCURACY_SCHEMA};

use crate::catalog::{CatalogStageView, CatalogTrustBadge, CommunityCatalogSnapshot};

#[derive(Debug, Clone, Copy, Eq, PartialEq, Default)]
pub enum VersionChangeKind {
    #[default]
    NewInstall,
    Upgrade,
    Downgrade,
    ReinstallSame,
    Remove,
}

#[derive(Debug, Clone)]
pub struct SuccessBanner {
    pub headline: String,
    pub detail: String,
}

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct ForeignStageView {
    pub stem: String,
    pub display_name: String,
    pub has_menu_tables: bool,
    pub is_parked: bool,
    pub requires_priority_3: bool,
    pub included_in_merge: bool,
    pub file_count: usize,
    pub reason: Option<String>,
}

#[derive(Debug, Clone)]
pub struct RebuildPromptView {
    pub active_foreign_stems: Vec<String>,
    pub pending_pack: Option<PathBuf>,
}

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct StageRowView {
    pub stage_id: String,
    pub rally_id: String,
    pub rally_name: String,
    pub stage_name: String,
    pub maker_name: String,
    pub maker_url: Option<String>,
    pub display_label: Option<String>,
    pub build_number: String,
    pub full_build_id: String,
    pub short_build_id: String,
    pub stage_order: Option<u32>,
    pub pack_kind: PackKind,
    pub size_bytes: u64,
    pub is_legacy: bool,
    pub update_available_build: Option<String>,
    pub update_page_url: Option<String>,
    pub summary: Option<String>,
    pub surface: Option<String>, // "TARMAC", "GRAVEL", "SNOW"
    pub length_km: Option<f32>,
    pub signature_status: SignatureStatus,
    pub channel: StageChannel,
    pub menu_art_approved_by: Option<String>,
    pub menu_art_approved_date: Option<String>,
    pub contact_sheet_jpeg: Option<Vec<u8>>,
    pub terrain_accuracy: Option<TerrainAccuracy>,
}

#[derive(Debug, Clone)]
pub struct PreviewFileRow {
    pub action: String, // "ADD", "REPLACE", "DELETE"
    pub path: String,
    pub size_bytes: u64,
}

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct ActionPreviewView {
    pub operation: OperationKind,
    pub headline: String,
    pub confirm_label: String,
    pub stage_name: String,
    pub rally_name: String,
    pub maker_name: String,
    pub maker_url: Option<String>,
    pub current_version: Option<String>,
    pub incoming_version: String,
    pub short_build_id: String,
    pub version_change: VersionChangeKind,
    pub old_version_short: Option<String>,
    pub new_version_short: String,
    pub signature_status: SignatureStatus,
    pub utoc_files_checked: usize,
    pub is_legacy_migration: bool,
    pub files: Vec<PreviewFileRow>,
    pub required_bytes: u64,
    pub available_bytes: u64,
    pub drive_label: String,
    pub source_pack: Option<PathBuf>,
    pub target_stage_id: String,
    pub queue_remaining: usize,
    pub surface: Option<String>,
    pub length_km: Option<f32>,
    pub channel: StageChannel,
    pub menu_art_approved_by: Option<String>,
    pub menu_art_approved_date: Option<String>,
    pub contact_sheet_jpeg: Option<Vec<u8>>,
    pub unverified_risk_acknowledged: bool,
    pub overwriting_verified_stage: bool,
    pub pack_kind: PackKind,
    pub recipe_tools_guidance: Option<String>,
    pub terrain_accuracy: Option<TerrainAccuracy>,
}

#[derive(Debug, Clone)]
pub struct LegacyConflictView {
    pub legacy_files: Vec<String>,
    pub mods_dir: PathBuf,
    pub pending_pack: Option<PathBuf>,
    pub pending_stage_name: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ProgressView {
    pub title: String,
    pub step_index: usize, // 0, 1, 2
    pub step_labels: [String; 3],
    pub fraction: f32,
    pub detail_mono: String,
    pub can_cancel: bool,
}

#[derive(Debug, Clone)]
pub struct JournalRecoveryView {
    pub stage_id: String,
    pub operation: String,
    pub interrupted_step: String,
    pub detail: String,
}

/// What the quick look (zip directory + small members, no hashing) found. NOT checked yet.
#[derive(Debug, Clone)]
pub struct PeekSummary {
    pub stage_name: String,
    pub rally_name: String,
    pub maker_name: String,
    /// e.g. `v1.0 \u{b7} b25-20261203-0550`
    pub incoming_version: String,
    pub surface: Option<String>,
    pub length_km: Option<f32>,
    /// Relation to the installed copy of the same stage (None = not installed).
    pub version_change: VersionChangeKind,
    pub installed_version: Option<String>,
    /// Card picture decoded off the UI thread (None = pack has none / still loading).
    pub card_image: Option<std::sync::Arc<egui::ColorImage>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpeningPhase {
    /// File name + size known, reading the zip directory.
    Reading,
    /// Full check running (progress below).
    Checking,
}

#[derive(Debug, Clone)]
pub struct OpeningPackView {
    pub file_name: String,
    pub file_size: u64,
    pub phase: OpeningPhase,
    pub peek: Option<PeekSummary>,
    pub bytes_done: u64,
    pub bytes_total: u64,
    /// Smoothed read + check speed, bytes per second (0 = not known yet).
    pub bytes_per_sec: f64,
    pub queue_remaining: usize,
}

#[derive(Debug, Clone)]
pub struct BrokenPackView {
    pub file_name: String,
    pub technical_reason: String,
    pub is_signature_tampered: bool,
}

#[derive(Debug, Clone)]
pub struct ModConflictBanner {
    pub conflicting_files: Vec<String>,
    pub mods_dir: PathBuf,
}

#[derive(Debug, Clone)]
pub struct UnsupportedVersionBanner {
    pub detected_build_id: String,
    pub verified_build_id: String,
}

#[derive(Debug, Clone)]
pub enum ScreenState {
    FirstStart {
        probe_path: String,
    },
    GameNotFound {
        last_checked: String,
    },
    StageList,
    CatalogBrowser,
    ActionPreview(ActionPreviewView),
    WorkingProgress(ProgressView),
    JournalRecovery(JournalRecoveryView),
    LegacyConflict(LegacyConflictView),
    BrokenPack(BrokenPackView),
    /// A dropped / opened pack: shown at once, real card after ~1 ms, full check in background.
    OpeningPack(OpeningPackView),
    SelfCheckFailed {
        reason: String,
    },
}

#[derive(Debug, Clone)]
pub struct AppViewState {
    pub screen: ScreenState,
    pub game_root: Option<PathBuf>,
    pub game_build_id: Option<String>,
    pub mods_dir: Option<PathBuf>,
    pub drive_free_bytes: u64,
    pub drive_label: String,
    pub game_running: bool,
    pub offline_mode: bool,
    pub about_open: bool,
    pub filter_query: String,
    pub selected_stage_id: Option<String>,
    pub stages: Vec<StageRowView>,
    pub foreign_stages: Vec<ForeignStageView>,
    pub rebuild_prompt: Option<RebuildPromptView>,
    pub success_banner: Option<SuccessBanner>,
    pub mod_conflict: Option<ModConflictBanner>,
    pub acr_daily_notice: Option<String>,
    pub unsupported_game: Option<UnsupportedVersionBanner>,
    pub status_note: Option<String>,
    pub update_banner_dismissed: bool,
    pub catalog: CommunityCatalogSnapshot,
    pub catalog_loading: bool,
    pub catalog_filter_query: String,
    pub catalog_country_filter: Option<String>,
    pub catalog_surface_filter: Option<String>,
    /// Active `rsm-manager://install/<stage_id>` deep-link awaiting explicit user confirmation.
    pub deep_link_stage_id: Option<String>,
    /// Modal guidance when a clean-room `pack_kind: "recipe"` pack needs local user tools (`retoc`/`usmap`).
    pub recipe_tools_modal: Option<(String, String, PathBuf)>,
    /// File names currently dragged over the window (drop zone overlay). Empty = no drag.
    pub drop_hover_files: Vec<String>,
    /// Available newer RSM Stage Manager release (populated asynchronously on launch or manual check).
    pub manager_update_available: Option<crate::updater::UpdateManifest>,
    /// User clicked "Later" on the Stage Manager update banner for this session.
    pub manager_update_dismissed: bool,
    /// True while a background update check is in flight.
    pub manager_update_checking: bool,
    /// True while downloading/verifying/staging a Stage Manager self-update.
    pub manager_update_applying: bool,
    /// Short manual-check / progress status line (e.g. "Up to date (v0.1.4)").
    pub manager_update_status: Option<String>,
    /// Actionable self-update error (shown alongside the Download page fallback).
    pub manager_update_error: Option<String>,
}

impl Default for AppViewState {
    fn default() -> Self {
        Self {
            screen: ScreenState::FirstStart {
                probe_path: r"Scanning Steam libraries for AppID 3917090...".to_string(),
            },
            game_root: None,
            game_build_id: None,
            mods_dir: None,
            drive_free_bytes: 0,
            drive_label: "G:\\".to_string(),
            game_running: false,
            offline_mode: false,
            about_open: false,
            filter_query: String::new(),
            selected_stage_id: None,
            stages: Vec::new(),
            foreign_stages: Vec::new(),
            rebuild_prompt: None,
            success_banner: None,
            mod_conflict: None,
            acr_daily_notice: None,
            unsupported_game: None,
            status_note: None,
            update_banner_dismissed: false,
            catalog: CommunityCatalogSnapshot::default(),
            catalog_loading: false,
            catalog_filter_query: String::new(),
            catalog_country_filter: None,
            catalog_surface_filter: None,
            deep_link_stage_id: None,
            recipe_tools_modal: None,
            drop_hover_files: Vec::new(),
            manager_update_available: None,
            manager_update_dismissed: false,
            manager_update_checking: false,
            manager_update_applying: false,
            manager_update_status: None,
            manager_update_error: None,
        }
    }
}

pub fn format_gb(bytes: u64) -> String {
    if bytes >= 1_000_000_000 {
        format!("{:.2} GB", bytes as f64 / 1_000_000_000.0)
    } else if bytes >= 1_000_000 {
        format!("{:.1} MB", bytes as f64 / 1_000_000.0)
    } else if bytes >= 1_000 {
        format!("{:.1} KB", bytes as f64 / 1_000.0)
    } else {
        format!("{bytes} B")
    }
}

fn base_detected_state() -> AppViewState {
    AppViewState {
        screen: ScreenState::StageList,
        game_root: Some(PathBuf::from(
            r"G:\SteamLibrary\steamapps\common\Assetto Corsa Rally",
        )),
        game_build_id: Some("26756580".to_string()),
        mods_dir: Some(PathBuf::from(
            r"G:\SteamLibrary\steamapps\common\Assetto Corsa Rally\acr\Content\Paks\~mods",
        )),
        drive_free_bytes: 84_200_000_000,
        drive_label: "G:\\".to_string(),
        game_running: false,
        offline_mode: false,
        about_open: false,
        filter_query: String::new(),
        selected_stage_id: None,
        stages: Vec::new(),
        foreign_stages: Vec::new(),
        rebuild_prompt: None,
        success_banner: None,
        mod_conflict: None,
        acr_daily_notice: None,
        unsupported_game: None,
        status_note: None,
        update_banner_dismissed: false,
        catalog: CommunityCatalogSnapshot::default(),
        catalog_loading: false,
        catalog_filter_query: String::new(),
        catalog_country_filter: None,
        catalog_surface_filter: None,
        deep_link_stage_id: None,
        recipe_tools_modal: None,
        drop_hover_files: Vec::new(),
        manager_update_available: None,
        manager_update_dismissed: false,
        manager_update_checking: false,
        manager_update_applying: false,
        manager_update_status: None,
        manager_update_error: None,
    }
}

fn sample_contact_sheet_jpeg() -> Vec<u8> {
    let mut img = image::RgbImage::from_pixel(320, 180, image::Rgb([0x14, 0x17, 0x1d]));
    let panels = [
        (10u32, 10u32, 145u32, 74u32, [0x3d, 0x52, 0x6b]),
        (165, 10, 145, 74, [0x6e, 0x4f, 0x1e]),
        (10, 96, 145, 74, [0x24, 0x45, 0x36]),
        (165, 96, 145, 74, [0x3c, 0x46, 0x59]),
    ];
    for (x0, y0, w, h, rgb) in panels {
        for y in y0..(y0 + h) {
            for x in x0..(x0 + w) {
                img.put_pixel(x, y, image::Rgb(rgb));
            }
        }
    }
    let mut out = std::io::Cursor::new(Vec::new());
    let _ = image::DynamicImage::ImageRgb8(img).write_to(&mut out, image::ImageFormat::Jpeg);
    out.into_inner()
}

fn sample_stage_es5() -> StageRowView {
    StageRowView {
        stage_id: "es5bozouls".to_string(),
        rally_id: "rivesdolt".to_string(),
        rally_name: "Rives d\u{2019}Olt".to_string(),
        stage_name: "ES5 Bozouls - Bessuejouls".to_string(),
        maker_name: "El Corto Maltese".to_string(),
        maker_url: Some("https://ko-fi.com/cortomaltess".to_string()),
        display_label: Some("1.0".to_string()),
        build_number: "b18-20261201-2015".to_string(),
        full_build_id: "a3f9c012e4".to_string(),
        short_build_id: "a3f9c012e4".to_string(),
        stage_order: Some(1),
        pack_kind: PackKind::Cooked,
        size_bytes: 7_435_584_000,
        is_legacy: false,
        update_available_build: None,
        update_page_url: None,
        summary: Some(
            "10.3 km narrow tarmac stage across the limestone plateaus and canyons of northern Aveyron."
                .to_string(),
        ),
        surface: Some("TARMAC".to_string()),
        length_km: Some(10.3),
        signature_status: SignatureStatus::OfficialVerified {
            signer: "Rally Studio Maker".to_string(),
            key_fingerprint: "c1e86bfca52f".to_string(),
        },
        channel: StageChannel::Release,
        menu_art_approved_by: Some("ElCortoMaltess".to_string()),
        menu_art_approved_date: Some("2026-12-03".to_string()),
        contact_sheet_jpeg: None,
        terrain_accuracy: None,
    }
}

fn sample_stage_es6() -> StageRowView {
    StageRowView {
        stage_id: "es6estaing".to_string(),
        rally_id: "rivesdolt".to_string(),
        rally_name: "Rives d\u{2019}Olt".to_string(),
        stage_name: "ES6 Estaing - Le Nayrac".to_string(),
        maker_name: "El Corto Maltese".to_string(),
        maker_url: Some("https://ko-fi.com/cortomaltess".to_string()),
        display_label: Some("0.9-beta".to_string()),
        build_number: "b11-20261128-1840".to_string(),
        full_build_id: "7b21e809d1".to_string(),
        short_build_id: "7b21e809d1".to_string(),
        stage_order: Some(2),
        pack_kind: PackKind::Cooked,
        size_bytes: 6_180_000_000,
        is_legacy: false,
        update_available_build: None,
        update_page_url: None,
        summary: Some("Technical Lot valley climb from Estaing bridge.".to_string()),
        surface: Some("TARMAC".to_string()),
        length_km: Some(8.7),
        signature_status: SignatureStatus::Unsigned,
        channel: StageChannel::Draft,
        menu_art_approved_by: None,
        menu_art_approved_date: None,
        contact_sheet_jpeg: None,
        terrain_accuracy: None,
    }
}

fn sample_stage_causses() -> StageRowView {
    StageRowView {
        stage_id: "shakedown".to_string(),
        rally_id: "causses".to_string(),
        rally_name: "Terre des Causses".to_string(),
        stage_name: "Shakedown Villeneuve".to_string(),
        maker_name: "El Corto Maltese".to_string(),
        maker_url: Some("https://ko-fi.com/cortomaltess".to_string()),
        display_label: Some("1.0".to_string()),
        build_number: "b25-20261203-0550".to_string(),
        full_build_id: "4d01f98a22".to_string(),
        short_build_id: "4d01f98a22".to_string(),
        stage_order: Some(1),
        pack_kind: PackKind::Cooked,
        size_bytes: 1_735_112_189,
        is_legacy: false,
        update_available_build: None,
        update_page_url: None,
        summary: Some("Fast limestone gravel shakedown with sweeping crests.".to_string()),
        surface: Some("GRAVEL".to_string()),
        length_km: Some(2.1),
        signature_status: SignatureStatus::OfficialVerified {
            signer: "Rally Studio Maker".to_string(),
            key_fingerprint: "c1e86bfca52f".to_string(),
        },
        channel: StageChannel::Release,
        menu_art_approved_by: Some("ElCortoMaltess".to_string()),
        menu_art_approved_date: Some("2026-12-03".to_string()),
        contact_sheet_jpeg: Some(sample_contact_sheet_jpeg()),
        terrain_accuracy: None,
    }
}

fn sample_stage_snow() -> StageRowView {
    StageRowView {
        stage_id: "coldugalibier".to_string(),
        rally_id: "alpeshiver".to_string(),
        rally_name: "Alpes Hiver".to_string(),
        stage_name: "Col du Lautaret - Winter".to_string(),
        maker_name: "Rally Studio Maker".to_string(),
        maker_url: None,
        display_label: Some("0.8".to_string()),
        build_number: "b3-20261201-0810".to_string(),
        full_build_id: "9c82a10f44".to_string(),
        short_build_id: "9c82a10f44".to_string(),
        stage_order: Some(1),
        pack_kind: PackKind::Cooked,
        size_bytes: 4_150_000_000,
        is_legacy: false,
        update_available_build: None,
        update_page_url: None,
        summary: Some("Packed snow alpine hairpins and icy descents.".to_string()),
        surface: Some("SNOW".to_string()),
        length_km: Some(7.4),
        signature_status: SignatureStatus::Unsigned,
        channel: StageChannel::Release,
        menu_art_approved_by: None,
        menu_art_approved_date: None,
        contact_sheet_jpeg: None,
        terrain_accuracy: None,
    }
}

fn sample_legacy_es5() -> StageRowView {
    StageRowView {
        stage_id: "zz_aveyron_s_es5bozouls_p".to_string(),
        rally_id: "aveyron".to_string(),
        rally_name: "Legacy Single-Stage Install".to_string(),
        stage_name: "zz_aveyron_s_es5bozouls_P (Legacy ES5)".to_string(),
        maker_name: "El Corto Maltese".to_string(),
        maker_url: None,
        display_label: None,
        build_number: "legacy-single-stage".to_string(),
        full_build_id: "unmanaged".to_string(),
        short_build_id: "unmanaged".to_string(),
        stage_order: None,
        pack_kind: PackKind::Cooked,
        size_bytes: 7_433_638_051,
        is_legacy: true,
        update_available_build: None,
        update_page_url: None,
        summary: Some(
            "Detected legacy zz_aveyron_* files. Back them up or drop the updated ES5 .rsmstage pack to migrate."
                .to_string(),
        ),
        surface: Some("TARMAC".to_string()),
        length_km: None,
        signature_status: SignatureStatus::Unsigned,
        channel: StageChannel::Release,
        menu_art_approved_by: None,
        menu_art_approved_date: None,
        contact_sheet_jpeg: None,
        terrain_accuracy: None,
    }
}

/// Build deterministic view-state fixtures for all 17 window states from `design-brief.md`.
pub fn all_screenshot_fixtures() -> Vec<(&'static str, AppViewState)> {
    let mut fixtures = Vec::new();

    // 01: First start
    fixtures.push((
        "01_first_start",
        AppViewState {
            screen: ScreenState::FirstStart {
                probe_path: r"Checking G:\SteamLibrary\steamapps\appmanifest_3917090.acf"
                    .to_string(),
            },
            ..Default::default()
        },
    ));

    // 02: Game not found
    fixtures.push((
        "02_game_not_found",
        AppViewState {
            screen: ScreenState::GameNotFound {
                last_checked: r"C:\Program Files (x86)\Steam\steamapps\libraryfolders.vdf"
                    .to_string(),
            },
            ..Default::default()
        },
    ));

    // 03: Game running
    {
        let mut s = base_detected_state();
        s.game_running = true;
        s.stages = vec![sample_stage_es5()];
        fixtures.push(("03_game_running", s));
    }

    // 04: Empty (no stages)
    fixtures.push(("04_empty_no_stages", base_detected_state()));

    // 05: 1 stage installed
    {
        let mut s = base_detected_state();
        s.stages = vec![sample_stage_es5()];
        s.selected_stage_id = Some("es5bozouls".to_string());
        fixtures.push(("05_one_stage", s));
    }

    // 06: Many stages grouped by rally (TARMAC, GRAVEL, SNOW + legacy)
    {
        let mut s = base_detected_state();
        s.stages = vec![
            sample_stage_es5(),
            sample_stage_es6(),
            sample_stage_causses(),
            sample_stage_snow(),
            sample_legacy_es5(),
        ];
        fixtures.push(("06_many_stages_grouped", s));
    }

    // 07: Action preview (updating gravel stage with VERIFIED · OFFICIAL + UPDATING badge)
    {
        let mut s = base_detected_state();
        s.screen = ScreenState::ActionPreview(ActionPreviewView {
            operation: OperationKind::Update,
            headline: "UPDATE STAGE".to_string(),
            confirm_label: "UPDATE STAGE".to_string(),
            stage_name: "Shakedown Villeneuve".to_string(),
            rally_name: "Terre des Causses".to_string(),
            maker_name: "El Corto Maltese".to_string(),
            maker_url: Some("https://ko-fi.com/cortomaltess".to_string()),
            current_version: Some("v0.9  \u{2022}  b21-20261202-1420".to_string()),
            incoming_version: "v1.0  \u{2022}  b25-20261203-0550".to_string(),
            short_build_id: "4d01f98a22".to_string(),
            version_change: VersionChangeKind::Upgrade,
            old_version_short: Some("v0.9 (b21)".to_string()),
            new_version_short: "v1.0 (b25)".to_string(),
            signature_status: SignatureStatus::OfficialVerified {
                signer: "Rally Studio Maker".to_string(),
                key_fingerprint: "c1e86bfca52f".to_string(),
            },
            utoc_files_checked: 2268,
            is_legacy_migration: false,
            files: vec![
                PreviewFileRow {
                    action: "REPLACE".to_string(),
                    path: "~mods\\zz_rsm_tdc_causses917_P.pak".to_string(),
                    size_bytes: 347,
                },
                PreviewFileRow {
                    action: "REPLACE".to_string(),
                    path: "~mods\\zz_rsm_tdc_causses917_P.utoc".to_string(),
                    size_bytes: 563_415,
                },
                PreviewFileRow {
                    action: "REPLACE".to_string(),
                    path: "~mods\\zz_rsm_tdc_causses917_P.ucas".to_string(),
                    size_bytes: 1_734_548_427,
                },
                PreviewFileRow {
                    action: "REPLACE".to_string(),
                    path: "~mods\\zz_rsm_registry_P.{pak,utoc,ucas}".to_string(),
                    size_bytes: 148_000,
                },
            ],
            required_bytes: 1_735_260_189,
            available_bytes: 84_200_000_000,
            drive_label: "G:\\".to_string(),
            source_pack: None,
            target_stage_id: "causses917".to_string(),
            queue_remaining: 0,
            surface: Some("GRAVEL".to_string()),
            length_km: Some(2.1),
            channel: StageChannel::Release,
            menu_art_approved_by: Some("ElCortoMaltess".to_string()),
            menu_art_approved_date: Some("2026-12-03".to_string()),
            contact_sheet_jpeg: Some(sample_contact_sheet_jpeg()),
            unverified_risk_acknowledged: false,
            overwriting_verified_stage: false,
            pack_kind: PackKind::Cooked,
            recipe_tools_guidance: None,
            terrain_accuracy: None,
        });
        fixtures.push(("07_action_preview", s));
    }

    // 08: Working progress
    {
        let mut s = base_detected_state();
        s.screen = ScreenState::WorkingProgress(ProgressView {
            title: "INSTALLING ES5 BOZOULS - BESSUEJOULS".to_string(),
            step_index: 1,
            step_labels: [
                "1. Verify SHA-256 integrity".to_string(),
                "2. Write verified stage pack to ~mods".to_string(),
                "3. Rebuild zz_rsm_registry_P for all stages".to_string(),
            ],
            fraction: 0.43,
            detail_mono: "3.21 / 7.43 GB  •  410 MB/s  •  43%".to_string(),
            can_cancel: true,
        });
        fixtures.push(("08_working_progress", s));
    }

    // 09: Journal recovery
    {
        let mut s = base_detected_state();
        s.screen = ScreenState::JournalRecovery(JournalRecoveryView {
            stage_id: "es5bozouls".to_string(),
            operation: "Install".to_string(),
            interrupted_step: "staging_files".to_string(),
            detail: "A previous install of ES5 Bozouls was interrupted before registry swap. No corrupted registry was written; roll back to remove leftover temporary files."
                .to_string(),
        });
        fixtures.push(("09_journal_recovery", s));
    }

    // 10: Update available
    {
        let mut s = base_detected_state();
        let mut es5 = sample_stage_es5();
        es5.update_available_build = Some("v1.1 (b19-20261202-1100)".to_string());
        es5.update_page_url = Some("https://rallystudiomaker.com/stages/#es5bozouls".to_string());
        s.stages = vec![es5, sample_stage_causses()];
        fixtures.push(("10_update_available", s));
    }

    // 11: Error - no disk space
    {
        let mut s = base_detected_state();
        s.drive_free_bytes = 4_120_000_000;
        s.screen = ScreenState::ActionPreview(ActionPreviewView {
            operation: OperationKind::Install,
            headline: "INSTALL STAGE".to_string(),
            confirm_label: "INSTALL".to_string(),
            stage_name: "ES5 Bozouls - Bessuejouls".to_string(),
            rally_name: "Rives d\u{2019}Olt".to_string(),
            maker_name: "El Corto Maltese".to_string(),
            maker_url: Some("https://ko-fi.com/cortomaltess".to_string()),
            current_version: None,
            incoming_version: "1.0  •  b18-20261201-2015".to_string(),
            short_build_id: "a3f9c012e4".to_string(),
            version_change: VersionChangeKind::NewInstall,
            old_version_short: None,
            new_version_short: "v1.0 (b18)".to_string(),
            signature_status: SignatureStatus::Unsigned,
            utoc_files_checked: 4865,
            is_legacy_migration: false,
            files: vec![PreviewFileRow {
                action: "ADD".to_string(),
                path: "~mods\\zz_rsm_rivesdolt_es5bozouls_P.ucas".to_string(),
                size_bytes: 7_433_638_051,
            }],
            required_bytes: 7_930_000_000,
            available_bytes: 4_120_000_000,
            drive_label: "G:\\".to_string(),
            source_pack: None,
            target_stage_id: "es5bozouls".to_string(),
            queue_remaining: 0,
            surface: Some("TARMAC".to_string()),
            length_km: Some(10.3),
            channel: StageChannel::Draft,
            menu_art_approved_by: None,
            menu_art_approved_date: None,
            contact_sheet_jpeg: None,
            unverified_risk_acknowledged: false,
            overwriting_verified_stage: false,
            pack_kind: PackKind::Cooked,
            recipe_tools_guidance: None,
            terrain_accuracy: None,
        });
        fixtures.push(("11_error_no_disk_space", s));
    }

    // 12: Error - broken/tampered pack
    {
        let mut s = base_detected_state();
        s.screen = ScreenState::BrokenPack(BrokenPackView {
            file_name: "es5_bozouls_b18.rsmstage".to_string(),
            technical_reason:
                "Ed25519 cryptographic signature verification failed against manifest.json"
                    .to_string(),
            is_signature_tampered: true,
        });
        fixtures.push(("12_error_broken_pack", s));
    }

    // 13: Error - foreign mod conflict
    {
        let mut s = base_detected_state();
        s.stages = vec![sample_stage_es5()];
        s.mod_conflict = Some(ModConflictBanner {
            conflicting_files: vec![
                "zz_acrxs_registry_P.utoc".to_string(),
                "pakchunk99-WrcgTables_P.utoc".to_string(),
            ],
            mods_dir: PathBuf::from(
                r"G:\SteamLibrary\steamapps\common\Assetto Corsa Rally\acr\Content\Paks\~mods",
            ),
        });
        fixtures.push(("13_error_mod_conflict", s));
    }

    // 14: Error - unsupported game version
    {
        let mut s = base_detected_state();
        s.game_build_id = Some("28991004".to_string());
        s.stages = vec![sample_stage_es5()];
        s.unsupported_game = Some(UnsupportedVersionBanner {
            detected_build_id: "28991004".to_string(),
            verified_build_id: "26756580".to_string(),
        });
        fixtures.push(("14_error_unsupported_game_version", s));
    }

    // 15: Offline mode
    {
        let mut s = base_detected_state();
        s.offline_mode = true;
        s.stages = vec![sample_stage_es5()];
        fixtures.push(("15_offline_mode", s));
    }

    // 16: About box
    {
        let mut s = base_detected_state();
        s.stages = vec![sample_stage_es5()];
        s.about_open = true;
        fixtures.push(("16_about_box", s));
    }

    // 17: Self-check failed (tampered binary)
    fixtures.push((
        "17_self_check_failed",
        AppViewState {
            screen: ScreenState::SelfCheckFailed {
                reason: "Embedded fixed attribution block SHA-256 mismatch (expected bc9266e5ab..., got 0000000000...)".to_string(),
            },
            ..Default::default()
        },
    ));

    // 18: Legacy mod detected in ~mods (1-click backup & continue flow)
    {
        let mut s = base_detected_state();
        s.screen = ScreenState::LegacyConflict(LegacyConflictView {
            legacy_files: vec![
                "zz_aveyron_registry_P.pak".to_string(),
                "zz_aveyron_registry_P.utoc".to_string(),
                "zz_aveyron_registry_P.ucas".to_string(),
            ],
            mods_dir: PathBuf::from(
                r"G:\SteamLibrary\steamapps\common\Assetto Corsa Rally\acr\Content\Paks\~mods",
            ),
            pending_pack: Some(PathBuf::from("causses_shakedown_b6.rsmstage")),
            pending_stage_name: Some("Shakedown Villeneuve (Terre des Causses)".to_string()),
        });
        fixtures.push(("18_legacy_mod_detected", s));
    }

    // 19: v3 Security + Green Confirmation Banner + Foreign Stage Co-Management + Rebuild Registry
    {
        let mut s = base_detected_state();
        s.success_banner = Some(SuccessBanner {
            headline: "INSTALLED & REGISTERED \u{2014} Safe to launch Assetto Corsa Rally!"
                .to_string(),
            detail: "Terre des Causses: Shakedown Villeneuve (v1.0 \u{00b7} b25-20261203-0550) \u{2022} 11 DataTables merged into zz_rsm_registry_3_P."
                .to_string(),
        });
        let mut es5 = sample_stage_es5();
        es5.signature_status = SignatureStatus::Unsigned;
        s.stages = vec![sample_stage_causses(), es5];
        s.foreign_stages = vec![
            ForeignStageView {
                stem: "pakchunk99-SandoRegistry_2_P".to_string(),
                display_name: "Sando Registry (pakchunk99-SandoRegistry_2_P)".to_string(),
                has_menu_tables: true,
                is_parked: false,
                requires_priority_3: true,
                included_in_merge: true,
                file_count: 3,
                reason: Some("competing menu registry mod (pakchunk99-SandoRegistry_2_P)".to_string()),
            },
            ForeignStageView {
                stem: "zz_acrxs_registry_P".to_string(),
                display_name: "ACR XS Registry (zz_acrxs_registry_P)".to_string(),
                has_menu_tables: true,
                is_parked: true,
                requires_priority_3: false,
                included_in_merge: false,
                file_count: 3,
                reason: Some("competing menu registry mod (zz_acrxs_registry_P)".to_string()),
            },
        ];
        fixtures.push(("19_v3_security_and_foreign", s));
    }

    // 20: Draft dev-test preview (amber DRAFT · DEV TEST pill + local test notice, still installable)
    {
        let mut s = base_detected_state();
        s.screen = ScreenState::ActionPreview(ActionPreviewView {
            operation: OperationKind::Install,
            headline: "INSTALL STAGE".to_string(),
            confirm_label: "INSTALL STAGE".to_string(),
            stage_name: "ES6 Estaing - Le Nayrac".to_string(),
            rally_name: "Rives d\u{2019}Olt".to_string(),
            maker_name: "El Corto Maltese".to_string(),
            maker_url: Some("https://ko-fi.com/cortomaltess".to_string()),
            current_version: None,
            incoming_version: "0.9-dev  \u{2022}  b12-20261203-0915".to_string(),
            short_build_id: "8e10a44c91".to_string(),
            version_change: VersionChangeKind::NewInstall,
            old_version_short: None,
            new_version_short: "v0.9-dev (b12)".to_string(),
            signature_status: SignatureStatus::Unsigned,
            utoc_files_checked: 1842,
            is_legacy_migration: false,
            files: vec![
                PreviewFileRow {
                    action: "ADD".to_string(),
                    path: "~mods\\zz_rsm_rivesdolt_es6_P.pak".to_string(),
                    size_bytes: 347,
                },
                PreviewFileRow {
                    action: "ADD".to_string(),
                    path: "~mods\\zz_rsm_rivesdolt_es6_P.utoc".to_string(),
                    size_bytes: 420_000,
                },
                PreviewFileRow {
                    action: "ADD".to_string(),
                    path: "~mods\\zz_rsm_rivesdolt_es6_P.ucas".to_string(),
                    size_bytes: 2_180_000_000,
                },
            ],
            required_bytes: 2_184_620_347,
            available_bytes: 84_200_000_000,
            drive_label: "G:\\".to_string(),
            source_pack: None,
            target_stage_id: "es6estaing".to_string(),
            queue_remaining: 0,
            surface: Some("TARMAC".to_string()),
            length_km: Some(8.7),
            channel: StageChannel::Draft,
            menu_art_approved_by: None,
            menu_art_approved_date: None,
            contact_sheet_jpeg: None,
            unverified_risk_acknowledged: false,
            overwriting_verified_stage: false,
            pack_kind: PackKind::Cooked,
            recipe_tools_guidance: None,
            terrain_accuracy: None,
        });
        fixtures.push(("20_draft_preview", s));
    }

    // 21: Responsive layout proof (owner's 2026-12-04 screenshot): long draft title with many badges,
    //     an approved stage, and a third rally group. Rendered at several widths by `--render-states`.
    fixtures.push(("21_layout_long_title", layout_long_title_state()));

    // 22: In-app Verified Community Stage Catalog Browser (FR / PL / ES country badges, update badge, recipe pack)
    {
        let mut s = base_detected_state();
        s.screen = ScreenState::CatalogBrowser;
        s.stages = vec![sample_stage_es5()];
        s.catalog = CommunityCatalogSnapshot {
            trust_verified: true,
            updated_utc: Some("2026-12-11T12:00:00Z".to_string()),
            source_label: "https://rallystudiomaker.com/api/stages".to_string(),
            from_cache: false,
            allow_local_downloads: false,
            trust_catalog: None,
            error: None,
            stages: vec![
                CatalogStageView {
                    stage_id: "es5bozouls".to_string(),
                    rally_id: "rivesdolt".to_string(),
                    rally_name: "Rives d\u{2019}Olt".to_string(),
                    stage_name: "ES5 Bozouls - Bessuejouls".to_string(),
                    country_code: Some("FR".to_string()),
                    surface: Some("TARMAC".to_string()),
                    length_km: Some(10.3),
                    stage_order: Some(1),
                    maker_name: "Rally Studio Maker".to_string(),
                    maker_url: None,
                    build_id: Some("ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff".to_string()),
                    build_number: Some("b21-20261211-1000".to_string()),
                    display_label: Some("1.2".to_string()),
                    pack_kind: PackKind::Cooked,
                    sha256: Some("a".repeat(64)),
                    size_bytes: Some(7_435_584_000),
                    download_url: Some("https://rallystudiomaker.com/downloads/es5bozouls.rsmstage".to_string()),
                    page_url: Some("https://rallystudiomaker.com/stages/#es5bozouls".to_string()),
                    summary: Some("Technical limestone tarmac canyon stage.".to_string()),
                    trust_badge: CatalogTrustBadge::VerifiedCatalog,
                },
                CatalogStageView {
                    stage_id: "mikolajki_ss1".to_string(),
                    rally_id: "rajdpolski".to_string(),
                    rally_name: "Rajd Polski".to_string(),
                    stage_name: "SS1 Mikolajki Arena".to_string(),
                    country_code: Some("PL".to_string()),
                    surface: Some("GRAVEL".to_string()),
                    length_km: Some(6.8),
                    stage_order: Some(1),
                    maker_name: "Community Builder".to_string(),
                    maker_url: None,
                    build_id: Some("b".repeat(64)),
                    build_number: Some("b4-20261210-1600".to_string()),
                    display_label: Some("1.0".to_string()),
                    pack_kind: PackKind::Recipe,
                    sha256: Some("b".repeat(64)),
                    size_bytes: Some(18_400_000),
                    download_url: Some("https://rallystudiomaker.com/downloads/mikolajki_ss1.rsmstage".to_string()),
                    page_url: None,
                    summary: Some("Fast Masurian gravel stage packaged as a zero-game-byte recipe.".to_string()),
                    trust_badge: CatalogTrustBadge::VerifiedCatalog,
                },
                CatalogStageView {
                    stage_id: "catalunya_ss1".to_string(),
                    rally_id: "catalunya".to_string(),
                    rally_name: "Rally Catalunya".to_string(),
                    stage_name: "SS1 Terra Alta".to_string(),
                    country_code: Some("ES".to_string()),
                    surface: Some("TARMAC".to_string()),
                    length_km: Some(11.4),
                    stage_order: Some(1),
                    maker_name: "Community Builder".to_string(),
                    maker_url: None,
                    build_id: Some("c".repeat(64)),
                    build_number: Some("b2-20261209-1400".to_string()),
                    display_label: Some("1.0".to_string()),
                    pack_kind: PackKind::Cooked,
                    sha256: Some("c".repeat(64)),
                    size_bytes: Some(2_900_000_000),
                    download_url: Some("https://rallystudiomaker.com/downloads/catalunya_ss1.rsmstage".to_string()),
                    page_url: None,
                    summary: Some("Flowing mountain switchbacks in Tarragona.".to_string()),
                    trust_badge: CatalogTrustBadge::VerifiedCatalog,
                },
            ],
        };
        fixtures.push(("22_catalog_browser", s));
    }

    // 23: Low-Accuracy Terrain Badges (Grade A accurate = no badge, Grade B 5 m DTM = amber, Grade C 30 m DEM = red)
    {
        let mut s = base_detected_state();
        let mut grade_a = sample_stage_es5();
        grade_a.terrain_accuracy = Some(TerrainAccuracy {
            schema: TERRAIN_ACCURACY_SCHEMA.to_string(),
            grade: "A".to_string(),
            dtm_res_m: Some(0.5),
            has_canopy_lidar: true,
            accurate: true,
            badge: None,
            warning: None,
        });

        let mut grade_b = sample_stage_causses();
        grade_b.stage_id = "dtm5_stage".to_string();
        grade_b.stage_name = "SS1 Coarse Plateau (5 m DTM)".to_string();
        grade_b.terrain_accuracy = Some(TerrainAccuracy {
            schema: TERRAIN_ACCURACY_SCHEMA.to_string(),
            grade: "B".to_string(),
            dtm_res_m: Some(5.0),
            has_canopy_lidar: false,
            accurate: false,
            badge: Some("LOW-ACCURACY TERRAIN (5 m DTM \u{2014} no LiDAR)".to_string()),
            warning: Some(
                "Coarse DTM terrain (5 m, no LiDAR): road camber, ditches, banks, and tree heights are approximated."
                    .to_string(),
            ),
        });

        let mut grade_c = sample_stage_snow();
        grade_c.stage_id = "dem30_stage".to_string();
        grade_c.stage_name = "SS2 Alpine Pass (30 m DEM)".to_string();
        grade_c.terrain_accuracy = Some(TerrainAccuracy {
            schema: TERRAIN_ACCURACY_SCHEMA.to_string(),
            grade: "C".to_string(),
            dtm_res_m: Some(30.0),
            has_canopy_lidar: false,
            accurate: false,
            badge: Some("LOW-ACCURACY TERRAIN (30 m DEM \u{2014} no LiDAR)".to_string()),
            warning: Some(
                "Very coarse DEM terrain (30 m, no LiDAR): road profile, camber, ditches, banks, and tree heights are rough approximations."
                    .to_string(),
            ),
        });

        s.stages = vec![grade_a, grade_b, grade_c];
        fixtures.push(("23_low_accuracy_terrain", s));
    }


    // 24-29 (0.1.3): opening a pack - instant skeleton, real card + live check, drop zone, plain errors.
    let fixture_card = {
        let (w, h) = (320usize, 180usize);
        let mut px = Vec::with_capacity(w * h);
        for y in 0..h {
            for x in 0..w {
                let sky = y < h * 9 / 20;
                let road = (x as i32 - (w as i32 / 2 + (y as i32 - 90) / 2)).abs() < (y as i32 - 70).max(0) / 2;
                let c = if sky {
                    egui::Color32::from_rgb(170 - (y as u8 / 2), 190 - (y as u8 / 3), 215)
                } else if road {
                    egui::Color32::from_rgb(96, 92, 88)
                } else {
                    egui::Color32::from_rgb(70 + (x % 7) as u8, 104 + (y % 5) as u8, 52)
                };
                px.push(c);
            }
        }
        std::sync::Arc::new(egui::ColorImage { size: [w, h], pixels: px })
    };
    let peek = |change: VersionChangeKind, installed: Option<&str>| PeekSummary {
        stage_name: "SS2 Espalion".to_string(),
        rally_name: "Rives d'Olt".to_string(),
        maker_name: "El Corto Maltese".to_string(),
        incoming_version: "v0.4 \u{00b7} b4-20261217-1530".to_string(),
        surface: Some("TARMAC".to_string()),
        length_km: Some(9.8),
        version_change: change,
        installed_version: installed.map(str::to_string),
        card_image: Some(fixture_card.clone()),
    };
    {
        let mut s = base_detected_state();
        s.screen = ScreenState::OpeningPack(OpeningPackView {
            file_name: "rives-d-olt-ss2-espalion_4.rsmstage".to_string(),
            file_size: 2_827_466_473,
            phase: OpeningPhase::Reading,
            peek: None,
            bytes_done: 0,
            bytes_total: 2_827_466_473,
            bytes_per_sec: 0.0,
            queue_remaining: 0,
        });
        fixtures.push(("24_opening_skeleton", s));
    }
    {
        let mut s = base_detected_state();
        s.screen = ScreenState::OpeningPack(OpeningPackView {
            file_name: "rives-d-olt-ss2-espalion_4.rsmstage".to_string(),
            file_size: 2_827_466_473,
            phase: OpeningPhase::Checking,
            peek: Some(peek(VersionChangeKind::NewInstall, None)),
            bytes_done: 1_216_000_000,
            bytes_total: 2_827_466_473,
            bytes_per_sec: 1_047_000_000.0,
            queue_remaining: 1,
        });
        fixtures.push(("25_opening_checking_new", s));
    }
    {
        let mut s = base_detected_state();
        s.screen = ScreenState::OpeningPack(OpeningPackView {
            file_name: "rives-d-olt-ss2-espalion_4.rsmstage".to_string(),
            file_size: 2_827_466_473,
            phase: OpeningPhase::Checking,
            peek: Some(peek(VersionChangeKind::Upgrade, Some("v0.3 (b3)"))),
            bytes_done: 2_400_000_000,
            bytes_total: 2_827_466_473,
            bytes_per_sec: 1_030_000_000.0,
            queue_remaining: 0,
        });
        fixtures.push(("26_opening_checking_update", s));
    }
    {
        let mut s = base_detected_state();
        s.screen = ScreenState::OpeningPack(OpeningPackView {
            file_name: "rives-d-olt-ss2-espalion_4.rsmstage".to_string(),
            file_size: 2_827_466_473,
            phase: OpeningPhase::Checking,
            peek: Some(peek(VersionChangeKind::Downgrade, Some("v0.5 (b5)"))),
            bytes_done: 300_000_000,
            bytes_total: 2_827_466_473,
            bytes_per_sec: 990_000_000.0,
            queue_remaining: 0,
        });
        fixtures.push(("27_opening_checking_older", s));
    }
    {
        let mut s = base_detected_state();
        s.drop_hover_files = vec!["rives-d-olt-ss2-espalion_4.rsmstage".to_string()];
        fixtures.push(("28_drop_hover", s));
    }
    {
        let mut s = base_detected_state();
        s.drop_hover_files = vec!["holiday_photo.jpg".to_string()];
        fixtures.push(("29_drop_hover_not_a_pack", s));
    }
    {
        let mut s = base_detected_state();
        s.screen = ScreenState::BrokenPack(BrokenPackView {
            file_name: "rives-d-olt-ss2-espalion_4.rsmstage".to_string(),
            technical_reason: "size mismatch for 'stage/zz_rsm_rsmtest_rivesdoltss2espaliont4_P.ucas': expected 2826463588 bytes, got 1048576000 bytes".to_string(),
            is_signature_tampered: false,
        });
        fixtures.push(("30_broken_pack_incomplete", s));
    }
    fixtures
}

/// Fixture for the responsive layout proof: reproduces the owner's 2026-12-04 screenshot
/// (long draft title + 5 badges + note line, one ART APPROVED stage, three rally groups).
pub fn layout_long_title_state() -> AppViewState {
    let mut s = base_detected_state();
    s.drive_free_bytes = 768_790_000_000;
    let test_stage = StageRowView {
        stage_id: "rsmtest_tile_a".to_string(),
        rally_id: "rsmtest".to_string(),
        rally_name: "RSM TEST".to_string(),
        stage_name: "TEST RSM proof tile A - technique A: VT masks + external blend".to_string(),
        maker_name: "RSM TEST".to_string(),
        maker_url: None,
        display_label: Some("TEST".to_string()),
        build_number: "b2".to_string(),
        full_build_id: "a2232f5c4d".to_string(),
        short_build_id: "a2232f5c4d".to_string(),
        stage_order: None,
        pack_kind: PackKind::Cooked,
        size_bytes: 327_000_000,
        is_legacy: false,
        update_available_build: None,
        update_page_url: None,
        summary: None,
        surface: Some("GRAVEL".to_string()),
        length_km: Some(0.8),
        signature_status: SignatureStatus::Unsigned,
        channel: StageChannel::Draft,
        menu_art_approved_by: None,
        menu_art_approved_date: None,
        contact_sheet_jpeg: None,
        terrain_accuracy: None,
    };
    let mut es5 = sample_stage_es5();
    es5.maker_name = "ElCortoMaltess".to_string();
    es5.maker_url = None;
    es5.display_label = Some("20".to_string());
    es5.build_number = "b20".to_string();
    es5.short_build_id = "7da9ee774e".to_string();
    es5.size_bytes = 5_310_000_000;
    es5.signature_status = SignatureStatus::CatalogVerified {
        title: "ES5 Bozouls - Bessuejouls".to_string(),
        maker: "ElCortoMaltess".to_string(),
        catalog_updated_utc: "2026-12-04T00:00:00Z".to_string(),
    };
    es5.menu_art_approved_date = Some("2026-12-04".to_string());
    es5.contact_sheet_jpeg = Some(sample_contact_sheet_jpeg());
    let mut causses = sample_stage_causses();
    causses.size_bytes = 7_650_000_000;
    s.stages = vec![test_stage, es5, causses];
    s
}
